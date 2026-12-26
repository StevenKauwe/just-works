//! The network on a GPU, through wgpu: Metal, Vulkan, DirectX 12 and the browser's WebGPU.
//!
//! The backbone runs on SpeechWorks' kernels for transformers, the decoder on those in `picture.wgsl` and the same
//! matrix product. An FP4 weight is a whole number times its row's scale, so the backbone's weights are uploaded as
//! 8-bit integers without losing anything; what is multiplied by them stays in floats here.
use crate::backbone::{self, EXTRA, HEAD, HEADS, PATCH, READ, WIDTH};
use crate::decoder::Decoder;
use crate::fp4::{self, BLOCK, CELL};
use crate::kernel::NR;
use crate::layers::{self, Parts, Run};
use crate::picture::by_place;
use crate::product::Fp4;
use crate::tensors::Tensors;
use half::f16;
use jw_device::wgpu::Adapter;
use speechworks_gpu::{
    Buffer, Channels, Epilogue, F32Weight, Gpu, Groups, Linear, Pass, Pipeline, Weight, WeightType,
};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Mutex;

/// The matrix product takes rows whose length is a multiple of this.
const STEP: usize = 32;
/// Numbers [`Kernels::around`] writes at a time: more, and the convolution is done some rows at a time.
const MOST: usize = 16 << 20;
/// Bytes of 32 weights as the GPU crate takes them: a 16-bit scale, then 8 bits each.
const BYTES: usize = 34;

fn failed(e: impl std::fmt::Display) -> String {
    e.to_string()
}

struct Kernels {
    copy: Pipeline,
    put: Pipeline,
    patches: Pipeline,
    around: Pipeline,
    depthwise: Pipeline,
    resize: Pipeline,
    norm: Pipeline,
    bend: Pipeline,
    pair: Pipeline,
    fuse: Pipeline,
    average: Pipeline,
    attend: Pipeline,
    turn: Pipeline,
}

impl Kernels {
    fn new(gpu: &Gpu) -> Self {
        let names = [
            "copy",
            "put",
            "patches",
            "around",
            "depthwise",
            "resize",
            "norm",
            "bend",
            "pair",
            "fuse",
            "average",
            "attend",
            "turn",
        ];
        let [
            copy,
            put,
            patches,
            around,
            depthwise,
            resize,
            norm,
            bend,
            pair,
            fuse,
            average,
            attend,
            turn,
        ] = gpu.kernels(include_str!("picture.wgsl"), names);
        Self {
            copy,
            put,
            patches,
            around,
            depthwise,
            resize,
            norm,
            bend,
            pair,
            fuse,
            average,
            attend,
            turn,
        }
    }
}

/// The network's weights on a GPU, and the buffers it runs in.
pub struct Network {
    device: Device,
    embed: Conv,
    extra: Buffer,
    blocks: Vec<Block>,
    decoder: Decoder<Device>,
    /// What a run leaves for the next one of the same size.
    ready: Mutex<Option<Ready>>,
}

struct Block {
    norm1: Channels,
    qkv: Linear,
    proj: (Linear, f32),
    norm2: Channels,
    fc1: Linear,
    fc2: (Linear, f32),
}

struct Ready {
    size: (usize, usize),
    turns: Buffer,
    groups: Groups,
    buffers: Vec<Buffer>,
}

/// An FP4 layer as the GPU crate takes 8-bit weights, each row's scale times `by`.
struct Whole<'a> {
    layer: &'a Fp4,
    dims: [usize; 2],
    by: Vec<f32>,
}

impl Weight for Whole<'_> {
    fn dims(&self) -> &[usize] {
        &self.dims
    }
    fn ty(&self) -> WeightType {
        WeightType::Q8_0
    }
    fn read(&self, _: usize, f: &mut dyn FnMut(usize, &[u8])) -> speechworks_gpu::Result<()> {
        let k = self.layer.inputs;
        let row = k / STEP * BYTES;
        let mut numbers = vec![0i8; NR * k];
        let mut bytes = vec![0u8; NR * row];
        for (p, cells) in self.layer.codes.chunks_exact(k / BLOCK * CELL).enumerate() {
            fp4::decode(cells, &mut numbers);
            for (r, bytes) in bytes.chunks_exact_mut(row).enumerate() {
                let at = p * NR + r;
                let scale = f16::from_f32(self.layer.scales[at] * self.by[at]).to_le_bytes();
                for (b, block) in bytes.as_chunks_mut::<BYTES>().0.iter_mut().enumerate() {
                    block[..2].copy_from_slice(&scale);
                    for (i, to) in block[2..].iter_mut().enumerate() {
                        let c = b * STEP + i;
                        *to = numbers[c / 4 * 4 * NR + r * 4 + c % 4].cast_unsigned();
                    }
                }
            }
            f(p * bytes.len(), &bytes);
        }
        Ok(())
    }
    fn to_f32(&self) -> speechworks_gpu::Result<Vec<f32>> {
        unreachable!("the backbone's rows are multiples of {STEP}")
    }
}

/// `layer` on the GPU, its results times `gain`: what is left to multiply them by keeps the scales inside 16 bits.
fn linear(gpu: &Gpu, layer: &Fp4, gain: &[f32]) -> Result<(Linear, f32), String> {
    let most = layer
        .scales
        .iter()
        .zip(gain)
        .fold(f32::MIN_POSITIVE, |m, (s, g)| m.max((s * g).abs()));
    let by: Vec<f32> = gain.iter().map(|g| g / most).collect();
    let bias: Vec<f32> = layer.bias.iter().zip(&by).map(|(b, g)| b * g).collect();
    let whole = Whole {
        layer,
        dims: [layer.inputs, layer.outputs],
        by,
    };
    Ok((gpu.linear(&[&whole], &bias).map_err(failed)?, most))
}

fn plain(gpu: &Gpu, layer: &Fp4) -> Result<Linear, String> {
    let whole = Whole {
        layer,
        dims: [layer.inputs, layer.outputs],
        by: vec![1.; layer.outputs],
    };
    gpu.linear(&[&whole], &layer.bias).map_err(failed)
}

impl Network {
    /// Load the network from the file a [`crate::Packer`] made.
    pub async fn load(adapter: Adapter, file: &[u8]) -> Result<Self, String> {
        let tensors = Tensors::read(file)?;
        let gpu = Gpu::new(adapter).await.map_err(failed)?;
        let backbone = backbone::Backbone::load(&tensors)?;
        let channels = |n: &crate::picture::Norm| gpu.channels(&n.gain, &n.bias).map_err(failed);
        let blocks = backbone.blocks.iter().map(|b| {
            Ok(Block {
                norm1: channels(&b.norm1)?,
                qkv: plain(&gpu, &b.qkv)?,
                proj: linear(&gpu, &b.proj, &b.gamma1)?,
                norm2: channels(&b.norm2)?,
                fc1: plain(&gpu, &b.fc1)?,
                fc2: linear(&gpu, &b.fc2, &b.gamma2)?,
            })
        });
        let blocks = blocks.collect::<Result<_, String>>()?;
        let (weights, bias) = backbone::embed(&tensors)?;
        let extra = gpu.upload(&backbone.extra).map_err(failed)?;
        let device = Device {
            kernels: Kernels::new(&gpu),
            gpu,
        };
        let embed = device.conv(&weights, 3 * PATCH * PATCH, 1, 1, bias)?;
        let decoder = Decoder::load(&tensors, &device)?;
        Ok(Self {
            device,
            embed,
            extra,
            blocks,
            decoder,
            ready: Mutex::new(None),
        })
    }

    /// As [`crate::Network::run`].
    pub async fn run(
        &self,
        picture: &[f32],
        height: usize,
        width: usize,
    ) -> Result<Vec<f32>, String> {
        crate::check_size(picture, height, width);
        let size = (height, width);
        let ready = self
            .ready
            .lock()
            .map_err(failed)?
            .take()
            .filter(|r| r.size == size);
        let gpu = &self.device.gpu;
        let mut ready = match ready {
            Some(ready) => ready,
            None => {
                let turns = backbone::turns(height / PATCH, width / PATCH);
                let turns = gpu.upload(&turns).map_err(failed)?;
                let pixels = height * width;
                let buffers = vec![
                    gpu.buffer(pixels),
                    gpu.readback(pixels),
                    gpu.buffer(3 * pixels),
                ];
                Ready {
                    size,
                    turns,
                    groups: Groups::new(),
                    buffers,
                }
            }
        };
        let [out, read, input] = std::array::from_fn(|i| ready.buffers[i].clone());
        gpu.write(&input, picture);
        let free: Free = Rc::new(RefCell::new(ready.buffers.split_off(3)));
        let shown = gpu.run(&mut ready.groups, &out, &read, height * width, |pass| {
            let mut on = Recorder {
                device: &self.device,
                pass,
                free: free.clone(),
                out: &out,
                shown: 0,
            };
            let x = Map {
                held: Rc::new(Held {
                    buffer: input.clone(),
                    free: None,
                }),
                height,
                width,
                channels: 3,
            };
            let seen = on.backbone(self, &x, &ready.turns);
            self.decoder.run(&mut on, &x, seen);
        });
        let shown = shown.await.map_err(failed)?;
        ready.buffers.append(&mut free.borrow_mut());
        *self.ready.lock().map_err(failed)? = Some(ready);
        Ok(shown)
    }
}

/// Buffers no map uses.
type Free = Rc<RefCell<Vec<Buffer>>>;

/// A map's buffer, free for others once the map is dropped: the GPU works in the order the work was recorded.
struct Held {
    buffer: Buffer,
    /// `None` for the picture, which is written once a run.
    free: Option<Free>,
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(free) = &self.free {
            free.borrow_mut().push(self.buffer.clone());
        }
    }
}

/// A picture of `channels` numbers a pixel on the GPU. Its buffer may be longer.
#[derive(Clone)]
pub struct Map {
    held: Rc<Held>,
    height: usize,
    width: usize,
    channels: usize,
}

impl Map {
    fn buffer(&self) -> &Buffer {
        &self.held.buffer
    }
    fn pixels(&self) -> usize {
        self.height * self.width
    }
    fn len(&self) -> usize {
        self.pixels() * self.channels
    }
}

/// A GPU and the decoder's kernels on it.
pub struct Device {
    gpu: Gpu,
    kernels: Kernels,
}

impl Device {
    fn two(&self, weights: &[f32], bias: &[f32]) -> Result<[Buffer; 2], String> {
        Ok([
            self.gpu.upload(weights).map_err(failed)?,
            self.gpu.upload(bias).map_err(failed)?,
        ])
    }
}

pub struct Conv {
    linear: Linear,
    channels: usize,
    outputs: usize,
    side: usize,
    dilation: usize,
}

pub struct Depthwise {
    /// The weights by place in the kernel, then by channel, and what is added.
    weights: [Buffer; 2],
    side: usize,
    dilation: usize,
}

pub struct Norm {
    /// The gain and what is added.
    weights: [Buffer; 2],
    eps: f32,
}

impl Parts for Device {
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
        let (turned, outputs) = (by_place(weights, channels, side), bias.len());
        let weight = F32Weight {
            dims: vec![channels * side * side, outputs],
            data: &turned,
        };
        let linear = self.gpu.linear_compact(&[&weight], &bias).map_err(failed)?;
        Ok(Conv {
            linear,
            channels,
            outputs,
            side,
            dilation,
        })
    }
    fn depthwise(
        &self,
        weights: &[f32],
        side: usize,
        dilation: usize,
        bias: Vec<f32>,
    ) -> Result<Depthwise, String> {
        Ok(Depthwise {
            weights: self.two(&by_place(weights, bias.len(), side), &bias)?,
            side,
            dilation,
        })
    }
    fn norm(&self, gain: Vec<f32>, bias: Vec<f32>, eps: f32) -> Result<Norm, String> {
        Ok(Norm {
            weights: self.two(&gain, &bias)?,
            eps,
        })
    }
}

/// Records a run's work.
struct Recorder<'a, 'b> {
    device: &'a Device,
    pass: &'a mut Pass<'b>,
    free: Free,
    out: &'a Buffer,
    /// Numbers of the answer so far.
    shown: usize,
}

/// Groups of `size` invocations for `count`, in rows as `picture.wgsl` counts them.
fn spread(count: usize, size: usize) -> [usize; 3] {
    const ACROSS: usize = 32768;
    let groups = count.div_ceil(size);
    if groups <= ACROSS {
        [groups, 1, 1]
    } else {
        [ACROSS, groups.div_ceil(ACROSS), 1]
    }
}

impl Recorder<'_, '_> {
    /// A map with whatever is in its buffer.
    fn map(&mut self, height: usize, width: usize, channels: usize) -> Map {
        let numbers = height * width * channels;
        let bytes = 4 * numbers as u64;
        let mut free = self.free.borrow_mut();
        let fits = free
            .iter()
            .enumerate()
            .filter(|(_, b)| b.size() >= bytes && b.size() <= 2 * bytes);
        let best = fits.min_by_key(|(_, b)| b.size()).map(|(i, _)| i);
        let buffer = match best {
            Some(i) => free.swap_remove(i),
            None => self.device.gpu.buffer(numbers),
        };
        let held = Rc::new(Held {
            buffer,
            free: Some(self.free.clone()),
        });
        Map {
            held,
            height,
            width,
            channels,
        }
    }

    fn like(&mut self, x: &Map) -> Map {
        self.map(x.height, x.width, x.channels)
    }

    fn run(
        &mut self,
        kernel: impl Fn(&Kernels) -> &Pipeline,
        buffers: &[&Buffer],
        params: &[usize],
        size: [usize; 3],
    ) {
        let mut words = [0u32; 8];
        for (to, from) in words.iter_mut().zip(params) {
            *to = *from as u32;
        }
        self.pass
            .run(kernel(&self.device.kernels), buffers, &words, size);
    }

    fn copy(&mut self, from: &Buffer, start: usize, to: &Buffer, at: usize, count: usize) {
        self.run(
            |k| &k.copy,
            &[from, to],
            &[count, start, at],
            spread(count, 256),
        );
    }

    fn pair(&mut self, x: &Map, y: &Map, how: usize) -> Map {
        let out = self.like(x);
        self.run(
            |k| &k.pair,
            &[x.buffer(), y.buffer(), out.buffer()],
            &[x.len(), how],
            spread(x.len(), 256),
        );
        out
    }

    fn normal(&mut self, norm: &Norm, x: &Map, gelu: bool) -> Map {
        let out = self.like(x);
        let [gain, bias] = &norm.weights;
        let params = [
            x.pixels(),
            x.channels,
            norm.eps.to_bits() as usize,
            usize::from(gelu),
        ];
        self.run(
            |k| &k.norm,
            &[x.buffer(), gain, bias, out.buffer()],
            &params,
            spread(x.pixels(), 64),
        );
        out
    }

    /// The backbone's four pictures of `x`, as [`backbone::Backbone::run`].
    fn backbone(&mut self, net: &Network, x: &Map, turns: &Buffer) -> Vec<Map> {
        let squares = self.patches(x, PATCH, 0);
        let (h, w) = (squares.height, squares.width);
        let squares = self.conv(&net.embed, &squares);
        let count = h * w + EXTRA;
        // Attention may read rows up to a multiple of 64.
        let room = count.next_multiple_of(64);
        let [tokens, normal, seen] = [(); 3].map(|()| self.map(room, 1, WIDTH));
        let qkv = self.map(room, 1, 3 * WIDTH);
        let wide = self.map(room, 1, 4 * WIDTH);
        let unused = self.map(1, 1, 1);
        self.copy(&net.extra, 0, tokens.buffer(), 0, EXTRA * WIDTH);
        self.copy(
            squares.buffer(),
            0,
            tokens.buffer(),
            EXTRA * WIDTH,
            h * w * WIDTH,
        );
        drop(squares);
        let mut read = Vec::new();
        let blocks: Vec<_> = net.blocks.iter().enumerate().collect();
        let (device, free, out) = (self.device, self.free.clone(), self.out);
        self.pass.layers(&blocks, |pass, (i, block)| {
            let (t, n) = (tokens.buffer(), normal.buffer());
            pass.layer_norm(t, &block.norm1, n, count, WIDTH, None);
            pass.gemm(n, &block.qkv, qkv.buffer(), count, Epilogue::Bias);
            let mut on = Recorder {
                device,
                pass,
                free: free.clone(),
                out,
                shown: 0,
            };
            let params = [h * w, EXTRA, 3 * WIDTH, 2 * WIDTH, HEAD / 2];
            on.run(
                |k| &k.turn,
                &[turns, qkv.buffer()],
                &params,
                spread(h * w * WIDTH, 256),
            );
            on.pass.attention(
                qkv.buffer(),
                None,
                None,
                unused.buffer(),
                seen.buffer(),
                count,
                HEADS,
                HEAD,
            );
            on.pass.gemm(
                seen.buffer(),
                &block.proj.0,
                t,
                count,
                Epilogue::Residual(block.proj.1),
            );
            on.pass.layer_norm(t, &block.norm2, n, count, WIDTH, None);
            on.pass
                .gemm(n, &block.fc1, wide.buffer(), count, Epilogue::Gelu);
            on.pass.gemm(
                wide.buffer(),
                &block.fc2.0,
                t,
                count,
                Epilogue::Residual(block.fc2.1),
            );
            if READ.contains(i) {
                let picture = on.map(h, w, WIDTH);
                on.copy(t, EXTRA * WIDTH, picture.buffer(), 0, h * w * WIDTH);
                read.push(picture);
            }
            tokens.buffer()
        });
        read
    }
}

impl Run<Device> for Recorder<'_, '_> {
    fn size(x: &Map) -> (usize, usize) {
        (x.height, x.width)
    }

    fn conv_rows(&mut self, conv: &Conv, x: &Map, rows: Range<usize>) -> Map {
        assert_eq!(x.channels, conv.channels);
        let (w, side) = (x.width, conv.side);
        let out = self.map(rows.len(), w, conv.outputs);
        let inputs = conv.channels * side * side;
        if side == 1 && inputs.is_multiple_of(STEP) && rows.len() == x.height {
            self.pass.gemm(
                x.buffer(),
                &conv.linear,
                out.buffer(),
                out.pixels(),
                Epilogue::Bias,
            );
            return out;
        }
        let stride = inputs.next_multiple_of(STEP);
        let most = (MOST / (w * stride)).max(1);
        for from in rows.clone().step_by(most) {
            let some = most.min(rows.end - from);
            let around = self.map(some, w, stride);
            let count = around.len();
            let params = [
                x.height,
                w,
                x.channels,
                side,
                conv.dilation,
                stride,
                from,
                count,
            ];
            self.run(
                |k| &k.around,
                &[x.buffer(), around.buffer()],
                &params,
                spread(count, 256),
            );
            if some == rows.len() {
                self.pass.gemm(
                    around.buffer(),
                    &conv.linear,
                    out.buffer(),
                    some * w,
                    Epilogue::Bias,
                );
            } else {
                let part = self.map(some, w, conv.outputs);
                self.pass.gemm(
                    around.buffer(),
                    &conv.linear,
                    part.buffer(),
                    some * w,
                    Epilogue::Bias,
                );
                self.copy(
                    part.buffer(),
                    0,
                    out.buffer(),
                    (from - rows.start) * w * conv.outputs,
                    part.len(),
                );
            }
        }
        out
    }

    fn depthwise_rows(&mut self, conv: &Depthwise, x: &Map, rows: Range<usize>) -> Map {
        let out = self.map(rows.len(), x.width, x.channels);
        let [weights, bias] = &conv.weights;
        let params = [
            x.height,
            x.width,
            x.channels,
            conv.side,
            conv.dilation,
            0,
            rows.start,
            out.len(),
        ];
        let buffers = [x.buffer(), weights, bias, out.buffer()];
        self.run(|k| &k.depthwise, &buffers, &params, spread(out.len(), 256));
        out
    }

    fn norm(&mut self, norm: &Norm, x: Map) -> Map {
        self.normal(norm, &x, false)
    }
    fn norm_gelu(&mut self, norm: &Norm, x: Map) -> Map {
        self.normal(norm, &x, true)
    }
    fn gelu(&mut self, x: Map) -> Map {
        let out = self.like(&x);
        self.run(
            |k| &k.bend,
            &[x.buffer(), out.buffer()],
            &[x.len()],
            spread(x.len(), 256),
        );
        out
    }

    fn resize(&mut self, x: &Map, height: usize, width: usize, rows: Range<usize>) -> Map {
        if (height, width, rows.len()) == (x.height, x.width, height) {
            return x.clone();
        }
        let out = self.map(rows.len(), width, x.channels);
        let params = [
            x.height,
            x.width,
            x.channels,
            height,
            width,
            0,
            rows.start,
            out.len(),
        ];
        self.run(
            |k| &k.resize,
            &[x.buffer(), out.buffer()],
            &params,
            spread(out.len(), 256),
        );
        out
    }

    fn rows(&mut self, x: &Map, rows: Range<usize>) -> Map {
        let out = self.map(rows.len(), x.width, x.channels);
        self.copy(
            x.buffer(),
            rows.start * x.width * x.channels,
            out.buffer(),
            0,
            out.len(),
        );
        out
    }

    fn join(&mut self, parts: &[&Map]) -> Map {
        let channels = parts.iter().map(|p| p.channels).sum();
        let out = self.map(parts[0].height, parts[0].width, channels);
        let mut at = 0;
        for part in parts {
            let params = [part.len(), part.channels, channels, at];
            self.run(
                |k| &k.put,
                &[part.buffer(), out.buffer()],
                &params,
                spread(part.len(), 256),
            );
            at += part.channels;
        }
        out
    }

    fn plus(&mut self, x: Map, y: &Map) -> Map {
        self.pair(&x, y, 0)
    }
    fn times(&mut self, x: Map, y: &Map) -> Map {
        self.pair(&x, y, 1)
    }
    fn through(&mut self, x: Map, gate: &Map) -> Map {
        self.pair(&x, gate, 2)
    }
    fn lift(&mut self, x: Map, gate: &Map) -> Map {
        self.pair(&x, gate, 3)
    }
    fn fuse(&mut self, mix: Map, gate: &Map, both: &Map) -> Map {
        let out = self.like(&mix);
        let buffers = [mix.buffer(), gate.buffer(), both.buffer(), out.buffer()];
        self.run(
            |k| &k.fuse,
            &buffers,
            &[mix.len(), mix.channels],
            spread(mix.len(), 256),
        );
        out
    }

    fn average(&mut self, x: &Map) -> Map {
        let out = self.map(1, 1, x.channels);
        self.run(
            |k| &k.average,
            &[x.buffer(), out.buffer()],
            &[x.pixels(), x.channels],
            spread(x.channels, 64),
        );
        out
    }

    fn attend(&mut self, query: &Map, answer: &Map) -> Map {
        let out = self.like(query);
        let count = query.len() / layers::HEAD;
        let buffers = [query.buffer(), answer.buffer(), out.buffer()];
        self.run(
            |k| &k.attend,
            &buffers,
            &[count, query.width, query.channels],
            spread(count, 64),
        );
        out
    }

    fn patches(&mut self, x: &Map, side: usize, over: usize) -> Map {
        let whole = side + 2 * over;
        let channels = x.channels * whole * whole;
        let out = self.map(x.height / side, x.width / side, channels);
        let params = [x.height, x.width, side, over, out.len()];
        self.run(
            |k| &k.patches,
            &[x.buffer(), out.buffer()],
            &params,
            spread(out.len(), 256),
        );
        out
    }

    fn show(&mut self, x: Map) {
        let out = self.out;
        self.copy(x.buffer(), 0, out, self.shown, x.len());
        self.shown += x.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::{self, Cpu};
    use jw_device::wgpu;

    /// Numbers from -2 to 2 that look random, the same every time, and fit the 16 bits the matrix product keeps of a
    /// weight.
    fn numbers(count: usize, seed: u32) -> Vec<f32> {
        let mut state = seed;
        let next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as f32 / 64. - 2.
        };
        std::iter::repeat_with(next).take(count).collect()
    }

    /// A small picture through layers of every kind, on whatever runs them.
    fn try_all<P: Parts, R: Run<P>>(parts: &P, on: &mut R, x: &P::Map) {
        let c = 32;
        let weights = |count: usize, seed: u32| -> Vec<f32> {
            numbers(count, seed).iter().map(|v| v / 8.).collect()
        };
        let conv = |from: usize, to: usize, side: usize, dilation: usize| {
            parts
                .conv(
                    &weights(from * to * side * side, 7),
                    from,
                    side,
                    dilation,
                    numbers(to, 3),
                )
                .unwrap()
        };
        let norm = parts.norm(numbers(c, 4), numbers(c, 5), 1e-5).unwrap();
        // Squares that reach over their neighbours and the edges, and rows that are no multiple of 32.
        let y = on.patches(x, 1, 1);
        let y = on.conv(&conv(27, c, 3, 2), &y);
        on.show(y.clone());
        let y = on.norm_gelu(&norm, y);
        on.show(y.clone());
        let plain = on.norm(&norm, y.clone());
        let wide = on.conv(&conv(c, 2 * c, 1, 1), &plain);
        on.show(wide.clone());
        let seen = on.attend(&plain, &wide);
        on.show(seen.clone());
        let far = parts
            .depthwise(&weights(c * 49, 8), 7, 3, numbers(c, 9))
            .unwrap();
        let far = on.depthwise_rows(&far, &y, 3..20);
        on.show(far.clone());
        let near = on.conv_rows(&conv(c, c, 3, 1), &y, 3..20);
        on.show(near.clone());
        let some = on.rows(&seen, 3..20);
        let both = on.join(&[&far, &some]);
        let fused = on.fuse(near, &some, &both);
        let sum = on.plus(fused.clone(), &some);
        let product = on.times(sum, &far);
        let through = on.through(product, &some);
        let lifted = on.lift(through, &fused);
        let bent = on.gelu(lifted);
        on.show(bent.clone());
        let average = on.average(&bent);
        on.show(average.clone());
        let flat = on.resize(&average, 5, 7, 0..5);
        on.show(flat);
        let more = on.resize(&bent, 40, 50, 6..31);
        on.show(more);
    }

    /// Any adapter will do, a software one too: this is about the numbers.
    #[test]
    fn layers_are_the_processors() {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        let (h, w) = (32, 48);
        let input = numbers(h * w * 3, 1);
        let mut cpu = Cpu::default();
        try_all(
            &Cpu::default(),
            &mut cpu,
            &picture::Map::new(h, w, 3, input.clone()),
        );

        let gpu = pollster::block_on(Gpu::new(adapter)).unwrap();
        let device = Device {
            kernels: Kernels::new(&gpu),
            gpu,
        };
        let count = cpu.shown.len();
        let (out, read) = (device.gpu.buffer(count), device.gpu.readback(count));
        let input = device.gpu.upload(&input).unwrap();
        let mut groups = Groups::new();
        let shown = device.gpu.run(&mut groups, &out, &read, count, |pass| {
            let mut on = Recorder {
                device: &device,
                pass,
                free: Free::default(),
                out: &out,
                shown: 0,
            };
            let x = Map {
                held: Rc::new(Held {
                    buffer: input,
                    free: None,
                }),
                height: h,
                width: w,
                channels: 3,
            };
            try_all(&device, &mut on, &x);
        });
        let shown = pollster::block_on(shown).unwrap();
        // The matrix product takes its input as 16-bit floats: 3 parts in 10,000 of the largest number was the most.
        const RUN: usize = 8192;
        for (i, (got, want)) in shown.chunks(RUN).zip(cpu.shown.chunks(RUN)).enumerate() {
            let off = got
                .iter()
                .zip(want)
                .fold(0f32, |m, (a, b)| m.max((a - b).abs()));
            let most = want.iter().fold(0f32, |m, v| m.max(v.abs()));
            assert!(
                off <= 1e-3 * most,
                "off by {off} of {most} from number {} of {count}",
                i * RUN
            );
        }
    }
}
