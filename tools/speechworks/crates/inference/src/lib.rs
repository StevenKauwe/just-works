//! Model inference for SpeechWorks. Models are supplied as GGUF bytes; the caller owns
//! downloading, persistence, model selection and microphone capture. Native and browser GPU
//! inference share the same portable WGSL kernels and asynchronous API.
//!
//! Moonshine dimensions, vocabulary and token limits come from the model metadata. Tiny and
//! base use the same implementation. The CPU backend uses only Rust. In `Choice::Auto`, GPU setup or
//! execution failure replays the entire supplied phrase on CPU, recording the reason in [`Model::device`].
#![allow(dead_code)] // Shared upstream math retains kernels useful to additional model families.
mod align;
mod conformer;
mod cpu;
mod error;
mod gguf;

mod moonshine;
mod profile;
mod runtime;
mod sentencepiece;
mod streaming;
mod transformer;
mod whisper {
    pub mod tokenizer;
}

/// Register the existing global Rayon pool before constructing a model.
/// The browser adapter calls this after its awaited thread-pool initialization.
#[cfg(all(target_arch = "wasm32", feature = "wasm-threads"))]
#[doc(hidden)]
pub fn register_wasm_thread_pool() {
    cpu::register_wasm_thread_pool();
}

pub use error::{Error, Result};
use jw_device::Pick;
pub use jw_device::{Choice, Ran};
use runtime::Target;
pub use speechworks_gpu::Kernels;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static MODEL_ID: AtomicU64 = AtomicU64::new(1);

/// Bounds for one phrase, independent of the model chosen by an application.
#[derive(Debug, Clone, Copy)]
pub struct LoadOptions {
    /// Where the model runs. The CPU unless the caller chooses: a library never opens
    /// a GPU unasked. Command lines and the WASM binding pass the user's choice, `auto` by default.
    pub device: Choice,
    /// Long recordings must be segmented by the caller.
    pub max_audio_samples: usize,
    /// Conservative bound for activations and decoder caches; model weights are separate.
    pub max_work_bytes: usize,
}
impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            device: Choice::Cpu,
            max_audio_samples: 16_000 * 30,
            max_work_bytes: 256 << 20,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Transcript {
    pub text: String,
    pub tokens: Vec<Token>,
    pub language: Option<String>,
}
/// A decoded token and when it was heard, from the decoder's cross-attention (both 0 when the
/// backend gives no alignment).
#[derive(Debug, Clone)]
pub struct Token {
    pub id: u32,
    pub piece: String,
    pub start_ms: u32,
    pub end_ms: u32,
}

/// A word of a transcript: its tokens' text without the leading space, from its first token's
/// start to its last token's end.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    pub start_ms: u32,
    pub end_ms: u32,
}

/// A stretch of a long recording heard in one window, timed in ms from the recording's start.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub start_ms: u32,
    pub end_ms: u32,
    pub text: String,
    pub words: Vec<Word>,
}

/// `Model::transcribe_long`'s window: 20 s fits Streaming Medium in the default work budget.
const WINDOW_SAMPLES: usize = 16_000 * 20;
/// Words ending in a window's last second may be cut off: the next window starts with them.
const MARGIN_MS: u32 = 1_000;
/// The next window starts this far before the first word it takes over, which may be heard late.
const PREROLL_MS: u32 = 200;

impl Transcript {
    /// `ids` and their `pieces`, timed by `path` (`align::path` over the decoder steps, one more
    /// than the tokens; empty for no times) through `frames` encoder frames.
    pub(crate) fn new(ids: &[usize], pieces: Vec<String>, path: &[usize], frames: usize) -> Self {
        let ms = |row: usize| {
            let frame = path
                .get(row)
                .map_or(frames, |&f| f.saturating_sub(align::LAG_FRAMES));
            (frame.min(frames) * 1000 / align::FRAMES_PER_SECOND) as u32
        };
        let timed = !path.is_empty();
        Self {
            text: sentencepiece::text(&pieces),
            tokens: (ids.iter().zip(pieces).enumerate())
                .map(|(i, (&id, piece))| Token {
                    id: id as u32,
                    piece,
                    start_ms: if timed { ms(i) } else { 0 },
                    end_ms: if timed { ms(i + 1) } else { 0 },
                })
                .collect(),
            language: None,
        }
    }

    /// The words, each with a letter or digit (`♪` and lone punctuation are not words): a token
    /// whose piece starts with `▁` starts one. As Whisper's `add_word_timestamps`, a word longer
    /// than twice the median word (at most 0.7 s) is cut to that length when it opens the
    /// transcript or a sentence, from its end, and when it closes a sentence, from its start:
    /// there the attention also covers the pause.
    pub fn words(&self) -> Vec<Word> {
        let mut words: Vec<Word> = Vec::new();
        for t in &self.tokens {
            let piece = t.piece.replace('▁', " ");
            match words.last_mut() {
                Some(w) if !piece.starts_with(' ') => {
                    w.text.push_str(&piece);
                    w.end_ms = t.end_ms;
                }
                _ => words.push(Word {
                    text: piece.trim_start().to_string(),
                    start_ms: t.start_ms,
                    end_ms: t.end_ms,
                }),
            }
        }
        words.retain(|w| w.text.chars().any(char::is_alphanumeric));
        let mut lengths: Vec<u32> = words.iter().map(|w| w.end_ms - w.start_ms).collect();
        lengths.sort_unstable();
        let longest = 2 * lengths.get(lengths.len() / 2).map_or(0, |&m| m.min(700));
        let ends_sentence = |w: &Word| w.text.ends_with(['.', '!', '?']);
        for i in 0..words.len() {
            if words[i].end_ms - words[i].start_ms <= longest {
                continue;
            }
            if i == 0 || ends_sentence(&words[i - 1]) {
                words[i].start_ms = words[i].end_ms - longest;
            } else if ends_sentence(&words[i]) {
                words[i].end_ms = words[i].start_ms + longest;
            }
        }
        words
    }
}

pub struct Model {
    id: u64,
    source: gguf::Gguf,
    model: Mutex<Family>,
    options: LoadOptions,
    ran: Mutex<Ran>,
}

/// State of one phrase. Feed fresh 16-kHz PCM with `Model::transcribe_chunk`;
/// pass `final_chunk=true` once to flush look-ahead and the last partial frame.
/// Partial transcripts may change. A finalized stream cannot accept more audio.
/// Keep a separate state for every concurrent phrase; model weights are shared.
#[derive(Default)]
pub struct StreamState {
    model_id: Option<u64>,
    pcm: Vec<f32>,
    streaming: streaming::State,
    finished: bool,
}
impl StreamState {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn samples(&self) -> usize {
        self.pcm.len()
    }
    pub fn is_finished(&self) -> bool {
        self.finished
    }
    /// Whether a growing phrase still includes exactly the audio already fed.
    /// Useful when a phrase splitter can move a final boundary behind a preview.
    pub fn matches_prefix(&self, samples: &[f32]) -> bool {
        samples.starts_with(&self.pcm)
    }
}

#[expect(
    clippy::large_enum_variant,
    reason = "one per loaded model, never moved in a hot path"
)]
enum Family {
    Moonshine(moonshine::Moonshine),
    Streaming(streaming::Streaming),
}
impl Family {
    async fn load(g: &gguf::Gguf, target: Target, max_samples: usize) -> Result<Self> {
        match g.get::<&str>("general.architecture")? {
            "moonshine" => Ok(Self::Moonshine(
                moonshine::Moonshine::load(g, target).await?,
            )),
            "moonshine_streaming" => Ok(Self::Streaming(
                streaming::Streaming::load(g, target, max_samples).await?,
            )),
            name => Err(Error::Model(format!(
                "unsupported architecture {name:?}; expected moonshine or moonshine_streaming"
            ))),
        }
    }
    fn kernels(&self) -> Kernels {
        match self {
            Self::Moonshine(m) => m.kernels(),
            Self::Streaming(m) => m.kernels(),
        }
    }
    fn working_bytes(&self, n: usize) -> usize {
        match self {
            Self::Moonshine(m) => m.working_bytes(n),
            Self::Streaming(m) => m.working_bytes(n),
        }
    }
    async fn transcribe(&self, samples: &[f32]) -> Result<Transcript> {
        match self {
            Self::Moonshine(m) => m.transcribe(samples).await,
            Self::Streaming(m) => m.transcribe(samples).await,
        }
    }
    #[cfg(test)]
    fn destroy_gpu_for_test(&self) {
        match self {
            Self::Moonshine(m) => m.destroy_gpu_for_test(),
            Self::Streaming(m) => m.destroy_gpu_for_test(),
        }
    }
}
impl Model {
    pub fn is_streaming(&self) -> bool {
        self.source
            .get::<&str>("general.architecture")
            .is_ok_and(|name| name == "moonshine_streaming")
    }
    pub async fn from_bytes(bytes: Vec<u8>, device: Choice) -> Result<Self> {
        Self::from_bytes_with(
            bytes,
            LoadOptions {
                device,
                ..Default::default()
            },
        )
        .await
    }
    pub async fn from_bytes_with(bytes: Vec<u8>, options: LoadOptions) -> Result<Self> {
        if options.max_audio_samples == 0
            || options.max_audio_samples > 16_000 * 60
            || options.max_work_bytes == 0
        {
            return Err(Error::Model(
                "audio/work budgets must be positive, with at most 60 seconds per phrase".into(),
            ));
        }
        let source = gguf::Gguf::from_bytes(bytes)?;
        let max = options.max_audio_samples;
        let (model, ran) = match options
            .device
            .pick()
            .await
            .map_err(speechworks_gpu::Error::Gpu)?
        {
            Pick::Cpu(why) => (
                Family::load(&source, Target::Cpu, max).await?,
                Ran::cpu(cpu::threads(), why),
            ),
            Pick::Gpu(adapter) => {
                let ran = Ran::gpu(&adapter.get_info());
                match Family::load(&source, Target::Gpu(adapter), max).await {
                    Ok(model) => (model, ran),
                    Err(error) if error.is_fatal() => match options.device.fall_back(&error) {
                        Ok(why) => (
                            Family::load(&source, Target::Cpu, max).await?,
                            Ran::cpu(cpu::threads(), why),
                        ),
                        Err(_) => return Err(error),
                    },
                    Err(error) => return Err(error),
                }
            }
        };
        Ok(Self {
            id: MODEL_ID.fetch_add(1, Ordering::Relaxed),
            source,
            model: Mutex::new(model),
            options,
            ran: Mutex::new(ran),
        })
    }
    /// The GPU's kernel tier or `Kernels::Cpu`. Returns `Error::Busy` while transcribing.
    pub fn kernels(&self) -> Result<Kernels> {
        Ok(self.model.try_lock().map_err(|_| Error::Busy)?.kernels())
    }
    /// What runs this model: the GPU (its name and API), or the CPU with its threads and why:
    /// asked for, no GPU, or the GPU failed (then every later phrase runs on the CPU too).
    pub fn device(&self) -> Ran {
        self.ran
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
    #[expect(
        clippy::await_holding_lock,
        reason = "a try_lock guard never waits; it marks the model busy until inference ends"
    )]
    pub async fn transcribe(&self, samples: &[f32]) -> Result<Transcript> {
        if samples.len() > self.options.max_audio_samples {
            return Err(Error::Audio(format!(
                "{} samples exceed the configured {} sample limit",
                samples.len(),
                self.options.max_audio_samples
            )));
        }
        if samples.iter().any(|s| !s.is_finite() || s.abs() > 1.0) {
            return Err(Error::Audio(
                "expected finite mono PCM samples in [-1, 1] at 16 kHz".into(),
            ));
        }
        let mut model = self.model.try_lock().map_err(|_| Error::Busy)?;
        let needed = model.working_bytes(samples.len());
        if needed > self.options.max_work_bytes {
            return Err(Error::MemoryBudget {
                needed,
                budget: self.options.max_work_bytes,
            });
        }
        match model.transcribe(samples).await {
            Err(error) if error.is_fatal() => {
                let Ok(why) = self.options.device.fall_back(&error) else {
                    return Err(error);
                };
                *model =
                    Family::load(&self.source, Target::Cpu, self.options.max_audio_samples).await?;
                *self
                    .ran
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Ran::cpu(cpu::threads(), why);
                model.transcribe(samples).await
            }
            result => result,
        }
    }

    /// Transcribe a recording of any length, as Whisper does a long one: a window at a time,
    /// each starting where the last one's words stopped. A window's words ending in its last
    /// second are left to the next window, which starts just before the first of them. No
    /// voice detection decides what is heard, so sung words over loud music still are.
    pub async fn transcribe_long(&self, samples: &[f32]) -> Result<Vec<Segment>> {
        let mut segments = Vec::new();
        let mut seek = 0;
        while seek < samples.len() {
            let end = (seek + WINDOW_SAMPLES).min(samples.len());
            let words = self.transcribe(&samples[seek..end]).await?.words();
            let at = |ms: u32| (seek / 16) as u32 + ms;
            let last = end == samples.len();
            let cut = ((end - seek) / 16) as u32 - MARGIN_MS;
            let kept = match last {
                true => words.len(),
                false => words.iter().take_while(|w| w.end_ms <= cut).count(),
            };
            if kept > 0 {
                segments.push(Segment {
                    start_ms: at(words[0].start_ms),
                    end_ms: at(words[kept - 1].end_ms),
                    text: (words[..kept].iter())
                        .map(|w| w.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                    words: (words[..kept].iter())
                        .map(|w| Word {
                            text: w.text.clone(),
                            start_ms: at(w.start_ms),
                            end_ms: at(w.end_ms),
                        })
                        .collect(),
                });
            }
            seek = match words.get(kept) {
                Some(next) if !last => {
                    let done = kept.checked_sub(1).map_or(0, |k| words[k].end_ms);
                    let resume = next.start_ms.saturating_sub(PREROLL_MS).max(done);
                    // a window always moves on, at least a margin's worth
                    seek + 16 * resume.max(MARGIN_MS) as usize
                }
                _ => end,
            };
        }
        Ok(segments)
    }

    /// Append audio and return the current hypothesis. Streaming models cache
    /// every finalized encoder row and cross-attention projection. Original
    /// Moonshine models retain their bounded whole-phrase preview behavior.
    /// `Choice::Auto` replays the accumulated phrase on CPU after a GPU failure.
    #[expect(
        clippy::await_holding_lock,
        reason = "a try_lock guard never waits; it marks the model busy until inference ends"
    )]
    pub async fn transcribe_chunk(
        &self,
        state: &mut StreamState,
        chunk: &[f32],
        final_chunk: bool,
    ) -> Result<Transcript> {
        if state.finished {
            return Err(Error::Audio("stream is already finalized".into()));
        }
        if state.model_id.is_some_and(|id| id != self.id) {
            return Err(Error::Audio("stream belongs to a different model".into()));
        }
        let samples = state
            .pcm
            .len()
            .checked_add(chunk.len())
            .ok_or_else(|| Error::Audio("audio size overflow".into()))?;
        if samples > self.options.max_audio_samples {
            return Err(Error::Audio(
                "stream exceeds the configured audio limit".into(),
            ));
        }
        if chunk.iter().any(|x| !x.is_finite() || x.abs() > 1.0) {
            return Err(Error::Audio(
                "expected finite mono PCM samples in [-1, 1] at 16 kHz".into(),
            ));
        }
        let mut model = self.model.try_lock().map_err(|_| Error::Busy)?;
        let needed = model.working_bytes(samples);
        if needed > self.options.max_work_bytes {
            return Err(Error::MemoryBudget {
                needed,
                budget: self.options.max_work_bytes,
            });
        }
        state.model_id = Some(self.id);
        state.pcm.extend_from_slice(chunk);
        let result = match &*model {
            Family::Moonshine(m) => m.transcribe(&state.pcm).await,
            Family::Streaming(m) => {
                m.update(&mut state.streaming, &state.pcm, final_chunk)
                    .await
            }
        };
        let result = match result {
            Err(error) if error.is_fatal() => match self.options.device.fall_back(&error) {
                Err(_) => Err(error),
                Ok(why) => {
                    match Family::load(&self.source, Target::Cpu, self.options.max_audio_samples)
                        .await
                    {
                        Ok(cpu) => {
                            *model = cpu;
                            *self
                                .ran
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                Ran::cpu(cpu::threads(), why);
                            state.streaming = streaming::State::default();
                            match &*model {
                                Family::Moonshine(m) => m.transcribe(&state.pcm).await,
                                Family::Streaming(m) => {
                                    m.update(&mut state.streaming, &state.pcm, final_chunk)
                                        .await
                                }
                            }
                        }
                        Err(load_error) => Err(load_error),
                    }
                }
            },
            result => result,
        };
        match result {
            Ok(text) => {
                state.finished = final_chunk;
                Ok(text)
            }
            Err(error) => {
                // A caller may retry the same chunk after a transient failure.
                // Invalidate mutated caches and roll back only this append.
                state.pcm.truncate(samples - chunk.len());
                state.streaming = streaming::State::default();
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_runs_on_the_cpu_unless_asked() {
        assert_eq!(LoadOptions::default().device, Choice::Cpu);
    }

    fn transcript(pieces: &[&str], path: &[usize], frames: usize) -> Transcript {
        let ids: Vec<usize> = (0..pieces.len()).collect();
        Transcript::new(
            &ids,
            pieces.iter().map(|p| p.to_string()).collect(),
            path,
            frames,
        )
    }

    #[test]
    fn tokens_are_timed_by_the_path_less_the_lag() {
        // token r spans rows r..r + 1 of the path; 20 ms frames, 3 frames of lag
        let t = transcript(&["▁Hel", "lo", "▁there."], &[13, 23, 33, 53], 60);
        let times: Vec<(u32, u32)> = t.tokens.iter().map(|t| (t.start_ms, t.end_ms)).collect();
        assert_eq!(times, [(200, 400), (400, 600), (600, 1000)]);
        let words = t.words();
        assert_eq!(words.len(), 2);
        assert_eq!(
            (words[0].text.as_str(), words[0].start_ms, words[0].end_ms),
            ("Hello", 200, 600)
        );
        assert_eq!(t.text, "Hello there.");
    }

    #[test]
    fn untimed_tokens_and_music_marks() {
        let t = transcript(&["▁♪", "▁la", "▁,"], &[], 50);
        assert!(t.tokens.iter().all(|t| t.start_ms == 0 && t.end_ms == 0));
        let words = t.words();
        assert_eq!(words.len(), 1, "{words:?}");
        assert_eq!(words[0].text, "la");
    }

    #[test]
    fn a_long_first_word_is_cut_from_its_end() {
        // the first word's row also covers the silence before it: 3 s, against 0.2 s words
        let t = transcript(
            &["▁So", "▁we", "▁go", "▁on", "▁now."],
            &[3, 153, 163, 173, 183, 193],
            200,
        );
        let words = t.words();
        assert_eq!((words[0].start_ms, words[0].end_ms), (2600, 3000));
        assert_eq!(words[1].start_ms, 3000);
    }
    #[test]
    fn invalid_models_return_errors() {
        for bytes in [vec![], b"GGUF".to_vec(), vec![0; 1024]] {
            assert!(pollster::block_on(Model::from_bytes(bytes, Choice::Cpu)).is_err());
        }
    }
    #[test]
    #[ignore = "requires GPU access and SPEECHWORKS_TEST_MODELS fixtures"]
    fn device_loss_replays_current_phrase_on_cpu() {
        let dir = std::path::PathBuf::from(
            std::env::var("SPEECHWORKS_TEST_MODELS").expect("set fixture directory"),
        );
        let model = pollster::block_on(Model::from_bytes(
            std::fs::read(dir.join("moonshine-tiny-Q8_0.gguf")).unwrap(),
            Choice::Auto,
        ))
        .unwrap();
        assert!(
            matches!(model.device(), Ran::Gpu { .. }),
            "this acceptance test requires a hardware GPU"
        );
        let mut wav = hound::WavReader::open(dir.join("jfk.wav")).unwrap();
        let pcm: Vec<f32> = wav
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32768.0)
            .collect();
        let before = pollster::block_on(model.transcribe(&pcm)).unwrap().text;
        model.model.lock().unwrap().destroy_gpu_for_test();
        let replayed = pollster::block_on(model.transcribe(&pcm)).unwrap().text;
        assert_eq!(replayed, before);
        assert!(
            matches!(model.device(), Ran::Cpu { ref why, .. } if why.starts_with("the GPU failed"))
        );
    }
}
