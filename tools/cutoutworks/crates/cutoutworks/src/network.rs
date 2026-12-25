//! BiRefNet_lite on rten, with its deformable convolutions done here.
//!
//! ONNX had no deformable convolution when the network was exported, so each of its 20 is spelled out in the file as
//! some 70 steps that gather, transpose and multiply whole tensors. Those steps are most of the work, and 1.2 GB of
//! the memory. So the graph is run in six pieces: up to the input of a block of four deformable convolutions, the
//! four computed directly ([`Deform::run`]), and on from their results. The file is pinned, so its node names are too.
use rayon::prelude::*;
use rten::{FloatOperators, Model, NodeId, Value, ValueOrView};
use rten_tensor::Tensor;
use rten_tensor::prelude::*;

/// The side of the network's square input and output.
pub const SIDE: usize = 512;

/// The blocks of deformable convolutions, in the order they run: the block's name in the graph and in the weights,
/// and the values made before it that something after it reads (besides the picture).
const BLOCKS: [(&str, &str, &[&str]); 5] = [
    (
        "/squeeze_module/squeeze_module.0",
        "squeeze_module.0",
        &[
            "/decoder/ipt_blk5/conv_out/Conv_output_0",
            LATERAL_4,
            SPLIT_4,
            JOIN_4,
            LATERAL_3,
            SPLIT_3,
            JOIN_3,
            LATERAL_2,
            SPLIT_2,
            JOIN_2,
        ],
    ),
    (
        "/decoder/decoder_block4",
        "decoder.decoder_block4",
        &[
            LATERAL_4, SPLIT_4, JOIN_4, LATERAL_3, SPLIT_3, JOIN_3, LATERAL_2, SPLIT_2, JOIN_2,
        ],
    ),
    (
        "/decoder/decoder_block3",
        "decoder.decoder_block3",
        &[LATERAL_3, SPLIT_3, JOIN_3, LATERAL_2, SPLIT_2, JOIN_2],
    ),
    (
        "/decoder/decoder_block2",
        "decoder.decoder_block2",
        &[LATERAL_2, SPLIT_2, JOIN_2],
    ),
    ("/decoder/decoder_block1", "decoder.decoder_block1", &[]),
];
const LATERAL_4: &str = "/decoder/lateral_block4/conv/Conv_output_0";
const LATERAL_3: &str = "/decoder/lateral_block3/conv/Conv_output_0";
const LATERAL_2: &str = "/decoder/lateral_block2/conv/Conv_output_0";
// Shapes the decoder cuts the picture into patches by, worked out from the backbone's results.
const SPLIT_4: &str = "/decoder/Concat_2_output_0";
const JOIN_4: &str = "/decoder/Concat_3_output_0";
const SPLIT_3: &str = "/decoder/Concat_9_output_0";
const JOIN_3: &str = "/decoder/Concat_10_output_0";
const SPLIT_2: &str = "/decoder/Concat_16_output_0";
const JOIN_2: &str = "/decoder/Concat_17_output_0";

/// The deformable convolutions of a block: kernels of 1, 1, 3 and 7 pixels.
const DEFORMS: [&str; 4] = [
    "aspp1",
    "aspp_deforms.0",
    "aspp_deforms.1",
    "aspp_deforms.2",
];

pub struct Network {
    model: Model,
    picture: NodeId,
    logits: NodeId,
    blocks: Vec<Block>,
}

struct Block {
    input: NodeId,
    /// Values to carry past the block.
    carry: Vec<NodeId>,
    deforms: Vec<Deform>,
}

/// A deformable convolution and the batch normalisation after it (rten fuses the file's two into one step).
struct Deform {
    offsets: NodeId,
    /// How much each sample counts, before the sigmoid.
    modulation: NodeId,
    output: NodeId,
    kernel: Kernel,
}

struct Kernel {
    side: usize,
    /// (side² · channels in) × channels out.
    weights: Tensor<f32>,
    bias: Vec<f32>,
}

impl Network {
    pub fn load(data: Vec<u8>) -> Result<Self, String> {
        let model = Model::load(data).map_err(|e| e.to_string())?;
        let (&[picture], &[logits]) = (model.input_ids(), model.output_ids()) else {
            return Err("the network should have one input and one output".into());
        };
        let blocks = BLOCKS
            .iter()
            .map(|(graph, weights, carry)| {
                let node = |name: &str| find(&model, &format!("{graph}{name}"));
                let mut carried = vec![node("/dec_att/Resize_output_0")?];
                for name in *carry {
                    carried.push(find(&model, name)?);
                }
                let deforms = DEFORMS
                    .iter()
                    .map(|name| {
                        let conv = format!("/dec_att/{name}/atrous_conv");
                        Ok(Deform {
                            offsets: node(&format!("{conv}/offset_conv/Conv_output_0"))?,
                            modulation: node(&format!("{conv}/modulator_conv/Conv_output_0"))?,
                            output: node(&format!(
                                "/dec_att/{name}/bn/BatchNormalization_output_0"
                            ))?,
                            kernel: Kernel::read(&model, &format!("{weights}.dec_att.{name}"))?,
                        })
                    })
                    .collect::<Result<_, String>>()?;
                Ok(Block {
                    input: node("/relu_in/Relu_output_0")?,
                    carry: carried,
                    deforms,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            model,
            picture,
            logits,
            blocks,
        })
    }

    /// The logit of each pixel being the subject, for a normalised picture of 3 × [`SIDE`] × [`SIDE`].
    pub fn run(&self, picture: Vec<f32>) -> Result<Vec<f32>, String> {
        let picture = Tensor::from_data(&[1, 3, SIDE, SIDE], picture);
        let mut known: Vec<(NodeId, Value)> = vec![(self.picture, picture.into())];
        for block in &self.blocks {
            let wanted = std::iter::once(block.input)
                .chain(block.deforms.iter().flat_map(|d| [d.offsets, d.modulation]))
                .chain(block.carry.iter().copied());
            let missing: Vec<NodeId> = wanted
                .filter(|id| known.iter().all(|(k, _)| k != id))
                .collect();
            let made = run(&self.model, &known, &missing)?;
            let made: Vec<(NodeId, Value)> = missing.into_iter().zip(made).collect();
            let get = |id: NodeId| -> Result<Tensor<f32>, String> {
                let (_, value) = made
                    .iter()
                    .find(|(m, _)| *m == id)
                    .expect("asked for just now");
                floats(value.clone())
            };
            let input = Rows::of(&get(block.input)?);
            let mut done = Vec::with_capacity(block.deforms.len());
            for d in &block.deforms {
                let result = d.kernel.run(&input, &get(d.offsets)?, &get(d.modulation)?);
                done.push((d.output, result.into()));
            }
            known = known
                .into_iter()
                .chain(made)
                .filter(|(id, _)| *id == self.picture || block.carry.contains(id))
                .chain(done)
                .collect();
        }
        let logits = run(&self.model, &known, &[self.logits])?.remove(0);
        Ok(floats(logits)?.to_vec())
    }

    /// [`Self::run`] with every step as the file has it: the reference the deformable convolutions are tested against.
    #[cfg(test)]
    pub fn run_whole(&self, picture: Vec<f32>) -> Vec<f32> {
        let picture = Tensor::from_data(&[1, 3, SIDE, SIDE], picture);
        let [logits] = self
            .model
            .run_n(vec![(self.picture, picture.into())], [self.logits], None)
            .unwrap();
        let logits: Tensor<f32> = logits.try_into().unwrap();
        logits.to_vec()
    }
}

fn find(model: &Model, name: &str) -> Result<NodeId, String> {
    model.node_id(name).map_err(|e| e.to_string())
}

/// The values of `wanted`, given those of `known`.
fn run(model: &Model, known: &[(NodeId, Value)], wanted: &[NodeId]) -> Result<Vec<Value>, String> {
    let known: Vec<(NodeId, ValueOrView)> = known
        .iter()
        .map(|(id, v)| (*id, v.as_view().into()))
        .collect();
    model.run(known, wanted, None).map_err(|e| e.to_string())
}

fn floats(value: Value) -> Result<Tensor<f32>, String> {
    value.try_into().map_err(|e| format!("{e:?}"))
}

/// A 1 × channels × height × width tensor with each pixel's channels side by side.
struct Rows {
    channels: usize,
    height: usize,
    width: usize,
    data: Vec<f32>,
}

impl Rows {
    fn of(tensor: &Tensor<f32>) -> Self {
        let &[_, channels, height, width] = tensor.shape() else {
            unreachable!("the network's activations have four axes")
        };
        let (planes, count) = (tensor.to_vec(), height * width);
        let mut data = vec![0.; planes.len()];
        for (c, plane) in planes.chunks_exact(count).enumerate() {
            for (pixel, &v) in data.chunks_exact_mut(channels).zip(plane) {
                pixel[c] = v;
            }
        }
        Self {
            channels,
            height,
            width,
            data,
        }
    }
}

impl Kernel {
    /// Read the convolution `name`.atrous_conv and fold `name`.bn into it.
    fn read(model: &Model, name: &str) -> Result<Self, String> {
        let read = |part: &str| -> Result<Tensor<f32>, String> {
            let id = find(model, &format!("{name}.{part}"))?;
            floats(run(model, &[], &[id])?.remove(0))
        };
        let stored = read("atrous_conv.regular_conv.weight")?;
        let &[outputs, inputs, side, _] = stored.shape() else {
            unreachable!("a convolution's weights have four axes")
        };
        let (gain, shift) = (read("bn.weight")?.to_vec(), read("bn.bias")?.to_vec());
        let mean = read("bn.running_mean")?.to_vec();
        let scale: Vec<f32> = read("bn.running_var")?
            .iter()
            .zip(&gain)
            .map(|(variance, gain)| gain / (variance + 1e-5).sqrt())
            .collect();
        let bias = (0..outputs)
            .map(|o| shift[o] - mean[o] * scale[o])
            .collect();
        let (stored, samples) = (stored.to_vec(), side * side);
        let mut weights = vec![0.; stored.len()];
        for o in 0..outputs {
            for i in 0..inputs {
                for s in 0..samples {
                    weights[(s * inputs + i) * outputs + o] =
                        stored[(o * inputs + i) * samples + s] * scale[o];
                }
            }
        }
        Ok(Self {
            side,
            weights: Tensor::from_data(&[samples * inputs, outputs], weights),
            bias,
        })
    }

    /// Each pixel's result is the kernel over side² samples of `input`, each moved by its own offset (y, x), read
    /// between pixels, and weighted by twice the sigmoid of its modulation. Outside the picture is zero.
    fn run(&self, input: &Rows, offsets: &Tensor<f32>, modulation: &Tensor<f32>) -> Tensor<f32> {
        let Rows {
            channels,
            height,
            width,
            ref data,
        } = *input;
        let (count, samples, outputs) = (height * width, self.side * self.side, self.bias.len());
        let reach = (self.side / 2) as isize;
        let (offsets, modulation) = (offsets.to_vec(), modulation.to_vec());
        // As many pixels at a time as make a 2 MB matrix of samples.
        let batch = ((512 << 10) / (samples * channels)).clamp(64, 1024);
        let mut rows = vec![0f32; count * outputs];
        let fill = |(n, out): (usize, &mut [f32])| {
            let pixels = out.len() / outputs;
            let mut gathered = vec![0f32; pixels * samples * channels];
            for (i, sample) in gathered.chunks_exact_mut(channels).enumerate() {
                let (at, s) = (n * batch + i / samples, i % samples);
                let y = offsets[2 * s * count + at] + (at / width + s / self.side) as f32;
                let x = offsets[(2 * s + 1) * count + at] + (at % width + s % self.side) as f32;
                let weight = 2. / (1. + (-modulation[s * count + at]).exp());
                let (top, left) = (y.floor(), x.floor());
                let (down, right) = (y - top, x - left);
                for (dy, wy) in [(0, 1. - down), (1, down)] {
                    for (dx, wx) in [(0, 1. - right), (1, right)] {
                        // The kernel reaches `reach` zeros past each edge, and a sample beyond reads the last one.
                        let y =
                            (top as isize + dy).clamp(0, height as isize + 2 * reach - 1) - reach;
                        let x =
                            (left as isize + dx).clamp(0, width as isize + 2 * reach - 1) - reach;
                        if !(0..height as isize).contains(&y) || !(0..width as isize).contains(&x) {
                            continue;
                        }
                        let source = &data[(y as usize * width + x as usize) * channels..];
                        let w = wy * wx * weight;
                        for (to, from) in sample.iter_mut().zip(source) {
                            *to += from * w;
                        }
                    }
                }
            }
            let gathered = Tensor::from_data(&[pixels, samples * channels], gathered);
            let product = gathered
                .matmul(self.weights.view())
                .expect("the shapes agree");
            for (row, product) in out
                .chunks_exact_mut(outputs)
                .zip(product.to_vec().chunks_exact(outputs))
            {
                for ((to, from), bias) in row.iter_mut().zip(product).zip(&self.bias) {
                    *to = from + bias;
                }
            }
        };
        rten::thread_pool().run(|| {
            rows.par_chunks_mut(batch * outputs)
                .enumerate()
                .for_each(fill)
        });
        let mut planes = vec![0f32; rows.len()];
        for (o, plane) in planes.chunks_exact_mut(count).enumerate() {
            for (to, row) in plane.iter_mut().zip(rows.chunks_exact(outputs)) {
                *to = row[o];
            }
        }
        Tensor::from_data(&[1, outputs, height, width], planes)
    }
}
