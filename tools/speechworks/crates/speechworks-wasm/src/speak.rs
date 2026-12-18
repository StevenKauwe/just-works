//! Long-form speech in the browser: Kokoro-82M with the misaki dictionaries, from bytes the page
//! fetched (the files of `speak.lock.json`). Run it in a worker: a paragraph takes seconds.
use speechworks_tts::g2p::{Bart, G2p};
use speechworks_tts::speak::{self, Options};
use speechworks_tts::{Kokoro, Voice, wav};
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;

use crate::{Choice, js_error};

#[wasm_bindgen]
pub struct Speaker {
    model: Kokoro,
    g2p: G2p,
    voices: BTreeMap<String, Voice>,
}

fn options(value: JsValue) -> Result<Options, JsValue> {
    if value.is_undefined() || value.is_null() {
        Ok(Options::default())
    } else {
        serde_wasm_bindgen::from_value(value).map_err(js_error)
    }
}

fn to_js(value: &impl serde::Serialize) -> Result<JsValue, JsValue> {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(js_error)
}

/// `model` is kokoro-v1_0.pth, `gold` and `silver` misaki's us_gold.json and us_silver.json,
/// `fallback` the BART model for unknown words (without it they are spelled out), `device` `auto`, `cpu` or `gpu`.
#[wasm_bindgen(js_name = loadSpeaker)]
pub async fn load_speaker(
    model: Vec<u8>,
    gold: Vec<u8>,
    silver: Vec<u8>,
    fallback: Option<Vec<u8>>,
    device: String,
) -> Result<Speaker, JsValue> {
    let device = device.parse::<Choice>().map_err(js_error)?;
    let mut g2p = G2p::new(&gold, &silver).map_err(js_error)?;
    if let Some(bytes) = fallback {
        g2p = g2p.with_fallback(Bart::from_safetensors(&bytes).map_err(js_error)?);
    }
    Ok(Speaker {
        model: Kokoro::from_pth(&model, device).await.map_err(js_error)?,
        g2p,
        voices: BTreeMap::new(),
    })
}

#[wasm_bindgen]
impl Speaker {
    /// What runs the vocoder, as `Recognizer::device` says it.
    pub fn device(&self) -> String {
        self.model.device().to_string()
    }

    /// A voice file (voices/<name>.pt), to use by its name.
    #[wasm_bindgen(js_name = addVoice)]
    pub fn add_voice(&mut self, name: String, bytes: &[u8]) -> Result<(), JsValue> {
        self.voices
            .insert(name, Voice::from_pt(bytes).map_err(js_error)?);
        Ok(())
    }

    /// `word /pronunciation/` lines; returns how many words were added.
    #[wasm_bindgen(js_name = addLexicon)]
    pub fn add_lexicon(&mut self, text: &str) -> Result<usize, JsValue> {
        self.g2p.add_lexicon(text).map_err(js_error)
    }

    /// The chunks a text would be spoken in, with their phonemes, and the words no dictionary had.
    pub fn plan(&self, text: &str, options: JsValue) -> Result<JsValue, JsValue> {
        to_js(&speak::plan(&self.g2p, text, &self::options(options)?).map_err(js_error)?)
    }

    /// Speak `text` with a voice added before (`af_heart`, or a mix like `af_heart:0.7,am_michael:0.3`).
    pub async fn speak(
        &self,
        text: &str,
        voice: &str,
        options: JsValue,
    ) -> Result<Spoken, JsValue> {
        let options = self::options(options)?;
        let parts = speak::voice_parts(voice).map_err(js_error)?;
        let mix = parts
            .iter()
            .map(|(name, weight)| {
                self.voices
                    .get(name)
                    .map(|v| (v, *weight))
                    .ok_or_else(|| js_error(format!("add the voice {name} first")))
            })
            .collect::<Result<Vec<_>, JsValue>>()?;
        let voice = Voice::mix(&mix).map_err(js_error)?;
        let plan = speak::plan(&self.g2p, text, &options).map_err(js_error)?;
        let speech = speak::render(&self.model, &voice, &plan, &options, |_, _| {})
            .await
            .map_err(js_error)?;
        Ok(Spoken {
            timings: to_js(&speech)?,
            unsure: to_js(&plan.unsure)?,
            speech,
        })
    }
}

/// A spoken recording: 24 kHz mono samples, a WAV file of them, and the times of every chunk and word.
#[wasm_bindgen]
pub struct Spoken {
    speech: speak::Speech,
    timings: JsValue,
    unsure: JsValue,
}

#[wasm_bindgen]
impl Spoken {
    #[wasm_bindgen(getter)]
    pub fn samples(&self) -> Vec<f32> {
        self.speech.samples.clone()
    }
    #[wasm_bindgen(getter, js_name = sampleRate)]
    pub fn sample_rate(&self) -> u32 {
        self.speech.sample_rate
    }
    pub fn wav(&self) -> Vec<u8> {
        wav::encode(&self.speech.samples, self.speech.sample_rate)
    }
    /// `{ seconds, chunks: [{ text, phonemes, start, end, words: [{ text, start, end }] }] }`.
    #[wasm_bindgen(getter)]
    pub fn timings(&self) -> JsValue {
        self.timings.clone()
    }
    /// The words no dictionary had: `[{ text, phonemes, source }]`.
    #[wasm_bindgen(getter)]
    pub fn unsure(&self) -> JsValue {
        self.unsure.clone()
    }
}
