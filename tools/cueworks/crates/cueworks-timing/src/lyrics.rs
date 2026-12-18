//! Lyric timing: the songwriter's lines, placed in time by matching them word by word to what a recogniser heard.
//!
//! A recogniser (speechworks, see [`crate::speech`]) hears the song as phrases: a start, an end, the text it
//! made out and when each of its words was heard. Sung words are often misheard, so the lyrics and the heard
//! words are aligned as two sequences (Needleman-Wunsch, with near-miss spellings scoring between a match and a
//! miss). Each lyric word matched to a heard word takes that word's time; a line starts where its first heard
//! word starts and ends where its last heard word ends. Lines nobody heard are placed between their neighbours
//! by word count and get `matched: 0`, so a reader knows they are guesses.

use serde::Deserialize;

use crate::map::{LyricLine, LyricWord};

/// What a recogniser heard: one phrase of the song and its words (`{"start": 1.5, "end": 3.0, "text": "...",
/// "words": [{"start": 1.6, "end": 1.9, "text": "..."}, ...]}` in JSON, as a speechworks transcript has them).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phrase {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub words: Vec<Word>,
}

/// A heard word and when it was sung.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// The lyric lines of a lyrics text: one per non-blank line, without part markers such as `[Chorus]`.
pub fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !(l.starts_with('[') && l.ends_with(']')))
        .map(str::to_string)
        .collect()
}

/// The lines with no times (when there is nothing to align them to).
pub fn untimed(text: &str) -> Vec<LyricLine> {
    lines(text)
        .into_iter()
        .map(|text| LyricLine {
            words: line_words(&text),
            text,
            ..LyricLine::default()
        })
        .collect()
}

/// A line's words as written, untimed.
fn line_words(line: &str) -> Vec<LyricWord> {
    line.split_whitespace()
        .filter(|w| !words(w).is_empty())
        .map(|w| LyricWord {
            text: w.to_string(),
            start: None,
            end: None,
        })
        .collect()
}

/// Lower case, letters and digits only ("Don't!" is "dont").
fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// A heard word, when it was sung, and the mean length of the words of its phrase.
struct Heard {
    word: String,
    start: f64,
    end: f64,
    spacing: f64,
}

/// Time the lyric lines of `text` against the phrases a recogniser heard in a song `duration` s long.
pub fn align(text: &str, phrases: &[Phrase], duration: f64) -> Vec<LyricLine> {
    let lines = lines(text);
    let mut out: Vec<LyricLine> = lines
        .iter()
        .map(|l| LyricLine {
            text: l.clone(),
            words: line_words(l),
            ..LyricLine::default()
        })
        .collect();
    // (line, index of the written word in its line, the word compared); "low-low" is one written word
    let lyric: Vec<(usize, usize, String)> = lines
        .iter()
        .enumerate()
        .flat_map(|(i, l)| {
            l.split_whitespace()
                .filter(|w| !words(w).is_empty())
                .enumerate()
                .map(move |(k, w)| (i, k, words(w).concat()))
        })
        .collect();
    let heard: Vec<Heard> = phrases
        .iter()
        .flat_map(|p| {
            let n = p.words.len().max(1) as f64;
            let spacing = p
                .words
                .iter()
                .map(|w| (w.end - w.start).max(0.0))
                .sum::<f64>()
                / n;
            p.words.iter().map(move |w| Heard {
                word: words(&w.text).concat(),
                start: w.start,
                end: w.end.max(w.start),
                spacing,
            })
        })
        .filter(|h| !h.word.is_empty())
        .collect();
    let keys: Vec<(usize, String)> = lyric.iter().map(|(l, _, w)| (*l, w.clone())).collect();
    let pairs = align_words(&keys, &heard);

    // per line: its first heard word (index in the line, the heard word) and its last heard word's end
    let mut first: Vec<Option<(usize, &Heard)>> = vec![None; lines.len()];
    let mut last_end: Vec<Option<f64>> = vec![None; lines.len()];
    let mut hits = vec![0usize; lines.len()];
    for (li, hi) in pairs {
        let (line, k, _) = lyric[li];
        let h = &heard[hi];
        first[line].get_or_insert((k, h));
        last_end[line] = Some(h.end);
        hits[line] += 1;
        let w = &mut out[line].words[k];
        w.start = Some(round2(h.start));
        w.end = Some(round2(h.end));
    }
    for (i, l) in out.iter_mut().enumerate() {
        l.start = first[i].map(|(k, h)| (h.start - k as f64 * h.spacing).max(0.0));
        l.matched = round2(hits[i] as f64 / l.words.len().max(1) as f64);
    }
    // keep the starts in order: a line never starts before the one above it
    let mut floor = 0.0f64;
    for l in &mut out {
        if let Some(s) = &mut l.start {
            *s = round2(s.max(floor));
            floor = *s;
        }
    }
    // lines nobody heard: placed between their timed neighbours by word count
    let timed: Vec<usize> = (0..out.len()).filter(|&i| out[i].start.is_some()).collect();
    for w in timed.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (ta, tb) = (out[a].start.unwrap_or(0.0), out[b].start.unwrap_or(0.0));
        let total: usize = (a..b).map(|i| out[i].words.len().max(1)).sum();
        let mut acc = 0;
        for i in a + 1..b {
            acc += out[i - 1].words.len().max(1);
            out[i].start = Some(round2(ta + (tb - ta) * acc as f64 / total as f64));
        }
    }
    // each line ends where the next begins, or sooner, when its last heard word ends
    for i in 0..out.len() {
        let Some(start) = out[i].start else { continue };
        let next = out[i + 1..].iter().find_map(|l| l.start);
        let end = match (next, last_end[i]) {
            (Some(n), Some(e)) => n.min(e),
            (Some(n), None) => n,
            (None, Some(e)) => e,
            (None, None) => duration,
        };
        out[i].end = Some(round2(end.max(start)));
    }
    out
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// Global alignment of lyric words and heard words; the pairs (lyric index, heard index) that match well.
fn align_words(lyric: &[(usize, String)], heard: &[Heard]) -> Vec<(usize, usize)> {
    const GAP: f64 = -0.4;
    const GOOD: f64 = 0.6;
    let (n, m) = (lyric.len(), heard.len());
    let score = |i: usize, j: usize| 2.0 * similarity(&lyric[i].1, &heard[j].word) - 1.0;
    let mut d = vec![vec![0.0f64; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = GAP * i as f64;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = GAP * j as f64;
    }
    for i in 1..=n {
        for j in 1..=m {
            d[i][j] = (d[i - 1][j - 1] + score(i - 1, j - 1))
                .max(d[i - 1][j] + GAP)
                .max(d[i][j - 1] + GAP);
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        let s = score(i - 1, j - 1);
        if (d[i][j] - (d[i - 1][j - 1] + s)).abs() < 1e-9 {
            if similarity(&lyric[i - 1].1, &heard[j - 1].word) >= GOOD {
                pairs.push((i - 1, j - 1));
            }
            i -= 1;
            j -= 1;
        } else if (d[i][j] - (d[i - 1][j] + GAP)).abs() < 1e-9 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    pairs.reverse();
    pairs
}

/// 1 for the same word, falling with edit distance to 0.
fn similarity(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 1.0;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut row = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            row[j + 1] = (prev[j] + usize::from(ca != cb))
                .min(prev[j + 1] + 1)
                .min(row[j] + 1);
        }
        prev = row;
    }
    1.0 - prev[b.len()] as f64 / longest as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const LYRICS: &str = "[Verse]\nMorning on the river\nLight along the stone\n\n[Chorus]\nOh, my little lantern\nCarry me back home\nOh, my little lantern\n";

    /// A phrase whose words fill it evenly.
    fn phrase(start: f64, end: f64, text: &str) -> Phrase {
        let n = text.split_whitespace().count() as f64;
        let step = (end - start) / n;
        Phrase {
            start,
            end,
            text: text.into(),
            words: (text.split_whitespace().enumerate())
                .map(|(k, w)| Word {
                    start: start + step * k as f64,
                    end: start + step * (k + 1) as f64,
                    text: w.into(),
                })
                .collect(),
        }
    }

    #[test]
    fn lines_and_words_take_the_heard_words_times() {
        // a held note and a long rest inside one phrase: even spacing would put every word wrong
        let word = |start, end, text: &str| Word {
            start,
            end,
            text: text.into(),
        };
        let heard = [Phrase {
            start: 1.0,
            end: 12.0,
            text: "morning on the river light along the stone".into(),
            words: vec![
                word(1.4, 2.0, "morning"),
                word(2.0, 2.2, "on"),
                word(2.2, 2.4, "the"),
                word(2.4, 5.0, "river"),
                word(9.0, 9.3, "light"),
                word(9.3, 9.7, "along"),
                word(9.7, 9.8, "the"),
                word(9.8, 10.5, "stone"),
            ],
        }];
        let out = align("Morning on the river\nLight along the stone", &heard, 20.0);
        assert_eq!((out[0].start, out[0].end), (Some(1.4), Some(5.0)));
        assert_eq!((out[1].start, out[1].end), (Some(9.0), Some(10.5)));
        let river = &out[0].words[3];
        assert_eq!(
            (river.text.as_str(), river.start, river.end),
            ("river", Some(2.4), Some(5.0))
        );
        assert_eq!(out[1].words[0].text, "Light", "words keep their spelling");
    }

    #[test]
    fn markers_and_blank_lines_are_not_lines() {
        assert_eq!(lines(LYRICS).len(), 5);
        assert!(untimed(LYRICS).iter().all(|l| l.start.is_none()));
    }

    #[test]
    fn misheard_words_still_place_their_lines() {
        let heard = [
            phrase(2.0, 4.0, "morning on the rivers"),
            phrase(4.5, 6.5, "light alone the stone"),
            phrase(10.0, 12.0, "oh my little lantern"),
            phrase(12.5, 14.5, "carry me back home"),
            phrase(20.0, 22.0, "oh my little lanterns"),
        ];
        let out = align(LYRICS, &heard, 30.0);
        let starts: Vec<Option<f64>> = out.iter().map(|l| l.start).collect();
        assert_eq!(
            starts,
            [Some(2.0), Some(4.5), Some(10.0), Some(12.5), Some(20.0)]
        );
        assert_eq!(
            out[0].end,
            Some(4.0),
            "ends with its phrase, not at the next line"
        );
        assert_eq!(out[4].end, Some(22.0));
        assert!(out.iter().all(|l| l.matched >= 0.5), "{out:?}");
    }

    #[test]
    fn unheard_lines_are_placed_between_neighbours_and_marked() {
        // the recogniser missed the second line and the chorus's second line entirely
        let heard = [
            phrase(2.0, 4.0, "morning on the river"),
            phrase(10.0, 12.0, "oh my little lantern"),
            phrase(20.0, 22.0, "oh my little lantern"),
        ];
        let out = align(LYRICS, &heard, 30.0);
        assert_eq!(out[1].matched, 0.0);
        let s1 = out[1].start.expect("interpolated");
        assert!(s1 > 2.0 && s1 < 10.0, "{s1}");
        let s3 = out[3].start.expect("interpolated");
        assert!(s3 > 10.0 && s3 < 20.0, "{s3}");
        // the repeated chorus line goes to the second hearing, not the first
        assert_eq!(out[2].start, Some(10.0));
        assert_eq!(out[4].start, Some(20.0));
    }

    #[test]
    fn nothing_heard_leaves_lines_untimed() {
        let out = align(LYRICS, &[], 30.0);
        assert!(out.iter().all(|l| l.start.is_none() && l.matched == 0.0));
        let noise = [phrase(1.0, 2.0, "zzz qqq")];
        assert!(
            align(LYRICS, &noise, 30.0)
                .iter()
                .all(|l| l.start.is_none())
        );
    }

    #[test]
    fn a_line_heard_mid_way_starts_before_its_first_heard_word() {
        let heard = [phrase(5.0, 7.0, "on the river")];
        let out = align("Morning on the river", &heard, 10.0);
        let s = out[0].start.expect("timed");
        assert!(s < 5.0 && s > 4.0, "{s}");
        assert_eq!(out[0].matched, 0.75);
        assert_eq!(out[0].words[0].start, None, "an unheard word has no time");
    }
}
