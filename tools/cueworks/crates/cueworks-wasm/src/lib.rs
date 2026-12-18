//! cueworks in a browser, every call plain JSON and bytes:
//!
//! - `analyze(bytes, options_json)`: an audio file's bytes (m4a, mp3, wav, flac, ogg, webm) decoded and analysed
//!   into its timing map, as JSON. The options are any of `{"min_bpm": 60, "max_bpm": 200, "meter": 4}`.
//! - `align_lyrics(timing_json, lyrics, phrases_json)`: the timing map with its lyric lines timed against what a
//!   recogniser heard (`[{"start": 1.5, "end": 3.0, "text": "...", "words": [{"start": 1.6, "end": 1.9, "text":
//!   "..."}]}]`, as speechworks' `Recognizer.transcribeLong` gives it), every lyric word timed.
//! - `render_frame(timing_json, t, width, height)`: the built-in `pulse` film (the starter film `cueworks new`
//!   writes) painted at song time `t` to the given timing, as RGBA bytes.
//!
//! The functions below are the same calls for Rust; the `browser` module binds them for JavaScript.

use std::ops::Deref;
use std::sync::Mutex;

use cueworks_timing::{Options, TimingMap, lyrics};

/// The starter film's shots (the same file `cueworks new` puts in a new film), painting to [`TIMING`].
#[path = "../../../template/film/src/shots.rs"]
mod shots;

/// The timing map of the song a film paints to: the one `render_frame` was last given.
static TIMING: Timing = Timing;

/// The last timing map `render_frame` was given, as JSON and parsed. A film's shots are plain functions that read
/// a `'static` timing map, so each different map is kept for the life of the module (a few kB to a few hundred).
/// One film paints at a time: in a browser the module has one thread.
static CURRENT: Mutex<Option<(String, &'static TimingMap)>> = Mutex::new(None);

struct Timing;

impl Deref for Timing {
    type Target = TimingMap;
    fn deref(&self) -> &TimingMap {
        let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        current
            .as_ref()
            .map(|(_, map)| *map)
            .expect("render_frame sets the timing before the film reads it")
    }
}

/// An audio file's timing map, as JSON.
pub fn analyze(bytes: Vec<u8>, options_json: &str) -> Result<String, String> {
    let options: Options = if options_json.trim().is_empty() {
        Options::default()
    } else {
        serde_json::from_str(options_json).map_err(|e| format!("options: {e}"))?
    };
    options.check()?;
    let decoded = cueworks_timing::decode(bytes, None)?;
    let pcm = cueworks_timing::to_analysis_rate(&decoded)?;
    Ok(cueworks_timing::analyze(&pcm, &options).to_json())
}

/// The timing map with the lyric lines of `lyrics` (one per line) timed against a recogniser's phrases.
pub fn align_lyrics(timing_json: &str, lyrics: &str, phrases_json: &str) -> Result<String, String> {
    let mut map = TimingMap::from_json(timing_json)?;
    let phrases: Vec<lyrics::Phrase> =
        serde_json::from_str(phrases_json).map_err(|e| format!("phrases: {e}"))?;
    map.lyrics = lyrics::align(lyrics, &phrases, map.duration);
    Ok(map.to_json())
}

/// The pulse film at song time `t`, painted to `timing_json`, as `width` x `height` RGBA.
pub fn render_frame(timing_json: &str, t: f64, width: u32, height: u32) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width > 3840 || height > 2160 {
        return Err(format!(
            "a frame is 1x1 to 3840x2160 pixels, not {width}x{height}"
        ));
    }
    if !t.is_finite() {
        return Err(format!("t is a time in seconds, not {t}"));
    }
    {
        let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        if current.as_ref().is_none_or(|(json, _)| json != timing_json) {
            let map = TimingMap::from_json(timing_json)?;
            *current = Some((timing_json.to_string(), Box::leak(Box::new(map))));
        }
    }
    let film = shots::film("Pulse", "");
    film.check()?;
    let rgb = cueworks::render_at(&film, t, width, height);
    let mut rgba = Vec::with_capacity(rgb.len() / 3 * 4);
    for p in rgb.pixels() {
        rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
    }
    Ok(rgba)
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use wasm_bindgen::prelude::*;

    /// An audio file's timing map, as JSON.
    #[wasm_bindgen]
    pub fn analyze(bytes: Vec<u8>, options_json: &str) -> Result<String, JsError> {
        super::analyze(bytes, options_json).map_err(|e| JsError::new(&e))
    }

    /// The timing map with its lyric lines timed against a recogniser's phrases (JSON).
    #[wasm_bindgen]
    pub fn align_lyrics(
        timing_json: &str,
        lyrics: &str,
        phrases_json: &str,
    ) -> Result<String, JsError> {
        super::align_lyrics(timing_json, lyrics, phrases_json).map_err(|e| JsError::new(&e))
    }

    /// The pulse film at song time `t`, as RGBA bytes (`new ImageData(new Uint8ClampedArray(px.buffer), w, h)`).
    #[wasm_bindgen]
    pub fn render_frame(
        timing_json: &str,
        t: f64,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, JsError> {
        super::render_frame(timing_json, t, width, height).map_err(|e| JsError::new(&e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cueworks_timing::synth::{self, Part};

    fn timing() -> TimingMap {
        let song = synth::song(120.0, &[Part::A, Part::B], 8.0, 0.0, 1);
        cueworks_timing::analyze(&song, &Options::default())
    }

    #[test]
    fn lyrics_are_timed_from_phrases() {
        let phrases = r#"[{"start": 1.0, "end": 2.0, "text": "la la", "words": [{"start": 1.0, "end": 1.5, "text": "la"},
                                                                    {"start": 1.5, "end": 2.0, "text": "la"}]},
                          {"start": 4.0, "end": 5.5, "text": "turn", "words": [{"start": 4.0, "end": 5.5, "text": "turn"}]}]"#;
        let map = TimingMap::from_json(
            &align_lyrics(&timing().to_json(), "[Intro]\nla la\nturn\n", phrases).expect("aligned"),
        )
        .expect("a timing map");
        let starts: Vec<_> = map.lyrics.iter().map(|l| l.start).collect();
        assert_eq!(starts, [Some(1.0), Some(4.0)]);
        assert!(align_lyrics(&map.to_json(), "x", "[{}]").is_err());
    }

    #[test]
    fn bad_options_and_audio_are_refused() {
        assert!(analyze(Vec::new(), r#"{"min_bpm": 200, "max_bpm": 100}"#).is_err());
        assert!(analyze(Vec::new(), r#"{"bpm": 100}"#).is_err());
        assert!(analyze(b"not audio".to_vec(), "").is_err());
    }

    #[test]
    fn frames_follow_the_timing_they_are_given() {
        let map = timing();
        // half a second in (after each section's opening flash), in the first section and in the second, which has
        // its own colour
        let px = render_frame(&map.to_json(), 0.5, 32, 18).expect("a frame");
        assert_eq!(px.len(), 32 * 18 * 4);
        assert!(render_frame("{}", 0.5, 32, 18).is_err());
        assert!(render_frame(&map.to_json(), 0.5, 0, 18).is_err());
        let later =
            render_frame(&map.to_json(), map.sections[1].start + 0.5, 32, 18).expect("a frame");
        assert!(px != later, "the second section looks like the first");
    }
}
