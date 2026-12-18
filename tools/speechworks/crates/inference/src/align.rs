//! Token times from the decoder's cross-attention, as Whisper times words (`whisper/timing.py`,
//! `find_alignment`, MIT): the attention weights of the alignment heads, each normalized over the
//! tokens, median-filtered over time (width 7) and averaged, then a dynamic-time-warping path
//! through the negated matrix. A token starts at the first encoder frame its row of the path
//! reaches.
//!
//! Row r of the matrix is the decoder step at position r, the one that emits token r (its input is
//! `<s>` at 0, else token r − 1): token r starts where row r does and ends where row r + 1 starts.
//! The attention follows the audio by `LAG_FRAMES` (measured with the alignment layers), which
//! the times take off.

use half::f16;

/// Encoder frames per second of every Moonshine model (20 ms each).
pub const FRAMES_PER_SECOND: usize = 50;
const MEDIAN_WIDTH: usize = 7;
/// How far the alignment layers' attention trails the audio: 60 ms on Streaming Medium and Small.
pub const LAG_FRAMES: usize = 3;

/// The cross-attention of one layer for every decoder step: queries `[rows][heads · hd]` and keys
/// `[heads][frames][hd]`.
pub struct Layer {
    pub queries: Vec<f32>,
    pub keys: Vec<f32>,
}

/// The layers whose heads align: three from 30% of the depth. Moonshine publishes no alignment
/// heads; these were measured on speech with known word times (Kokoro, clean and under loud
/// music): with them Streaming Medium (layers 4 to 6 of 14) and Small (3 to 5 of 10) put 87% of
/// word starts within 0.1 s. Whisper's default, the upper half, trails the audio by 230 ms (3%
/// within 0.1 s). The original tiny and base models use the same rule, unmeasured.
pub fn layers(layers: usize) -> std::ops::Range<usize> {
    let first = layers * 3 / 10;
    first..(first + 3).min(layers)
}

/// For each of `rows` decoder steps, the first of `frames` encoder frames its row of the path
/// reaches, nondecreasing; empty without rows or frames.
pub fn path(layers: &[Layer], rows: usize, frames: usize, heads: usize, hd: usize) -> Vec<usize> {
    if rows == 0 || frames == 0 || layers.is_empty() {
        return Vec::new();
    }
    let scale = 1.0 / (hd as f32).sqrt();
    let d = heads * hd;
    let mut matrix = vec![0.0f32; rows * frames];
    let mut w = vec![0.0f32; rows * frames];
    let mut filtered = vec![0.0f32; frames];
    for layer in layers {
        for h in 0..heads {
            let keys = &layer.keys[h * frames * hd..][..frames * hd];
            for r in 0..rows {
                let q: Vec<f32> = layer.queries[r * d + h * hd..][..hd]
                    .iter()
                    .map(|&x| f16::from_f32(x).to_f32())
                    .collect();
                let row = &mut w[r * frames..][..frames];
                for (s, k) in row.iter_mut().zip(keys.chunks_exact(hd)) {
                    *s = q.iter().zip(k).map(|(a, b)| a * b).sum::<f32>() * scale;
                }
                let max = row.iter().fold(f32::NEG_INFINITY, |m, &x| m.max(x));
                row.iter_mut().for_each(|x| *x = (*x - max).exp());
                let sum: f32 = row.iter().sum();
                row.iter_mut().for_each(|x| *x /= sum);
            }
            // Standardize each frame's column over the tokens.
            for t in 0..frames {
                let mean = (0..rows).map(|r| w[r * frames + t]).sum::<f32>() / rows as f32;
                let var = (0..rows)
                    .map(|r| (w[r * frames + t] - mean).powi(2))
                    .sum::<f32>()
                    / rows as f32;
                let inv = 1.0 / (var.sqrt() + 1e-6);
                for r in 0..rows {
                    w[r * frames + t] = (w[r * frames + t] - mean) * inv;
                }
            }
            for r in 0..rows {
                median(&w[r * frames..][..frames], &mut filtered);
                for (m, f) in matrix[r * frames..][..frames].iter_mut().zip(&filtered) {
                    *m += f;
                }
            }
        }
    }
    dtw(&matrix, rows, frames)
}

/// `x` median-filtered with a window of `MEDIAN_WIDTH`, its edges reflected as Whisper's
/// `median_filter` pads them (`F.pad(mode="reflect")`).
fn median(x: &[f32], out: &mut [f32]) {
    let n = x.len();
    let half = MEDIAN_WIDTH / 2;
    if n <= half {
        out.copy_from_slice(x);
        return;
    }
    let mut window = [0.0f32; MEDIAN_WIDTH];
    for (i, o) in out.iter_mut().enumerate() {
        for (k, w) in window.iter_mut().enumerate() {
            let j = i as isize + k as isize - half as isize;
            let j = if j < 0 {
                -j
            } else if j >= n as isize {
                2 * (n as isize - 1) - j
            } else {
                j
            };
            *w = x[j as usize];
        }
        window.sort_unstable_by(f32::total_cmp);
        *o = window[half];
    }
}

/// The cheapest monotonic path through `-matrix` (`rows` × `cols`), steps diagonal, down or
/// right; for each row, the first column the path visits in it.
fn dtw(matrix: &[f32], rows: usize, cols: usize) -> Vec<usize> {
    let w = cols + 1;
    let mut cost = vec![f32::INFINITY; (rows + 1) * w];
    let mut from = vec![0u8; (rows + 1) * w];
    cost[0] = 0.0;
    for i in 1..=rows {
        for j in 1..=cols {
            let (c0, c1, c2) = (
                cost[(i - 1) * w + j - 1],
                cost[(i - 1) * w + j],
                cost[i * w + j - 1],
            );
            let (c, t) = if c0 < c1 && c0 < c2 {
                (c0, 0)
            } else if c1 < c0 && c1 < c2 {
                (c1, 1)
            } else {
                (c2, 2)
            };
            cost[i * w + j] = -matrix[(i - 1) * cols + j - 1] + c;
            from[i * w + j] = t;
        }
    }
    let mut first = vec![0; rows];
    let (mut i, mut j) = (rows, cols);
    while i > 0 && j > 0 {
        first[i - 1] = j - 1;
        match from[i * w + j] {
            0 => {
                i -= 1;
                j -= 1;
            }
            1 => i -= 1,
            _ => j -= 1,
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dtw_follows_a_diagonal_band() {
        // Three tokens over 9 frames, each attended in its own third and avoided elsewhere.
        let (rows, cols) = (3, 9);
        let mut m = vec![-1.0; rows * cols];
        for r in 0..rows {
            for c in 3 * r..3 * r + 3 {
                m[r * cols + c] = 1.0;
            }
        }
        assert_eq!(dtw(&m, rows, cols), [0, 3, 6]);
    }

    #[test]
    fn median_reflects_edges() {
        let x = [5.0, 1.0, 1.0, 1.0, 1.0, 9.0, 1.0, 1.0];
        let mut out = [0.0; 8];
        median(&x, &mut out);
        assert_eq!(out, [1.0; 8]);
    }
}
