//! SSIMULACRA2: how close a picture looks to its original, from 100 (identical) down.
//!
//! The colour space, error maps, weights and final curve are those of the ssimulacra2 crate 0.5.1 (rust-av), a port
//! of Cloudinary's. Copyright (c) 2022-2022, the rav1e contributors. BSD-2-Clause. See
//! tools/imageworks/LICENSE-ssimulacra2.
//!
//! What differs is the work: its recursive Gaussian is nine symmetric taps, so rows stream through a small ring of
//! lines in bands on every core; two of its five blurs combine; and the maps its weights ignore are not computed.
use rayon::prelude::*;
use std::sync::LazyLock;

#[cfg(test)]
mod tests;

/// Each scale halves the picture.
const SCALES: usize = 6;
/// Rows scored together. Fixed, so that sums round the same on every machine.
const BAND: usize = 64;
/// The Gaussian's taps from the centre outwards (sigma 1.5); outside the picture there is nothing.
const TAPS: [f32; 5] = [
    0.264_621_1,
    0.212_928_6,
    0.109_335_37,
    0.036_011_115,
    0.009_414_368,
];
const REACH: usize = TAPS.len() - 1;
/// Lines held while blurring down the columns.
const RING: usize = 2 * REACH + 1;
const LANES: usize = 8;
/// Weights this small (of up to 225) can't move a score by a hundredth.
const IGNORED: f64 = 0.01;

/// An original that candidates are compared with.
pub(crate) struct Original {
    width: usize,
    height: usize,
    /// Channels of the pixels: 3, or 4 with alpha last.
    channels: usize,
    /// The picture, or with alpha what it looks like on something dark and on something light.
    faces: Vec<Face>,
}

struct Face {
    rgb: Vec<u8>,
    smaller: Vec<Level>,
}

/// The greys, of 255, a transparent picture is judged on.
const BACKGROUNDS: [u32; 2] = [26, 230];

impl Original {
    pub fn new(pixels: &[u8], width: usize, height: usize) -> Self {
        let channels = pixels.len() / (width * height);
        let faces = faces(pixels, width, height, channels)
            .map(|rgb| Face {
                smaller: smaller(&rgb, width.max(8), height.max(8)),
                rgb,
            })
            .collect();
        Self {
            width,
            height,
            channels,
            faces,
        }
    }

    /// The score of `pixels`, which have the original's size and channels. With alpha, the worse of its two looks.
    pub fn score(&self, pixels: &[u8]) -> f64 {
        let (w, h) = (self.width.max(8), self.height.max(8));
        faces(pixels, self.width, self.height, self.channels)
            .zip(&self.faces)
            .map(|(rgb, face)| compare(face, &rgb, w, h))
            .fold(100., f64::min)
    }

    /// Whether most of the picture is flat, or nearly: fewer than a quarter of its 8 × 8 blocks stray from their mean
    /// by more than 6 of 255. In 29 photos at least 36% did.
    pub fn calm(&self) -> bool {
        let across = self.width.max(8) * 3;
        self.faces.iter().any(|face| {
            let (busy, blocks) = face
                .rgb
                .par_chunks_exact(across * 8)
                .map(|rows| {
                    let busy = (0..across / 24).filter(|x| {
                        let (mut sum, mut squares) = ([0u32; 3], 0u32);
                        for row in rows.chunks_exact(across) {
                            for px in row[x * 24..][..24].as_chunks::<3>().0 {
                                for (sum, &v) in sum.iter_mut().zip(px) {
                                    *sum += u32::from(v);
                                    squares += u32::from(v) * u32::from(v);
                                }
                            }
                        }
                        // 64 times the squared distance from the means, over 3 colours.
                        squares - sum.iter().map(|s| s * s / 64).sum::<u32>() > 3 * 64 * 6 * 6
                    });
                    (busy.count(), across / 24)
                })
                .reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            busy * 4 < blocks
        })
    }
}

/// The RGB pictures to judge, at least 8 pixels on each side: the metric is defined from there, so smaller ones
/// repeat their last pixels.
fn faces(pixels: &[u8], w: usize, h: usize, channels: usize) -> impl Iterator<Item = Vec<u8>> {
    let backgrounds = if channels == 4 {
        &BACKGROUNDS[..]
    } else {
        &BACKGROUNDS[..1]
    };
    backgrounds.iter().map(move |&background| {
        let (across, down) = (w.max(8), h.max(8));
        let mut out = vec![0; across * down * 3];
        out.par_chunks_mut(across * 3)
            .enumerate()
            .for_each(|(y, out)| {
                let row = &pixels[y.min(h - 1) * w * channels..][..w * channels];
                let (out, rest) = out.split_at_mut(w * 3);
                if channels == 3 {
                    out.copy_from_slice(row);
                } else {
                    let blend = |v: u8, a: u8| {
                        let a = u32::from(a);
                        ((u32::from(v) * a + background * (255 - a) + 127) / 255) as u8
                    };
                    let pixels = row.as_chunks::<4>().0;
                    for (out, &[r, g, b, a]) in out.as_chunks_mut::<3>().0.iter_mut().zip(pixels) {
                        *out = [r, g, b].map(|v| blend(v, a));
                    }
                }
                let last = *out.last_chunk::<3>().unwrap();
                rest.as_chunks_mut::<3>().0.fill(last);
            });
        out
    })
}

/// Linear light, one plane per colour.
struct Level {
    planes: [Vec<f32>; 3],
    width: usize,
    height: usize,
}

/// The picture at one scale: its bytes, or a smaller level.
#[derive(Clone, Copy)]
enum Scale<'a> {
    Bytes(&'a [u8]),
    Linear(&'a Level),
}

static LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|v| {
        let v = v as f64 / 255.;
        let linear = if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        };
        linear as f32
    })
});

impl Scale<'_> {
    /// Row `y` in linear light.
    fn read(self, y: usize, out: &mut [Vec<f32>; 3]) {
        let [r, g, b] = out;
        let w = r.len();
        match self {
            Self::Bytes(rgb) => {
                let table = &*LINEAR;
                let row = rgb[y * w * 3..][..w * 3].as_chunks::<3>().0;
                for (((r, g), b), px) in r.iter_mut().zip(g).zip(b).zip(row) {
                    (*r, *g, *b) = (
                        table[usize::from(px[0])],
                        table[usize::from(px[1])],
                        table[usize::from(px[2])],
                    );
                }
            }
            Self::Linear(level) => {
                for (out, plane) in out.iter_mut().zip(&level.planes) {
                    out.copy_from_slice(&plane[y * w..][..w]);
                }
            }
        }
    }
}

/// The scales after the first, each while the one before has 8 pixels on both sides.
fn smaller(rgb: &[u8], width: usize, height: usize) -> Vec<Level> {
    let mut levels: Vec<Level> = Vec::new();
    let (mut w, mut h) = (width, height);
    while levels.len() + 1 < SCALES && w >= 8 && h >= 8 {
        let from = levels.last().map_or(Scale::Bytes(rgb), Scale::Linear);
        let level = halve(from, w, h);
        (w, h) = (level.width, level.height);
        levels.push(level);
    }
    levels
}

fn halve(from: Scale<'_>, w: usize, h: usize) -> Level {
    let (width, height) = (w.div_ceil(2), h.div_ceil(2));
    let mut planes = [(); 3].map(|()| vec![0.; width * height]);
    let [r, g, b] = &mut planes;
    let rows = 16 * width;
    r.par_chunks_mut(rows)
        .zip(g.par_chunks_mut(rows))
        .zip(b.par_chunks_mut(rows))
        .enumerate()
        .for_each(|(band, ((r, g), b))| {
            let mut lines = [(); 2].map(|()| [(); 3].map(|()| vec![0f32; w]));
            for y in 0..r.len() / width {
                let at = 2 * (band * 16 + y);
                from.read(at, &mut lines[0]);
                from.read((at + 1).min(h - 1), &mut lines[1]);
                for (c, out) in [&mut *r, &mut *g, &mut *b].into_iter().enumerate() {
                    let out = &mut out[y * width..][..width];
                    let (up, down) = (&lines[0][c], &lines[1][c]);
                    let (ups, up_last) = up.as_chunks::<2>();
                    let (downs, down_last) = down.as_chunks::<2>();
                    for ((out, up), down) in out.iter_mut().zip(ups).zip(downs) {
                        *out = (up[0] + up[1] + down[0] + down[1]) * 0.25;
                    }
                    if let (&[a], &[b]) = (up_last, down_last) {
                        out[width - 1] = (a + b) * 0.5;
                    }
                }
            }
        });
    Level {
        planes,
        width,
        height,
    }
}

/// Two Halley steps from a guess within a few percent leave rounding error only. Written to vectorise.
#[inline(always)]
fn cube_root(x: f32) -> f32 {
    let mut t = f32::from_bits(x.to_bits() / 3 + 709_921_077);
    for _ in 0..2 {
        let r = t * t * t;
        t *= (x + x + r) / (x + r + r);
    }
    t
}

/// Linear light to the metric's own X, Y or B, all roughly from 0 to 1.
fn colour(channel: usize, rgb: &[Vec<f32>; 3], out: &mut [f32]) {
    const BIAS: f32 = 0.003_793_073_4;
    const BIAS_ROOT: f32 = 0.155_954_2;
    let [r, g, b] = rgb;
    let long = |r: f32, g: f32, b: f32| cube_root(0.3 * r + 0.622 * g + 0.078 * b + BIAS);
    let medium = |r: f32, g: f32, b: f32| cube_root(0.23 * r + 0.692 * g + 0.078 * b + BIAS);
    let short = |r: f32, g: f32, b: f32| {
        cube_root(0.243_422_69 * r + 0.204_767_45 * g + 0.551_809_86 * b + BIAS)
    };
    let rows = out.iter_mut().zip(r).zip(g).zip(b);
    match channel {
        0 => rows.for_each(|(((out, &r), &g), &b)| {
            *out = (long(r, g, b) - medium(r, g, b)) * 7. + 0.42;
        }),
        1 => rows.for_each(|(((out, &r), &g), &b)| {
            *out = (long(r, g, b) + medium(r, g, b)) * 0.5 - BIAS_ROOT + 0.01;
        }),
        _ => rows.for_each(|(((out, &r), &g), &b)| {
            *out = short(r, g, b) - (long(r, g, b) + medium(r, g, b)) * 0.5 + 0.55;
        }),
    }
}

/// Blur along a row that has [`REACH`] zeros on each side.
fn across(padded: &[f32], out: &mut [f32]) {
    let w = out.len();
    let at = |i: usize| &padded[i..][..w];
    let [a, b, c, d, e, f, g, h, i]: [&[f32]; RING] = std::array::from_fn(at);
    for x in 0..w {
        out[x] = e[x] * TAPS[0]
            + (d[x] + f[x]) * TAPS[1]
            + (c[x] + g[x]) * TAPS[2]
            + (b[x] + h[x]) * TAPS[3]
            + (a[x] + i[x]) * TAPS[4];
    }
}

/// The last [`RING`] lines of one channel, blurred along the rows.
struct Lines {
    width: usize,
    /// The two pictures' lines as they are.
    raw: [Vec<f32>; 2],
    /// Both means, the mean of the squares' sum, and the mean of the squared difference.
    blurred: [Vec<f32>; 4],
    padded: [Vec<f32>; 4],
    /// The four after blurring down the columns.
    down: [Vec<f32>; 4],
}

/// Sums over pixels of each error map and of its fourth power, in the order of the weights.
type Sums = [f64; 6];

impl Lines {
    fn new(width: usize) -> Self {
        let lines = |n: usize| vec![0.; n];
        Self {
            width,
            raw: [(); 2].map(|()| lines(RING * width)),
            blurred: [(); 4].map(|()| lines(RING * width)),
            padded: [(); 4].map(|()| lines(width + 2 * REACH)),
            down: [(); 4].map(|()| lines(width)),
        }
    }

    /// Take the two pictures' colours as line `n`, or a line outside them.
    fn push(&mut self, n: usize, rgb: Option<[&[Vec<f32>; 3]; 2]>, channel: usize) {
        let w = self.width;
        let line = n % RING * w..(n % RING + 1) * w;
        let Some(rgb) = rgb else {
            for plane in &mut self.blurred {
                plane[line.clone()].fill(0.);
            }
            return;
        };
        for (raw, rgb) in self.raw.iter_mut().zip(rgb) {
            colour(channel, rgb, &mut raw[line.clone()]);
        }
        let (one, two) = (&self.raw[0][line.clone()], &self.raw[1][line.clone()]);
        let [a, b, sum, difference] = self.padded.each_mut().map(|p| &mut p[REACH..][..w]);
        for x in 0..w {
            (a[x], b[x]) = (one[x], two[x]);
            sum[x] = one[x] * one[x] + two[x] * two[x];
            difference[x] = (one[x] - two[x]) * (one[x] - two[x]);
        }
        for (padded, out) in self.padded.iter().zip(&mut self.blurred) {
            across(padded, &mut out[line.clone()]);
        }
    }

    /// Add up the errors of line `n`, once the [`REACH`] lines after it are in.
    fn add(&mut self, n: usize, sums: &mut Sums) {
        let w = self.width;
        for (plane, out) in self.blurred.iter().zip(&mut self.down) {
            let [a, b, c, d, e, f, g, h, i]: [&[f32]; RING] =
                std::array::from_fn(|k| &plane[(n + RING + k - REACH) % RING * w..][..w]);
            let out = &mut out[..w];
            for x in 0..w {
                out[x] = e[x] * TAPS[0]
                    + (d[x] + f[x]) * TAPS[1]
                    + (c[x] + g[x]) * TAPS[2]
                    + (b[x] + h[x]) * TAPS[3]
                    + (a[x] + i[x]) * TAPS[4];
            }
        }
        let raw = self.raw.each_ref().map(|r| &r[n % RING * w..][..w]);
        let mut totals = [[0f32; LANES]; 6];
        let mut at = 0;
        while at + LANES <= w {
            let lane = |v: &[f32]| *v[at..].first_chunk::<LANES>().unwrap();
            errors(
                raw.map(lane),
                self.down.each_ref().map(|v| lane(v)),
                &mut totals,
            );
            at += LANES;
        }
        if at < w {
            // Lanes past the end hold nothing and add nothing.
            let lane = |v: &[f32]| std::array::from_fn(|i| v.get(at + i).copied().unwrap_or(0.));
            errors(
                raw.map(lane),
                self.down.each_ref().map(|v| lane(v)),
                &mut totals,
            );
        }
        for (sum, lanes) in sums.iter_mut().zip(totals) {
            *sum += lanes.iter().map(|&v| f64::from(v)).sum::<f64>();
        }
    }
}

#[inline(always)]
fn errors(raw: [[f32; LANES]; 2], blurred: [[f32; LANES]; 4], totals: &mut [[f32; LANES]; 6]) {
    const C2: f32 = 0.0009;
    let [a, b] = raw;
    let [mean_a, mean_b, squares, difference] = blurred;
    for i in 0..LANES {
        let mean = (mean_a[i] - mean_b[i]) * (mean_a[i] - mean_b[i]);
        let variance = squares[i] - mean_a[i] * mean_a[i] - mean_b[i] * mean_b[i] + C2;
        // One minus the similarity (1 - mean)·(2·covariance + C2) / variance, without cancelling near one.
        let apart = difference[i] - mean;
        let structure = ((apart + mean * (variance - apart)) / variance).max(0.);
        // An edge the original lacks, or one it has that is gone.
        let edge = (1. + (b[i] - mean_b[i]).abs()) / (1. + (a[i] - mean_a[i]).abs()) - 1.;
        let maps = [structure, edge.max(0.), (-edge).max(0.)];
        for (m, v) in maps.into_iter().enumerate() {
            totals[m][i] += v;
            totals[m + 3][i] += v * v * v * v;
        }
    }
}

fn compare(face: &Face, rgb: &[u8], w: usize, h: usize) -> f64 {
    let smaller = smaller(rgb, w, h);
    let count = smaller.len() + 1;
    let mut total = 0.;
    for scale in 0..count {
        let weights: [&[f64]; 3] =
            std::array::from_fn(|c| &WEIGHTS[(c * count + scale) * 6..][..6]);
        let (original, coded, w, h) = if scale == 0 {
            (Scale::Bytes(&face.rgb), Scale::Bytes(rgb), w, h)
        } else {
            let level = &smaller[scale - 1];
            let original = Scale::Linear(&face.smaller[scale - 1]);
            (original, Scale::Linear(level), level.width, level.height)
        };
        let channels: Vec<usize> = (0..3)
            .filter(|&c| weights[c].iter().sum::<f64>() > IGNORED)
            .collect();
        if channels.is_empty() {
            continue;
        }
        let bands: Vec<[Sums; 3]> = (0..h.div_ceil(BAND))
            .into_par_iter()
            .map(|band| {
                let rows = band * BAND..((band + 1) * BAND).min(h);
                let mut sums = [[0.; 6]; 3];
                let mut lines: Vec<_> = channels.iter().map(|&c| (c, Lines::new(w))).collect();
                let mut light = [(); 2].map(|()| [(); 3].map(|()| vec![0f32; w]));
                // Rows count from REACH before the picture.
                for n in rows.start..rows.end + 2 * REACH {
                    let y = n.checked_sub(REACH).filter(|&y| y < h);
                    if let Some(y) = y {
                        original.read(y, &mut light[0]);
                        coded.read(y, &mut light[1]);
                    }
                    let read = y.map(|_| light.each_ref());
                    for (c, lines) in &mut lines {
                        lines.push(n, read, *c);
                        if n >= rows.start + 2 * REACH {
                            lines.add(n - REACH, &mut sums[*c]);
                        }
                    }
                }
                sums
            })
            .collect();
        let pixels = (w * h) as f64;
        for &c in &channels {
            for m in 0..3 {
                let sum = |i: usize| bands.iter().map(|b| b[c][i]).sum::<f64>() / pixels;
                total += weights[c][m] * sum(m) + weights[c][m + 3] * sum(m + 3).sqrt().sqrt();
            }
        }
    }
    curve(total)
}

/// The sum of weighted errors on a scale where people's opinions are roughly even.
fn curve(total: f64) -> f64 {
    let v = total * 0.956_238_261_683_484_4;
    let v = 6.248_496_625_763_138e-5 * v * v * v - 0.020_884_521_182_843_837 * v * v
        + 2.326_765_642_916_932 * v;
    if v > 0. {
        100. - 10. * v.powf(0.627_633_646_783_138_7)
    } else {
        100.
    }
}

/// By channel (X, Y, B), scale, norm (mean, then fourth root of the mean fourth power) and map (structure, new
/// edges, lost edges). A picture too small for every scale reads them without gaps, like the reference.
#[rustfmt::skip]
const WEIGHTS: [f64; 108] = [
    0., 0.000_737_660_670_740_658_6, 0., 0., 0.000_779_348_168_286_730_9, 0.,
    0., 0.000_437_115_573_010_737_9, 0., 1.104_172_642_665_734_6, 0.000_662_848_341_292_71, 0.000_152_316_327_837_187_52,
    0., 0.001_640_643_745_659_975_4, 0., 1.842_245_552_053_929_8, 11.441_172_603_757_666, 0.,
    0.000_798_910_943_601_516_3, 0.000_176_816_438_078_653, 0., 1.878_759_497_954_638_7, 10.949_069_906_051_42, 0.,
    0.000_728_934_699_150_807_2, 0.967_793_708_062_683_3, 0., 0.000_140_034_242_854_358_84, 0.998_176_697_785_496_7, 0.000_319_497_559_344_350_53,
    0.000_455_099_211_379_206_3, 0., 0., 0.001_364_876_616_324_339_8, 0., 0.,
    0., 0., 0., 7.466_890_328_078_848, 0., 17.445_833_984_131_262,
    0.000_623_560_163_404_146_6, 0., 0., 6.683_678_146_179_332, 0.000_377_244_079_796_112_96, 1.027_889_937_768_264,
    225.205_153_008_492_74, 0., 0., 19.213_238_186_143_016, 0.001_140_152_458_661_836_1, 0.001_237_755_635_509_985,
    176.393_175_984_506_94, 0., 0., 24.433_009_998_704_76, 0.285_208_026_121_177_57, 0.000_448_543_692_383_340_8,
    0., 0., 0., 34.779_063_444_837_72, 44.835_625_328_877_896, 0.,
    0., 0., 0., 0., 0., 0.,
    0., 0.000_868_055_657_329_169_8, 0., 0., 0., 0.,
    0., 0.000_531_319_187_435_874_7, 0., 0.000_165_338_141_613_791_12, 0., 0.,
    0., 0., 0., 0.000_417_917_180_325_133_6, 0.001_729_082_823_472_283_3, 0.,
    0.002_082_700_584_663_643_7, 0., 0., 8.826_982_764_996_862, 23.192_433_439_989_26, 0.,
    95.108_049_881_108_6, 0.986_397_803_440_068_2, 0.983_438_279_246_535_3, 0.001_228_640_504_827_849_3, 171.266_725_589_730_7, 0.980_785_887_243_537_9,
    0., 0., 0., 0.000_513_006_458_899_067_9, 0., 0.000_108_540_578_584_115_37,
];
