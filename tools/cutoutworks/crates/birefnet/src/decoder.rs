//! BiRefNet-V2's decoder: from the backbone's four pictures back up to the full one, looking at the original pixels
//! again at each of its five sizes. Written once, over the [`layers`](crate::layers) of whatever runs it.
use crate::backbone::WIDTH;
use crate::layers::{Parts, Run};
use crate::tensors::Tensors;
use std::ops::Range;

/// Channels inside each decoder block.
const INNER: usize = 64;
/// Channels of the original pixels' branch.
const AGAIN: usize = 96;
/// Channels of the backbone's pictures once each has its size, smallest picture first.
const NECKS: [usize; 4] = [1536, 768, 384, 192];
/// Channels of each block's result.
const RESULTS: [usize; 4] = [768, 384, 192, 96];
/// Pixels of the original to a side of one of each block's pixels, and how far a square of them reaches over.
const SQUARES: [(usize, usize); 4] = [(32, 6), (16, 3), (8, 1), (4, 0)];
/// Rows of the full-size picture worked out at a time: it has 96 numbers a pixel several times over.
const STRIP: usize = 32;

/// Where in the file a part's weights are, and what makes layers of them.
struct At<'a, P>(&'a Tensors<'a>, &'a P, String);

impl<'a, P: Parts> At<'a, P> {
    fn to(&self, name: &str) -> At<'a, P> {
        let dot = if self.2.is_empty() { "" } else { "." };
        At(self.0, self.1, format!("{}{dot}{name}", self.2))
    }
    fn get(&self, name: &str, shape: &[usize]) -> Result<Vec<f32>, String> {
        self.0.floats(&self.to(name).2, shape)
    }
    fn bias(&self, channels: usize) -> Result<Vec<f32>, String> {
        match self.0.has(&self.to("bias").2) {
            true => self.get("bias", &[channels]),
            false => Ok(vec![0.; channels]),
        }
    }
    fn conv(&self, from: usize, to: usize, side: usize) -> Result<P::Conv, String> {
        self.dilated(from, to, side, 1)
    }
    fn dilated(
        &self,
        from: usize,
        to: usize,
        side: usize,
        dilation: usize,
    ) -> Result<P::Conv, String> {
        self.1.conv(
            &self.get("weight", &[to, from, side, side])?,
            from,
            side,
            dilation,
            self.bias(to)?,
        )
    }
    fn depthwise(
        &self,
        channels: usize,
        side: usize,
        dilation: usize,
    ) -> Result<P::Depthwise, String> {
        self.1.depthwise(
            &self.get("weight", &[channels, 1, side, side])?,
            side,
            dilation,
            self.bias(channels)?,
        )
    }
    /// A dense layer, which is a convolution of one pixel.
    fn dense(&self, from: usize, to: usize) -> Result<P::Conv, String> {
        self.1.conv(
            &self.get("weight", &[to, from])?,
            from,
            1,
            1,
            self.bias(to)?,
        )
    }
    fn norm(&self, channels: usize, eps: f32) -> Result<P::Norm, String> {
        self.1.norm(
            self.get("weight", &[channels])?,
            self.get("bias", &[channels])?,
            eps,
        )
    }
    /// A normalisation the file has between two turns of the axes.
    fn norm_1(&self, channels: usize) -> Result<P::Norm, String> {
        self.to("1").norm(channels, 1e-6)
    }
}

pub struct Decoder<P: Parts> {
    squeeze: Squeeze<P>,
    necks: Vec<P::Conv>,
    again: Vec<Again<P>>,
    gates: Vec<WindowGate<P>>,
    blocks: Vec<Block<P>>,
    edges: Vec<Edge<P>>,
    last: Last<P>,
}

impl<P: Parts> Decoder<P> {
    pub fn load(tensors: &Tensors, parts: &P) -> Result<Self, String> {
        let root = At(tensors, parts, String::new());
        let own = root.to("decoder");
        let each = |i: usize| -> Result<_, String> {
            let (side, over) = SQUARES[i];
            let around = side + 2 * over;
            let again = own.to(&format!("inward_refs.{i}"));
            Ok((
                own.to(&format!("pyramid_necks.{i}.conv"))
                    .conv(WIDTH, NECKS[i], 1)?,
                Again::load(&again.to("ipt_blk"), 3 * around * around)?,
                WindowGate::load(&again.to("gate"), NECKS[i])?,
                Block::load(
                    &own.to(&format!("decoder_blocks.{i}")),
                    NECKS[i] + AGAIN,
                    RESULTS[i],
                )?,
            ))
        };
        let (mut necks, mut again, mut gates, mut blocks) = (vec![], vec![], vec![], vec![]);
        for i in 0..4 {
            let (neck, a, gate, block) = each(i)?;
            necks.push(neck);
            again.push(a);
            gates.push(gate);
            blocks.push(block);
        }
        let edge = |i: usize| Edge::load(&own.to(&format!("or_module.stages.{i}")), RESULTS[i]);
        Ok(Self {
            squeeze: Squeeze::load(&root.to("squeeze_module.0"))?,
            necks,
            again,
            gates,
            blocks,
            edges: (0..3).map(edge).collect::<Result<_, _>>()?,
            last: Last::load(&own)?,
        })
    }

    /// The logit of each pixel of `x` being the subject, from the backbone's pictures of it.
    pub fn run<R: Run<P>>(&self, on: &mut R, x: &P::Map, mut seen: Vec<P::Map>) {
        let (height, width) = R::size(x);
        let mut before: Option<P::Map> = None;
        for (i, (side, over)) in SQUARES.into_iter().enumerate() {
            let (h, w) = (height / side, width / side);
            let from = seen.pop().expect("one for each block");
            let from = if i == 0 {
                self.squeeze.run(on, from)
            } else {
                from
            };
            let from = on.resize(&from, h, w, 0..h);
            let mut now = on.conv(&self.necks[i], &from);
            if let Some(before) = before {
                let before = on.resize(&before, h, w, 0..h);
                now = on.plus(now, &before);
            }
            let again = on.patches(x, side, over);
            let again = self.again[i].run(on, again);
            let again = self.gates[i].run(on, &now, again);
            let both = on.join(&[&now, &again]);
            let result = self.blocks[i].run(on, &both);
            before = Some(match self.edges.get(i) {
                Some(edge) => edge.run(on, result),
                None => result,
            });
        }
        self.last.run(on, x, &before.expect("four blocks ran"));
    }
}

/// A convolution, its normalisation and GELU.
fn step<P: Parts, R: Run<P>>(on: &mut R, (conv, norm): (&P::Conv, &P::Norm), x: &P::Map) -> P::Map {
    let y = on.conv(conv, x);
    on.norm_gelu(norm, y)
}

/// The last of the backbone's pictures, looked at with wider and wider kernels.
struct Squeeze<P: Parts> {
    conv_in: P::Conv,
    norm_in: P::Norm,
    wider: Vec<(P::Conv, P::Norm)>,
    whole: (P::Conv, P::Norm),
    join: (P::Conv, P::Norm),
    conv_out: P::Conv,
    norm_out: P::Norm,
}

impl<P: Parts> Squeeze<P> {
    fn load(at: &At<P>) -> Result<Self, String> {
        const EACH: usize = 256;
        let aspp = at.to("aspp");
        let wider = [(1, 1, 1), (2, 3, 6), (3, 3, 12), (4, 3, 18)].map(|(i, side, dilation)| {
            let at = aspp.to(&format!("aspp{i}"));
            let conv = at.to("atrous_conv").dilated(INNER, EACH, side, dilation)?;
            Ok::<_, String>((conv, at.to("norm").norm_1(EACH)?))
        });
        let whole = aspp.to("global_avg_pool");
        Ok(Self {
            conv_in: at.to("conv_in").conv(WIDTH, INNER, 3)?,
            norm_in: at.to("norm_in").norm_1(INNER)?,
            wider: wider.into_iter().collect::<Result<_, _>>()?,
            whole: (
                whole.to("1").conv(INNER, EACH, 1)?,
                whole.to("2").norm_1(EACH)?,
            ),
            join: (
                aspp.to("conv1").conv(5 * EACH, INNER, 1)?,
                aspp.to("norm1").norm_1(INNER)?,
            ),
            conv_out: at.to("conv_out").conv(INNER, WIDTH, 3)?,
            norm_out: at.to("norm_out").norm_1(WIDTH)?,
        })
    }

    fn run<R: Run<P>>(&self, on: &mut R, x: P::Map) -> P::Map {
        let y = step(on, (&self.conv_in, &self.norm_in), &x);
        let mut parts: Vec<_> = self
            .wider
            .iter()
            .map(|(conv, norm)| step(on, (conv, norm), &y))
            .collect();
        let average = on.average(&y);
        let whole = step(on, (&self.whole.0, &self.whole.1), &average);
        let (h, w) = R::size(&y);
        parts.push(on.resize(&whole, h, w, 0..h));
        let all = on.join(&parts.iter().collect::<Vec<_>>());
        let y = step(on, (&self.join.0, &self.join.1), &all);
        let y = on.conv(&self.conv_out, &y);
        let y = on.norm(&self.norm_out, y);
        on.plus(y, &x)
    }
}

/// The original pixels at one size, a square of them for each pixel.
struct Again<P: Parts> {
    compress: Option<(P::Conv, P::Norm)>,
    first: (P::Conv, P::Norm),
    second: (P::Conv, P::Norm),
}

impl<P: Parts> Again<P> {
    fn load(at: &At<P>, channels: usize) -> Result<Self, String> {
        let compress = (channels > INNER)
            .then(|| {
                let at = at.to("compress");
                Ok::<_, String>((
                    at.to("proj").conv(channels, INNER, 1)?,
                    at.to("norm").norm_1(INNER)?,
                ))
            })
            .transpose()?;
        let channels = channels.min(INNER);
        let at = at.to("blocks");
        Ok(Self {
            compress,
            first: (
                at.to("0").conv(channels, INNER, 3)?,
                at.to("1").norm_1(INNER)?,
            ),
            second: (at.to("3").conv(INNER, AGAIN, 3)?, at.to("4").norm_1(AGAIN)?),
        })
    }

    fn run<R: Run<P>>(&self, on: &mut R, mut x: P::Map) -> P::Map {
        for (conv, norm) in self.compress.iter().chain([&self.first, &self.second]) {
            x = step(on, (conv, norm), &x);
        }
        x
    }
}

/// How much of the original pixels' branch to let through, by attention in squares of [`WINDOW`]: its pixels ask, the
/// decoder's answer.
struct WindowGate<P: Parts> {
    query: (P::Conv, P::Norm),
    answer: (P::Conv, P::Norm),
    out: P::Conv,
    gate: P::Conv,
}

impl<P: Parts> WindowGate<P> {
    fn load(at: &At<P>, channels: usize) -> Result<Self, String> {
        let (q, kv) = (at.to("q_proj"), at.to("kv_proj"));
        Ok(Self {
            query: (q.to("0").conv(AGAIN, AGAIN, 1)?, q.to("1").norm_1(AGAIN)?),
            answer: (
                kv.to("0").conv(channels, 2 * AGAIN, 1)?,
                kv.to("1").norm_1(2 * AGAIN)?,
            ),
            out: at.to("out_proj").conv(AGAIN, AGAIN, 1)?,
            gate: at.to("gate_proj").conv(AGAIN, AGAIN, 1)?,
        })
    }

    fn run<R: Run<P>>(&self, on: &mut R, meaning: &P::Map, pixels: P::Map) -> P::Map {
        let query = on.conv(&self.query.0, &pixels);
        let query = on.norm(&self.query.1, query);
        let answer = on.conv(&self.answer.0, meaning);
        let answer = on.norm(&self.answer.1, answer);
        let found = on.attend(&query, &answer);
        let found = on.conv(&self.out, &found);
        let gate = on.conv(&self.gate, &found);
        on.through(pixels, &gate)
    }
}

/// A decoder block: one branch for edges (small kernels), one for surroundings (large ones), mixed by a gate.
struct Block<P: Parts> {
    conv_in: P::Conv,
    norm_in: P::Norm,
    edge: [(P::Depthwise, P::Norm); 2],
    around: Around<P>,
    gate: P::Conv,
    mix: P::Conv,
    conv_out: P::Conv,
    norm_out: P::Norm,
    shortcut: (P::Conv, P::Norm),
}

impl<P: Parts> Block<P> {
    fn load(at: &At<P>, from: usize, to: usize) -> Result<Self, String> {
        let both = at.to("dual_branch");
        let edge = |conv: &str, norm: &str| -> Result<_, String> {
            let at = both.to("boundary_branch");
            Ok((
                at.to(conv).depthwise(INNER, 3, 1)?,
                at.to(norm).norm_1(INNER)?,
            ))
        };
        let shortcut = at.to("shortcut");
        Ok(Self {
            conv_in: at.to("conv_in").conv(from, INNER, 1)?,
            norm_in: at.to("norm_in").norm_1(INNER)?,
            edge: [edge("0", "1")?, edge("3", "4")?],
            around: Around::load(&both.to("context_branch"))?,
            gate: both.to("fusion_gate.0").conv(2 * INNER, INNER, 1)?,
            mix: both.to("fusion_proj").conv(2 * INNER, INNER, 1)?,
            conv_out: at.to("conv_out").conv(INNER, to, 3)?,
            norm_out: at.to("norm_out").norm_1(to)?,
            shortcut: (
                shortcut.to("0").conv(from, to, 1)?,
                shortcut.to("1").norm_1(to)?,
            ),
        })
    }

    fn run<R: Run<P>>(&self, on: &mut R, x: &P::Map) -> P::Map {
        let y = step(on, (&self.conv_in, &self.norm_in), x);
        let [first, second] = &self.edge;
        let edge = on.depthwise(&first.0, &y);
        let edge = on.norm_gelu(&first.1, edge);
        let edge = on.depthwise(&second.0, &edge);
        let edge = on.norm(&second.1, edge);
        let around = self.around.run(on, y);
        let both = on.join(&[&edge, &around]);
        let gate = on.conv(&self.gate, &both);
        let mix = on.conv(&self.mix, &both);
        let y = on.fuse(mix, &gate, &both);
        let y = on.conv(&self.conv_out, &y);
        let y = on.norm(&self.norm_out, y);
        let short = on.conv(&self.shortcut.0, x);
        let short = on.norm(&self.shortcut.1, short);
        on.plus(y, &short)
    }
}

/// A block of attention by large kernels, then two dense layers.
struct Around<P: Parts> {
    norm1: P::Norm,
    proj_in: P::Conv,
    near: P::Depthwise,
    far: P::Depthwise,
    point: P::Conv,
    proj_out: P::Conv,
    norm2: P::Norm,
    fc1: P::Conv,
    fc2: P::Conv,
}

impl<P: Parts> Around<P> {
    fn load(at: &At<P>) -> Result<Self, String> {
        let lka = at.to("lka");
        Ok(Self {
            norm1: at.to("norm1").norm_1(INNER)?,
            proj_in: at.to("proj_in").conv(INNER, INNER, 1)?,
            near: lka.to("dw").depthwise(INNER, 5, 1)?,
            far: lka.to("dw_dilated").depthwise(INNER, 7, 3)?,
            point: lka.to("pw").conv(INNER, INNER, 1)?,
            proj_out: at.to("proj_out").conv(INNER, INNER, 1)?,
            norm2: at.to("norm2").norm(INNER, 1e-5)?,
            fc1: at.to("ffn.fc1").dense(INNER, 2 * INNER)?,
            fc2: at.to("ffn.fc2").dense(2 * INNER, INNER)?,
        })
    }

    fn run<R: Run<P>>(&self, on: &mut R, x: P::Map) -> P::Map {
        let y = on.norm(&self.norm1, x.clone());
        let y = on.conv(&self.proj_in, &y);
        let y = on.gelu(y);
        let by = on.depthwise(&self.near, &y);
        let by = on.depthwise(&self.far, &by);
        let by = on.conv(&self.point, &by);
        let y = on.times(y, &by);
        let y = on.conv(&self.proj_out, &y);
        let x = on.plus(y, &x);
        let y = on.norm(&self.norm2, x.clone());
        let y = on.conv(&self.fc1, &y);
        let y = on.gelu(y);
        let y = on.conv(&self.fc2, &y);
        on.plus(y, &x)
    }
}

/// Strengthens what lies on an edge.
struct Edge<P: Parts> {
    near: (P::Depthwise, P::Norm),
    point: (P::Conv, P::Norm),
    gate: P::Conv,
}

impl<P: Parts> Edge<P> {
    fn load(at: &At<P>, channels: usize) -> Result<Self, String> {
        const FEW: usize = 16;
        let f = at.to("feat");
        Ok(Self {
            near: (
                f.to("0").depthwise(channels, 3, 1)?,
                f.to("1").norm_1(channels)?,
            ),
            point: (f.to("3").conv(channels, FEW, 1)?, f.to("4").norm_1(FEW)?),
            gate: at.to("gdt_convs_attn.0").conv(FEW, channels, 1)?,
        })
    }

    fn run<R: Run<P>>(&self, on: &mut R, x: P::Map) -> P::Map {
        let y = on.depthwise(&self.near.0, &x);
        let y = on.norm_gelu(&self.near.1, y);
        let y = step(on, (&self.point.0, &self.point.1), &y);
        let gate = on.conv(&self.gate, &y);
        on.lift(x, &gate)
    }
}

/// The full-size picture: its own pixels a last time, let through by a gate of small kernels, then one number each.
struct Last<P: Parts> {
    again: Again<P>,
    meaning: P::Conv,
    detail: P::Conv,
    point: P::Conv,
    near: (P::Depthwise, P::Conv),
    norm: P::Norm,
    gate: P::Conv,
    out: P::Conv,
}

impl<P: Parts> Last<P> {
    fn load(own: &At<P>) -> Result<Self, String> {
        const FEW: usize = AGAIN / 4;
        let at = own.to("inward_refs.4");
        let gate = at.to("gate");
        Ok(Self {
            again: Again::load(&at.to("ipt_blk"), 3)?,
            meaning: gate.to("conv_sem_align").conv(RESULTS[3], FEW, 1)?,
            detail: gate.to("conv_det_align").conv(AGAIN, FEW, 1)?,
            point: gate.to("branch_1x1").conv(2 * FEW, FEW, 1)?,
            near: (
                gate.to("branch_3x3.0").depthwise(2 * FEW, 3, 1)?,
                gate.to("branch_3x3.1").conv(2 * FEW, FEW, 1)?,
            ),
            norm: gate.to("norm").norm_1(FEW)?,
            gate: gate.to("conv_out").conv(FEW, AGAIN, 1)?,
            out: own.to("conv_out1.0").conv(RESULTS[3] + AGAIN, 1, 1)?,
        })
    }

    fn run<R: Run<P>>(&self, on: &mut R, x: &P::Map, before: &P::Map) {
        let (h, w) = R::size(x);
        for from in (0..h).step_by(STRIP) {
            let to = (from + STRIP).min(h);
            // Each 3 × 3 kernel on the way needs a row more above and below: three, two and one.
            let reach = |by: usize| from.saturating_sub(by)..(to + by).min(h);
            let less = |of: &Range<usize>, by: usize| of.start - by..of.end - by;
            let (two, one) = (reach(2), reach(1));
            let y = on.conv_rows(&self.again.first.0, x, two.clone());
            let y = on.norm_gelu(&self.again.first.1, y);
            let pixels = on.conv_rows(&self.again.second.0, &y, less(&one, two.start));
            let pixels = on.norm_gelu(&self.again.second.1, pixels);
            let meaning = on.resize(before, h, w, one.clone());
            let small = [
                on.conv(&self.meaning, &meaning),
                on.conv(&self.detail, &pixels),
            ];
            let both = on.join(&[&small[0], &small[1]]);
            let own = less(&(from..to), one.start);
            let gate = on.conv_rows(&self.point, &both, own.clone());
            let near = on.depthwise_rows(&self.near.0, &both, own.clone());
            let near = on.conv(&self.near.1, &near);
            let gate = on.plus(gate, &near);
            let gate = on.norm_gelu(&self.norm, gate);
            let gate = on.conv(&self.gate, &gate);
            let pixels = on.rows(&pixels, own.clone());
            let pixels = on.through(pixels, &gate);
            let meaning = on.rows(&meaning, own);
            let both = on.join(&[&meaning, &pixels]);
            let logits = on.conv(&self.out, &both);
            on.show(logits);
        }
    }
}
