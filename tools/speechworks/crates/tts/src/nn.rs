//! The layers Kokoro is built from, on `ndarray` matrices. Sequences are `[channels, time]`
//! unless a layer says otherwise; everything is one batch item in float32.

use std::collections::BTreeMap;

use ndarray::{Array1, Array2, Array3, ArrayView1, ArrayView2, ArrayViewMut2, Axis, Slice};

use crate::torch::Tensor;
use crate::{Error, Result};

/// Named weights, taken out one layer at a time so a missing or misshapen one names itself.
pub struct Weights(BTreeMap<String, Tensor>);

impl Weights {
    pub fn new(map: BTreeMap<String, Tensor>) -> Self {
        Self(map)
    }

    pub fn take(&mut self, name: &str) -> Result<Tensor> {
        self.0
            .remove(name)
            .ok_or_else(|| Error::Weights(format!("missing weight {name}")))
    }

    fn shaped(&mut self, name: &str, rank: usize) -> Result<Tensor> {
        let t = self.take(name)?;
        if t.shape.len() != rank {
            return Err(Error::Weights(format!(
                "{name} has shape {:?}, expected rank {rank}",
                t.shape
            )));
        }
        Ok(t)
    }

    pub fn vec(&mut self, name: &str) -> Result<Array1<f32>> {
        let t = self.take(name)?;
        Ok(Array1::from(t.data))
    }

    pub fn mat(&mut self, name: &str) -> Result<Array2<f32>> {
        let t = self.shaped(name, 2)?;
        Ok(Array2::from_shape_vec((t.shape[0], t.shape[1]), t.data)?)
    }

    /// A convolution weight `[a, b, k]`: plain, or `weight_g`/`weight_v` with weight norm over
    /// every axis but the first, as `torch.nn.utils.weight_norm` stores it.
    pub fn conv_weight(&mut self, prefix: &str) -> Result<Array3<f32>> {
        let plain = format!("{prefix}.weight");
        let t = if self.0.contains_key(&plain) {
            self.shaped(&plain, 3)?
        } else {
            let g = self.take(&format!("{prefix}.weight_g"))?;
            let mut v = self.shaped(&format!("{prefix}.weight_v"), 3)?;
            let per = v.data.len() / v.shape[0];
            for (row, g) in v.data.chunks_mut(per).zip(&g.data) {
                let norm = row.iter().map(|x| x * x).sum::<f32>().sqrt();
                row.iter_mut().for_each(|x| *x *= g / norm);
            }
            v
        };
        Ok(Array3::from_shape_vec(
            (t.shape[0], t.shape[1], t.shape[2]),
            t.data,
        )?)
    }

    /// Whatever is left over: weights the model does not use.
    pub fn rest(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }
}

/// `y = x·Wᵀ + b` over rows `x` `[time, in]`.
pub struct Linear {
    w: Array2<f32>,
    b: Array1<f32>,
}

impl Linear {
    pub fn load(w: &mut Weights, prefix: &str) -> Result<Self> {
        Ok(Self {
            w: w.mat(&format!("{prefix}.weight"))?,
            b: w.vec(&format!("{prefix}.bias"))?,
        })
    }

    pub fn forward(&self, x: ArrayView2<f32>) -> Array2<f32> {
        let mut y = Array2::zeros((x.nrows(), self.w.nrows()));
        matmul(x, self.w.t(), 0., y.view_mut());
        y += &self.b;
        y
    }

    pub fn vector(&self, x: ArrayView1<f32>) -> Array1<f32> {
        let mut y = Array1::zeros(self.w.nrows());
        matmul(
            self.w.view(),
            x.insert_axis(Axis(1)),
            0.,
            y.view_mut().insert_axis(Axis(1)),
        );
        y += &self.b;
        y
    }
}

/// `c = a·b + beta·c`, every product in the crate. On macOS this is Accelerate's `cblas_sgemm`
/// (through ndarray's `blas` feature), which threads itself and is what PyTorch uses there;
/// elsewhere `c` is cut into tiles of at least 64 rows × 128 columns, about four per thread, each
/// one a matrixmultiply product (SIMD128 in the browser, where there is one thread and one tile).
pub fn matmul(a: ArrayView2<f32>, b: ArrayView2<f32>, beta: f32, mut c: ArrayViewMut2<f32>) {
    use ndarray::linalg::general_mat_mul;
    #[cfg(target_os = "macos")]
    general_mat_mul(1., &a, &b, beta, &mut c);
    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(target_arch = "wasm32")]
        let threads = 1;
        // A product inside parallel work (a block of a convolution) stays on its thread.
        #[cfg(not(target_arch = "wasm32"))]
        let threads = match rayon::current_thread_index() {
            Some(_) => 1,
            None => rayon::current_num_threads(),
        };
        let (m, n) = c.dim();
        let (mut rows, mut cols) = (1, 1);
        while threads > 1 && rows * cols < 4 * threads {
            let r = m / (rows + 1);
            let k = n / (cols + 1);
            if r >= 64 && (k < 128 || r >= k / 2) {
                rows += 1;
            } else if k >= 128 {
                cols += 1;
            } else {
                break;
            }
        }
        // Cut evenly, so the last tiles meet the minimum size too.
        let mut tiles = Vec::with_capacity(rows * cols);
        let mut top = 0;
        for i in 1..=rows {
            let end = m * i / rows;
            let (mut strip, rest) = c.split_at(Axis(0), end - top);
            c = rest;
            let mut left = 0;
            for j in 1..=cols {
                let right = n * j / cols;
                let (tile, tail) = strip.split_at(Axis(1), right - left);
                strip = tail;
                tiles.push((
                    a.slice_axis(Axis(0), Slice::from(top..end)),
                    b.slice_axis(Axis(1), Slice::from(left..right)),
                    tile,
                ));
                left = right;
            }
            top = end;
        }
        par_map(tiles, |(a, b, mut tile)| {
            general_mat_mul(1., &a, &b, beta, &mut tile)
        });
    }
}

/// A 1-D convolution over `[in, time]`: one product per tap, each over the (padded) input
/// shifted by the tap, accumulated into the output. No unrolled copy of the input.
pub struct Conv1d {
    /// `[tap, out, in]`
    pub(crate) w: Array3<f32>,
    pub(crate) b: Option<Array1<f32>>,
    pub(crate) stride: usize,
    pub(crate) pad: usize,
    pub(crate) dilation: usize,
}

/// Output steps per block of a convolution off macOS.
const BLOCK: usize = 1024;

impl Conv1d {
    pub fn load(
        w: &mut Weights,
        prefix: &str,
        stride: usize,
        pad: usize,
        dilation: usize,
    ) -> Result<Self> {
        let weight = w.conv_weight(prefix)?;
        let bias = format!("{prefix}.bias");
        let b = if w.0.contains_key(&bias) {
            Some(w.vec(&bias)?)
        } else {
            None
        };
        Ok(Self::new(weight, b, stride, pad, dilation))
    }
    pub(crate) fn new(
        weight: Array3<f32>,
        b: Option<Array1<f32>>,
        stride: usize,
        pad: usize,
        dilation: usize,
    ) -> Self {
        Self {
            w: weight
                .permuted_axes([2, 0, 1])
                .as_standard_layout()
                .into_owned(),
            b,
            stride,
            pad,
            dilation,
        }
    }

    pub fn forward(&self, x: ArrayView2<f32>) -> Array2<f32> {
        let (in_ch, t) = x.dim();
        let (taps, out_ch, _) = self.w.dim();
        let span = self.dilation * (taps - 1) + 1;
        let t_out = (t + 2 * self.pad - span) / self.stride + 1;
        let mut padded;
        let xp = if self.pad == 0 {
            x
        } else {
            padded = Array2::zeros((in_ch, t + 2 * self.pad));
            padded
                .slice_axis_mut(Axis(1), Slice::from(self.pad..self.pad + t))
                .assign(&x);
            padded.view()
        };
        let mut y = Array2::zeros((out_ch, t_out));
        // Accelerate is fastest on whole rows; matrixmultiply when a block of the output stays in
        // the cache across the taps, blocks spread over threads.
        let block = if cfg!(target_os = "macos") {
            t_out
        } else {
            BLOCK
        };
        let blocks = y.axis_chunks_iter_mut(Axis(1), block).enumerate().collect();
        par_map(blocks, |(i, mut out)| {
            for (k, w) in self.w.outer_iter().enumerate() {
                let start = (i * block) * self.stride + k * self.dilation;
                let end = start + (out.ncols() - 1) * self.stride + 1;
                let input = xp.slice_axis(
                    Axis(1),
                    Slice::from(start..end).step_by(self.stride as isize),
                );
                matmul(w, input, 1., out.view_mut());
            }
        });
        if let Some(b) = &self.b {
            y += &b.view().insert_axis(Axis(1));
        }
        y
    }
}

/// `f(item)` for every item, in order, on as many threads as the machine has (one in the
/// browser).
pub fn par_map<T: Send, R: Send>(items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    #[cfg(target_arch = "wasm32")]
    return items.into_iter().map(f).collect();
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        items.into_par_iter().map(&f).collect()
    }
}

/// A transposed 1-D convolution (`groups = 1`) over `[in, time]`, as PyTorch computes it: one
/// product for every tap at once, then each tap's rows added into the output at its offset.
pub struct ConvTranspose1d {
    /// `[tap * out + channel, in]`
    pub(crate) wt: Array2<f32>,
    pub(crate) b: Array1<f32>,
    pub(crate) stride: usize,
    pub(crate) pad: usize,
}

impl ConvTranspose1d {
    pub fn load(w: &mut Weights, prefix: &str, stride: usize, pad: usize) -> Result<Self> {
        let weight = w.conv_weight(prefix)?;
        Self::new(weight, w.vec(&format!("{prefix}.bias"))?, stride, pad)
    }
    pub(crate) fn new(
        weight: Array3<f32>,
        b: Array1<f32>,
        stride: usize,
        pad: usize,
    ) -> Result<Self> {
        let (in_ch, out_ch, taps) = weight.dim();
        Ok(Self {
            wt: weight
                .permuted_axes([2, 1, 0])
                .as_standard_layout()
                .into_owned()
                .into_shape_with_order((taps * out_ch, in_ch))?,
            b,
            stride,
            pad,
        })
    }

    pub fn forward(&self, x: ArrayView2<f32>) -> Array2<f32> {
        let out_ch = self.b.len();
        let taps = self.wt.nrows() / out_ch;
        let t = x.ncols();
        let mut z = Array2::zeros((self.wt.nrows(), t));
        matmul(self.wt.view(), x, 0., z.view_mut());

        let full = (t - 1) * self.stride + taps;
        let mut y = Array2::zeros((out_ch, full));
        let chunks = y.axis_chunks_iter_mut(Axis(0), 16).enumerate().collect();
        par_map(chunks, |(chunk, mut rows)| {
            for (r, mut row) in rows.outer_iter_mut().enumerate() {
                let o = chunk * 16 + r;
                for j in 0..taps {
                    for (i, &value) in z.row(j * out_ch + o).iter().enumerate() {
                        row[i * self.stride + j] += value;
                    }
                }
            }
        });
        let mut y = y
            .slice_axis(Axis(1), Slice::from(self.pad..full - self.pad))
            .to_owned();
        y += &self.b.view().insert_axis(Axis(1));
        y
    }
}

/// The depthwise transposed convolution of an upsampling block: kernel 3, stride 2, padding 1,
/// output padding 1, so `t` steps become `2t`.
pub struct DepthwiseUp {
    /// `[channel][tap]`
    pub(crate) w: Array2<f32>,
    pub(crate) b: Array1<f32>,
}

impl DepthwiseUp {
    pub fn load(w: &mut Weights, prefix: &str) -> Result<Self> {
        let weight = w.conv_weight(prefix)?;
        let (c, one, k) = weight.dim();
        if one != 1 || k != 3 {
            return Err(Error::Weights(format!("{prefix} is not depthwise k=3")));
        }
        Ok(Self::new(
            weight.into_shape_with_order((c, 3))?,
            w.vec(&format!("{prefix}.bias"))?,
        ))
    }
    pub(crate) fn new(w: Array2<f32>, b: Array1<f32>) -> Self {
        Self { w, b }
    }

    pub fn forward(&self, x: ArrayView2<f32>) -> Array2<f32> {
        let (c, t) = x.dim();
        let mut y = Array2::zeros((c, 2 * t));
        for ch in 0..c {
            let (w, b) = (self.w.row(ch), self.b[ch]);
            for o in 0..2 * t {
                // y[o] = Σ x[i]·w[k] over o = 2i - 1 + k.
                let mut acc = b;
                for k in 0..3 {
                    let at = o as isize + 1 - k as isize;
                    if at >= 0 && at % 2 == 0 && ((at / 2) as usize) < t {
                        acc += x[[ch, at as usize / 2]] * w[k];
                    }
                }
                y[[ch, o]] = acc;
            }
        }
        y
    }
}

/// A bidirectional single-layer LSTM over rows `[time, in]`, giving `[time, 2·hidden]`.
pub struct Lstm {
    dirs: [LstmDir; 2],
}

struct LstmDir {
    w_ih: Array2<f32>,
    w_hh: Array2<f32>,
    b: Array1<f32>,
}

impl Lstm {
    pub fn load(w: &mut Weights, prefix: &str) -> Result<Self> {
        let dir = |w: &mut Weights, suffix: &str| -> Result<LstmDir> {
            Ok(LstmDir {
                w_ih: w.mat(&format!("{prefix}.weight_ih_l0{suffix}"))?,
                w_hh: w.mat(&format!("{prefix}.weight_hh_l0{suffix}"))?,
                b: w.vec(&format!("{prefix}.bias_ih_l0{suffix}"))?
                    + w.vec(&format!("{prefix}.bias_hh_l0{suffix}"))?,
            })
        };
        Ok(Self {
            dirs: [dir(w, "")?, dir(w, "_reverse")?],
        })
    }

    pub fn forward(&self, x: ArrayView2<f32>) -> Array2<f32> {
        let t = x.nrows();
        let h = self.dirs[0].w_hh.ncols();
        let mut out = Array2::zeros((t, 2 * h));
        for (d, dir) in self.dirs.iter().enumerate() {
            let mut gates_in = Array2::zeros((t, 4 * h));
            matmul(x, dir.w_ih.t(), 0., gates_in.view_mut());
            gates_in += &dir.b;
            let mut hidden = Array1::<f32>::zeros(h);
            let mut cell = Array1::<f32>::zeros(h);
            let steps: Box<dyn Iterator<Item = usize>> = if d == 0 {
                Box::new(0..t)
            } else {
                Box::new((0..t).rev())
            };
            for step in steps {
                let mut g = gates_in.row_mut(step);
                matmul(
                    dir.w_hh.view(),
                    hidden.view().insert_axis(Axis(1)),
                    1.,
                    g.view_mut().insert_axis(Axis(1)),
                );
                // PyTorch's gate order: input, forget, cell, output.
                for k in 0..h {
                    let i = sigmoid(g[k]);
                    let f = sigmoid(g[h + k]);
                    let c = g[2 * h + k].tanh();
                    let o = sigmoid(g[3 * h + k]);
                    cell[k] = f * cell[k] + i * c;
                    hidden[k] = o * cell[k].tanh();
                }
                out.row_mut(step)
                    .slice_axis_mut(Axis(0), Slice::from(d * h..(d + 1) * h))
                    .assign(&hidden);
            }
        }
        out
    }
}

pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

pub fn leaky_relu(x: &mut Array2<f32>, slope: f32) {
    x.mapv_inplace(|v| if v < 0.0 { v * slope } else { v });
}

/// Layer norm of each row `[time, channels]` over its channels, without an affine.
pub fn layer_norm_rows(x: &mut Array2<f32>, eps: f32) {
    for mut row in x.rows_mut() {
        let n = row.len() as f32;
        let mean = row.sum() / n;
        let var = row.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n;
        let inv = 1.0 / (var + eps).sqrt();
        row.mapv_inplace(|v| (v - mean) * inv);
    }
}

/// Repeat every column twice: nearest-neighbour upsampling by 2.
pub fn upsample2(x: ArrayView2<f32>) -> Array2<f32> {
    let (c, t) = x.dim();
    let mut y = Array2::zeros((c, 2 * t));
    y.slice_axis_mut(Axis(1), Slice::from(0..).step_by(2))
        .assign(&x);
    y.slice_axis_mut(Axis(1), Slice::from(1..).step_by(2))
        .assign(&x);
    y
}
