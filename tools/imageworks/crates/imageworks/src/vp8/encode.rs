//! The writing side: one still picture in, one VP8 key frame out.
//!
//! Every macroblock is coded each way that looks promising, exactly as a decoder will rebuild it, and the way with
//! the least squared error plus price in bits is kept. The rows of macroblocks run together ([`wave`]), the
//! coefficients go into eight partitions written at once, and the picture a decoder will make of the file is
//! there without decoding it.
//!
//! The choice by rate and distortion, the busier-is-coarser segments and the scale from quality to quantiser follow
//! webp-lossy 0.2.0. Copyright Alakazam Labs. MIT OR Apache-2.0. See tools/imageworks/LICENSE-webp-lossy.
use super::entropy::{Coeffs, Context};
use super::filter::{self, Filter};
use super::pixels::{Plane, intra, predict};
use super::tables::{AC_QUANT, COEFF_PROBS, COEFF_UPDATE_PROBS, DC_QUANT, Tables, ZIGZAG};
use super::write::{self, Counts, INTRA, MAX_LEVEL, Prices, WHOLE, Writer};
use super::{Frame, Header, Intra, Mode, Modes, Segment, wave};
use rayon::prelude::*;
use std::sync::LazyLock;

/// The longest side a VP8 frame can have.
pub(crate) const MAX_SIDE: usize = 16_383;
/// The first partition's size has 19 bits.
const MAX_FIRST: usize = (1 << 19) - 1;

/// A picture as the encoder reads it: 4:2:0 planes of whole macroblocks, and how busy each macroblock is.
pub(crate) struct Source {
    width: usize,
    height: usize,
    cols: usize,
    rows: usize,
    planes: [Vec<u8>; 3],
    segment: Vec<u8>,
    /// How much busier than the picture each segment is, in powers of two of its activity.
    busier: Vec<f64>,
}

impl Source {
    /// `pixels` has 3 channels, or 4 with alpha last. The colour under wholly transparent pixels is not kept.
    pub fn new(pixels: &[u8], width: usize, height: usize) -> Self {
        let channels = pixels.len() / (width * height);
        let (cols, rows) = (width.div_ceil(16), height.div_ceil(16));
        let size = cols * rows * 64;
        let mut planes = [vec![0; 4 * size], vec![0; size], vec![0; size]];
        let [y, u, v] = &mut planes;
        let stride = cols * 16;
        y.par_chunks_mut(stride * 16)
            .zip(u.par_chunks_mut(stride * 4))
            .zip(v.par_chunks_mut(stride * 4))
            .enumerate()
            .for_each(|(r, ((y, u), v))| {
                let line = |i: usize| {
                    let at = (r * 16 + i).min(height - 1) * width * channels;
                    &pixels[at..at + width * channels]
                };
                if channels == 4 {
                    convert::<4>(line, y, u, v);
                    hide(line, y, u, v);
                } else {
                    convert::<3>(line, y, u, v);
                }
            });
        let (segment, busier) = segments(&planes[0], cols, rows);
        Self {
            width,
            height,
            cols,
            rows,
            planes,
            segment,
            busier,
        }
    }
}

/// One row of macroblocks to Y'CbCr (Rec. 601, 16 to 235), its edge pixels repeated.
fn convert<'a, const N: usize>(
    line: impl Fn(usize) -> &'a [u8],
    y: &mut [u8],
    u: &mut [u8],
    v: &mut [u8],
) {
    let stride = y.len() / 16;
    let mut sums = vec![[0i32; 3]; stride / 2];
    for i in 0..16 {
        let row = line(i).as_chunks::<N>().0;
        let out = &mut y[i * stride..][..stride];
        for (out, p) in out.iter_mut().zip(row) {
            let [r, g, b] = [p[0], p[1], p[2]].map(i32::from);
            *out = ((16829 * r + 33039 * g + 6416 * b + (16 << 16) + (1 << 15)) >> 16) as u8;
        }
        let last = out[row.len() - 1];
        out[row.len()..].fill(last);
        if i % 2 == 0 {
            sums.fill([0; 3]);
        }
        let (pairs, odd) = row.as_chunks::<2>();
        for (sum, [a, b]) in sums.iter_mut().zip(pairs) {
            for c in 0..3 {
                sum[c] += i32::from(a[c]) + i32::from(b[c]);
            }
        }
        if let [p] = odd {
            for c in 0..3 {
                sums[pairs.len()][c] += 2 * i32::from(p[c]);
            }
        }
        if i % 2 == 1 {
            let half = row.len().div_ceil(2);
            let chroma = |out: &mut [u8], k: [i32; 3]| {
                let out = &mut out[i / 2 * (stride / 2)..][..stride / 2];
                for (out, s) in out.iter_mut().zip(&sums[..half]) {
                    let sum = k[0] * s[0] + k[1] * s[1] + k[2] * s[2];
                    *out = ((sum + (128 << 18) + (1 << 17)) >> 18) as u8;
                }
                let last = out[half - 1];
                out[half..].fill(last);
            };
            chroma(u, [-9714, -19070, 28784]);
            chroma(v, [28784, -24103, -4681]);
        }
    }
}

/// Give wholly transparent pixels the mean of the visible ones in their macroblock, or the last mean to the left.
fn hide<'a>(line: impl Fn(usize) -> &'a [u8], y: &mut [u8], u: &mut [u8], v: &mut [u8]) {
    let stride = y.len() / 16;
    let alpha: Vec<bool> = (0..16)
        .flat_map(|i| {
            let row = line(i).as_chunks::<4>().0;
            let last = row[row.len() - 1][3];
            let pad = stride - row.len();
            row.iter()
                .map(|p| p[3])
                .chain(std::iter::repeat_n(last, pad))
        })
        .map(|a| a > 0)
        .collect();
    let visible = |x: usize, y: usize, n: usize| {
        let scale = 16 / n;
        (0..scale * scale).any(|i| alpha[(y * scale + i / scale) * stride + x * scale + i % scale])
    };
    for (plane, n) in [(y, 16), (u, 8), (v, 8)] {
        let stride = stride * n / 16;
        let mut mean = 128;
        for x in (0..stride).step_by(n) {
            let (mut sum, mut count) = (0, 0);
            for i in 0..n * n {
                if visible(x + i % n, i / n, n) {
                    sum += u32::from(plane[i / n * stride + x + i % n]);
                    count += 1;
                }
            }
            if let Some(m) = (sum + count / 2).checked_div(count) {
                mean = m as u8;
            }
            if count < (n * n) as u32 {
                for i in 0..n * n {
                    if !visible(x + i % n, i / n, n) {
                        plane[i / n * stride + x + i % n] = mean;
                    }
                }
            }
        }
    }
}

/// Sort macroblocks into up to four groups by how busy their luma is: noise hides coarser steps.
fn segments(y: &[u8], cols: usize, rows: usize) -> (Vec<u8>, Vec<f64>) {
    let stride = cols * 16;
    let mut busy = vec![0f64; cols * rows];
    busy.par_chunks_mut(cols)
        .zip(y.par_chunks(stride * 16))
        .for_each(|(busy, y)| {
            for (x, busy) in busy.iter_mut().enumerate() {
                let mut sum = 0;
                for b in 0..16 {
                    let block: [[u8; 4]; 4] = std::array::from_fn(|r| {
                        let at = (b / 4 * 4 + r) * stride + x * 16 + b % 4 * 4;
                        *y[at..].first_chunk().unwrap()
                    });
                    let block = block.as_flattened();
                    let mean = (block.iter().map(|&v| u32::from(v)).sum::<u32>() + 8) / 16;
                    sum += block
                        .iter()
                        .map(|&v| u32::from(v).abs_diff(mean))
                        .sum::<u32>();
                }
                *busy = f64::from(1 + sum).ln();
            }
        });
    let mut sorted = busy.clone();
    sorted.sort_unstable_by(f64::total_cmp);
    let mut centres: Vec<f64> = (0..4)
        .map(|i| sorted[(2 * i + 1) * busy.len() / 8])
        .collect();
    centres.dedup();
    if busy.len() < 4 || centres.len() < 2 {
        return (Vec::new(), vec![0.]);
    }
    // The nearest centre changes halfway between two, and sorted values fall in runs: k-means on prefix sums.
    let mut sums = vec![0.; sorted.len() + 1];
    for (i, v) in sorted.iter().enumerate() {
        sums[i + 1] = sums[i] + v;
    }
    let middles =
        |centres: &[f64]| -> Vec<f64> { centres.windows(2).map(|c| (c[0] + c[1]) / 2.).collect() };
    for _ in 0..12 {
        let mut from = 0;
        let ends: Vec<usize> = middles(&centres)
            .iter()
            .map(|&m| sorted.partition_point(|&v| v <= m))
            .chain([sorted.len()])
            .collect();
        for (centre, end) in centres.iter_mut().zip(ends) {
            if end > from {
                *centre = (sums[end] - sums[from]) / (end - from) as f64;
            }
            from = end;
        }
    }
    let middles = middles(&centres);
    let segment = busy
        .iter()
        .map(|v| middles.iter().filter(|m| v > m).count() as u8)
        .collect();
    let mean = sums[sorted.len()] / sorted.len() as f64;
    (segment, centres.iter().map(|c| c - mean).collect())
}

/// The quantiser index for a quality from 1 to 100, at about the file size libwebp gives the same number.
fn index(quality: u8) -> u8 {
    const POINTS: [(f64, f64); 9] = [
        (0., 90.),
        (20., 50.),
        (35., 39.),
        (50., 31.),
        (65., 24.),
        (75., 20.),
        (85., 10.),
        (92., 4.),
        (100., 0.),
    ];
    let q = f64::from(quality.min(100));
    let i = POINTS.iter().position(|p| q <= p.0).unwrap().max(1);
    let ((a, x), (b, y)) = (POINTS[i - 1], POINTS[i]);
    (x + (y - x) * (q - a) / (b - a)).round() as u8
}

/// A segment's steps, as reciprocals to multiply by.
struct Steps {
    /// Luma, second-order luma and chroma.
    kinds: [Step; 3],
    /// Squared error worth 1/256 bit, times 65536.
    lambda: u64,
}
struct Step {
    q: [i32; 2],
    reciprocal: [u32; 2],
    /// Added before dividing, in 65536ths of a level: below a half, small levels fall to zero.
    round: [u32; 2],
}

impl Steps {
    fn new(s: &Segment) -> Self {
        let step = |q: [i32; 2], ac: f64| Step {
            q,
            // Exact enough for magnitudes under 2^15 and steps from 4 to 314.
            reciprocal: q.map(|q| (1u32 << 16).div_ceil(q as u32)),
            round: [1 << 15, (ac * 65536.) as u32],
        };
        let ac = f64::from(s.y[1]);
        Self {
            kinds: [step(s.y, 0.35), step(s.y2, 0.5), step(s.uv, 0.5)],
            lambda: (0.06 * ac * ac / 4. * 256.).max(1.) as u64,
        }
    }
}

impl Step {
    /// Levels in scan order and one past the last that isn't zero.
    #[inline]
    fn quantise(&self, block: &[i32; 16], first: usize) -> ([i16; 16], u8) {
        let mut levels = [0i16; 16];
        for (n, out) in levels.iter_mut().enumerate() {
            let v = block[usize::from(ZIGZAG[n])];
            let ac = usize::from(n > 0);
            let level = (v.unsigned_abs() * self.reciprocal[ac] + self.round[ac]) >> 16;
            let level = level.min(MAX_LEVEL as u32) as i32;
            *out = if v < 0 { -level } else { level } as i16;
        }
        if first == 1 {
            levels[0] = 0;
        }
        let end = levels
            .iter()
            .rposition(|&v| v != 0)
            .map_or(0, |n| n as u8 + 1);
        (levels, end)
    }
    /// What the decoder multiplies out, in raster order.
    #[inline]
    fn restore(&self, levels: &[i16; 16]) -> [i32; 16] {
        let mut out = [0; 16];
        for (n, &v) in levels.iter().enumerate() {
            out[usize::from(ZIGZAG[n])] = i32::from(v) * self.q[usize::from(n > 0)];
        }
        out
    }
}

type Block = [[u8; 4]; 4];

#[inline(always)]
fn transpose(m: [[i32; 4]; 4]) -> [[i32; 4]; 4] {
    std::array::from_fn(|r| std::array::from_fn(|c| m[c][r]))
}

/// The transpose of the decoder's inverse, so what isn't quantised comes back.
#[inline]
fn forward(source: &Block, guess: &Block) -> [i32; 16] {
    // √2·cos(π/8) and √2·sin(π/8) in 4096ths.
    const C: i32 = 5352;
    const S: i32 = 2217;
    #[inline(always)]
    fn pass<const SHIFT: i32>(m: [[i32; 4]; 4]) -> [[i32; 4]; 4] {
        let mut out = [[0; 4]; 4];
        let half = 1 << (SHIFT - 1);
        for i in 0..4 {
            let (a, b) = (m[0][i] + m[3][i], m[1][i] + m[2][i]);
            let (d, e) = (m[0][i] - m[3][i], m[1][i] - m[2][i]);
            out[0][i] = (((a + b) << 12) + half) >> SHIFT;
            out[2][i] = (((a - b) << 12) + half) >> SHIFT;
            out[1][i] = (C * d + S * e + half) >> SHIFT;
            out[3][i] = (S * d - C * e + half) >> SHIFT;
        }
        out
    }
    let residual: [[i32; 4]; 4] = std::array::from_fn(|r| {
        std::array::from_fn(|c| i32::from(source[r][c]) - i32::from(guess[r][c]))
    });
    // Keep three more bits between the passes, then halve.
    let rows = pass::<9>(residual);
    let out = transpose(pass::<16>(transpose(rows)));
    *out.as_flattened().first_chunk().unwrap()
}

/// The same for the sixteen DCs.
fn forward_dc(v: &[i32; 16]) -> [i32; 16] {
    let pass = |m: [[i32; 4]; 4]| -> [[i32; 4]; 4] {
        let mut out = [[0; 4]; 4];
        for i in 0..4 {
            let (a, b) = (m[0][i] + m[3][i], m[1][i] + m[2][i]);
            let (d, e) = (m[0][i] - m[3][i], m[1][i] - m[2][i]);
            out[0][i] = a + b;
            out[1][i] = d + e;
            out[2][i] = a - b;
            out[3][i] = d - e;
        }
        out
    };
    let m = std::array::from_fn(|r| std::array::from_fn(|c| v[4 * r + c]));
    let out = transpose(pass(transpose(pass(m))));
    std::array::from_fn(|i| (out[i / 4][i % 4] + 1) >> 1)
}

/// The decoder's inverse transform added to the guess. The encoder's own levels keep every product in 32 bits.
#[inline]
fn rebuild(block: &[i32; 16], guess: &Block) -> Block {
    #[inline(always)]
    fn pass(m: [[i32; 4]; 4]) -> [[i32; 4]; 4] {
        let mut out = [[0; 4]; 4];
        for i in 0..4 {
            let [a, b, c, d] = [m[0][i], m[1][i], m[2][i], m[3][i]];
            let u = ((b * 35468) >> 16) - d - ((d * 20091) >> 16);
            let v = b + ((b * 20091) >> 16) + ((d * 35468) >> 16);
            out[0][i] = a + c + v;
            out[1][i] = a - c + u;
            out[2][i] = a - c - u;
            out[3][i] = a + c - v;
        }
        out
    }
    let m = std::array::from_fn(|r| std::array::from_fn(|c| block[4 * r + c]));
    let out = transpose(pass(transpose(pass(m))));
    std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            (i32::from(guess[r][c]) + ((out[r][c] + 4) >> 3)).clamp(0, 255) as u8
        })
    })
}

#[inline]
fn error<const W: usize, const H: usize>(a: &[[u8; W]; H], b: &[[u8; W]; H]) -> u32 {
    let mut sum = 0;
    for (a, b) in a.iter().zip(b) {
        for (&a, &b) in a.iter().zip(b) {
            let d = i32::from(a) - i32::from(b);
            sum += (d * d) as u32;
        }
    }
    sum
}

/// Squared error plus the price of the bits, both times 65536.
#[inline]
fn weigh(error: u32, bits: u32, lambda: u64) -> u64 {
    (u64::from(error) << 16) + lambda * u64::from(bits)
}

/// A transformed block: its levels in scan order, one past the last, and the picture it makes.
#[derive(Clone, Copy)]
struct Coded {
    levels: [i16; 16],
    end: u8,
    pixels: Block,
}

/// What a macroblock leaves for the one below it.
#[derive(Clone, Copy)]
struct Above {
    y: [u8; 16],
    uv: [[u8; 8]; 2],
    modes: [Intra; 4],
    nonzero: Context,
}

/// What it leaves for the one to its right: the last column, and the pixel above and to the left of that one.
#[derive(Clone, Copy)]
struct Left {
    y: [u8; 16],
    uv: [[u8; 8]; 2],
    corner: [u8; 3],
    modes: [Intra; 4],
    nonzero: Context,
}

/// One macroblock as decided.
#[derive(Clone, Default)]
struct Macroblock {
    modes: Modes,
    coeffs: Coeffs,
    /// The contexts it leaves below and to its right.
    nonzero: Context,
    nonzero_left: Context,
}

/// Lines a filtered row keeps of the row above.
const OVERLAP: usize = 4;

/// A row of macroblocks at work. Its pixels have [`OVERLAP`] lines above them for the filter.
struct Row {
    at: usize,
    left: Left,
    pixels: [Vec<u8>; 3],
}

/// A frame decided but not yet written.
pub(crate) struct Coding<'a> {
    source: &'a Source,
    header: Header,
    /// Each segment's quantiser index.
    indices: [u8; 4],
    macroblocks: Vec<Macroblock>,
    rows: Vec<Row>,
}

/// Decide every macroblock at `quality`. `keep` keeps the pixels a decoder will make, for [`Coding::picture`].
pub(crate) fn encode(source: &Source, quality: u8, keep: bool) -> Coding<'_> {
    decide(source, quality, keep, true)
}

fn decide(source: &Source, quality: u8, keep: bool, split: bool) -> Coding<'_> {
    static PRICES: LazyLock<Prices> = LazyLock::new(Prices::new);
    let base = f64::from(AC_QUANT[usize::from(index(quality))]);
    let mut header = Header {
        segments: [Segment::default(); 4],
        map: None,
        skip: None,
        simple: false,
        sharpness: 0,
        probs: COEFF_PROBS,
    };
    let mut indices = [0; 4];
    for (i, (index, segment)) in indices.iter_mut().zip(&mut header.segments).enumerate() {
        // Segments without macroblocks repeat the last one's.
        let busier = source.busier[i.min(source.busier.len() - 1)];
        let target = base * (0.45 * busier).exp2();
        let q = (0..128)
            .min_by(|&a, &b| {
                let off = |q: usize| (f64::from(AC_QUANT[q]) - target).abs();
                off(a).total_cmp(&off(b))
            })
            .unwrap();
        *index = q as u8;
        let (dc, ac) = (i32::from(DC_QUANT[q]), i32::from(AC_QUANT[q]));
        *segment = Segment {
            y: [dc, ac],
            y2: [2 * dc, (ac * 155 / 100).max(8)],
            uv: [dc.min(132), ac],
            level: [(q as f64 * 0.17).min(63.) as u8; 2],
        };
    }
    let coder = Coder {
        source,
        prices: &PRICES,
        steps: header.segments.each_ref().map(Steps::new),
        split,
        keep,
    };
    let stride = source.cols * 16;
    let mut macroblocks = vec![Macroblock::default(); source.cols * source.rows];
    let mut rows: Vec<Row> = (0..source.rows)
        .map(|at| Row {
            at,
            left: Left {
                y: [129; 16],
                uv: [[129; 8]; 2],
                corner: [if at == 0 { 127 } else { 129 }; 3],
                modes: [Intra::Dc; 4],
                nonzero: [0; 9],
            },
            pixels: if keep {
                [
                    vec![0; stride * (16 + OVERLAP)],
                    vec![0; stride / 2 * (8 + OVERLAP)],
                    vec![0; stride / 2 * (8 + OVERLAP)],
                ]
            } else {
                Default::default()
            },
        })
        .collect();
    let above = vec![
        Above {
            y: [127; 16],
            uv: [[127; 8]; 2],
            modes: [Intra::Dc; 4],
            nonzero: [0; 9],
        };
        source.cols
    ];
    let jobs = rows
        .iter_mut()
        .zip(macroblocks.chunks_mut(source.cols))
        .collect();
    wave::advance(jobs, above, 2, |(row, out), columns, above| {
        for x in columns {
            let next = above.get(x + 1).map(|a| a.lock().unwrap().y);
            coder.macroblock(row, x, &mut above[x].lock().unwrap(), next, &mut out[x]);
        }
    });
    let coding = Coding {
        source,
        header,
        indices,
        macroblocks,
        rows,
    };
    // Subblock modes are the one thing that can outgrow the first partition, in a very large picture.
    if split
        && source.cols * source.rows > MAX_FIRST / 40
        && coding.first(&coding.probabilities()).len() > MAX_FIRST
    {
        return decide(source, quality, keep, false);
    }
    coding
}

/// The way a whole luma macroblock or its chroma comes out: blocks in file order, second-order luma last.
struct Whole<const N: usize, const BLOCKS: usize> {
    levels: [[i16; 16]; BLOCKS],
    ends: [u8; BLOCKS],
    pixels: [[u8; N]; N],
    nonzero: [Context; 2],
    error: u32,
    bits: u32,
}

#[inline(always)]
fn block<const N: usize>(tile: &[[u8; N]; N], x: usize, y: usize) -> Block {
    std::array::from_fn(|r| *tile[y + r][x..].first_chunk().unwrap())
}
#[inline(always)]
fn place<const N: usize>(tile: &mut [[u8; N]; N], x: usize, y: usize, block: &Block) {
    for (r, line) in block.iter().enumerate() {
        tile[y + r][x..x + 4].copy_from_slice(line);
    }
}
fn cut<const N: usize>(plane: &[u8], stride: usize, x: usize, y: usize) -> [[u8; N]; N] {
    std::array::from_fn(|r| *plane[(y * N + r) * stride + x * N..].first_chunk().unwrap())
}

struct Coder<'a> {
    source: &'a Source,
    prices: &'a Prices,
    steps: [Steps; 4],
    split: bool,
    keep: bool,
}

impl Coder<'_> {
    fn luma(
        &self,
        source: &[[u8; 16]; 16],
        guess: &[[u8; 16]; 16],
        steps: &Steps,
        nonzero: [Context; 2],
    ) -> Whole<16, 17> {
        let [luma, second, _] = &steps.kinds;
        let mut blocks: [[i32; 16]; 16] = std::array::from_fn(|i| {
            forward(
                &block(source, i % 4 * 4, i / 4 * 4),
                &block(guess, i % 4 * 4, i / 4 * 4),
            )
        });
        let (levels, end) = second.quantise(&forward_dc(&blocks.map(|b| b[0])), 0);
        let mut out = Whole {
            levels: [[0; 16]; 17],
            ends: [0; 17],
            pixels: *guess,
            nonzero,
            error: 0,
            bits: self
                .prices
                .block(1, nonzero[0][0] + nonzero[1][0], 0, &levels, end),
        };
        (out.levels[16], out.ends[16]) = (levels, end);
        let [up, left] = &mut out.nonzero;
        up[0] = u8::from(end > 0);
        left[0] = up[0];
        let dc = undo_dc(&second.restore(&levels));
        for (i, block) in blocks.iter_mut().enumerate() {
            let (x, y) = (i % 4, i / 4);
            let (levels, end) = luma.quantise(block, 1);
            out.bits += self
                .prices
                .block(0, up[1 + x] + left[1 + y], 1, &levels, end);
            up[1 + x] = u8::from(end > 0);
            left[1 + y] = up[1 + x];
            if end > 0 || dc[i] != 0 {
                let mut restored = luma.restore(&levels);
                restored[0] = dc[i];
                let guess = self::block(guess, 4 * x, 4 * y);
                place(&mut out.pixels, 4 * x, 4 * y, &rebuild(&restored, &guess));
            }
            (out.levels[i], out.ends[i]) = (levels, end);
        }
        out.error = error(source, &out.pixels);
        out
    }

    fn chroma(
        &self,
        source: &[[u8; 8]; 8],
        guess: &[[u8; 8]; 8],
        steps: &Steps,
        plane: usize,
        nonzero: [Context; 2],
    ) -> Whole<8, 4> {
        let step = &steps.kinds[2];
        let mut out = Whole {
            levels: [[0; 16]; 4],
            ends: [0; 4],
            pixels: *guess,
            nonzero,
            error: 0,
            bits: 0,
        };
        let [up, left] = &mut out.nonzero;
        let base = 5 + 2 * plane;
        for i in 0..4 {
            let (x, y) = (i % 2, i / 2);
            let guess = block(guess, 4 * x, 4 * y);
            let (levels, end) = step.quantise(&forward(&block(source, 4 * x, 4 * y), &guess), 0);
            out.bits += self
                .prices
                .block(2, up[base + x] + left[base + y], 0, &levels, end);
            up[base + x] = u8::from(end > 0);
            left[base + y] = up[base + x];
            if end > 0 {
                place(
                    &mut out.pixels,
                    4 * x,
                    4 * y,
                    &rebuild(&step.restore(&levels), &guess),
                );
            }
            (out.levels[i], out.ends[i]) = (levels, end);
        }
        out.error = error(source, &out.pixels);
        out
    }

    fn subblock(
        &self,
        source: &Block,
        guess: &Block,
        steps: &Steps,
        context: u8,
    ) -> (Coded, u32, u32) {
        let step = &steps.kinds[0];
        let (levels, end) = step.quantise(&forward(source, guess), 0);
        let pixels = if end > 0 {
            rebuild(&step.restore(&levels), guess)
        } else {
            *guess
        };
        let bits = self.prices.block(3, context, 0, &levels, end);
        (
            Coded {
                levels,
                end,
                pixels,
            },
            error(source, &pixels),
            bits,
        )
    }

    /// Decide the macroblock in column `x`. `up` is what the one above left, `next` the line above the next column.
    fn macroblock(
        &self,
        row: &mut Row,
        x: usize,
        up: &mut Above,
        next: Option<[u8; 16]>,
        out: &mut Macroblock,
    ) {
        let source = self.source;
        let stride = source.cols * 16;
        let segment = source
            .segment
            .get(row.at * source.cols + x)
            .copied()
            .unwrap_or(0);
        let steps = &self.steps[usize::from(segment)];
        let left = &mut row.left;
        let (top, start) = (row.at == 0, x == 0);
        let nonzero = [up.nonzero, left.nonzero];

        let luma: [[u8; 16]; 16] = cut(&source.planes[0], stride, x, row.at);
        let mut best: Option<(u64, Mode, Whole<16, 17>)> = None;
        for mode in WHOLE {
            let mut guess = [[0; 16]; 16];
            predict(&mut guess, mode, &up.y, &left.y, left.corner[0], top, start);
            let coded = self.luma(&luma, &guess, steps, nonzero);
            let cost = weigh(
                coded.error,
                coded.bits + self.prices.luma[mode as usize],
                steps.lambda,
            );
            if best.as_ref().is_none_or(|(c, ..)| cost < *c) {
                best = Some((cost, mode, coded));
            }
        }
        let (cost, mode, whole) = best.unwrap();
        out.modes = Modes {
            y: mode,
            segment,
            ..Modes::default()
        };
        let mut pixels = whole.pixels;
        let mut nonzero = whole.nonzero;
        let mut levels = whole.levels;
        let mut ends = whole.ends;
        if self.split {
            let right = match next {
                _ if top => [127; 4],
                Some(next) => *next.first_chunk().unwrap(),
                None => [up.y[15]; 4],
            };
            if let Some(split) = self.subblocks(&luma, up, right, left, steps, cost) {
                out.modes.y = Mode::Split;
                out.modes.sub = split.modes;
                pixels = split.pixels;
                nonzero = split.nonzero;
                levels[..16].copy_from_slice(&split.levels);
                ends[..16].copy_from_slice(&split.ends);
                ends[16] = 0;
            }
        }

        let mut best: Option<(u64, Mode, [Whole<8, 4>; 2], [Context; 2])> = None;
        let chroma: [[[u8; 8]; 8]; 2] =
            std::array::from_fn(|p| cut(&source.planes[1 + p], stride / 2, x, row.at));
        for mode in WHOLE {
            let mut contexts = nonzero;
            let mut bits = self.prices.chroma[mode as usize];
            let mut error = 0;
            let coded: [_; 2] = std::array::from_fn(|p| {
                let mut guess = [[0; 8]; 8];
                predict(
                    &mut guess,
                    mode,
                    &up.uv[p],
                    &left.uv[p],
                    left.corner[1 + p],
                    top,
                    start,
                );
                let coded = self.chroma(&chroma[p], &guess, steps, p, contexts);
                contexts = coded.nonzero;
                bits += coded.bits;
                error += coded.error;
                coded
            });
            let cost = weigh(error, bits, steps.lambda);
            if best.as_ref().is_none_or(|(c, ..)| cost < *c) {
                best = Some((cost, mode, coded, contexts));
            }
        }
        let (_, mode, chroma, contexts) = best.unwrap();
        nonzero = contexts;
        out.modes.uv = mode;

        let blocks = levels[..16]
            .iter()
            .chain(chroma.iter().flat_map(|c| &c.levels))
            .chain(&levels[16..]);
        let all = ends[..16]
            .iter()
            .chain(chroma.iter().flat_map(|c| &c.ends))
            .chain(&ends[16..]);
        for (i, (levels, &end)) in blocks.zip(all).enumerate() {
            out.coeffs.ends[i] = end;
            for (&at, &v) in ZIGZAG.iter().zip(&levels[..usize::from(end)]) {
                out.coeffs.blocks[i][usize::from(at)] = v;
            }
        }
        out.modes.skip = out.coeffs.ends == [0; 25];
        // The other contexts are zero already: nothing was coded. A split macroblock has no second-order block and
        // leaves that context as it was.
        out.nonzero = nonzero[0];
        out.nonzero_left = nonzero[1];

        if self.keep {
            let mut keep = |c: usize, n: usize, lines: &mut dyn Iterator<Item = &[u8]>| {
                let stride = stride * n / 16;
                for (r, line) in lines.enumerate() {
                    row.pixels[c][(OVERLAP + r) * stride + x * n..][..n].copy_from_slice(line);
                }
            };
            keep(0, 16, &mut pixels.iter().map(|l| &l[..]));
            for (c, chroma) in chroma.iter().enumerate() {
                keep(1 + c, 8, &mut chroma.pixels.iter().map(|l| &l[..]));
            }
        }
        left.corner = [up.y[15], up.uv[0][7], up.uv[1][7]];
        left.y = pixels.map(|l| l[15]);
        left.uv = chroma.each_ref().map(|c| c.pixels.map(|l| l[7]));
        left.nonzero = nonzero[1];
        left.modes = out.modes.right();
        *up = Above {
            y: pixels[15],
            uv: chroma.each_ref().map(|c| c.pixels[7]),
            modes: out.modes.bottom(),
            nonzero: nonzero[0],
        };
    }

    /// Sixteen subblocks, each guessed its own way, if together they cost less than `limit`.
    fn subblocks(
        &self,
        source: &[[u8; 16]; 16],
        up: &Above,
        right: [u8; 4],
        left: &Left,
        steps: &Steps,
        limit: u64,
    ) -> Option<Split> {
        let mut out = Split {
            modes: [Intra::Dc; 16],
            levels: [[0; 16]; 16],
            ends: [0; 16],
            pixels: [[0; 16]; 16],
            nonzero: [up.nonzero, left.nonzero],
        };
        let mut total = weigh(0, self.prices.luma[Mode::Split as usize], steps.lambda);
        for i in 0..16 {
            let (bx, by) = (i % 4, i / 4);
            let (x, y) = (4 * bx, 4 * by);
            let line = if y == 0 { &up.y } else { &out.pixels[y - 1] };
            let corner = match (x, y) {
                (0, 0) => left.corner[0],
                (0, _) => left.y[y - 1],
                _ => line[x - 1],
            };
            let a = *line[x..].first_chunk().unwrap();
            let r = if x == 12 {
                right
            } else {
                *line[x + 4..].first_chunk().unwrap()
            };
            let l = std::array::from_fn(|j| {
                if x == 0 {
                    left.y[y + j]
                } else {
                    out.pixels[y + j][x - 1]
                }
            });
            let mode_up = if y == 0 {
                up.modes[bx]
            } else {
                out.modes[i - 4]
            };
            let mode_left = if x == 0 {
                left.modes[by]
            } else {
                out.modes[i - 1]
            };
            let prices = &self.prices.intra[mode_up as usize][mode_left as usize];
            let context = out.nonzero[0][1 + bx] + out.nonzero[1][1 + by];
            let want = block(source, x, y);
            // Code only the guesses that start closest.
            let guesses = INTRA.map(|mode| intra(mode, corner, a, r, l));
            let mut closest = [u64::MAX; TRIED];
            for (n, guess) in guesses.iter().enumerate() {
                let mut this = weigh(error(&want, guess), prices[n], steps.lambda) << 4 | n as u64;
                for slot in &mut closest {
                    (*slot, this) = ((*slot).min(this), (*slot).max(this));
                }
            }
            let mut best: Option<(u64, usize, Coded)> = None;
            for n in closest.map(|c| (c & 15) as usize) {
                let (coded, error, bits) = self.subblock(&want, &guesses[n], steps, context);
                let cost = weigh(error, bits + prices[n], steps.lambda);
                if best.as_ref().is_none_or(|b| cost < b.0) {
                    best = Some((cost, n, coded));
                }
            }
            let (cost, n, coded) = best.unwrap();
            total += cost;
            if total >= limit {
                return None;
            }
            out.modes[i] = INTRA[n];
            out.levels[i] = coded.levels;
            out.ends[i] = coded.end;
            place(&mut out.pixels, x, y, &coded.pixels);
            out.nonzero[0][1 + bx] = u8::from(coded.end > 0);
            out.nonzero[1][1 + by] = u8::from(coded.end > 0);
        }
        Some(out)
    }
}

/// Subblock guesses that are coded in full, of the ten.
const TRIED: usize = 3;

struct Split {
    modes: [Intra; 16],
    levels: [[i16; 16]; 16],
    ends: [u8; 16],
    pixels: [[u8; 16]; 16],
    nonzero: [Context; 2],
}

/// The decoder's inverse of [`forward_dc`].
fn undo_dc(v: &[i32; 16]) -> [i32; 16] {
    let pass = |m: [[i32; 4]; 4]| -> [[i32; 4]; 4] {
        let mut out = [[0; 4]; 4];
        for i in 0..4 {
            let (s, t) = (m[0][i] + m[3][i], m[1][i] + m[2][i]);
            let (u, v) = (m[1][i] - m[2][i], m[0][i] - m[3][i]);
            out[0][i] = s + t;
            out[1][i] = v + u;
            out[2][i] = s - t;
            out[3][i] = v - u;
        }
        out
    };
    let m = std::array::from_fn(|r| std::array::from_fn(|c| v[4 * r + c]));
    let out = transpose(pass(transpose(pass(m))));
    std::array::from_fn(|i| (out[i / 4][i % 4] + 3) >> 3)
}

impl Modes {
    fn implied(self) -> Intra {
        match self.y {
            Mode::Vertical => Intra::Ve,
            Mode::Horizontal => Intra::He,
            Mode::TrueMotion => Intra::Tm,
            _ => Intra::Dc,
        }
    }
    /// The subblock modes the macroblock below sees.
    fn bottom(self) -> [Intra; 4] {
        if self.y == Mode::Split {
            *self.sub.last_chunk().unwrap()
        } else {
            [self.implied(); 4]
        }
    }
    /// The subblock modes the macroblock to the right sees.
    fn right(self) -> [Intra; 4] {
        if self.y == Mode::Split {
            std::array::from_fn(|i| self.sub[4 * i + 3])
        } else {
            [self.implied(); 4]
        }
    }
}

/// The last lines of a macroblock, for the row below to filter.
#[derive(Clone, Copy)]
struct Edge {
    y: [[u8; 16]; OVERLAP],
    uv: [[[u8; 8]; OVERLAP]; 2],
}

impl Row {
    fn lines<const N: usize>(
        &mut self,
        c: usize,
        x: usize,
        from: usize,
        edge: &mut [[u8; N]; OVERLAP],
        save: bool,
    ) {
        let plane = &mut self.pixels[c];
        let stride = plane.len() / (N + OVERLAP);
        for (r, line) in edge.iter_mut().enumerate() {
            let here = &mut plane[(from + r) * stride + x * N..][..N];
            if save {
                line.copy_from_slice(here);
            } else {
                here.copy_from_slice(line);
            }
        }
    }
    fn load(&mut self, x: usize, edge: &mut Edge) {
        self.lines(0, x, 0, &mut edge.y, false);
        self.lines(1, x, 0, &mut edge.uv[0], false);
        self.lines(2, x, 0, &mut edge.uv[1], false);
    }
    fn save(&mut self, x: usize, edge: &mut Edge) {
        self.lines(0, x, 16, &mut edge.y, true);
        self.lines(1, x, 8, &mut edge.uv[0], true);
        self.lines(2, x, 8, &mut edge.uv[1], true);
    }
    fn filter<const N: usize>(&mut self, c: usize, x: usize, f: Filter) {
        let plane = &mut self.pixels[c];
        let stride = plane.len() / (N + OVERLAP);
        let start = OVERLAP * stride + x * N;
        filter::macroblock::<N>(plane, start, stride, [x > 0, self.at > 0], f, false);
    }
}

impl Coding<'_> {
    /// The picture a decoder makes of the file, with `alpha` if there is any. Only after [`encode`] kept the pixels.
    pub fn picture(&mut self, alpha: Option<&[u8]>) -> image::DynamicImage {
        let (cols, header) = (self.source.cols, &self.header);
        let edges = vec![
            Edge {
                y: [[0; 16]; OVERLAP],
                uv: [[[0; 8]; OVERLAP]; 2],
            };
            cols
        ];
        let rows = self
            .rows
            .iter_mut()
            .zip(self.macroblocks.chunks(cols))
            .collect();
        wave::advance(rows, edges, 16, |(row, macroblocks), columns, edges| {
            for x in columns {
                if row.at > 0 {
                    row.load(x, &mut edges[x].lock().unwrap());
                }
                let m = &macroblocks[x];
                let f = Filter::new(header, &m.modes, &m.coeffs);
                row.filter::<16>(0, x, f);
                row.filter::<8>(1, x, f);
                row.filter::<8>(2, x, f);
                // Filtering the next macroblock's left edge changes this one's last columns.
                if x > 0 {
                    row.save(x - 1, &mut edges[x - 1].lock().unwrap());
                }
                if x == cols - 1 {
                    row.save(x, &mut edges[x].lock().unwrap());
                }
            }
        });
        let planes = std::array::from_fn(|c| {
            let n = if c == 0 { 16 } else { 8 };
            let mut plane = Plane::new(cols * n, self.source.rows * n);
            plane
                .pixels
                .par_chunks_mut(cols * n * n)
                .enumerate()
                .for_each(|(r, out)| {
                    let overlap = OVERLAP * cols * n;
                    out.copy_from_slice(&self.rows[r].pixels[c][overlap..]);
                    if let Some(below) = self.rows.get(r + 1) {
                        let at = out.len() - overlap;
                        out[at..].copy_from_slice(&below.pixels[c][..overlap]);
                    }
                });
            plane
        });
        Frame {
            planes,
            width: self.source.width,
            height: self.source.height,
        }
        .render(alpha)
    }

    /// The contexts the macroblock at `i` sees above it and to its left.
    fn contexts(&self, i: usize) -> [Context; 2] {
        let cols = self.source.cols;
        [
            if i >= cols {
                self.macroblocks[i - cols].nonzero
            } else {
                [0; 9]
            },
            if i.is_multiple_of(cols) {
                [0; 9]
            } else {
                self.macroblocks[i - 1].nonzero_left
            },
        ]
    }

    fn probabilities(&self) -> Tables {
        let empty = || Box::new([[[[[0; 2]; 11]; 3]; 8]; 4]);
        let counts: Box<Counts> = self
            .macroblocks
            .par_iter()
            .enumerate()
            .with_min_len(self.source.cols)
            .fold(empty, |mut counts, (i, m)| {
                let [up, left] = self.contexts(i);
                write::count(&m.modes, &m.coeffs, &up, &left, &mut counts);
                counts
            })
            .reduce(empty, |mut a, b| {
                let into = a
                    .as_flattened_mut()
                    .as_flattened_mut()
                    .as_flattened_mut()
                    .as_flattened_mut();
                let from = b
                    .as_flattened()
                    .as_flattened()
                    .as_flattened()
                    .as_flattened();
                for (a, b) in into.iter_mut().zip(from) {
                    *a += b;
                }
                a
            });
        write::fit(&counts)
    }

    fn partitions(&self) -> usize {
        // Each has a few bytes of its own: only a picture with enough to share out gets eight.
        if self.macroblocks.len() < 1024 { 1 } else { 8 }
    }

    /// The first partition: the header, then every macroblock's segment and modes.
    fn first(&self, probs: &Tables) -> Vec<u8> {
        let mut w = Writer::new();
        w.flag(false); // Y'CbCr.
        w.flag(false); // Decoders clamp.
        let share = |zeros: usize, all: usize| match (zeros * 256 + all / 2).checked_div(all) {
            Some(p) => p.clamp(1, 255) as u8,
            None => 255,
        };
        let map = (!self.source.segment.is_empty()).then(|| {
            let mut n = [0; 4];
            for &s in &self.source.segment {
                n[usize::from(s)] += 1;
            }
            [
                share(n[0] + n[1], self.macroblocks.len()),
                share(n[0], n[0] + n[1]),
                share(n[2], n[2] + n[3]),
            ]
        });
        w.flag(map.is_some());
        if let Some(map) = map {
            for _ in 0..3 {
                w.flag(true); // A map, values, and those absolute.
            }
            for q in self.indices {
                w.flag(true);
                w.literal(q, 7);
                w.flag(false);
            }
            for s in &self.header.segments {
                w.flag(true);
                w.literal(s.level[0], 6);
                w.flag(false);
            }
            for p in map {
                w.flag(true);
                w.literal(p, 8);
            }
        }
        w.flag(false); // The normal filter.
        w.literal(
            self.header
                .segments
                .iter()
                .map(|s| s.level[0])
                .max()
                .unwrap(),
            6,
        );
        w.literal(0, 3); // Sharpness.
        w.flag(false); // No filter changes by mode.
        w.literal(self.partitions().ilog2() as u8, 2);
        w.literal(self.indices[0], 7);
        for _ in 0..5 {
            w.flag(false); // No quantiser changes by plane.
        }
        w.flag(false); // No frame follows.
        let flat = |t: &Tables| t.as_flattened().as_flattened().as_flattened().to_vec();
        for ((p, start), update) in flat(probs)
            .into_iter()
            .zip(flat(&COEFF_PROBS))
            .zip(flat(&COEFF_UPDATE_PROBS))
        {
            w.bit(update, p != start);
            if p != start {
                w.literal(p, 8);
            }
        }
        let skipped = self.macroblocks.iter().filter(|m| m.modes.skip).count();
        let skip = share(self.macroblocks.len() - skipped, self.macroblocks.len());
        w.flag(skipped > 0);
        if skipped > 0 {
            w.literal(skip, 8);
        }
        for (i, m) in self.macroblocks.iter().enumerate() {
            if let Some(map) = map {
                let s = m.modes.segment;
                w.bit(map[0], s > 1);
                w.bit(map[1 + usize::from(s / 2)], s % 2 == 1);
            }
            if skipped > 0 {
                w.bit(skip, m.modes.skip);
            }
            let cols = self.source.cols;
            let up = if i >= cols {
                self.macroblocks[i - cols].modes.bottom()
            } else {
                [Intra::Dc; 4]
            };
            let left = if i.is_multiple_of(cols) {
                [Intra::Dc; 4]
            } else {
                self.macroblocks[i - 1].modes.right()
            };
            w.modes(&m.modes, up, left);
        }
        // Browsers decode as bytes arrive and want one more than the last bit needs.
        let mut out = w.finish();
        out.push(0);
        out
    }

    /// The `VP8 ` chunk's body.
    pub fn write(&self) -> Vec<u8> {
        let (cols, n) = (self.source.cols, self.partitions());
        let probs = self.probabilities();
        let (first, parts): (Vec<u8>, Vec<Vec<u8>>) = rayon::join(
            || self.first(&probs),
            || {
                (0..n)
                    .into_par_iter()
                    .map(|part| {
                        let mut w = Writer::new();
                        for r in (part..self.source.rows).step_by(n) {
                            for i in r * cols..(r + 1) * cols {
                                let [up, left] = self.contexts(i);
                                let m = &self.macroblocks[i];
                                w.tokens(&probs, &m.modes, &m.coeffs, &up, &left);
                            }
                        }
                        w.finish()
                    })
                    .collect()
            },
        );
        let mut out =
            Vec::with_capacity(first.len() + parts.iter().map(Vec::len).sum::<usize>() + 34);
        // A shown key frame of version 0, and the first partition's size.
        out.extend_from_slice(&((first.len() as u32) << 5 | 1 << 4).to_le_bytes()[..3]);
        out.extend_from_slice(&[0x9d, 1, 0x2a]);
        out.extend_from_slice(&(self.source.width as u16).to_le_bytes());
        out.extend_from_slice(&(self.source.height as u16).to_le_bytes());
        out.extend_from_slice(&first);
        for part in &parts[..n - 1] {
            out.extend_from_slice(&(part.len() as u32).to_le_bytes()[..3]);
        }
        for part in &parts {
            out.extend_from_slice(part);
        }
        out
    }
}
