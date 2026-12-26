//! Matrix products on every core: rows of numbers times a layer's weights, and attention.
use crate::fp4::{self, BLOCK, CELL};
use crate::kernel::{MR, NR, tile_14, tile_f32, tile_i8};
use crate::simd;
use rayon::prelude::*;

/// Bytes of weights a thread keeps at hand while it goes over the rows.
const NEAR: usize = 256 << 10;

/// Results that several threads write, each its own columns.
#[derive(Clone, Copy)]
struct Shared(*mut f32, usize);
// SAFETY: the threads write disjoint ranges, as each `row` call's caller promises.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

impl Shared {
    fn new(out: &mut [f32]) -> Self {
        Self(out.as_mut_ptr(), out.len())
    }
    /// `len` numbers from `at`.
    ///
    /// # Safety
    /// No other thread holds any of them.
    #[allow(clippy::mut_from_ref)]
    unsafe fn row(&self, at: usize, len: usize) -> &mut [f32] {
        assert!(at + len <= self.1);
        // SAFETY: inside the slice `new` was given, and not shared, as the caller promises.
        unsafe { std::slice::from_raw_parts_mut(self.0.add(at), len) }
    }
}

/// `y = x · weightsᵀ + bias` in 32-bit floats: the layers too small to be worth fewer bits.
pub struct Dense {
    pub inputs: usize,
    pub outputs: usize,
    /// [`NR`] outputs side by side, for each input.
    panels: Vec<f32>,
    bias: Vec<f32>,
}

impl Dense {
    /// `weights` are `outputs` rows of `inputs`.
    pub fn new(weights: &[f32], inputs: usize, bias: Option<Vec<f32>>) -> Self {
        let outputs = weights.len() / inputs;
        let mut panels = vec![0.; outputs.div_ceil(NR) * inputs * NR];
        for (r, row) in weights.chunks_exact(inputs).enumerate() {
            let panel = &mut panels[r / NR * inputs * NR..][..inputs * NR];
            for (to, w) in panel.as_chunks_mut::<NR>().0.iter_mut().zip(row) {
                to[r % NR] = *w;
            }
        }
        let bias = bias.unwrap_or_else(|| vec![0.; outputs]);
        assert_eq!(bias.len(), outputs);
        Self {
            inputs,
            outputs,
            panels,
            bias,
        }
    }

    /// The results of `x`'s rows, on this thread.
    pub fn rows(&self, x: &[f32], out: &mut [f32]) {
        let (k, n) = (self.inputs, self.outputs);
        let rows = x.len() / k;
        let mut tile = [[0.; NR]; MR];
        for (group, panels) in self
            .panels
            .chunks((NEAR / 4 / (k * NR)).max(1) * k * NR)
            .enumerate()
        {
            let first = group * (NEAR / 4 / (k * NR)).max(1) * NR;
            for r in (0..rows).step_by(MR) {
                let a = std::array::from_fn(|i| &x[(r + i).min(rows - 1) * k..][..k]);
                for (p, panel) in panels.chunks_exact(k * NR).enumerate() {
                    tile_f32(a, panel, k, &mut tile);
                    let from = first + p * NR;
                    let to = (from + NR).min(n);
                    for (i, tile) in tile.iter().enumerate().take(rows - r) {
                        let out = &mut out[(r + i) * n..][from..to];
                        for ((o, t), b) in out.iter_mut().zip(tile).zip(&self.bias[from..to]) {
                            *o = t + b;
                        }
                    }
                }
            }
        }
    }

    /// The results of `x`'s rows, on every core.
    pub fn run(&self, x: &[f32]) -> Vec<f32> {
        let mut out = vec![0.; x.len() / self.inputs * self.outputs];
        x.par_chunks(64 * self.inputs)
            .zip(out.par_chunks_mut(64 * self.outputs))
            .for_each(|(x, out)| self.rows(x, out));
        out
    }
}

/// `y = x · weightsᵀ + bias` with FP4 weights ([`fp4`]) and `x` rounded, row by row, to 7 bits, or to 14 if `fine`.
pub struct Fp4 {
    pub inputs: usize,
    pub outputs: usize,
    pub codes: Vec<u8>,
    pub scales: Vec<f32>,
    pub bias: Vec<f32>,
    fine: bool,
    /// The sum of each row's whole numbers, which times an input row's zero comes off its results.
    sums: Vec<i32>,
}

impl Fp4 {
    pub fn new(
        codes: Vec<u8>,
        scales: Vec<f32>,
        inputs: usize,
        bias: Option<Vec<f32>>,
        fine: bool,
    ) -> Self {
        let outputs = scales.len();
        assert!(
            !fine || inputs <= 1024,
            "sums of 14-bit numbers fit 32 bits"
        );
        assert!(outputs.is_multiple_of(NR) && inputs.is_multiple_of(BLOCK));
        assert_eq!(codes.len(), fp4::size(outputs, inputs));
        let mut sums = vec![0; outputs];
        codes
            .par_chunks_exact(inputs / BLOCK * CELL)
            .zip(sums.par_chunks_exact_mut(NR))
            .for_each(|(cells, sums)| {
                let mut numbers = vec![0; inputs * NR];
                fp4::decode(cells, &mut numbers);
                for group in numbers.as_chunks::<{ 4 * NR }>().0 {
                    for (sum, four) in sums.iter_mut().zip(group.as_chunks::<4>().0) {
                        *sum += four.iter().map(|&v| i32::from(v)).sum::<i32>();
                    }
                }
            });
        let bias = bias.unwrap_or_else(|| vec![0.; outputs]);
        assert_eq!(bias.len(), outputs);
        Self {
            inputs,
            outputs,
            codes,
            scales,
            bias,
            fine,
            sums,
        }
    }

    /// The results of `x`'s rows, on every core.
    pub fn run(&self, x: &[f32]) -> Vec<f32> {
        let (k, n) = (self.inputs, self.outputs);
        let rows = x.len() / k;
        // Each row's upper 7 bits beside its lower ones, or its only ones.
        let parts = if self.fine { 2 } else { 1 };
        let mut whole = vec![0u8; parts * x.len()];
        let mut by = vec![(0., 0); rows];
        x.par_chunks_exact(k)
            .zip(whole.par_chunks_exact_mut(parts * k))
            .zip(&mut by)
            .for_each(|((x, whole), by)| {
                *by = if self.fine {
                    let (high, low) = whole.split_at_mut(k);
                    simd::to_u14(x, f32::MIN_POSITIVE, high, low)
                } else {
                    simd::to_u7(x, whole)
                };
            });

        let mut out = vec![0.; rows * n];
        let shared = Shared::new(&mut out);
        let cells = k / BLOCK * CELL;
        let panels = (NEAR / (k * NR)).max(1);
        // Every group of panels over half of the rows is a job: the numbers are decoded for each.
        let half = rows.div_ceil(2).next_multiple_of(MR);
        let jobs = self.codes.chunks(panels * cells).enumerate();
        let jobs: Vec<_> = jobs
            .flat_map(|(g, codes)| [(g, codes, 0), (g, codes, half)])
            .collect();
        jobs.into_par_iter().for_each_init(
            || vec![0i8; panels * k * NR],
            |numbers, (group, codes, start)| {
                let numbers = &mut numbers[..codes.len() / cells * k * NR];
                fp4::decode(codes, numbers);
                let mut tile = [[0; NR]; MR];
                let end = (start + half).min(rows);
                for r in (start..end).step_by(MR) {
                    let part = |part: usize| {
                        std::array::from_fn(|i| {
                            &whole[((r + i).min(rows - 1) * parts + part) * k..][..k]
                        })
                    };
                    for (p, panel) in numbers.chunks_exact(k * NR).enumerate() {
                        if self.fine {
                            tile_14([part(0), part(1)], panel, k, &mut tile);
                        } else {
                            tile_i8(part(0), panel, k, &mut tile);
                        }
                        let from = (group * panels + p) * NR;
                        for (i, tile) in tile.iter().enumerate().take(end - r) {
                            let (scale, zero) = by[r + i];
                            // SAFETY: this job's own rows and columns.
                            let out = unsafe { shared.row((r + i) * n + from, NR) };
                            let columns = from..from + NR;
                            simd::rescale(
                                tile,
                                &self.sums[columns.clone()],
                                zero,
                                &self.scales[columns.clone()],
                                scale,
                                &self.bias[columns],
                                out,
                            );
                        }
                    }
                }
            },
        );
        out
    }
}

/// Attention of `heads` heads in integers. `qkv` is a row of queries, keys and values for each token; the result is a
/// row of `heads · size` for each. Queries are rounded to 7 bits and keys to 8, token by token, and values to 8, column
/// by column; the attention weights are rounded to 14 bits, query by query: over thousands of tokens many small ones
/// add up to much, and 7 bits would lose them.
pub fn attention(qkv: &[f32], heads: usize, size: usize) -> Vec<f32> {
    let width = heads * size;
    let tokens = qkv.len() / (3 * width);
    let mut out = vec![0.; tokens * width];
    let shared = Shared::new(&mut out);
    /// Queries a job takes.
    const JOB: usize = 256;
    let deep = tokens.next_multiple_of(4);

    struct Head {
        keys: Vec<i8>,
        key_scales: Vec<f32>,
        key_sums: Vec<i32>,
        values: Vec<i8>,
        value_scales: Vec<f32>,
    }
    let part = |token: usize, which: usize, head: usize| {
        &qkv[(3 * token + which) * width + head * size..][..size]
    };
    let ready: Vec<Head> = (0..heads)
        .into_par_iter()
        .map(|h| {
            let across = tokens.next_multiple_of(NR);
            let mut keys = vec![0i8; across * size];
            let (mut key_scales, mut key_sums) = (vec![0.; across], vec![0; across]);
            let mut row = vec![0i8; size];
            for t in 0..tokens {
                key_scales[t] = simd::to_i8(part(t, 1, h), &mut row);
                key_sums[t] = row.iter().map(|&v| i32::from(v)).sum();
                let panel = &mut keys[t / NR * NR * size..][..NR * size];
                for (group, four) in panel
                    .as_chunks_mut::<{ 4 * NR }>()
                    .0
                    .iter_mut()
                    .zip(row.as_chunks::<4>().0)
                {
                    group[t % NR * 4..][..4].copy_from_slice(four);
                }
            }
            let mut most = vec![f32::MIN_POSITIVE; size];
            for t in 0..tokens {
                for (m, v) in most.iter_mut().zip(part(t, 2, h)) {
                    *m = m.max(v.abs());
                }
            }
            let mut values = vec![0i8; deep * size.next_multiple_of(NR)];
            for t in 0..tokens {
                for (c, (v, m)) in part(t, 2, h).iter().zip(&most).enumerate() {
                    let at = c / NR * NR * deep + t / 4 * 4 * NR + c % NR * 4 + t % 4;
                    values[at] = (v * 127. / m).round() as i8;
                }
            }
            Head {
                keys,
                key_scales,
                key_sums,
                values,
                value_scales: most.iter().map(|m| m / 127.).collect(),
            }
        })
        .collect();

    let jobs: Vec<(usize, usize)> = (0..heads)
        .flat_map(|h| (0..tokens).step_by(JOB).map(move |t| (h, t)))
        .collect();
    let spread = 1. / (size as f32).sqrt();
    let none = vec![0.; tokens.next_multiple_of(NR)];
    let nothing = vec![0; size];
    /// The attention weights of a query add up to 1, so at this scale or a larger one their whole numbers add up to 2^24
    /// or less, and times values of up to 127 still fit 32 bits.
    const LEAST: f32 = 1. / (1 << 24) as f32;
    jobs.into_par_iter().for_each_init(
        || {
            (
                vec![0u8; MR * size],
                vec![0f32; MR * none.len()],
                [vec![0u8; MR * deep], vec![0u8; MR * deep]],
            )
        },
        |(queries, scores, weights), (h, start)| {
            let head = &ready[h];
            let mut tile = [[0; NR]; MR];
            let end = (start + JOB).min(tokens);
            for t in (start..end).step_by(MR) {
                let here = MR.min(end - t);
                let mut by = [(0., 0); MR];
                for i in 0..here {
                    by[i] = simd::to_u7(part(t + i, 0, h), &mut queries[i * size..][..size]);
                }
                let a = std::array::from_fn(|i| &queries[i.min(here - 1) * size..][..size]);
                for (p, panel) in head.keys.chunks_exact(size * NR).enumerate() {
                    tile_i8(a, panel, size, &mut tile);
                    let columns = p * NR..(p + 1) * NR;
                    for i in 0..here {
                        let (scale, zero) = by[i];
                        simd::rescale(
                            &tile[i],
                            &head.key_sums[columns.clone()],
                            zero,
                            &head.key_scales[columns.clone()],
                            scale * spread,
                            &none[columns.clone()],
                            &mut scores[i * none.len()..][columns.clone()],
                        );
                    }
                }
                let mut each = [0.; MR];
                for i in 0..here {
                    let scores = &mut scores[i * none.len()..][..tokens];
                    let [high, low] = weights;
                    let (high, low) = (&mut high[i * deep..], &mut low[i * deep..]);
                    simd::softmax(scores);
                    each[i] = simd::to_u14(scores, LEAST, high, low).0;
                }
                let part = |part: usize| {
                    std::array::from_fn(|i| &weights[part][i.min(here - 1) * deep..][..deep])
                };
                for (p, panel) in head.values.chunks_exact(deep * NR).enumerate() {
                    tile_14([part(0), part(1)], panel, deep, &mut tile);
                    let from = p * NR;
                    let to = (from + NR).min(size);
                    for i in 0..here {
                        // SAFETY: this job's own head and queries.
                        let out =
                            unsafe { shared.row((t + i) * width + h * size + from, to - from) };
                        let scales = &head.value_scales[from..to];
                        simd::rescale(
                            &tile[i],
                            &nothing[from..to],
                            0,
                            scales,
                            each[i],
                            &none[..to - from],
                            out,
                        );
                    }
                }
            }
        },
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Attention spread evenly over many tokens, which 7-bit weights lose and too large whole numbers overflow on, and
    /// attention to a few.
    #[test]
    fn attention_is_the_floats() {
        let (heads, size, tokens) = (2, 16, 4101);
        let width = heads * size;
        for strength in [0., 0.5, 4.] {
            let number = |i: usize| (i * 7919 % 1009) as f32 / 504. - 1.;
            let qkv: Vec<f32> = (0..tokens * 3 * width)
                .map(|i| match i % (3 * width) / width {
                    2 => number(i) + 1.,
                    _ => number(i) * strength,
                })
                .collect();
            let got = attention(&qkv, heads, size);
            let part = |t: usize, which: usize, h: usize| {
                &qkv[(3 * t + which) * width + h * size..][..size]
            };
            for (t, h) in [(0, 0), (1, 1), (4100, 1)] {
                let mut weights: Vec<f32> = (0..tokens)
                    .map(|k| simd::dot(part(t, 0, h), part(k, 1, h)) / 4.)
                    .collect();
                simd::softmax(&mut weights);
                for c in 0..size {
                    let want: f32 = (0..tokens).map(|k| weights[k] * part(k, 2, h)[c]).sum();
                    let got = got[t * width + h * size + c];
                    assert!(
                        (got - want).abs() < 0.02,
                        "{strength} {t} {c}: {got} {want}"
                    );
                }
            }
        }
    }
}
