//! What is sung, heard by speechworks: a Moonshine model transcribes the song a window at a time and times each
//! word from its attention (`Model::transcribe_long`). No voice detection decides what is heard: it misses
//! singing over loud music.
//!
//! The model is a GGUF file listed in tools/speechworks/models.lock.json (`just speechworks cli models install`
//! downloads the pinned ones into the just-works store). huggingface.co serves them.

use speechworks_inference::{Choice, Model};

use crate::lyrics::{Phrase, Word};

/// Hear the phrases of a song and their words: mono samples at [`crate::RATE`], and the bytes of a Moonshine
/// GGUF model.
pub fn recognise(pcm: &[f32], model: Vec<u8>) -> Result<Vec<Phrase>, String> {
    let model = pollster::block_on(Model::from_bytes(model, Choice::Auto))
        .map_err(|e| format!("loading the speech model: {e}"))?;
    let pcm: Vec<f32> = pcm.iter().map(|v| v.clamp(-1.0, 1.0)).collect();
    let segments = pollster::block_on(model.transcribe_long(&pcm))
        .map_err(|e| format!("transcribing: {e}"))?;
    let seconds = |ms: u32| f64::from(ms) / 1000.0;
    Ok(segments
        .into_iter()
        .map(|s| Phrase {
            start: seconds(s.start_ms),
            end: seconds(s.end_ms),
            text: s.text,
            words: (s.words.into_iter())
                .map(|w| Word {
                    start: seconds(w.start_ms),
                    end: seconds(w.end_ms),
                    text: w.text,
                })
                .collect(),
        })
        .collect())
}
