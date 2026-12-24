//! Reconstruct complete MCU rows, then read neighbouring chroma rows for smooth upsampling.
use super::{ColorSpace, Piece, Word, ZIGZAG};
use rayon::prelude::*;
use std::num::Wrapping;
use zune_jpeg::QuantizationTable;

pub(super) struct Frame {
    pub width: usize,
    pub height: usize,
    pub h: usize,
    pub v: usize,
    pub across: usize,
    pub color: ColorSpace,
    pub quant: Vec<QuantizationTable>,
}

impl Frame {
    pub fn render(&self, stripes: &[[Vec<u8>; 3]]) -> Vec<u8> {
        let mut rgb = vec![0; self.width * self.height * 3];
        let stride = self.across * 8;
        rgb.par_chunks_mut(self.width * 3 * self.v * 8)
            .enumerate()
            .for_each(|(i, out)| {
                let mut cb = vec![0; stride * self.h];
                let mut cr = vec![0; stride * self.h];
                let mut sums = vec![0; stride + 2];
                for (r, line) in out.chunks_exact_mut(self.width * 3).enumerate() {
                    let y = &stripes[i][0][r * stride * self.h..][..self.width];
                    if self.color == ColorSpace::Luma {
                        for (px, &v) in line.as_chunks_mut::<3>().0.iter_mut().zip(y) {
                            *px = [v; 3];
                        }
                        continue;
                    }
                    let row = i * 8 + r / self.v;
                    let other = if r % 2 == 0 {
                        row.saturating_sub(1)
                    } else {
                        (row + 1).min(self.height.div_ceil(self.v) - 1)
                    };
                    let chroma = |c: usize, j: usize| {
                        &stripes[j / 8][c][j % 8 * stride..][..self.width.div_ceil(self.h)]
                    };
                    let (cb, cr) = if self.h == 1 {
                        (chroma(1, row), chroma(2, row))
                    } else {
                        upsample(chroma(1, row), chroma(1, other), self.v, &mut sums, &mut cb);
                        upsample(chroma(2, row), chroma(2, other), self.v, &mut sums, &mut cr);
                        (&cb[..], &cr[..])
                    };
                    let pixels = line.as_chunks_mut::<3>().0;
                    if self.color == ColorSpace::RGB {
                        for (((p, &a), &b), &c) in pixels.iter_mut().zip(y).zip(cb).zip(cr) {
                            *p = [a, b, c];
                        }
                    } else {
                        convert(y, cb, cr, pixels);
                    }
                }
            });
        rgb
    }

    pub fn stripe(&self, row: &[Piece<'_>]) -> [Vec<u8>; 3] {
        let sample = [(self.h, self.v), (1, 1), (1, 1)];
        let mut planes = std::array::from_fn(|c| {
            if c < self.quant.len() {
                vec![0; self.across * 64 * sample[c].0 * sample[c].1]
            } else {
                Vec::new()
            }
        });
        let mut x = 0;
        for piece in row {
            let mut words = piece.words;
            for _ in 0..piece.count {
                for (c, q) in self.quant.iter().enumerate() {
                    let (h, v) = sample[c];
                    let stride = self.across * h * 8;
                    for dy in 0..v {
                        for dx in 0..h {
                            let start = dy * 8 * stride + (x * h + dx) * 8;
                            let dest = &mut planes[c][start..];
                            let len = 1 + usize::from(words[0].index);
                            let (block, rest) = words.split_at(len);
                            reconstruct(block, piece.prefix[c], &q.values, dest, stride);
                            words = rest;
                        }
                    }
                }
                x += 1;
            }
        }
        planes
    }
}

/// The RGB pixels of 4:2:0 `blocks` in zigzag order, whole MCUs of each plane, with luma and chroma `tables`.
pub(crate) fn rebuild(
    blocks: [&[[i16; 64]]; 3],
    tables: &[[u16; 64]; 2],
    width: usize,
    height: usize,
) -> Vec<u8> {
    let across = width.div_ceil(16);
    let stripes: Vec<[Vec<u8>; 3]> = (0..height.div_ceil(16))
        .into_par_iter()
        .map(|row| {
            std::array::from_fn(|c| {
                let (h, table) = if c == 0 {
                    (2, &tables[0])
                } else {
                    (1, &tables[1])
                };
                let (wide, count) = (across * h, across * h * h);
                let mut plane = vec![0; count * 64];
                for (i, block) in blocks[c][row * count..][..count].iter().enumerate() {
                    let mut raster = [0; 64];
                    for (&n, &v) in ZIGZAG.iter().zip(block) {
                        raster[n] = i32::from(v) * i32::from(table[n]);
                    }
                    let start = i / wide * 64 * wide + i % wide * 8;
                    idct(&raster, &mut plane[start..], wide * 8);
                }
                plane
            })
        })
        .collect();
    Frame {
        width,
        height,
        h: 2,
        v: 2,
        across,
        color: ColorSpace::YCbCr,
        quant: Vec::new(),
    }
    .render(&stripes)
}

/// Restore the predictor only once the chunk's starting DC is known.
#[inline]
fn reconstruct(words: &[Word], prefix: i16, q: &[u16; 64], dest: &mut [u8], stride: usize) {
    let dc = i32::from(words[0].value.wrapping_add(prefix)) * i32::from(q[0]);
    if words.len() == 1 {
        let value = ((dc + 1028) >> 3).clamp(0, 255) as u8;
        for j in 0..8 {
            dest[j * stride..][..8].fill(value);
        }
        return;
    }
    let mut block = [0i32; 64];
    block[0] = dc;
    for ac in &words[1..] {
        let k = usize::from(ac.index);
        block[k] = i32::from(ac.value) * i32::from(q[k]);
    }
    idct(&block, dest, stride);
}

/// The 3:1 triangle filter rounds only after both axes, with alternating half-way bias.
fn upsample(row: &[u8], neighbor: &[u8], v: usize, sums: &mut [u16], out: &mut [u8]) {
    let n = row.len();
    // Zune repeats samples on both axes when a three-tap filter would need padding.
    if n < 3 {
        for (pair, &value) in out.as_chunks_mut::<2>().0.iter_mut().zip(row) {
            *pair = [value; 2];
        }
        return;
    }
    if v == 2 {
        for ((s, &a), &b) in sums[1..].iter_mut().zip(row).zip(neighbor) {
            *s = 3 * u16::from(a) + u16::from(b);
        }
    } else {
        for (s, &a) in sums[1..].iter_mut().zip(row) {
            *s = u16::from(a);
        }
    }
    sums[0] = sums[1];
    sums[n + 1] = sums[n];
    if v == 2 {
        horizontal::<4, 8, 7>(&sums[..n + 2], out)
    } else {
        horizontal::<2, 1, 2>(&sums[..n + 2], out)
    }
}

fn horizontal<const SHIFT: u32, const EVEN: u16, const ODD: u16>(sums: &[u16], out: &mut [u8]) {
    for (pair, s) in out.as_chunks_mut::<2>().0.iter_mut().zip(sums.windows(3)) {
        pair[0] = ((3 * s[1] + s[0] + EVEN) >> SHIFT) as u8;
        pair[1] = ((3 * s[1] + s[2] + ODD) >> SHIFT) as u8;
    }
}

fn convert(y: &[u8], cb: &[u8], cr: &[u8], rgb: &mut [[u8; 3]]) {
    for (((p, &y), &cb), &cr) in rgb.iter_mut().zip(y).zip(cb).zip(cr) {
        let y = i16::from(y);
        let b = i32::from(cb) - 128;
        let r = i32::from(cr) - 128;
        // Split off the integer part so the multipliers all fit in a signed halfword.
        let red = y + r as i16 + ((26345 * r + 32768) >> 16) as i16;
        let green = y - ((11277 * b + 23401 * r + 16383) >> 15) as i16;
        let blue = y + b as i16 + ((25297 * b + 16384) >> 15) as i16;
        p[0] = red.clamp(0, 255) as u8;
        p[1] = green.clamp(0, 255) as u8;
        p[2] = blue.clamp(0, 255) as u8;
    }
}

// libjpeg's accurate integer inverse DCT. Keep two fractional bits between passes.
// Wrapping makes even out-of-range coefficients well defined.
fn idct(data: &[i32; 64], dest: &mut [u8], stride: usize) {
    let mut temp = [[0; 8]; 8];
    for x in 0..8 {
        temp[x] = pass::<11>(std::array::from_fn(|y| data[y * 8 + x]));
    }
    let mut output = [[0u8; 8]; 8];
    for (y, row) in output.iter_mut().enumerate() {
        *row =
            pass::<18>(std::array::from_fn(|x| temp[x][y])).map(|n| (n + 128).clamp(0, 255) as u8);
    }
    for (y, row) in output.iter().enumerate() {
        dest[y * stride..][..8].copy_from_slice(row);
    }
}

#[inline(always)]
fn pass<const SHIFT: usize>(d: [i32; 8]) -> [i32; 8] {
    let [a, b, c, d, e, f, g, h] = d.map(Wrapping);
    let z = (c + g) * Wrapping(4433);
    let even2 = z - g * Wrapping(15137);
    let even3 = z + c * Wrapping(6270);
    let bias = Wrapping(1 << (SHIFT - 1));
    let even0 = ((a + e) << 13) + bias;
    let even1 = ((a - e) << 13) + bias;
    let (x0, x1, x2, x3) = (even0 + even3, even1 + even2, even1 - even2, even0 - even3);

    let z = (b + d + f + h) * Wrapping(9633);
    let z1 = (h + b) * Wrapping(-7373);
    let z2 = (f + d) * Wrapping(-20995);
    let z3 = z - (h + d) * Wrapping(16069);
    let z4 = z - (f + b) * Wrapping(3196);
    let t0 = h * Wrapping(2446) + z1 + z3;
    let t1 = f * Wrapping(16819) + z2 + z4;
    let t2 = d * Wrapping(25172) + z2 + z3;
    let t3 = b * Wrapping(12299) + z1 + z4;
    [
        x0 + t3,
        x1 + t2,
        x2 + t1,
        x3 + t0,
        x3 - t0,
        x2 - t1,
        x1 - t2,
        x0 - t3,
    ]
    .map(|n| n.0 >> SHIFT)
}
