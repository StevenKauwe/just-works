//! The stretch of a page to show under a result.
use crate::words::{Word, words};
use serde::Serialize;
use std::collections::HashMap;

/// How many words a snippet has, at most.
const WORDS: usize = 30;
/// How many of them come before the first match, where the text has them.
const BEFORE: usize = 5;

/// A piece of a snippet. Show it as text, never as HTML: a page's text may well hold a `<`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub text: String,
    /// Whether it is a word that matches the query.
    pub hit: bool,
}

/// The 30 words of `text` that show the most different words of the query, then the most matches, then come first.
/// `marks` holds the terms that match, each with the query's words it stands for, a bit each. Runs of white space
/// become one space, and "…" stands where the text goes on.
pub fn snippet(text: &str, marks: &HashMap<&str, u32>) -> Vec<Part> {
    let words: Vec<Word> = words(text).collect();
    let hits: Vec<u32> = words
        .iter()
        .map(|w| marks.get(w.term.as_str()).copied().unwrap_or(0))
        .collect();

    let mut start = 0;
    let mut best = (0, 0);
    for first in (0..hits.len()).filter(|&i| hits[i] != 0) {
        let from = first
            .saturating_sub(BEFORE)
            .min(hits.len().saturating_sub(WORDS));
        let window = &hits[from..hits.len().min(from + WORDS)];
        let different = window.iter().fold(0_u32, |all, hit| all | hit).count_ones();
        let score = (different, window.iter().filter(|&&hit| hit != 0).count());
        if score > best {
            (start, best) = (from, score);
        }
    }
    let end = words.len().min(start + WORDS);

    let mut parts = Parts(Vec::new());
    let mut at = 0;
    if start > 0 {
        parts.push("… ", false);
        at = words[start].start;
    }
    for (word, &hit) in words[start..end].iter().zip(&hits[start..end]) {
        parts.push(&text[at..word.start], false);
        parts.push(&text[word.start..word.end], hit != 0);
        at = word.end;
    }
    if end < words.len() {
        parts.push(" …", false);
    } else {
        parts.push(text[at..].trim_end(), false);
    }
    parts.0
}

struct Parts(Vec<Part>);

impl Parts {
    /// Add `text`, its white space made single spaces, to the last part if that is of the same sort.
    fn push(&mut self, text: &str, hit: bool) {
        // At the very start, as after a space, white space adds nothing.
        let mut spaced = self.0.last().is_none_or(|p| p.text.ends_with(' '));
        let mut clean = String::with_capacity(text.len());
        for c in text.chars() {
            if !c.is_whitespace() {
                clean.push(c);
            } else if !spaced {
                clean.push(' ');
            }
            spaced = c.is_whitespace();
        }
        match self.0.last_mut() {
            _ if clean.is_empty() => {}
            Some(last) if last.hit == hit => last.text.push_str(&clean),
            _ => self.0.push(Part { text: clean, hit }),
        }
    }
}
