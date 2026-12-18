//! Long-form speech: text of any length to one clean recording.
//!
//! 1. **Plan.** Paragraphs (blank lines) and lines without closing punctuation split the text;
//!    each paragraph is phonemized whole, so heteronyms and weak forms see their neighbours. The
//!    words then split into sentences. A sentence too short to sound natural alone joins the next;
//!    one longer than `max_phonemes` splits at its best clause boundary (`;` `:` then `,` `—`, then
//!    before a conjunction), nearest its middle, keeping the punctuation so the voice stays
//!    mid-thought. `[pause]`, `[pause 2s]` or `[pause 400ms]` add a pause of your own.
//! 2. **Render.** Every chunk is spoken with the same voice, speed and noise seed. The voice's
//!    timbre half is taken at a length of at least `STEADY_TIMBRE` phonemes, so short lines do not
//!    drift in colour; its prosody half follows each chunk's length, as Kokoro was trained.
//! 3. **Stitch.** Each chunk's own leading and trailing silence is trimmed (keeping a margin for
//!    soft consonants), its level is matched to the recording's, its edges fade over a few
//!    milliseconds, and exactly the planned pause goes between chunks.

use serde::Serialize;

use crate::g2p::{G2p, Source, Word, is_abbreviation, phoneme_string};
use crate::kokoro::{
    Kokoro, MAX_PHONEMES, Noise, SAMPLE_RATE, SAMPLES_PER_FRAME, Voice, phoneme_id,
};
use crate::{Error, Result};

/// The voice's timbre is taken at no fewer phonemes than this.
const STEADY_TIMBRE: usize = 64;

/// How a recording is paced and joined.
#[derive(Clone, Debug, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    /// 1 is Kokoro's natural pace; 0.8 slower, 1.2 faster.
    pub speed: f32,
    /// Silence between sentences, in milliseconds.
    pub sentence_pause_ms: u32,
    /// Silence between paragraphs.
    pub paragraph_pause_ms: u32,
    /// Silence where a long sentence was split at a clause.
    pub clause_pause_ms: u32,
    /// Silence at the start and the end of the recording.
    pub edge_ms: u32,
    /// A chunk longer than this many phonemes is split at a clause (at most 510).
    pub max_phonemes: usize,
    /// A sentence shorter than this joins the next one in the same paragraph.
    pub min_phonemes: usize,
    /// The vocoder's noise seed: the same seed and text give the same audio.
    pub seed: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            speed: 1.0,
            sentence_pause_ms: 350,
            paragraph_pause_ms: 800,
            clause_pause_ms: 120,
            edge_ms: 150,
            max_phonemes: 300,
            min_phonemes: 24,
            seed: 7,
        }
    }
}

/// What follows a chunk.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Break {
    Clause,
    Sentence,
    Paragraph,
    /// A `[pause …]` you wrote, in milliseconds.
    Pause(u32),
    End,
}

/// One call to Kokoro.
#[derive(Clone, Debug, Serialize)]
pub struct Chunk {
    pub text: String,
    pub phonemes: String,
    #[serde(skip)]
    pub words: Vec<Word>,
    pub then: Break,
}

/// The planned chunks, and the words a person may want to check.
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub chunks: Vec<Chunk>,
    /// Words no dictionary had: guessed by the fallback model or spelled out. Give them a
    /// pronunciation in your lexicon or inline if they sound wrong.
    pub unsure: Vec<UnsureWord>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UnsureWord {
    pub text: String,
    pub phonemes: String,
    pub source: Source,
}

/// A voice by name, or a mix: `af_heart`, or `af_heart:0.7,am_michael:0.3` (weights need not
/// sum to one). Returns the names and their weights.
pub fn voice_parts(spec: &str) -> Result<Vec<(String, f32)>> {
    let parts = spec
        .split(',')
        .map(|part| {
            let (name, weight) = match part.trim().split_once(':') {
                Some((name, w)) => (
                    name.trim(),
                    w.trim()
                        .parse::<f32>()
                        .map_err(|_| Error::Input(format!("voice weight {w:?} is not a number")))?,
                ),
                None => (part.trim(), 1.0),
            };
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(Error::Input(format!("{name:?} is not a voice name")));
            }
            if !(weight.is_finite() && weight > 0.0) {
                return Err(Error::Input(format!(
                    "the weight of {name} must be above 0"
                )));
            }
            Ok((name.to_string(), weight))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(parts)
}

const CLOSERS: &[&str] = &[")", "”", "\""];
const CONJUNCTIONS: &[&str] = &[
    "and", "but", "or", "so", "because", "which", "while", "although", "though", "whereas",
    "unless", "until", "since", "when", "where", "that", "who", "if", "then",
];

/// Split `text` into chunks Kokoro speaks well.
pub fn plan(g2p: &G2p, text: &str, opts: &Options) -> Result<Plan> {
    let max = opts.max_phonemes.clamp(32, MAX_PHONEMES);
    let mut chunks: Vec<Chunk> = Vec::new();
    for (block, then) in blocks(text) {
        let words = g2p.phonemize(&block);
        let mut sentences = sentences(words);
        // Short sentences ride along with the next one.
        let mut merged: Vec<Vec<Word>> = Vec::new();
        let mut carry: Vec<Word> = Vec::new();
        for s in sentences.drain(..) {
            carry.extend(s);
            if phoneme_len(&carry) >= opts.min_phonemes {
                merged.push(std::mem::take(&mut carry));
            }
        }
        if !carry.is_empty() {
            match merged.last_mut() {
                Some(last) if phoneme_len(last) + phoneme_len(&carry) <= max => last.extend(carry),
                _ => merged.push(carry),
            }
        }
        let n = merged.len();
        for (i, sentence) in merged.into_iter().enumerate() {
            let pieces = split_long(sentence, max);
            let m = pieces.len();
            for (j, words) in pieces.into_iter().enumerate() {
                let phonemes = phoneme_string(&words);
                if phonemes.chars().all(|c| !c.is_alphabetic()) {
                    continue;
                }
                let text = words
                    .iter()
                    .map(|w| {
                        if w.whitespace {
                            format!("{} ", w.text)
                        } else {
                            w.text.clone()
                        }
                    })
                    .collect::<String>()
                    .trim()
                    .to_string();
                let brk = if j + 1 < m {
                    Break::Clause
                } else if i + 1 < n {
                    Break::Sentence
                } else {
                    then
                };
                chunks.push(Chunk {
                    text,
                    phonemes,
                    words,
                    then: brk,
                });
            }
        }
        // A block that ended without speech still keeps its pause.
        if let Some(last) = chunks.last_mut()
            && n == 0
        {
            last.then = stronger(last.then, then);
        }
    }
    if let Some(last) = chunks.last_mut() {
        last.then = Break::End;
    }
    let mut unsure: Vec<UnsureWord> = Vec::new();
    for w in chunks.iter().flat_map(|c| &c.words) {
        if matches!(w.source, Source::Guessed | Source::Spelled)
            && !unsure.iter().any(|u| u.text == w.text)
        {
            unsure.push(UnsureWord {
                text: w.text.clone(),
                phonemes: w.phonemes.clone(),
                source: w.source,
            });
        }
    }
    Ok(Plan { chunks, unsure })
}

fn stronger(a: Break, b: Break) -> Break {
    let rank = |x: Break| match x {
        Break::Clause => 0,
        Break::Sentence => 1,
        Break::Paragraph => 2,
        Break::Pause(_) => 3,
        Break::End => 4,
    };
    if rank(b) > rank(a) { b } else { a }
}

fn phoneme_len(words: &[Word]) -> usize {
    phoneme_string(words).chars().count()
}

/// Text blocks with the break that follows each: paragraphs, unpunctuated lines (headings,
/// list items, verse) and `[pause …]` marks.
fn blocks(text: &str) -> Vec<(String, Break)> {
    let mut out: Vec<(String, Break)> = Vec::new();
    let text = text.replace("\r\n", "\n");
    let paragraphs: Vec<&str> = text.split("\n\n").collect();
    for (pi, para) in paragraphs.iter().enumerate() {
        let lines: Vec<&str> = para
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let mut current = String::new();
        for (li, line) in lines.iter().enumerate() {
            let last_line = li + 1 == lines.len();
            // Explicit pauses split the line.
            let mut rest = *line;
            while let Some(start) = rest.find("[pause") {
                let Some(len) = rest[start..].find(']') else {
                    break;
                };
                let spec = rest[start + 6..start + len].trim();
                let ms = parse_pause(spec);
                current.push_str(&rest[..start]);
                out.push((std::mem::take(&mut current), Break::Pause(ms)));
                rest = &rest[start + len + 1..];
            }
            if !current.is_empty() && !current.ends_with(' ') {
                current.push(' ');
            }
            current.push_str(rest);
            let ends_open = !line
                .trim_end_matches(|c| CLOSERS.iter().any(|q| q.starts_with(c)))
                .ends_with(['.', '!', '?', '…', ':', ';', ',']);
            if last_line {
                let brk = if pi + 1 < paragraphs.len() {
                    Break::Paragraph
                } else {
                    Break::End
                };
                out.push((std::mem::take(&mut current), brk));
            } else if ends_open {
                out.push((std::mem::take(&mut current), Break::Sentence));
            }
        }
        if !current.trim().is_empty() {
            out.push((current, Break::Paragraph));
        }
    }
    out.retain(|(t, b)| !t.trim().is_empty() || matches!(b, Break::Pause(_)));
    out
}

/// `2s`, `1.5s`, `400ms` or nothing (half a second).
fn parse_pause(spec: &str) -> u32 {
    let spec = spec.trim();
    if let Some(ms) = spec.strip_suffix("ms") {
        ms.trim().parse::<f32>().map_or(500, |v| v.max(0.0) as u32)
    } else if let Some(s) = spec.strip_suffix('s') {
        s.trim()
            .parse::<f32>()
            .map_or(500, |v| (v.max(0.0) * 1000.0) as u32)
    } else {
        500
    }
}

/// Split after sentence-ending punctuation (and any closing quote or bracket after it).
fn sentences(words: Vec<Word>) -> Vec<Vec<Word>> {
    let mut out = Vec::new();
    let mut cur: Vec<Word> = Vec::new();
    let mut ending = false;
    for w in words {
        if ending && !(w.is_punctuation() && CLOSERS.contains(&w.phonemes.as_str())) {
            out.push(std::mem::take(&mut cur));
            ending = false;
        }
        let ends = w.is_punctuation() && matches!(w.phonemes.as_str(), "." | "!" | "?" | "…")
            || (!w.is_punctuation() && w.text.ends_with('.') && !is_abbreviation(&w.text));
        cur.push(w);
        if ends {
            ending = true;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Split a sentence longer than `max` phonemes at its best clause boundary, recursively.
fn split_long(words: Vec<Word>, max: usize) -> Vec<Vec<Word>> {
    if phoneme_len(&words) <= max || words.len() < 2 {
        return vec![words];
    }
    let total = phoneme_len(&words);
    // Candidate cut points: after index i. Strength 0 is best.
    let strength = |i: usize| -> Option<u8> {
        let w = &words[i];
        if w.is_punctuation() {
            return match w.phonemes.as_str() {
                ";" | ":" => Some(0),
                "," | "—" => Some(1),
                _ => None,
            };
        }
        let next = words.get(i + 1)?;
        if !next.is_punctuation() && CONJUNCTIONS.contains(&next.text.to_lowercase().as_str()) {
            return Some(2);
        }
        Some(3)
    };
    let mut best: Option<(u8, usize, usize)> = None;
    let mut before = 0;
    for (i, word) in words.iter().enumerate().take(words.len() - 1) {
        before += word.phonemes.chars().count() + usize::from(word.whitespace);
        let after = total.saturating_sub(before);
        if before < 16 || after < 16 {
            continue;
        }
        if let Some(s) = strength(i) {
            let off_centre = before.abs_diff(total / 2);
            // Prefer stronger boundaries unless they leave a piece over the limit.
            let fits = before <= max && after <= max;
            let key = (if fits { s } else { s + 4 }, off_centre, i);
            if best.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
                best = Some(key);
            }
        }
    }
    let Some((_, _, cut)) = best else {
        return vec![words];
    };
    let mut left = words;
    let right = left.split_off(cut + 1);
    let mut out = split_long(left, max);
    out.extend(split_long(right, max));
    out
}

/// A spoken recording.
#[derive(Clone, Debug, Serialize)]
pub struct Speech {
    #[serde(skip)]
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub seconds: f32,
    pub chunks: Vec<ChunkTiming>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChunkTiming {
    pub text: String,
    pub phonemes: String,
    pub start: f32,
    pub end: f32,
    pub words: Vec<WordTiming>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WordTiming {
    pub text: String,
    pub start: f32,
    pub end: f32,
}

/// Speak a plan. `progress(done, total)` is called after every chunk.
pub async fn render(
    model: &Kokoro,
    voice: &Voice,
    plan: &Plan,
    opts: &Options,
    mut progress: impl FnMut(usize, usize),
) -> Result<Speech> {
    if !(0.25..=4.0).contains(&opts.speed) {
        return Err(Error::Input("speed goes from 0.25 to 4".into()));
    }
    let rate = SAMPLE_RATE as f32;
    let ms = |m: u32| (m as f32 / 1000.0 * rate) as usize;
    let mut noise = Noise::new(opts.seed);
    let mut rendered = Vec::with_capacity(plan.chunks.len());
    for (i, chunk) in plan.chunks.iter().enumerate() {
        let ids: Vec<i64> = chunk.phonemes.chars().filter_map(phoneme_id).collect();
        let n = chunk.phonemes.chars().count();
        let mut style = voice.style(n).to_owned();
        let steady = voice.style(n.max(STEADY_TIMBRE));
        style
            .slice_axis_mut(ndarray::Axis(0), ndarray::Slice::from(..128))
            .assign(&steady.slice_axis(ndarray::Axis(0), ndarray::Slice::from(..128)));
        let out = model
            .synthesize(&ids, style.view(), opts.speed, &mut noise)
            .await?;
        let (start, end) = speech_bounds(&out.audio);
        let words = word_times(chunk, &out.durations, start);
        rendered.push((out.audio[start..end].to_vec(), words));
        progress(i + 1, plan.chunks.len());
    }
    // Match every chunk's level to the median, within ±3 dB, so the recording sounds even.
    let levels: Vec<f32> = rendered.iter().map(|(a, _)| rms(a)).collect();
    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let mut samples = vec![0.0; ms(opts.edge_ms)];
    let mut timings = Vec::new();
    for ((i, (audio, words)), level) in rendered.into_iter().enumerate().zip(levels) {
        let gain = if level > 0.0 {
            (median / level).clamp(0.71, 1.41)
        } else {
            1.0
        };
        let offset = samples.len();
        let fade = ms(5).min(audio.len() / 2);
        for (k, &v) in audio.iter().enumerate() {
            let edge = k.min(audio.len() - 1 - k);
            let f = if edge < fade {
                edge as f32 / fade as f32
            } else {
                1.0
            };
            samples.push(v * gain * f);
        }
        let t = |s: usize| s as f32 / rate;
        let chunk = &plan.chunks[i];
        timings.push(ChunkTiming {
            text: chunk.text.clone(),
            phonemes: chunk.phonemes.clone(),
            start: t(offset),
            end: t(samples.len()),
            words: words
                .into_iter()
                .map(|(text, a, b)| WordTiming {
                    text,
                    start: t(offset + a),
                    end: t(offset + b.min(audio.len())),
                })
                .collect(),
        });
        let pause = match chunk.then {
            Break::Clause => opts.clause_pause_ms,
            Break::Sentence => opts.sentence_pause_ms,
            Break::Paragraph => opts.paragraph_pause_ms,
            Break::Pause(p) => p,
            Break::End => opts.edge_ms,
        };
        samples.resize(samples.len() + ms(pause), 0.0);
    }
    let peak = samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak > 0.98 {
        samples.iter_mut().for_each(|v| *v *= 0.98 / peak);
    }
    Ok(Speech {
        seconds: samples.len() as f32 / rate,
        samples,
        sample_rate: SAMPLE_RATE,
        chunks: timings,
    })
}

fn rms(a: &[f32]) -> f32 {
    if a.is_empty() {
        return 0.0;
    }
    (a.iter().map(|v| v * v).sum::<f32>() / a.len() as f32).sqrt()
}

/// The span of `audio` that holds speech: from 40 ms before the first 10 ms window above
/// -40 dB of the peak to 80 ms after the last (fricatives and releases fade slowly).
fn speech_bounds(audio: &[f32]) -> (usize, usize) {
    let win = (SAMPLE_RATE / 100) as usize;
    let peak = audio.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak == 0.0 || audio.len() < win {
        return (0, audio.len());
    }
    let floor = peak * 0.01;
    let loud: Vec<bool> = audio
        .chunks(win)
        .map(|w| w.iter().fold(0.0f32, |m, v| m.max(v.abs())) > floor)
        .collect();
    let first = loud.iter().position(|&l| l).unwrap_or(0);
    let last = loud.iter().rposition(|&l| l).unwrap_or(loud.len() - 1);
    let start = (first * win).saturating_sub(4 * win);
    let end = ((last + 1) * win + 8 * win).min(audio.len());
    (start, end)
}

/// Each word's span in the chunk's audio (after trimming `trim` samples), from the predicted
/// duration of every phoneme: `durations[0]` is the start token, then one per phoneme Kokoro
/// knows, in the order `phoneme_string` wrote them.
fn word_times(chunk: &Chunk, durations: &[usize], trim: usize) -> Vec<(String, usize, usize)> {
    let mut at = durations.first().copied().unwrap_or(0) * SAMPLES_PER_FRAME;
    let mut next = 1;
    let mut step = |c: char, at: &mut usize| {
        if phoneme_id(c).is_some() {
            *at += durations.get(next).copied().unwrap_or(0) * SAMPLES_PER_FRAME;
            next += 1;
        }
    };
    let mut out = Vec::new();
    for w in &chunk.words {
        if w.phonemes.is_empty() {
            continue;
        }
        let begin = at;
        w.phonemes.chars().for_each(|c| step(c, &mut at));
        if !w.is_punctuation() {
            out.push((
                w.text.clone(),
                begin.saturating_sub(trim),
                at.saturating_sub(trim),
            ));
        }
        if w.whitespace {
            step(' ', &mut at);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, ps: &str, punct: bool) -> Word {
        Word {
            text: text.into(),
            phonemes: ps.into(),
            whitespace: !punct,
            source: if punct {
                Source::Punctuation
            } else {
                Source::Lexicon
            },
        }
    }

    #[test]
    fn voice_specs() {
        assert_eq!(voice_parts("af_heart").unwrap(), [("af_heart".into(), 1.0)]);
        assert_eq!(
            voice_parts("af_heart:0.7, am_michael:0.3").unwrap(),
            [("af_heart".into(), 0.7), ("am_michael".into(), 0.3)]
        );
        assert!(voice_parts("af_heart:0").is_err());
        assert!(voice_parts("../x").is_err());
        assert!(voice_parts("a:b").is_err());
    }

    #[test]
    fn blocks_follow_paragraphs_lines_and_pauses() {
        let b = blocks("Title\nFirst line. Second.\n\nNext para [pause 2s] after.");
        let got: Vec<(&str, Break)> = b.iter().map(|(t, b)| (t.trim(), *b)).collect();
        assert_eq!(
            got,
            [
                ("Title", Break::Sentence),
                ("First line. Second.", Break::Paragraph),
                ("Next para", Break::Pause(2000)),
                ("after.", Break::End),
            ]
        );
        assert_eq!(parse_pause("400ms"), 400);
        assert_eq!(parse_pause(""), 500);
    }

    #[test]
    fn sentences_keep_closing_quotes() {
        let words = vec![
            w("“", "“", true),
            w("Hi", "hˈI", false),
            w(".", ".", true),
            w("”", "”", true),
            w("Bye", "bˈI", false),
            w(".", ".", true),
        ];
        let s = sentences(words);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].len(), 4);
    }

    #[test]
    fn long_sentences_split_at_clauses() {
        let mut words = Vec::new();
        for i in 0..20 {
            words.push(w("word", "wˈɜɹd", false));
            if i == 9 {
                words.push(w(",", ",", true));
            }
        }
        let parts = split_long(words, 80);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].last().map(|w| w.phonemes.as_str()), Some(","));
    }
}
