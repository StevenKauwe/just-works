//! The out-of-vocabulary fallback misaki uses: a one-layer character BART that spells a word in
//! misaki's phonemes (PeterReid/graphemes_to_phonemes_en_us, Apache-2.0), greedy decoding.

use std::collections::BTreeMap;

use ndarray::{Array1, Array2, ArrayView2, Axis};

use crate::nn::{Linear, Weights, layer_norm_rows};
use crate::torch::Tensor;
use crate::{Error, Result};

/// The model's character sets (`config.json`), after four special tokens: pad, bos, eos, unk.
const GRAPHEMES: &str = "AIOWYbdfhijklmnpstuvwz'-.BCDEFGHJKLMNPQRSTUVXZacegoqrxy";
const PHONEMES: &str = "AIOWYbdfhijklmnpstuvwzæðŋɑɔəɛɜɡɪɹɾʃʊʌʒʔʤʧˈˌθᵊᵻ";
const BOS: usize = 1;
const EOS: usize = 2;
const UNK: usize = 3;
/// Learned positions start at offset 2 in BART.
const POS_OFFSET: usize = 2;

pub struct Bart {
    shared: Array2<f32>,
    final_bias: Array1<f32>,
    enc_pos: Array2<f32>,
    dec_pos: Array2<f32>,
    enc_ln: (Array1<f32>, Array1<f32>),
    dec_ln: (Array1<f32>, Array1<f32>),
    enc_self: Attention,
    enc_self_ln: (Array1<f32>, Array1<f32>),
    enc_ffn: (Linear, Linear),
    enc_ffn_ln: (Array1<f32>, Array1<f32>),
    dec_self: Attention,
    dec_self_ln: (Array1<f32>, Array1<f32>),
    dec_cross: Attention,
    dec_cross_ln: (Array1<f32>, Array1<f32>),
    dec_ffn: (Linear, Linear),
    dec_ffn_ln: (Array1<f32>, Array1<f32>),
}

struct Attention {
    q: Linear,
    k: Linear,
    v: Linear,
    out: Linear,
}

impl Attention {
    fn load(w: &mut Weights, prefix: &str) -> Result<Self> {
        Ok(Self {
            q: Linear::load(w, &format!("{prefix}.q_proj"))?,
            k: Linear::load(w, &format!("{prefix}.k_proj"))?,
            v: Linear::load(w, &format!("{prefix}.v_proj"))?,
            out: Linear::load(w, &format!("{prefix}.out_proj"))?,
        })
    }

    /// One head over all of `kv`; with `causal`, query i sees keys up to i.
    fn forward(&self, x: ArrayView2<f32>, kv: ArrayView2<f32>, causal: bool) -> Array2<f32> {
        let scale = 1.0 / (x.ncols() as f32).sqrt();
        let q = self.q.forward(x) * scale;
        let k = self.k.forward(kv);
        let v = self.v.forward(kv);
        let mut scores = q.dot(&k.t());
        for (i, mut row) in scores.rows_mut().into_iter().enumerate() {
            if causal {
                row.iter_mut()
                    .skip(i + 1)
                    .for_each(|s| *s = f32::NEG_INFINITY);
            }
            let max = row.fold(f32::NEG_INFINITY, |m, &v| m.max(v));
            row.mapv_inplace(|v| (v - max).exp());
            let sum = row.sum();
            row /= sum;
        }
        self.out.forward(scores.dot(&v).view())
    }
}

fn ln(w: &mut Weights, prefix: &str) -> Result<(Array1<f32>, Array1<f32>)> {
    Ok((
        w.vec(&format!("{prefix}.weight"))?,
        w.vec(&format!("{prefix}.bias"))?,
    ))
}

fn norm(mut x: Array2<f32>, (g, b): &(Array1<f32>, Array1<f32>)) -> Array2<f32> {
    layer_norm_rows(&mut x, 1e-5);
    x * g + b
}

fn erf(x: f32) -> f32 {
    // Abramowitz and Stegun 7.1.26, |error| < 1.5e-7.
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0
        - (((((1.061_405_4 * t - 1.453_152_1) * t) + 1.421_413_7) * t - 0.284_496_74) * t
            + 0.254_829_6)
            * t
            * (-x * x).exp();
    y.copysign(x)
}

fn ffn((fc1, fc2): &(Linear, Linear), x: ArrayView2<f32>) -> Array2<f32> {
    let mut h = fc1.forward(x);
    h.mapv_inplace(|v| 0.5 * v * (1.0 + erf(v * std::f32::consts::FRAC_1_SQRT_2)));
    fc2.forward(h.view())
}

/// Read a `.safetensors` file of float32 tensors.
pub fn safetensors(bytes: &[u8]) -> Result<BTreeMap<String, Tensor>> {
    let st = safetensors::SafeTensors::deserialize(bytes)
        .map_err(|e| Error::Weights(format!("safetensors: {e}")))?;
    let mut out = BTreeMap::new();
    for (name, view) in st.tensors() {
        if view.dtype() != safetensors::Dtype::F32 {
            return Err(Error::Weights(format!("{name} is not float32")));
        }
        let data = view
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        out.insert(
            name,
            Tensor {
                shape: view.shape().to_vec(),
                data,
            },
        );
    }
    Ok(out)
}

impl Bart {
    /// The model from its `model.safetensors`.
    pub fn from_safetensors(bytes: &[u8]) -> Result<Self> {
        let mut w = Weights::new(safetensors(bytes)?);
        let (e, d) = ("model.encoder", "model.decoder");
        let fc = |w: &mut Weights, p: &str| -> Result<(Linear, Linear)> {
            Ok((
                Linear::load(w, &format!("{p}.fc1"))?,
                Linear::load(w, &format!("{p}.fc2"))?,
            ))
        };
        Ok(Self {
            shared: w.mat("model.shared.weight")?,
            final_bias: w.mat("final_logits_bias")?.row(0).to_owned(),
            enc_pos: w.mat(&format!("{e}.embed_positions.weight"))?,
            dec_pos: w.mat(&format!("{d}.embed_positions.weight"))?,
            enc_ln: ln(&mut w, &format!("{e}.layernorm_embedding"))?,
            dec_ln: ln(&mut w, &format!("{d}.layernorm_embedding"))?,
            enc_self: Attention::load(&mut w, &format!("{e}.layers.0.self_attn"))?,
            enc_self_ln: ln(&mut w, &format!("{e}.layers.0.self_attn_layer_norm"))?,
            enc_ffn: fc(&mut w, &format!("{e}.layers.0"))?,
            enc_ffn_ln: ln(&mut w, &format!("{e}.layers.0.final_layer_norm"))?,
            dec_self: Attention::load(&mut w, &format!("{d}.layers.0.self_attn"))?,
            dec_self_ln: ln(&mut w, &format!("{d}.layers.0.self_attn_layer_norm"))?,
            dec_cross: Attention::load(&mut w, &format!("{d}.layers.0.encoder_attn"))?,
            dec_cross_ln: ln(&mut w, &format!("{d}.layers.0.encoder_attn_layer_norm"))?,
            dec_ffn: fc(&mut w, &format!("{d}.layers.0"))?,
            dec_ffn_ln: ln(&mut w, &format!("{d}.layers.0.final_layer_norm"))?,
        })
    }

    fn embed(
        &self,
        ids: &[usize],
        pos: &Array2<f32>,
        ln: &(Array1<f32>, Array1<f32>),
    ) -> Array2<f32> {
        let mut x = Array2::zeros((ids.len(), self.shared.ncols()));
        for (i, &id) in ids.iter().enumerate() {
            let mut row = x.row_mut(i);
            row.assign(&self.shared.row(id));
            row += &pos.row(i + POS_OFFSET);
        }
        norm(x, ln)
    }

    /// The phonemes the model spells `word` with.
    pub fn phonemize(&self, word: &str) -> String {
        let max = self.enc_pos.nrows() - POS_OFFSET;
        let mut ids = vec![BOS];
        ids.extend(word.chars().take(max - 2).map(|c| {
            GRAPHEMES
                .chars()
                .position(|g| g == c)
                .map_or(UNK, |p| p + 4)
        }));
        ids.push(EOS);
        let x = self.embed(&ids, &self.enc_pos, &self.enc_ln);
        let x = norm(
            &x + &self.enc_self.forward(x.view(), x.view(), false),
            &self.enc_self_ln,
        );
        let enc = norm(&x + &ffn(&self.enc_ffn, x.view()), &self.enc_ffn_ln);

        let mut out = vec![BOS];
        while out.len() < max {
            let y = self.embed(&out, &self.dec_pos, &self.dec_ln);
            let y = norm(
                &y + &self.dec_self.forward(y.view(), y.view(), true),
                &self.dec_self_ln,
            );
            let y = norm(
                &y + &self.dec_cross.forward(y.view(), enc.view(), false),
                &self.dec_cross_ln,
            );
            let y = norm(&y + &ffn(&self.dec_ffn, y.view()), &self.dec_ffn_ln);
            let last = y.index_axis(Axis(0), y.nrows() - 1);
            let logits = self.shared.dot(&last) + &self.final_bias;
            let next = logits
                .iter()
                .enumerate()
                .fold((0, f32::NEG_INFINITY), |(bi, bv), (i, &v)| {
                    if v > bv { (i, v) } else { (bi, bv) }
                })
                .0;
            if next == EOS {
                break;
            }
            out.push(next);
        }
        out.iter()
            .skip(1)
            .filter(|&&id| id > UNK)
            .filter_map(|&id| PHONEMES.chars().nth(id - 4))
            .collect()
    }
}
