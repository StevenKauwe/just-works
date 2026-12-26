//! Layers over pictures on the CPU: a [`Map`] holds the numbers of a pixel side by side, so a convolution is a matrix product
//! over the pixels around each one, and a normalisation takes one run of memory.
use crate::layers::{HEAD, Parts, Run, WINDOW};
use crate::product::Dense;
use crate::simd;
use rayon::prelude::*;
use std::ops::Range;

/// A picture of `channels` numbers a pixel, rows top to bottom.
#[derive(Clone)]
pub struct Map {
    pub height: usize,
    pub width: usize,
    pub channels: usize,
    pub data: Vec<f32>,
}

impl Map {
    pub fn new(height: usize, width: usize, channels: usize, data: Vec<f32>) -> Self {
        assert_eq!(data.len(), height * width * channels);
        Self {
            height,
            width,
            channels,
            data,
        }
    }

    /// The same picture with other numbers in it.
    fn with(&self, channels: usize, data: Vec<f32>) -> Self {
        Self::new(self.height, self.width, channels, data)
    }

    /// Change each row of pixels in place, on every core.
    fn each_row(mut self, f: impl Fn(&mut [f32]) + Sync + Send) -> Self {
        self.data
            .par_chunks_mut(self.width * self.channels)
            .for_each(f);
        self
    }

    /// Combine with another picture of the same shape, number by number.
    fn zip(mut self, other: &Map, f: impl Fn(f32, f32) -> f32 + Sync) -> Self {
        assert_eq!(self.data.len(), other.data.len());
        let row = self.width * self.channels;
        self.data
            .par_chunks_mut(row)
            .zip(other.data.par_chunks(row))
            .for_each(|(a, b)| {
                for (a, b) in a.iter_mut().zip(b) {
                    *a = f(*a, *b);
                }
            });
        self
    }

    /// The numbers of each picture's pixel side by side.
    fn join(parts: &[&Map]) -> Map {
        let channels = parts.iter().map(|p| p.channels).sum();
        let mut data = vec![0.; parts[0].height * parts[0].width * channels];
        data.par_chunks_exact_mut(channels)
            .enumerate()
            .for_each(|(i, mut to)| {
                for part in parts {
                    let (own, rest) = to.split_at_mut(part.channels);
                    own.copy_from_slice(&part.data[i * part.channels..][..part.channels]);
                    to = rest;
                }
            });
        parts[0].with(channels, data)
    }

    /// See [`Run::resize`].
    fn resize(&self, height: usize, width: usize, rows: Range<usize>) -> Map {
        if (height, width, rows.len()) == (self.height, self.width, height) {
            return self.clone();
        }
        let c = self.channels;
        let across: Vec<_> = (0..width).map(|x| between(x, width, self.width)).collect();
        let mut data = vec![0.; rows.len() * width * c];
        data.par_chunks_mut(width * c)
            .enumerate()
            .for_each(|(y, out)| {
                let (top, bottom, down) = between(rows.start + y, height, self.height);
                let row = |y: usize| &self.data[y * self.width * c..][..self.width * c];
                let (top, bottom) = (row(top), row(bottom));
                for (out, &(left, right, along)) in out.chunks_exact_mut(c).zip(&across) {
                    let corners = [(top, left), (top, right), (bottom, left), (bottom, right)];
                    let [a, b, d, e] = corners.map(|(row, x)| &row[x * c..][..c]);
                    for (i, out) in out.iter_mut().enumerate() {
                        let above = a[i] + (b[i] - a[i]) * along;
                        let below = d[i] + (e[i] - d[i]) * along;
                        *out = above + (below - above) * down;
                    }
                }
            });
        Map::new(rows.len(), width, c, data)
    }

    /// See [`Run::patches`].
    pub fn patches(&self, side: usize, over: usize) -> Map {
        let (h, w) = (self.height / side, self.width / side);
        let (c, whole) = (self.channels, side + 2 * over);
        let mirror = |at: isize, size: usize| {
            let last = size as isize - 1;
            (if at < 0 {
                -at
            } else if at > last {
                2 * last - at
            } else {
                at
            }) as usize
        };
        let mut data = vec![0.; h * w * c * whole * whole];
        data.par_chunks_exact_mut(c * whole * whole)
            .enumerate()
            .for_each(|(i, out)| {
                let corner = |at: usize| (at * side) as isize - over as isize;
                let (top, left) = (corner(i / w), corner(i % w));
                for py in 0..whole {
                    let y = mirror(top + py as isize, self.height);
                    for px in 0..whole {
                        let x = mirror(left + px as isize, self.width);
                        for (j, v) in self.data[(y * self.width + x) * c..][..c]
                            .iter()
                            .enumerate()
                        {
                            out[(j * whole + py) * whole + px] = *v;
                        }
                    }
                }
            });
        Map::new(h, w, c * whole * whole, data)
    }
}

/// Where place `at` of `size` lies among `from` places, end to end: the two around it, and how far it is to the second.
fn between(at: usize, size: usize, from: usize) -> (usize, usize, f32) {
    let place = if size > 1 {
        at as f32 * ((from - 1) as f32 / (size - 1) as f32)
    } else {
        0.
    };
    let first = (place as usize).min(from - 1);
    (first, (first + 1).min(from - 1), place - first as f32)
}

/// Layer normalisation.
pub struct Norm {
    pub gain: Vec<f32>,
    pub bias: Vec<f32>,
    pub eps: f32,
}

impl Norm {
    /// Of each run of as many numbers as there are gains.
    pub fn run(&self, x: &mut [f32]) {
        for pixel in x.chunks_exact_mut(self.gain.len()) {
            simd::layer_norm(pixel, &self.gain, &self.bias, self.eps);
        }
    }
}

/// Kernels of `channels` × `side` × `side` weights, turned to be by place in the kernel and then by channel.
pub fn by_place(weights: &[f32], channels: usize, side: usize) -> Vec<f32> {
    let cells = side * side;
    let mut turned = vec![0.; weights.len()];
    for (to, from) in turned
        .chunks_exact_mut(channels * cells)
        .zip(weights.chunks_exact(channels * cells))
    {
        for (i, to) in to.iter_mut().enumerate() {
            *to = from[i % channels * cells + i / channels];
        }
    }
    turned
}

/// A convolution with a square kernel, zeros around the picture, and a result for each pixel.
pub struct Conv {
    /// Weights by place in the kernel, then by channel in.
    dense: Dense,
    channels: usize,
    side: usize,
    dilation: usize,
}

impl Conv {
    /// `weights` are channels out × channels in × side × side.
    fn new(weights: &[f32], channels: usize, side: usize, dilation: usize, bias: Vec<f32>) -> Self {
        let dense = Dense::new(
            &by_place(weights, channels, side),
            channels * side * side,
            Some(bias),
        );
        Self {
            dense,
            channels,
            side,
            dilation,
        }
    }

    fn run(&self, x: &Map, rows: Range<usize>) -> Map {
        let (c, w, outputs) = (self.channels, x.width, self.dense.outputs);
        assert_eq!(x.channels, c);
        let mut data = vec![0.; rows.len() * w * outputs];
        /// Pixels gathered at a time.
        const RUN: usize = 64;
        data.par_chunks_mut(w * outputs).enumerate().for_each_init(
            Vec::new,
            |around: &mut Vec<f32>, (y, out)| {
                let y = rows.start + y;
                if self.side == 1 {
                    return self.dense.rows(&x.data[y * w * c..][..w * c], out);
                }
                around.resize(RUN * self.dense.inputs, 0.);
                for (run, out) in out.chunks_mut(RUN * outputs).enumerate() {
                    let around = &mut around[..out.len() / outputs * self.dense.inputs];
                    for (i, around) in around.chunks_exact_mut(self.dense.inputs).enumerate() {
                        let reach = |at: usize, k: usize, size: usize| {
                            (at + k * self.dilation)
                                .checked_sub(self.side / 2 * self.dilation)
                                .filter(|&v| v < size)
                        };
                        for (cell, to) in around.chunks_exact_mut(c).enumerate() {
                            let at = reach(y, cell / self.side, x.height).zip(reach(
                                run * RUN + i,
                                cell % self.side,
                                w,
                            ));
                            match at {
                                Some((y, x_)) => {
                                    to.copy_from_slice(&x.data[(y * w + x_) * c..][..c])
                                }
                                None => to.fill(0.),
                            }
                        }
                    }
                    self.dense.rows(around, out);
                }
            },
        );
        Map::new(rows.len(), w, outputs, data)
    }
}

/// A convolution of each channel by itself.
pub struct Depthwise {
    /// By place in the kernel, then by channel.
    weights: Vec<f32>,
    bias: Vec<f32>,
    side: usize,
    dilation: usize,
}

impl Depthwise {
    /// `weights` are channels × side × side.
    fn new(weights: &[f32], side: usize, dilation: usize, bias: Vec<f32>) -> Self {
        Self {
            weights: by_place(weights, bias.len(), side),
            bias,
            side,
            dilation,
        }
    }

    fn run(&self, x: &Map, rows: Range<usize>) -> Map {
        let (c, w) = (x.channels, x.width);
        let reach = (self.side / 2 * self.dilation) as isize;
        let mut data = vec![0.; rows.len() * w * c];
        data.par_chunks_mut(w * c).enumerate().for_each(|(y, out)| {
            for pixel in out.chunks_exact_mut(c) {
                pixel.copy_from_slice(&self.bias);
            }
            for (cell, weights) in self.weights.chunks_exact(c).enumerate() {
                let step = |i: usize| (i * self.dilation) as isize - reach;
                let (down, along) = (step(cell / self.side), step(cell % self.side));
                let row = (rows.start + y) as isize + down;
                if !(0..x.height as isize).contains(&row) {
                    continue;
                }
                let first = (-along).clamp(0, w as isize) as usize;
                let last = (w as isize - along).clamp(0, w as isize) as usize;
                if first >= last {
                    continue;
                }
                let source = row as usize * w + (first as isize + along) as usize;
                let source = &x.data[source * c..][..(last - first) * c];
                for (out, source) in out[first * c..last * c]
                    .chunks_exact_mut(c)
                    .zip(source.chunks_exact(c))
                {
                    simd::mul_add(out, source, weights);
                }
            }
        });
        Map::new(rows.len(), w, c, data)
    }
}

/// Attention of each pixel of `query` to the pixels of `answer` (see [`Run::attend`]).
fn attend(query: &Map, answer: &Map) -> Map {
    const SEEN: usize = WINDOW * WINDOW;
    let (h, w, c) = (query.height, query.width, query.channels);
    assert!(h.is_multiple_of(WINDOW) && w.is_multiple_of(WINDOW) && c.is_multiple_of(HEAD));
    let mut data = vec![0.; query.data.len()];
    data.par_chunks_exact_mut(WINDOW * w * c)
        .enumerate()
        .for_each(|(band, out)| {
            let mut scores = [0f32; SEEN];
            for left in (0..w).step_by(WINDOW) {
                let at = |i: usize| (band * WINDOW + i / WINDOW) * w + left + i % WINDOW;
                for head in 0..c / HEAD {
                    // Keys and values with the pixels side by side, so that a query meets 256 of them at once.
                    let mut turned = [[[0f32; SEEN]; HEAD]; 2];
                    for i in 0..SEEN {
                        let pixel = &answer.data[at(i) * 2 * c..][..2 * c];
                        for (part, turned) in turned.iter_mut().enumerate() {
                            for (j, turned) in turned.iter_mut().enumerate() {
                                turned[i] = pixel[part * c + head * HEAD + j];
                            }
                        }
                    }
                    let [keys, values] = &turned;
                    for i in 0..SEEN {
                        scores.fill(0.);
                        for (q, keys) in query.data[at(i) * c + head * HEAD..][..HEAD]
                            .iter()
                            .zip(keys)
                        {
                            simd::axpy(&mut scores, q / (HEAD as f32).sqrt(), keys);
                        }
                        simd::softmax(&mut scores);
                        let to = (i / WINDOW * w + left + i % WINDOW) * c + head * HEAD;
                        for (out, values) in out[to..][..HEAD].iter_mut().zip(values) {
                            *out = simd::dot(&scores, values);
                        }
                    }
                }
            }
        });
    query.with(c, data)
}

/// The CPU: layers in 32-bit floats, and the answer so far.
#[derive(Default)]
pub struct Cpu {
    pub shown: Vec<f32>,
}

impl Parts for Cpu {
    type Map = Map;
    type Conv = Conv;
    type Depthwise = Depthwise;
    type Norm = Norm;

    fn conv(
        &self,
        weights: &[f32],
        channels: usize,
        side: usize,
        dilation: usize,
        bias: Vec<f32>,
    ) -> Result<Conv, String> {
        Ok(Conv::new(weights, channels, side, dilation, bias))
    }
    fn depthwise(
        &self,
        weights: &[f32],
        side: usize,
        dilation: usize,
        bias: Vec<f32>,
    ) -> Result<Depthwise, String> {
        Ok(Depthwise::new(weights, side, dilation, bias))
    }
    fn norm(&self, gain: Vec<f32>, bias: Vec<f32>, eps: f32) -> Result<Norm, String> {
        Ok(Norm { gain, bias, eps })
    }
}

impl Run<Cpu> for Cpu {
    fn size(x: &Map) -> (usize, usize) {
        (x.height, x.width)
    }
    fn conv_rows(&mut self, conv: &Conv, x: &Map, rows: Range<usize>) -> Map {
        conv.run(x, rows)
    }
    fn depthwise_rows(&mut self, conv: &Depthwise, x: &Map, rows: Range<usize>) -> Map {
        conv.run(x, rows)
    }
    fn norm(&mut self, norm: &Norm, x: Map) -> Map {
        x.each_row(|row| norm.run(row))
    }
    fn norm_gelu(&mut self, norm: &Norm, x: Map) -> Map {
        x.each_row(|row| {
            norm.run(row);
            simd::gelu(row);
        })
    }
    fn gelu(&mut self, x: Map) -> Map {
        x.each_row(simd::gelu)
    }
    fn resize(&mut self, x: &Map, height: usize, width: usize, rows: Range<usize>) -> Map {
        x.resize(height, width, rows)
    }
    fn rows(&mut self, x: &Map, rows: Range<usize>) -> Map {
        let row = x.width * x.channels;
        Map::new(
            rows.len(),
            x.width,
            x.channels,
            x.data[rows.start * row..rows.end * row].to_vec(),
        )
    }
    fn join(&mut self, parts: &[&Map]) -> Map {
        Map::join(parts)
    }
    fn plus(&mut self, x: Map, y: &Map) -> Map {
        x.zip(y, |x, y| x + y)
    }
    fn times(&mut self, x: Map, y: &Map) -> Map {
        x.zip(y, |x, y| x * y)
    }
    fn through(&mut self, x: Map, gate: &Map) -> Map {
        x.zip(&gate.clone().each_row(simd::sigmoid), |x, g| x * g)
    }
    fn lift(&mut self, x: Map, gate: &Map) -> Map {
        x.zip(&gate.clone().each_row(simd::sigmoid), |x, g| x * (1. + g))
    }
    fn fuse(&mut self, mut mix: Map, gate: &Map, both: &Map) -> Map {
        let c = mix.channels;
        let gate = gate.clone().each_row(simd::sigmoid);
        let gated = gate
            .data
            .par_chunks_exact(c)
            .zip(both.data.par_chunks_exact(2 * c));
        mix.data
            .par_chunks_exact_mut(c)
            .zip(gated)
            .for_each(|(mix, (gate, both))| {
                let (a, b) = both.split_at(c);
                for (((mix, g), a), b) in mix.iter_mut().zip(gate).zip(a).zip(b) {
                    *mix = g * a + (1. - g) * b + *mix * 0.1;
                }
            });
        mix
    }
    fn average(&mut self, x: &Map) -> Map {
        let mut average = vec![0.; x.channels];
        for pixel in x.data.chunks_exact(x.channels) {
            simd::axpy(&mut average, 1. / (x.height * x.width) as f32, pixel);
        }
        Map::new(1, 1, x.channels, average)
    }
    fn attend(&mut self, query: &Map, answer: &Map) -> Map {
        attend(query, answer)
    }
    fn patches(&mut self, x: &Map, side: usize, over: usize) -> Map {
        x.patches(side, over)
    }
    fn show(&mut self, x: Map) {
        self.shown.extend(x.data);
    }
}
