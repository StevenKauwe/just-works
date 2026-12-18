//! Audio in, timing map out.
//!
//! [`decode`] turns an audio file (AAC in MP4/M4A, MP3, WAV, FLAC) into mono samples at [`RATE`]; [`analyze`]
//! finds the onsets, the tempo and the beats, the bars, the sections and the loudness, and returns a
//! [`TimingMap`]: plain data (JSON through serde) that a film reads to keep time with its song. Lyric lines are
//! timed by [`lyrics::align`] from a recogniser's phrases (with the `speech` feature, [`speech::recognise`] runs
//! speechworks on the song). Everything here is pure Rust and builds for `wasm32-unknown-unknown`.

mod analysis;
mod decode;
pub mod lyrics;
mod map;
#[cfg(feature = "speech")]
pub mod speech;
pub mod synth;

pub use analysis::{Options, analyze};
pub use decode::{Decoded, decode, to_analysis_rate};
pub use map::{Curve, LyricLine, LyricWord, Section, Tempo, TimingMap, Window};

/// The sample rate every analysis runs at (and speechworks' recogniser expects).
pub const RATE: u32 = speechworks::SAMPLE_RATE as u32;
