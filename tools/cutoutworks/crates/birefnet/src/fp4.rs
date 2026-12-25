//! 4-bit floating-point weights that multiply as exact 8-bit integers.
//!
//! A weight is `scale[row] · m · v`: `v` one of the sixteen FP4 (E2M1) numbers ±{0, 1, 2, 3, 4, 6, 8, 12} (the format's
//! 0 to 6, doubled), and `m` from 1 to 10, one for each 16 weights of a row. `m · v` is a whole number of at most ±120,
//! so a layer is one product of 8-bit integers and one multiplication for each result: no scales inside the loop, as
//! block formats such as MXFP4 and NVFP4 have. The form is from "Integer-Exact Microscaling" (arXiv 2611.00486).
use crate::kernel::NR;

/// Weights of a row that share a multiplier.
pub const BLOCK: usize = 16;
/// Bytes of [`NR`] rows by [`BLOCK`] weights: a multiplier each, then the codes, four of a row side by side.
pub const CELL: usize = NR / 2 + NR * BLOCK / 2;
/// The largest multiplier.
const MOST: i32 = 10;
/// The E2M1 numbers, doubled.
const VALUES: [i32; 8] = [0, 1, 2, 3, 4, 6, 8, 12];

/// Bytes of the codes of `n` rows of `k`.
pub fn size(n: usize, k: usize) -> usize {
    n.div_ceil(NR) * k.div_ceil(BLOCK) * CELL
}

/// Encode `n` rows of `k` weights: the codes, and each row's scale. `k` is a multiple of [`BLOCK`]. `importance` says
/// how much an error in each of the `k` columns matters (the mean square of the input it multiplies).
pub fn encode(weights: &[f32], k: usize, importance: Option<&[f32]>) -> (Vec<u8>, Vec<f32>) {
    use rayon::prelude::*;
    assert!(k.is_multiple_of(BLOCK) && weights.len().is_multiple_of(k));
    let even = vec![1.; k];
    let importance = importance.unwrap_or(&even);
    let rows: Vec<(f32, Vec<u8>, Vec<u8>)> = weights
        .par_chunks_exact(k)
        .map(|row| encode_row(row, importance))
        .collect();
    let mut codes = vec![0u8; size(rows.len(), k)];
    let across = k / BLOCK;
    for (r, (_, multipliers, values)) in rows.iter().enumerate() {
        let (panel, row) = (r / NR, r % NR);
        for b in 0..across {
            let cell = &mut codes[(panel * across + b) * CELL..][..CELL];
            cell[row / 2] |= multipliers[b] << (4 * (row % 2));
            for i in 0..BLOCK {
                let at = i / 4 * 4 * NR + 4 * row + i % 4;
                cell[NR / 2 + at / 2] |= values[b * BLOCK + i] << (4 * (at % 2));
            }
        }
    }
    (codes, rows.into_iter().map(|r| r.0).collect())
}

/// The scale, multipliers and codes of one row with the least error, out of twelve scales an eighth of a doubling
/// apart.
fn encode_row(row: &[f32], importance: &[f32]) -> (f32, Vec<u8>, Vec<u8>) {
    let peak = row.iter().fold(0f32, |m, w| m.max(w.abs()));
    let widest = peak / (VALUES[7] * MOST) as f32;
    let (mut least, mut scale) = (f32::INFINITY, 0.);
    let mut multipliers = vec![1; row.len() / BLOCK];
    if peak > 0. {
        for step in 0..12 {
            let tried = widest * 2f32.powf(-step as f32 / 8.);
            let mut chosen = vec![1; multipliers.len()];
            let error = crate::simd::multipliers(row, importance, tried, &mut chosen);
            if error < least {
                (least, scale, multipliers) = (error, tried, chosen);
            }
        }
    }
    let code = |(i, w): (usize, &f32)| match scale {
        0. => 0,
        _ => nearest(w / (scale * f32::from(multipliers[i / BLOCK]))),
    };
    let codes = row.iter().enumerate().map(code).collect();
    (scale, multipliers, codes)
}

/// The best multiplier for each block of a row at this scale, and the row's error with them.
#[inline(always)]
pub(crate) fn multipliers_plain(
    row: &[f32],
    importance: &[f32],
    scale: f32,
    chosen: &mut [u8],
) -> f32 {
    let blocks = row
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .zip(importance.as_chunks::<BLOCK>().0);
    let mut total = 0.;
    for ((w, importance), chosen) in blocks.zip(chosen) {
        let mut least = f32::INFINITY;
        for m in 1..=MOST {
            let s = scale * m as f32;
            let by = 1. / s;
            let mut errors = [0f32; BLOCK];
            for ((e, w), i) in errors.iter_mut().zip(w).zip(importance) {
                let a = w.abs();
                let mut near = 0.;
                for (middle, up) in MIDDLES.into_iter().zip(STEPS) {
                    near += if a * by > middle { up } else { 0. };
                }
                let off = a - near * s;
                *e = off * off * i;
            }
            let error = errors.iter().sum();
            if error < least {
                (least, *chosen) = (error, m as u8);
            }
        }
        total += least;
    }
    total
}

/// Halfway between each of [`VALUES`] and the next, and how far apart they are.
const MIDDLES: [f32; 7] = [0.5, 1.5, 2.5, 3.5, 5., 7., 10.];
const STEPS: [f32; 7] = [1., 1., 1., 1., 2., 2., 4.];

/// The code of the FP4 number nearest to `x`: its index in [`VALUES`], and 8 more if it is negative.
fn nearest(x: f32) -> u8 {
    let index = MIDDLES.iter().filter(|m| x.abs() > **m).count() as u8;
    if x < 0. && index > 0 {
        index + 8
    } else {
        index
    }
}

#[cfg(test)]
fn decoded(code: u8) -> i32 {
    let v = VALUES[usize::from(code & 7)];
    if code & 8 == 0 { v } else { -v }
}

/// The whole numbers of `cells` of one panel, side by side as [`crate::kernel::tile_i8`] takes them.
pub fn decode(cells: &[u8], out: &mut [i8]) {
    crate::simd::decode(cells, out);
}

/// [`decode`], in arithmetic that a compiler turns into vector instructions.
#[inline(always)]
pub(crate) fn decode_plain(cells: &[u8], out: &mut [i8]) {
    let cells = cells.as_chunks::<CELL>().0;
    let out = out.as_chunks_mut::<{ NR * BLOCK }>().0;
    for (cell, out) in cells.iter().zip(out) {
        let mut by = [0i16; 4 * NR];
        for (i, by) in by.iter_mut().enumerate() {
            let row = i / 4;
            *by = i16::from(cell[row / 2] >> (4 * (row % 2)) & 15);
        }
        let groups = cell[NR / 2..].as_chunks::<{ 2 * NR }>().0;
        for (codes, out) in groups.iter().zip(out.as_chunks_mut::<{ 4 * NR }>().0) {
            let mut wide = [0i16; 4 * NR];
            for (i, two) in codes.iter().enumerate() {
                wide[2 * i] = i16::from(two & 15);
                wide[2 * i + 1] = i16::from(two >> 4);
            }
            for ((out, code), by) in out.iter_mut().zip(wide).zip(by) {
                let i = code & 7;
                // VALUES[i], without a table: 0 1 2 3 4 6 8 12.
                let v = i + (i - 4).max(0) + 2 * (i - 6).max(0);
                let sign = 1 - (code >> 3) * 2;
                *out = (v * sign * by) as i8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Row `r`, column `c` of the whole numbers of a panel.
    fn at(numbers: &[i8], r: usize, c: usize) -> i8 {
        numbers[c / 4 * 4 * NR + 4 * r + c % 4]
    }

    #[test]
    fn every_code_and_multiplier() {
        for m in 1..=10 {
            for code in 0..16u8 {
                let mut cell = [0u8; CELL];
                cell[..NR / 2].fill(m | m << 4);
                cell[NR / 2..].fill(code | code << 4);
                let mut out = [99i8; NR * BLOCK];
                decode(&cell, &mut out);
                assert_eq!(out, [(decoded(code) * i32::from(m)) as i8; NR * BLOCK]);
            }
        }
    }

    #[test]
    fn numbers_it_can_hold_come_back_exactly() {
        // Ten blocks a row, so that each has every multiplier and its scale can be found.
        let (n, k) = (21, 160);
        let row_scale = |r: usize| 0.001 * (r + 1) as f32;
        let whole = |r: usize, c: usize| {
            let m = 1 + (r + c / BLOCK) as i32 % 10;
            // Each block holds the largest number, so that only its own multiplier fits.
            let code = if c.is_multiple_of(BLOCK) {
                7
            } else {
                (r * 7 + c * 5) as u8 % 16
            };
            m * decoded(code)
        };
        let weights: Vec<f32> = (0..n * k)
            .map(|i| whole(i / k, i % k) as f32 * row_scale(i / k))
            .collect();
        let (codes, scales) = encode(&weights, k, None);
        assert_eq!(codes.len(), size(n, k));
        for (p, cells) in codes.chunks_exact(k / BLOCK * CELL).enumerate() {
            let mut out = vec![0; NR * k];
            decode(cells, &mut out);
            for r in 0..NR.min(n - p * NR) {
                for c in 0..k {
                    let row = p * NR + r;
                    let got = f32::from(at(&out, r, c)) * scales[row];
                    let want = weights[row * k + c];
                    assert!(
                        (got - want).abs() <= want.abs() * 1e-5,
                        "{row} {c}: {got} {want}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_row_of_nothing() {
        let (codes, scales) = encode(&[0.; 32], 32, None);
        let mut out = vec![1; NR * 32];
        decode(&codes, &mut out);
        assert!(out.iter().all(|&v| v == 0) && scales == [0.]);
    }

    #[test]
    fn the_nearest_number() {
        for i in -1500..=1500 {
            let x = i as f32 / 100.;
            let off = (decoded(nearest(x)) as f32 - x).abs();
            let least = (0..16u8)
                .map(|c| (decoded(c) as f32 - x).abs())
                .fold(f32::MAX, f32::min);
            assert_eq!(off, least, "{x}");
        }
    }
}
