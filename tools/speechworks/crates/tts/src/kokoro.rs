//! Kokoro-82M (StyleTTS 2 with an iSTFTNet vocoder) in plain Rust: phoneme ids and a voice's
//! style vector in, 24 kHz audio out. A port of `kokoro/model.py`, `modules.py` and
//! `istftnet.py` from hexgrad/kokoro (Apache-2.0); names follow the checkpoint's.

use gpu::GpuDecoder;
use jw_device::{Choice, Pick, Ran};
use ndarray::{Array1, Array2, ArrayView1, ArrayView2, Axis, Slice, concatenate};
use speechworks_gpu::Gpu;
use std::sync::{Arc, Mutex, PoisonError};

use crate::nn::{
    Conv1d, ConvTranspose1d, DepthwiseUp, Linear, Lstm, Weights, layer_norm_rows, leaky_relu,
    matmul, par_map, sigmoid, upsample2,
};
use crate::{Error, Result, torch};

/// Output sample rate.
pub const SAMPLE_RATE: u32 = 24_000;
/// Most phoneme ids one call takes (the BERT has 512 positions; two go to the boundary tokens).
pub const MAX_PHONEMES: usize = 510;
/// Audio samples per predicted duration frame: two 300-sample vocoder frames per frame.
pub const SAMPLES_PER_FRAME: usize = 600;

/// The model's phoneme vocabulary (Kokoro v1.0 `config.json`): a phoneme character to its id.
pub fn phoneme_id(c: char) -> Option<i64> {
    VOCAB.iter().find(|(p, _)| *p == c).map(|(_, id)| *id)
}

const VOCAB: &[(char, i64)] = &[
    (';', 1),
    (':', 2),
    (',', 3),
    ('.', 4),
    ('!', 5),
    ('?', 6),
    ('—', 9),
    ('…', 10),
    ('"', 11),
    ('(', 12),
    (')', 13),
    ('“', 14),
    ('”', 15),
    (' ', 16),
    ('\u{303}', 17),
    ('ʣ', 18),
    ('ʥ', 19),
    ('ʦ', 20),
    ('ʨ', 21),
    ('ᵝ', 22),
    ('\u{AB67}', 23),
    ('A', 24),
    ('I', 25),
    ('O', 31),
    ('Q', 33),
    ('S', 35),
    ('T', 36),
    ('W', 39),
    ('Y', 41),
    ('ᵊ', 42),
    ('a', 43),
    ('b', 44),
    ('c', 45),
    ('d', 46),
    ('e', 47),
    ('f', 48),
    ('h', 50),
    ('i', 51),
    ('j', 52),
    ('k', 53),
    ('l', 54),
    ('m', 55),
    ('n', 56),
    ('o', 57),
    ('p', 58),
    ('q', 59),
    ('r', 60),
    ('s', 61),
    ('t', 62),
    ('u', 63),
    ('v', 64),
    ('w', 65),
    ('x', 66),
    ('y', 67),
    ('z', 68),
    ('ɑ', 69),
    ('ɐ', 70),
    ('ɒ', 71),
    ('æ', 72),
    ('β', 75),
    ('ɔ', 76),
    ('ɕ', 77),
    ('ç', 78),
    ('ɖ', 80),
    ('ð', 81),
    ('ʤ', 82),
    ('ə', 83),
    ('ɚ', 85),
    ('ɛ', 86),
    ('ɜ', 87),
    ('ɟ', 90),
    ('ɡ', 92),
    ('ɥ', 99),
    ('ɨ', 101),
    ('ɪ', 102),
    ('ʝ', 103),
    ('ɯ', 110),
    ('ɰ', 111),
    ('ŋ', 112),
    ('ɳ', 113),
    ('ɲ', 114),
    ('ɴ', 115),
    ('ø', 116),
    ('ɸ', 118),
    ('θ', 119),
    ('œ', 120),
    ('ɹ', 123),
    ('ɾ', 125),
    ('ɻ', 126),
    ('ʁ', 128),
    ('ɽ', 129),
    ('ʂ', 130),
    ('ʃ', 131),
    ('ʈ', 132),
    ('ʧ', 133),
    ('ʊ', 135),
    ('ʋ', 136),
    ('ʌ', 138),
    ('ɣ', 139),
    ('ɤ', 140),
    ('χ', 142),
    ('ʎ', 143),
    ('ʒ', 147),
    ('ʔ', 148),
    ('ˈ', 156),
    ('ˌ', 157),
    ('ː', 158),
    ('ʰ', 162),
    ('ʲ', 164),
    ('↓', 169),
    ('→', 171),
    ('↗', 172),
    ('↘', 173),
    ('ᵻ', 177),
];

/// A voice: one 256-value style vector per input length (1 to 510 phonemes). The first 128
/// values steer the vocoder (timbre), the last 128 the prosody predictor.
#[derive(Clone)]
pub struct Voice {
    styles: Array2<f32>,
}

impl Voice {
    /// A voice from a Kokoro `voices/*.pt` file.
    pub fn from_pt(bytes: &[u8]) -> Result<Self> {
        let mut tensors = torch::load(bytes)?;
        let t = tensors
            .remove("")
            .ok_or_else(|| Error::Weights("a voice file holds one tensor".into()))?;
        let rows = t.shape.first().copied().unwrap_or(0);
        if t.data.len() != rows * 256 || rows == 0 {
            return Err(Error::Weights(format!(
                "voice has shape {:?}, expected [510, 1, 256]",
                t.shape
            )));
        }
        Ok(Self {
            styles: Array2::from_shape_vec((rows, 256), t.data)?,
        })
    }

    /// A weighted mix of voices, `[(voice, weight)]`; weights need not sum to one.
    pub fn mix(parts: &[(&Voice, f32)]) -> Result<Self> {
        let total: f32 = parts.iter().map(|(_, w)| w).sum();
        let first = parts
            .first()
            .ok_or_else(|| Error::Input("mix at least one voice".into()))?;
        if total <= 0.0 {
            return Err(Error::Input(
                "voice weights must add up to more than 0".into(),
            ));
        }
        let mut styles = Array2::zeros(first.0.styles.dim());
        for (v, w) in parts {
            if v.styles.dim() != styles.dim() {
                return Err(Error::Input("voices to mix have different shapes".into()));
            }
            styles.scaled_add(*w / total, &v.styles);
        }
        Ok(Self { styles })
    }

    /// The style vector for an utterance of `phonemes` phonemes, as Kokoro picks it.
    pub fn style(&self, phonemes: usize) -> ArrayView1<'_, f32> {
        let row = phonemes.clamp(1, self.styles.nrows()) - 1;
        self.styles.row(row)
    }
}

/// What one call produced: audio and each input id's duration in frames (boundary tokens included).
pub struct Output {
    pub audio: Vec<f32>,
    pub durations: Vec<usize>,
}

mod gpu;

struct Aligned {
    asr: Array2<f32>, // [512, F]
    f0: Array1<f32>,
    n: Array1<f32>,
    durations: Vec<usize>,
}

pub struct Kokoro {
    bert: Albert,
    bert_encoder: Linear,
    predictor: Predictor,
    text_encoder: TextEncoder,
    decoder: Decoder,
    gpu: Mutex<Option<Arc<GpuDecoder>>>,
    ran: Mutex<Ran>,
    choice: Choice,
}

/// The CPU's threads, for `Ran::cpu` (tts uses rayon natively; on wasm32 the decoder runs on one thread).
fn threads() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    {
        rayon::current_num_threads()
    }
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
}

impl Kokoro {
    /// What runs the vocoder: the GPU (its name and API), or the CPU with its threads and why: asked for, no GPU,
    /// or the GPU failed (then every later chunk runs on the CPU too).
    pub fn device(&self) -> Ran {
        self.ran
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The model from `kokoro-v1_0.pth`, its vocoder on `device` (`auto`: a real GPU if there is one).
    pub async fn from_pth(bytes: &[u8], device: Choice) -> Result<Self> {
        let mut w = Weights::new(torch::load(bytes)?);
        let bert = Albert::load(&mut w)?;
        let bert_encoder = Linear::load(&mut w, "bert_encoder")?;
        let predictor = Predictor::load(&mut w)?;
        let text_encoder = TextEncoder::load(&mut w)?;
        let decoder = Decoder::load(&mut w)?;
        // The ALBERT pooler is in the checkpoint but plays no part in synthesis.
        if let Some(extra) = w.rest().find(|k| !k.starts_with("bert.pooler.")) {
            return Err(Error::Weights(format!("unexpected weight {extra}")));
        }
        let (gpu, ran) = match device.pick().await.map_err(speechworks_gpu::Error::Gpu)? {
            Pick::Cpu(why) => (None, Ran::cpu(threads(), why)),
            Pick::Gpu(adapter) => {
                let info = adapter.get_info();
                match Gpu::new(adapter)
                    .await
                    .map_err(Error::from)
                    .and_then(|gpu| GpuDecoder::new(gpu, &decoder))
                {
                    Ok(gpu) => (Some(Arc::new(gpu)), Ran::gpu(&info)),
                    Err(error) => {
                        let why = device.fall_back(&error).map_err(|_| error)?;
                        (None, Ran::cpu(threads(), why))
                    }
                }
            }
        };
        Ok(Self {
            bert,
            bert_encoder,
            predictor,
            text_encoder,
            decoder,
            gpu: Mutex::new(gpu),
            ran: Mutex::new(ran),
            choice: device,
        })
    }

    /// Speak phoneme ids (without the boundary tokens) in `style` at `speed` (1 is normal).
    /// `noise` drives the vocoder's excitation; the same seed gives the same audio.
    pub async fn synthesize(
        &self,
        ids: &[i64],
        style: ArrayView1<'_, f32>,
        speed: f32,
        noise: &mut Noise,
    ) -> Result<Output> {
        let Aligned {
            asr,
            f0,
            n,
            durations,
        } = self.align(ids, style, speed)?;
        let timbre = style.slice_axis(Axis(0), Slice::from(..128));
        let gpu = self
            .gpu
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(gpu) = gpu.filter(|g| g.fits(asr.ncols())) {
            let saved = noise.clone();
            match gpu
                .forward(
                    &self.decoder,
                    asr.view(),
                    f0.view(),
                    n.view(),
                    timbre,
                    noise,
                )
                .await
            {
                Ok(audio) => return Ok(Output { audio, durations }),
                Err(error) => {
                    let why = self.choice.fall_back(&error).map_err(|_| error)?;
                    *self.gpu.lock().unwrap_or_else(PoisonError::into_inner) = None;
                    *self.ran.lock().unwrap_or_else(PoisonError::into_inner) =
                        Ran::cpu(threads(), why);
                    *noise = saved;
                }
            }
        }
        let audio = self
            .decoder
            .forward(asr.view(), f0.view(), n.view(), timbre, noise);
        Ok(Output { audio, durations })
    }

    fn align(&self, ids: &[i64], style: ArrayView1<f32>, speed: f32) -> Result<Aligned> {
        if ids.is_empty() || ids.len() > MAX_PHONEMES {
            return Err(Error::Input(format!(
                "a chunk takes 1 to {MAX_PHONEMES} phonemes, got {}",
                ids.len()
            )));
        }
        if style.len() != 256 {
            return Err(Error::Input("a style vector has 256 values".into()));
        }
        let mut tokens = Vec::with_capacity(ids.len() + 2);
        tokens.push(0);
        tokens.extend_from_slice(ids);
        tokens.push(0);
        let prosody = style.slice_axis(Axis(0), Slice::from(128..));
        let bert = self.bert.forward(&tokens); // [T, 768]
        let d_en = self.bert_encoder.forward(bert.view()); // [T, 512]
        let d = self.predictor.duration_encoder(d_en.view(), prosody); // [T, 640]
        let x = self.predictor.lstm.forward(d.view()); // [T, 512]
        let logits = self.predictor.duration_proj.forward(x.view()); // [T, 50]
        let durations: Vec<usize> = logits
            .rows()
            .into_iter()
            .map(|r| {
                let frames = r.iter().map(|&v| sigmoid(v)).sum::<f32>() / speed;
                frames.round_ties_even().max(1.0) as usize
            })
            .collect();
        let en = expand(d.view(), &durations); // [F, 640]
        let (f0, n) = self.predictor.f0_n(en.view(), prosody);
        let t_en = self.text_encoder.forward(&tokens); // [T, 512]
        let asr = expand(t_en.view(), &durations).reversed_axes(); // [512, F]
        Ok(Aligned {
            asr,
            f0,
            n,
            durations,
        })
    }
}

/// Repeat each row `durations[i]` times: the alignment `x @ aln`.
fn expand(x: ArrayView2<f32>, durations: &[usize]) -> Array2<f32> {
    let frames: usize = durations.iter().sum();
    let mut out = Array2::zeros((frames, x.ncols()));
    let mut at = 0;
    for (row, &n) in x.rows().into_iter().zip(durations) {
        for f in at..at + n {
            out.row_mut(f).assign(&row);
        }
        at += n;
    }
    out
}

/// The vocoder's random excitation. `Noise::new(seed)` is a small seeded generator
/// (xorshift64* with Box-Muller), so the same seed gives the same audio everywhere.
#[derive(Clone)]
pub struct Noise {
    state: u64,
    pattern: bool,
    drawn: u64,
}

impl Noise {
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            pattern: false,
            drawn: 0,
        }
    }

    /// `sin(1.618 i)` for the i-th draw instead of random values: the reference tests feed
    /// PyTorch the same sequence, so both vocoders see identical excitation.
    #[doc(hidden)]
    pub fn pattern() -> Self {
        Self {
            state: 0,
            pattern: true,
            drawn: 0,
        }
    }

    fn uniform(&mut self) -> f32 {
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        let v = self.state.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (v >> 40) as f32 / (1u64 << 24) as f32
    }

    fn normal(&mut self) -> f32 {
        if self.pattern {
            let v = (self.drawn as f64 * 1.618).sin() as f32;
            self.drawn += 1;
            return v;
        }
        let u1 = self.uniform().max(1e-7);
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    }
}

// ---------------------------------------------------------------- ALBERT (PL-BERT)

struct Albert {
    word: Array2<f32>,
    position: Array2<f32>,
    token_type: Array1<f32>,
    emb_norm: (Array1<f32>, Array1<f32>),
    mapping: Linear,
    query: Linear,
    key: Linear,
    value: Linear,
    dense: Linear,
    attn_norm: (Array1<f32>, Array1<f32>),
    ffn: Linear,
    ffn_output: Linear,
    full_norm: (Array1<f32>, Array1<f32>),
}

const ALBERT_LAYERS: usize = 12;
const ALBERT_HEADS: usize = 12;

fn norm_pair(w: &mut Weights, prefix: &str) -> Result<(Array1<f32>, Array1<f32>)> {
    Ok((
        w.vec(&format!("{prefix}.weight"))?,
        w.vec(&format!("{prefix}.bias"))?,
    ))
}

fn affine_layer_norm(x: &mut Array2<f32>, (g, b): &(Array1<f32>, Array1<f32>), eps: f32) {
    layer_norm_rows(x, eps);
    *x *= g;
    *x += b;
}

fn gelu_new(x: f32) -> f32 {
    0.5 * x * (1.0 + (0.797_884_6 * (x + 0.044_715 * x * x * x)).tanh())
}

impl Albert {
    fn load(w: &mut Weights) -> Result<Self> {
        let l = "bert.encoder.albert_layer_groups.0.albert_layers.0";
        Ok(Self {
            word: w.mat("bert.embeddings.word_embeddings.weight")?,
            position: w.mat("bert.embeddings.position_embeddings.weight")?,
            token_type: w
                .mat("bert.embeddings.token_type_embeddings.weight")?
                .row(0)
                .to_owned(),
            emb_norm: norm_pair(w, "bert.embeddings.LayerNorm")?,
            mapping: Linear::load(w, "bert.encoder.embedding_hidden_mapping_in")?,
            query: Linear::load(w, &format!("{l}.attention.query"))?,
            key: Linear::load(w, &format!("{l}.attention.key"))?,
            value: Linear::load(w, &format!("{l}.attention.value"))?,
            dense: Linear::load(w, &format!("{l}.attention.dense"))?,
            attn_norm: norm_pair(w, &format!("{l}.attention.LayerNorm"))?,
            ffn: Linear::load(w, &format!("{l}.ffn"))?,
            ffn_output: Linear::load(w, &format!("{l}.ffn_output"))?,
            full_norm: norm_pair(w, &format!("{l}.full_layer_layer_norm"))?,
        })
    }

    fn forward(&self, tokens: &[i64]) -> Array2<f32> {
        let t = tokens.len();
        let mut x = Array2::zeros((t, self.word.ncols()));
        for (i, &id) in tokens.iter().enumerate() {
            let mut row = x.row_mut(i);
            row.assign(&self.word.row(id as usize));
            row += &self.position.row(i);
            row += &self.token_type;
        }
        affine_layer_norm(&mut x, &self.emb_norm, 1e-12);
        let mut h = self.mapping.forward(x.view());
        let width = h.ncols();
        let hd = width / ALBERT_HEADS;
        let scale = 1.0 / (hd as f32).sqrt();
        // ALBERT shares one layer's weights across all twelve layers.
        for _ in 0..ALBERT_LAYERS {
            let q = self.query.forward(h.view());
            let k = self.key.forward(h.view());
            let v = self.value.forward(h.view());
            let mut ctx = Array2::zeros((t, width));
            let mut scores = Array2::zeros((t, t));
            for head in 0..ALBERT_HEADS {
                let cols = Slice::from(head * hd..(head + 1) * hd);
                matmul(
                    q.slice_axis(Axis(1), cols),
                    k.slice_axis(Axis(1), cols).t(),
                    0.,
                    scores.view_mut(),
                );
                scores *= scale;
                for mut row in scores.rows_mut() {
                    let max = row.fold(f32::NEG_INFINITY, |m, &v| m.max(v));
                    row.mapv_inplace(|v| (v - max).exp());
                    let sum = row.sum();
                    row /= sum;
                }
                matmul(
                    scores.view(),
                    v.slice_axis(Axis(1), cols),
                    0.,
                    ctx.slice_axis_mut(Axis(1), cols),
                );
            }
            let mut attn = self.dense.forward(ctx.view()) + &h;
            affine_layer_norm(&mut attn, &self.attn_norm, 1e-12);
            let mut ff = self.ffn.forward(attn.view());
            ff.mapv_inplace(gelu_new);
            let mut out = self.ffn_output.forward(ff.view()) + &attn;
            affine_layer_norm(&mut out, &self.full_norm, 1e-12);
            h = out;
        }
        h
    }
}

// ---------------------------------------------------------------- prosody predictor

struct AdaLayerNorm(Linear);

impl AdaLayerNorm {
    /// `x` rows `[time, channels]`.
    fn forward(&self, mut x: Array2<f32>, s: ArrayView1<f32>) -> Array2<f32> {
        let c = x.ncols();
        let h = self.0.vector(s);
        layer_norm_rows(&mut x, 1e-5);
        let gamma = h.slice_axis(Axis(0), Slice::from(..c)).mapv(|g| 1.0 + g);
        x *= &gamma;
        x += &h.slice_axis(Axis(0), Slice::from(c..));
        x
    }
}

// SLEEF 3.6.1 xsinf (Boost Software License 1.0), reduced modulo π
// without the sign correction since we square the result.
// https://github.com/shibatch/sleef/blob/3.6.1/src/common/misc.h#L121-L124
// https://github.com/shibatch/sleef/blob/3.6.1/src/libm/sleefsimdsp.c#L642-L647
#[inline]
pub(crate) fn sin_sq(x: f32) -> f32 {
    const PI_A: f32 = 3.140625;
    const PI_B: f32 = 0.000_967_025_76;
    const PI_C: f32 = 6.277_114e-7;
    const PI_D: f32 = 1.215_420_1e-10;
    let q = (x * std::f32::consts::FRAC_1_PI).round_ties_even();
    let r = x - q * PI_A - q * PI_B - q * PI_C - q * PI_D;

    // https://github.com/shibatch/sleef/blob/3.6.1/src/libm/sleefsimdsp.c#L667-L673
    let z = r * r;
    let p = 2.608_316e-6 * z - 0.000_198_106_9;
    let p = p * z + 0.008_333_079;
    let p = p * z - 0.166_666_6;
    let s = r + r * (z * p);
    s * s
}

#[test]
fn sin_sq_accuracy() {
    use std::f32::consts::{FRAC_PI_2, PI};
    let check = |x: f32| {
        let error = (f64::from(sin_sq(x)) - f64::from(x).sin().powi(2)).abs();
        assert!(error <= 4e-7, "x={x}, error={error}");
    };
    for i in 0..1_000_000 {
        check((-200.0 + 400.0 * f64::from(i) / 999_999.0) as f32);
    }
    for x in [0.0, -FRAC_PI_2, FRAC_PI_2, -PI, PI] {
        check(x);
    }
    for i in -200..=200 {
        check(i as f32 * PI);
    }
}

struct AdaIn(Linear);

impl AdaIn {
    /// `x` `[channels, time]`.
    fn forward(&self, x: &Array2<f32>, s: ArrayView1<f32>) -> Array2<f32> {
        self.forward_snake(x, s, None)
    }

    /// Instance norm, the style's scale and shift, then optionally the Snake activation
    /// `x + sin²(αx)/α` per channel: one pass per channel, channels spread over threads.
    fn forward_snake(
        &self,
        x: &Array2<f32>,
        s: ArrayView1<f32>,
        alpha: Option<&Array1<f32>>,
    ) -> Array2<f32> {
        let h = self.0.vector(s);
        adain_apply(x, h.view(), alpha)
    }
    fn load(w: &mut Weights, prefix: &str) -> Result<Self> {
        Ok(Self(Linear::load(w, &format!("{prefix}.fc"))?))
    }
}

pub(crate) fn adain_apply(
    x: &Array2<f32>,
    h: ArrayView1<f32>,
    alpha: Option<&Array1<f32>>,
) -> Array2<f32> {
    let (c, t) = x.dim();
    let x = x.as_standard_layout();
    let mut y = Array2::zeros((c, t));
    let rows = c.div_ceil(16).max(1);
    let chunks: Vec<_> = y.axis_chunks_iter_mut(Axis(0), rows).enumerate().collect();
    par_map(chunks, |(i, mut out)| {
        for (j, mut row) in out.rows_mut().into_iter().enumerate() {
            let ch = i * rows + j;
            let xr = x.row(ch);
            let (xr, row) = (
                xr.as_slice().expect("standard layout"),
                row.as_slice_mut().expect("standard layout"),
            );
            let n = t as f32;
            let mean = xr.iter().sum::<f32>() / n;
            let var = xr.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n;
            let scale = (1.0 + h[ch]) / (var + 1e-5).sqrt();
            let shift = h[c + ch] - mean * scale;
            match alpha {
                Some(a) => {
                    let a = a[ch];
                    let inv_a = 1.0 / a;
                    for (o, v) in row.iter_mut().zip(xr) {
                        let v = v * scale + shift;
                        *o = v + sin_sq(a * v) * inv_a;
                    }
                }
                None => {
                    for (o, v) in row.iter_mut().zip(xr) {
                        *o = v * scale + shift;
                    }
                }
            }
        }
    });
    y
}

/// StyleTTS 2's `AdainResBlk1d`.
struct AdainResBlock {
    norm1: AdaIn,
    norm2: AdaIn,
    conv1: Conv1d,
    conv2: Conv1d,
    shortcut: Option<Conv1d>,
    pool: Option<DepthwiseUp>,
}

impl AdainResBlock {
    fn load(w: &mut Weights, prefix: &str, upsample: bool) -> Result<Self> {
        let p = |n: &str| format!("{prefix}.{n}");
        let shortcut = if w.rest().any(|k| k.starts_with(&p("conv1x1."))) {
            Some(Conv1d::load(w, &p("conv1x1"), 1, 0, 1)?)
        } else {
            None
        };
        Ok(Self {
            norm1: AdaIn::load(w, &p("norm1"))?,
            norm2: AdaIn::load(w, &p("norm2"))?,
            conv1: Conv1d::load(w, &p("conv1"), 1, 1, 1)?,
            conv2: Conv1d::load(w, &p("conv2"), 1, 1, 1)?,
            shortcut,
            pool: if upsample {
                Some(DepthwiseUp::load(w, &p("pool"))?)
            } else {
                None
            },
        })
    }

    fn forward(&self, x: &Array2<f32>, s: ArrayView1<f32>) -> Array2<f32> {
        let mut r = self.norm1.forward(x, s);
        leaky_relu(&mut r, 0.2);
        if let Some(pool) = &self.pool {
            r = pool.forward(r.view());
        }
        let r = self.conv1.forward(r.view());
        let mut r = self.norm2.forward(&r, s);
        leaky_relu(&mut r, 0.2);
        let r = self.conv2.forward(r.view());
        let mut sc = if self.pool.is_some() {
            upsample2(x.view())
        } else {
            x.clone()
        };
        if let Some(conv) = &self.shortcut {
            sc = conv.forward(sc.view());
        }
        (r + sc) * std::f32::consts::FRAC_1_SQRT_2
    }
}

struct Predictor {
    /// `DurationEncoder`: LSTM, AdaLayerNorm, three times.
    encoder: Vec<(Lstm, AdaLayerNorm)>,
    lstm: Lstm,
    duration_proj: Linear,
    shared: Lstm,
    f0: Vec<AdainResBlock>,
    n: Vec<AdainResBlock>,
    f0_proj: Conv1d,
    n_proj: Conv1d,
}

impl Predictor {
    fn load(w: &mut Weights) -> Result<Self> {
        let mut encoder = Vec::new();
        for i in 0..3 {
            encoder.push((
                Lstm::load(w, &format!("predictor.text_encoder.lstms.{}", 2 * i))?,
                AdaLayerNorm(Linear::load(
                    w,
                    &format!("predictor.text_encoder.lstms.{}.fc", 2 * i + 1),
                )?),
            ));
        }
        let blocks = |w: &mut Weights, name: &str| -> Result<Vec<AdainResBlock>> {
            (0..3)
                .map(|i| AdainResBlock::load(w, &format!("predictor.{name}.{i}"), i == 1))
                .collect()
        };
        Ok(Self {
            encoder,
            lstm: Lstm::load(w, "predictor.lstm")?,
            duration_proj: Linear::load(w, "predictor.duration_proj.linear_layer")?,
            shared: Lstm::load(w, "predictor.shared")?,
            f0: blocks(w, "F0")?,
            n: blocks(w, "N")?,
            f0_proj: Conv1d::load(w, "predictor.F0_proj", 1, 0, 1)?,
            n_proj: Conv1d::load(w, "predictor.N_proj", 1, 0, 1)?,
        })
    }

    fn with_style(x: ArrayView2<f32>, s: ArrayView1<f32>) -> Array2<f32> {
        let t = x.nrows();
        let style = s.insert_axis(Axis(0));
        let style = style.broadcast((t, s.len())).expect("broadcast style");
        concatenate(Axis(1), &[x, style]).expect("same rows")
    }

    /// `d_en` rows `[T, 512]` to `d` rows `[T, 640]`.
    fn duration_encoder(&self, d_en: ArrayView2<f32>, s: ArrayView1<f32>) -> Array2<f32> {
        let mut x = Self::with_style(d_en, s);
        for (lstm, norm) in &self.encoder {
            let y = lstm.forward(x.view());
            let y = norm.forward(y, s);
            x = Self::with_style(y.view(), s);
        }
        x
    }

    /// Pitch and energy curves, each `2F` long, from the aligned rows `en` `[F, 640]`.
    fn f0_n(&self, en: ArrayView2<f32>, s: ArrayView1<f32>) -> (Array1<f32>, Array1<f32>) {
        let x = self.shared.forward(en).reversed_axes(); // [512, F]
        let run = |blocks: &[AdainResBlock], proj: &Conv1d| {
            let mut y = x.clone();
            for b in blocks {
                y = b.forward(&y, s);
            }
            proj.forward(y.view()).row(0).to_owned()
        };
        (run(&self.f0, &self.f0_proj), run(&self.n, &self.n_proj))
    }
}

// ---------------------------------------------------------------- text encoder

struct TextEncoder {
    embedding: Array2<f32>,
    cnn: Vec<(Conv1d, Array1<f32>, Array1<f32>)>,
    lstm: Lstm,
}

impl TextEncoder {
    fn load(w: &mut Weights) -> Result<Self> {
        let mut cnn = Vec::new();
        for i in 0..3 {
            cnn.push((
                Conv1d::load(w, &format!("text_encoder.cnn.{i}.0"), 1, 2, 1)?,
                w.vec(&format!("text_encoder.cnn.{i}.1.gamma"))?,
                w.vec(&format!("text_encoder.cnn.{i}.1.beta"))?,
            ));
        }
        Ok(Self {
            embedding: w.mat("text_encoder.embedding.weight")?,
            cnn,
            lstm: Lstm::load(w, "text_encoder.lstm")?,
        })
    }

    /// Rows `[T, 512]`.
    fn forward(&self, tokens: &[i64]) -> Array2<f32> {
        let mut x = Array2::zeros((self.embedding.ncols(), tokens.len()));
        for (i, &id) in tokens.iter().enumerate() {
            x.column_mut(i).assign(&self.embedding.row(id as usize));
        }
        for (conv, gamma, beta) in &self.cnn {
            let mut y = conv.forward(x.view()).reversed_axes(); // rows [T, C]
            y = y.as_standard_layout().to_owned();
            layer_norm_rows(&mut y, 1e-5);
            y *= gamma;
            y += beta;
            leaky_relu(&mut y, 0.2);
            x = y.reversed_axes().as_standard_layout().to_owned();
        }
        self.lstm.forward(x.t())
    }
}

// ---------------------------------------------------------------- decoder and vocoder

struct Decoder {
    encode: AdainResBlock,
    decode: Vec<AdainResBlock>,
    f0_conv: Conv1d,
    n_conv: Conv1d,
    asr_res: Conv1d,
    generator: Generator,
}

impl Decoder {
    fn load(w: &mut Weights) -> Result<Self> {
        Ok(Self {
            encode: AdainResBlock::load(w, "decoder.encode", false)?,
            decode: (0..4)
                .map(|i| AdainResBlock::load(w, &format!("decoder.decode.{i}"), i == 3))
                .collect::<Result<_>>()?,
            f0_conv: Conv1d::load(w, "decoder.F0_conv", 2, 1, 1)?,
            n_conv: Conv1d::load(w, "decoder.N_conv", 2, 1, 1)?,
            asr_res: Conv1d::load(w, "decoder.asr_res.0", 1, 0, 1)?,
            generator: Generator::load(w)?,
        })
    }

    fn forward(
        &self,
        asr: ArrayView2<f32>,
        f0_curve: ArrayView1<f32>,
        n: ArrayView1<f32>,
        s: ArrayView1<f32>,
        noise: &mut Noise,
    ) -> Vec<f32> {
        let f0 = self.f0_conv.forward(f0_curve.insert_axis(Axis(0)));
        let n = self.n_conv.forward(n.insert_axis(Axis(0)));
        let x = concatenate(Axis(0), &[asr, f0.view(), n.view()]).expect("same frames");
        let mut x = self.encode.forward(&x, s);
        let asr_res = self.asr_res.forward(asr);
        for block in &self.decode {
            // Every decode block sees the aligned text and the curves again.
            let input = concatenate(Axis(0), &[x.view(), asr_res.view(), f0.view(), n.view()])
                .expect("same frames");
            x = block.forward(&input, s);
        }
        self.generator.forward(x, s, f0_curve, noise)
    }
}

/// iSTFTNet's `AdaINResBlock1`: three dilated pairs of convolutions with Snake activations.
struct SnakeBlock {
    convs1: Vec<Conv1d>,
    convs2: Vec<Conv1d>,
    adain1: Vec<AdaIn>,
    adain2: Vec<AdaIn>,
    alpha1: Vec<Array1<f32>>,
    alpha2: Vec<Array1<f32>>,
}

impl SnakeBlock {
    fn load(w: &mut Weights, prefix: &str, kernel: usize) -> Result<Self> {
        let mut b = Self {
            convs1: vec![],
            convs2: vec![],
            adain1: vec![],
            adain2: vec![],
            alpha1: vec![],
            alpha2: vec![],
        };
        for (i, d) in [1, 3, 5].into_iter().enumerate() {
            b.convs1.push(Conv1d::load(
                w,
                &format!("{prefix}.convs1.{i}"),
                1,
                (kernel * d - d) / 2,
                d,
            )?);
            b.convs2.push(Conv1d::load(
                w,
                &format!("{prefix}.convs2.{i}"),
                1,
                (kernel - 1) / 2,
                1,
            )?);
            b.adain1
                .push(AdaIn::load(w, &format!("{prefix}.adain1.{i}"))?);
            b.adain2
                .push(AdaIn::load(w, &format!("{prefix}.adain2.{i}"))?);
            b.alpha1.push(w.vec(&format!("{prefix}.alpha1.{i}"))?);
            b.alpha2.push(w.vec(&format!("{prefix}.alpha2.{i}"))?);
        }
        Ok(b)
    }

    fn forward(&self, x: &Array2<f32>, s: ArrayView1<f32>) -> Array2<f32> {
        let mut x = x.clone();
        for i in 0..3 {
            let xt = self.adain1[i].forward_snake(&x, s, Some(&self.alpha1[i]));
            let xt = self.convs1[i].forward(xt.view());
            let xt = self.adain2[i].forward_snake(&xt, s, Some(&self.alpha2[i]));
            x += &self.convs2[i].forward(xt.view());
        }
        x
    }
}

const N_FFT: usize = 20;
const HOP: usize = 5;
const BINS: usize = N_FFT / 2 + 1;
/// Vocoder samples per F0 value: the upsampling rates (10 · 6) times the iSTFT hop (5).
const F0_UPSAMPLE: usize = 300;

struct Generator {
    l_linear: (Array1<f32>, f32),
    noise_convs: Vec<Conv1d>,
    noise_res: Vec<SnakeBlock>,
    ups: Vec<ConvTranspose1d>,
    resblocks: Vec<SnakeBlock>,
    conv_post: Conv1d,
    stft: Stft,
}
pub(crate) struct Stft {
    pub(crate) window: [f32; N_FFT],
    /// cos and sin of 2πi/N, exactly 0 and ±1 where they should be.
    pub(crate) cos: [f32; N_FFT],
    pub(crate) sin: [f32; N_FFT],
}
impl Stft {
    pub(crate) fn new() -> Self {
        let window = std::array::from_fn(|n| {
            0.5 - 0.5 * (std::f32::consts::TAU * n as f32 / N_FFT as f32).cos()
        });
        let angle = |i: usize| std::f64::consts::TAU * i as f64 / N_FFT as f64;
        let exact = |v: f64| (v * 1e12).round() / 1e12;
        let cos = std::array::from_fn(|i| exact(angle(i).cos()) as f32);
        let sin = std::array::from_fn(|i| exact(angle(i).sin()) as f32);
        Self { window, cos, sin }
    }
    /// Magnitude and phase spectrogram `[22, frames]` (n_fft 20, hop 5, centred, reflect pad).
    fn stft(&self, x: &[f32]) -> Array2<f32> {
        let pad = N_FFT / 2;
        let n = x.len();
        let at = |i: isize| -> f32 {
            let i = if i < 0 {
                -i
            } else if i as usize >= n {
                2 * (n as isize - 1) - i
            } else {
                i
            };
            x[i as usize]
        };
        let frames = n / HOP + 1;
        let mut out = Array2::zeros((2 * BINS, frames));
        for f in 0..frames {
            let start = (f * HOP) as isize - pad as isize;
            let seg: [f32; N_FFT] =
                std::array::from_fn(|k| at(start + k as isize) * self.window[k]);
            for b in 0..BINS {
                let (mut re, mut im) = (0.0f32, 0.0f32);
                for (k, v) in seg.iter().enumerate() {
                    let i = (b * k) % N_FFT;
                    re += v * self.cos[i];
                    im -= v * self.sin[i];
                }
                out[[b, f]] = (re * re + im * im).sqrt();
                out[[BINS + b, f]] = im.atan2(re);
            }
        }
        out
    }

    /// The inverse: overlap-added windowed inverse DFTs, normalised by the summed squared
    /// window, centre padding trimmed, `hop · (frames - 1)` samples.
    pub(crate) fn istft(&self, mag: ArrayView2<f32>, phase: ArrayView2<f32>) -> Vec<f32> {
        let frames = mag.ncols();
        let full = N_FFT + HOP * (frames - 1);
        let mut out = vec![0.0f32; full];
        let mut env = vec![0.0f32; full];
        for f in 0..frames {
            let re: [f32; BINS] = std::array::from_fn(|b| mag[[b, f]] * phase[[b, f]].cos());
            let im: [f32; BINS] = std::array::from_fn(|b| mag[[b, f]] * phase[[b, f]].sin());
            for k in 0..N_FFT {
                // Real inverse DFT; the DC and Nyquist bins' imaginary parts do not count.
                let mut v = re[0] + re[BINS - 1] * if k % 2 == 0 { 1.0 } else { -1.0 };
                for b in 1..BINS - 1 {
                    let i = (b * k) % N_FFT;
                    v += 2.0 * (re[b] * self.cos[i] - im[b] * self.sin[i]);
                }
                v /= N_FFT as f32;
                out[f * HOP + k] += v * self.window[k];
                env[f * HOP + k] += self.window[k] * self.window[k];
            }
        }
        let pad = N_FFT / 2;
        (pad..full - pad)
            .map(|i| {
                if env[i] > 1e-11 {
                    out[i] / env[i]
                } else {
                    out[i]
                }
            })
            .collect()
    }
}

impl Generator {
    fn load(w: &mut Weights) -> Result<Self> {
        let g = "decoder.generator";
        let lw = w.mat(&format!("{g}.m_source.l_linear.weight"))?;
        let lb = w.vec(&format!("{g}.m_source.l_linear.bias"))?;
        let mut resblocks = Vec::new();
        for i in 0..6 {
            resblocks.push(SnakeBlock::load(
                w,
                &format!("{g}.resblocks.{i}"),
                [3, 7, 11][i % 3],
            )?);
        }
        Ok(Self {
            stft: Stft::new(),
            l_linear: (lw.row(0).to_owned(), lb[0]),
            noise_convs: vec![
                Conv1d::load(w, &format!("{g}.noise_convs.0"), 6, 3, 1)?,
                Conv1d::load(w, &format!("{g}.noise_convs.1"), 1, 0, 1)?,
            ],
            noise_res: vec![
                SnakeBlock::load(w, &format!("{g}.noise_res.0"), 7)?,
                SnakeBlock::load(w, &format!("{g}.noise_res.1"), 11)?,
            ],
            ups: vec![
                ConvTranspose1d::load(w, &format!("{g}.ups.0"), 10, 5)?,
                ConvTranspose1d::load(w, &format!("{g}.ups.1"), 6, 3)?,
            ],
            resblocks,
            conv_post: Conv1d::load(w, &format!("{g}.conv_post"), 1, 3, 1)?,
        })
    }

    /// The harmonic-plus-noise source: nine harmonics of F0, mixed to one excitation signal.
    fn source(&self, f0: ArrayView1<f32>, noise: &mut Noise) -> Vec<f32> {
        let frames = f0.len();
        let len = frames * F0_UPSAMPLE;
        const HARMONICS: usize = 9;
        // Per harmonic: the phase increment per sample, downsampled to one per F0 value by linear
        // interpolation at the frame centre (samples 149 and 150 of each 300), accumulated,
        // then linearly interpolated back up, as SineGen does. (SineGen's random initial phase
        // lands on sample 0, which that interpolation never reads, so it is left out.)
        let mut gaussian = vec![0.0f32; len * HARMONICS];
        gaussian.iter_mut().for_each(|g| *g = noise.normal());
        let mut phases = Vec::with_capacity(HARMONICS);
        for h in 0..HARMONICS {
            let mult = (h + 1) as f64;
            let rad = |i: usize| -> f64 {
                let f = f0[i / F0_UPSAMPLE] as f64 * mult / SAMPLE_RATE as f64;
                f - f.floor()
            };
            let mut phase = Vec::with_capacity(frames);
            let mut acc = 0.0f64;
            for i in 0..frames {
                let a = F0_UPSAMPLE * i + 149;
                acc += 0.5 * (rad(a) + rad((a + 1).min(len - 1)));
                phase.push(acc * std::f64::consts::TAU * F0_UPSAMPLE as f64);
            }
            phases.push(phase);
        }

        const CHUNK: usize = 4096;
        let mut merged = vec![self.l_linear.1; len];
        par_map(
            merged.chunks_mut(CHUNK).enumerate().collect(),
            |(chunk, samples)| {
                for (offset, m) in samples.iter_mut().enumerate() {
                    let j = chunk * CHUNK + offset;
                    let src = ((j as f64 + 0.5) / F0_UPSAMPLE as f64 - 0.5).max(0.0);
                    let i0 = (src.floor() as usize).min(frames - 1);
                    let i1 = (i0 + 1).min(frames - 1);
                    let lambda = src - i0 as f64;
                    let voiced = f0[j / F0_UPSAMPLE] > 10.0;
                    let amp = if voiced { 0.003 } else { 0.1 / 3.0 };
                    for (h, phase) in phases.iter().enumerate() {
                        let w = self.l_linear.0[h];
                        let p = phase[i0] * (1.0 - lambda) + phase[i1] * lambda;
                        let sine = 0.1 * p.sin() as f32;
                        let v = if voiced { sine } else { 0.0 } + amp * gaussian[j * HARMONICS + h];
                        *m += w * v;
                    }
                    *m = m.tanh();
                }
            },
        );
        merged
    }

    fn forward(
        &self,
        mut x: Array2<f32>,
        s: ArrayView1<f32>,
        f0: ArrayView1<f32>,
        noise: &mut Noise,
    ) -> Vec<f32> {
        let har = self.stft.stft(&self.source(f0, noise));
        // The two noise branches need only the source, so they run side by side.
        let sources = par_map(vec![0, 1], |i| {
            let source = self.noise_convs[i].forward(har.view());
            self.noise_res[i].forward(&source, s)
        });
        for (i, source) in sources.iter().enumerate() {
            leaky_relu(&mut x, 0.1);
            x = self.ups[i].forward(x.view());
            if i == 1 {
                // ReflectionPad1d((1, 0)).
                let (c, t) = x.dim();
                let mut padded = Array2::zeros((c, t + 1));
                padded.column_mut(0).assign(&x.column(1));
                padded.slice_axis_mut(Axis(1), Slice::from(1..)).assign(&x);
                x = padded;
            }
            x += source;
            // Three residual stacks read the same input: run them side by side, then average.
            let stacks = par_map(self.resblocks[3 * i..3 * i + 3].iter().collect(), |b| {
                b.forward(&x, s)
            });
            x = (&stacks[0] + &stacks[1] + &stacks[2]) / 3.0;
        }
        leaky_relu(&mut x, 0.01);
        let x = self.conv_post.forward(x.view());
        let mag = x.slice_axis(Axis(0), Slice::from(..BINS)).mapv(f32::exp);
        let phase = x.slice_axis(Axis(0), Slice::from(BINS..)).mapv(f32::sin);
        self.stft.istft(mag.view(), phase.view())
    }
}
