//! Quantisation that weighs each coefficient's error against its price in bits (rate-distortion optimisation, solved
//! block by block with dynamic programming). Written from the published idea, not from another encoder.
//!
//! Only additions, products, quotients and square roots of `f32`, which are the same on every machine: so is the file.
use super::{LONGEST_RUN, Plane, Quant, SCRIPT, ZIGZAG, bit_length};
use rayon::prelude::*;

#[cfg(test)]
mod tests;

/// What a bit is worth, for luma and chroma, in the units of [`Trellis::weight`].
const BIT: [f32; 2] = [0.055, 0.03];
/// The error of a flat block, below which its bits get no cheaper.
const FLAT: f32 = 0.15;

/// Quantise `planes` (their DCT, eight times too large) by the luma and chroma steps in `tables`.
pub(super) fn quantise(planes: &[Plane; 3], tables: &[[u16; 64]; 2]) -> [Plane; 3] {
    std::array::from_fn(|c| {
        let (plane, table) = (&planes[c], &tables[c.min(1)]);
        let quant = Quant::new(table);
        let plain: Vec<_> = plane.blocks.par_iter().map(|b| quant.divide(b)).collect();
        let trellis = Trellis::new(c, table, &plain);
        Plane {
            blocks: plane
                .blocks
                .par_iter()
                .zip(plain)
                .map(|(raw, plain)| trellis.choose(raw, plain))
                .collect(),
            ..*plane
        }
    })
}

/// The coefficients of one component that one scan codes, and what coding them costs.
struct Band {
    first: usize,
    last: usize,
    /// Bits for each Huffman symbol (run of zeros << 4 | size), without the `size` bits after it.
    symbol: [f32; 256],
    /// Bits for ending the band early, which neighbouring blocks share.
    end: f32,
}

impl Band {
    /// Prices from how often each symbol occurs in `blocks`, quantised plainly.
    fn new(blocks: &[[i16; 64]], first: usize, last: usize) -> Self {
        let (count, ends) = blocks
            .par_chunks(4096)
            .map(|blocks| Self::count(blocks, first, last))
            .reduce(
                || ([0; 256], 0),
                |(a, x), (b, y)| (std::array::from_fn(|i| a[i] + b[i]), x + y),
            );
        // A symbol that never occurred gets a high price, not an infinite one.
        let often = count.map(|n: u32| n as f32 + 0.1);
        let total = log2(often.iter().sum());
        let symbol = often.map(|n| total - log2(n));
        let end = (0..15)
            .map(|size| count[size << 4] as f32 * (symbol[size << 4] + size as f32))
            .sum::<f32>()
            / (ends as f32).max(1.);
        Self {
            first,
            last,
            symbol,
            end,
        }
    }

    /// The symbols in `blocks`, and how many blocks end the band early.
    fn count(blocks: &[[i16; 64]], first: usize, last: usize) -> ([u32; 256], u32) {
        let (mut count, mut ends, mut waiting) = ([0; 256], 0, 0);
        let mut flush = |waiting: &mut u32, count: &mut [u32; 256]| {
            if *waiting > 0 {
                count[(bit_length(*waiting) as usize - 1) << 4] += 1;
                ends += *waiting;
                *waiting = 0;
            }
        };
        for block in blocks {
            let mut run = 0;
            for &v in &block[first..=last] {
                if v == 0 {
                    run += 1;
                    continue;
                }
                flush(&mut waiting, &mut count);
                count[0xf0] += run as u32 >> 4;
                count[(run & 15) << 4 | bit_length(v.unsigned_abs().into()) as usize] += 1;
                run = 0;
            }
            waiting += u32::from(run > 0);
            if waiting == LONGEST_RUN {
                flush(&mut waiting, &mut count);
            }
        }
        flush(&mut waiting, &mut count);
        (count, ends)
    }
}

struct Trellis {
    /// In zigzag order, eight times larger, like the DCT.
    step: [f32; 64],
    /// What a squared error in each coefficient counts for. An error of the same share of its step counts for more
    /// where the step is larger, but by less than the square.
    weight: [f32; 64],
    bands: Vec<Band>,
    bit: f32,
}

impl Trellis {
    fn new(component: usize, table: &[u16; 64], plain: &[[i16; 64]]) -> Self {
        let step: [f32; 64] = std::array::from_fn(|k| f32::from(table[ZIGZAG[k]]) * 8.);
        let mean = step.iter().sum::<f32>() / 64.;
        Self {
            step,
            weight: step.map(|s| 1. / (s * (s * mean).sqrt())),
            bands: SCRIPT
                .iter()
                .filter(|scan| scan.ss > 0 && scan.comps == [component])
                .map(|scan| Band::new(plain, scan.ss.into(), scan.se.into()))
                .collect(),
            bit: BIT[component.min(1)],
        }
    }

    /// The cheapest way to code `raw` in error and bits together. `block` is `raw` plainly rounded; each coefficient may
    /// come out smaller or zero.
    fn choose(&self, raw: &[i16; 64], mut block: [i16; 64]) -> [i16; 64] {
        // zeros[k]: the error of coding coefficients 1 to k - 1 as zero.
        let mut zeros = [0f32; 65];
        for k in 1..64 {
            let v = f32::from(raw[k]);
            zeros[k + 1] = zeros[k] + v * v * self.weight[k];
        }
        // Error shows less in a busy block, so there a bit has to earn more.
        let bit = self.bit * (FLAT + zeros[64] / 63.).sqrt().sqrt();
        for band in &self.bands {
            // The best way to reach each coefficient that could be kept, as if it were the band's last: its place, its
            // cost less the error of zeros up to there, the one kept before it, and its size without a sign.
            let mut kept = [(band.first - 1, -zeros[band.first], 0, 0i16); 64];
            let mut n = 1;
            for k in band.first..=band.last {
                let most = block[k].abs();
                if most == 0 {
                    continue;
                }
                let exact = f32::from(raw[k].unsigned_abs());
                let mut best = (k, f32::INFINITY, 0, 0);
                // The nearest value, the next one down, and the largest that takes a bit less.
                let shorter = (1 << (bit_length(most as u32) - 1)) - 1;
                let next = if shorter == most - 1 { 0 } else { most - 1 };
                for value in [most, next, shorter] {
                    if value == 0 {
                        continue;
                    }
                    let error = exact - f32::from(value) * self.step[k];
                    let here = zeros[k] + error * error * self.weight[k];
                    let size = bit_length(value as u32) as usize;
                    for (from, &(place, cost, ..)) in kept[..n].iter().enumerate().rev() {
                        let cost = cost + here;
                        if cost >= best.1 {
                            continue;
                        }
                        let run = k - place - 1;
                        let bits = (run >> 4) as f32 * band.symbol[0xf0]
                            + band.symbol[(run & 15) << 4 | size]
                            + size as f32;
                        let cost = cost + bit * bits;
                        if cost < best.1 {
                            best = (k, cost, from, value);
                        }
                    }
                }
                best.1 -= zeros[k + 1];
                kept[n] = best;
                n += 1;
            }
            let total = |&(place, cost, ..): &(usize, f32, usize, i16)| {
                cost + if place == band.last {
                    0.
                } else {
                    bit * band.end
                }
            };
            let mut at = (0..n)
                .min_by(|&a, &b| total(&kept[a]).total_cmp(&total(&kept[b])))
                .expect("the band may stay empty");
            block[band.first..=band.last].fill(0);
            while at > 0 {
                let (place, _, from, value) = kept[at];
                block[place] = if raw[place] < 0 { -value } else { value };
                at = from;
            }
        }
        block
    }
}

/// The logarithm to base 2 of a positive number, to within 0.0001, by arithmetic that no machine's library changes.
fn log2(x: f32) -> f32 {
    let bits = x.to_bits();
    let exponent = (bits >> 23) as i32 - 127;
    let m = f32::from_bits(bits & 0x7f_ffff | 127 << 23);
    // ln m = 2 atanh((m - 1) / (m + 1)).
    let t = (m - 1.) / (m + 1.);
    let s = t * t;
    let series = 1. + s * (1. / 3. + s * (1. / 5. + s * (1. / 7. + s / 9.)));
    exponent as f32 + 2. * std::f32::consts::LOG2_E * t * series
}
