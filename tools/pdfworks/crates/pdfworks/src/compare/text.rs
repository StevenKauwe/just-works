//! A whole document as it is compared.
use super::page::{self, Glyph, Look, Word};
use super::{figure::Figure, running::Line};
use crate::{Document, Error, Unsearchable};
use rayon::prelude::*;
use std::collections::{BTreeSet, HashSet};
use std::ops::Range;

/// Pixels drawn at once: each takes some 7 bytes.
const MOST_PIXELS: f64 = 80e6;
/// A word broken without a hyphen at the end of a line, such as a web address, is known from this length on, in letters.
const LONG: usize = 20;
/// How far the mean colour over a band of a letter may be off, of 255: this, and as much again as the other divided by the
/// pixels the letter's em was drawn at. Of five fonts at 5 to 30 points, moved by parts of a pixel, the furthest was 41 at
/// 5 points, where this makes 48, then 36 of 41, 30 of 33, 21 of 28, 18 of 24, 12 of 19 and, at 30 points, 10 of 14.
const LOOKS: (f64, f64) = (8.0, 400.0);
/// How far the colours of two numbers may be off, of 255.
const INK: u8 = 8;
/// How much wider letters can be drawn for their size, or how far turned, in parts of their width, and be the same.
const WIDER: f64 = 0.06;
/// How much more may show beside the letters of one of two words, in square ems: this and half of what does. Moved by
/// parts of a pixel, plain words have nothing there at any size from 5 points; underlines and edges of colour were up to
/// 0.4 of themselves off, and more where they come to lie outside the word's box. A dot of one point beside letters of
/// ten is 0.01.
const BESIDE: (f64, f64) = (0.004, 0.5);

pub(super) struct Text {
    pub words: Vec<Word>,
    pub glyphs: Vec<Glyph>,
    pub figures: Vec<Figure>,
    pub pages: Vec<Sheet>,
}

/// What is kept of a page beside what is on it.
pub(super) struct Sheet {
    pub size: (f32, f32),
    pub paper: Option<[u8; 3]>,
    pub unread: BTreeSet<Unsearchable>,
    pub lost: BTreeSet<&'static str>,
}

/// Reads every page, as many at once as `together`.
pub(super) fn read(doc: &Document, drawn: bool, together: usize) -> Result<Text, Error> {
    let mut text = Text {
        words: Vec::new(),
        glyphs: Vec::new(),
        figures: Vec::new(),
        pages: Vec::new(),
    };
    let mut lines = 0;
    let sizes: Vec<f64> = (0..doc.pages())
        .map(|i| doc.size(i).map_or(0.0, page::pixels))
        .collect();
    for some in batches(&sizes, together) {
        let read: Vec<page::Page> = some
            .into_par_iter()
            .map(|i| page::read(doc, i, drawn))
            .collect::<Result<_, _>>()?;
        for page in read {
            let first = text.glyphs.len();
            text.pages.push(Sheet {
                size: page.size,
                paper: page.paper,
                unread: page.unread,
                lost: page.lost,
            });
            text.glyphs.extend(page.glyphs);
            text.figures.extend(page.figures);
            let used = page.words.last().map_or(0, |w| w.line + 1);
            text.words.extend(page.words.into_iter().map(|mut w| {
                w.line += lines;
                w.glyphs = w.glyphs.start + first..w.glyphs.end + first;
                w
            }));
            lines += used;
        }
    }
    Ok(text)
}

/// What can be drawn at once: as many as `together` in a row, and no more than [`MOST_PIXELS`] unless one alone is more.
pub(super) fn batches(pixels: &[f64], together: usize) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut sum = 0.0;
    for (i, n) in pixels.iter().enumerate() {
        sum += n;
        match out.last_mut() {
            Some(last) if last.len() < together && sum <= MOST_PIXELS => last.end = i + 1,
            _ => {
                out.push(i..i + 1);
                sum = *n;
            }
        }
    }
    out
}

/// The words that aren't in running lines, in order.
pub(super) fn body(text: &Text, running: &[Line]) -> Vec<usize> {
    let mut is = vec![true; text.words.len()];
    for line in running {
        is[line.words.clone()].fill(false);
    }
    (0..is.len()).filter(|&i| is[i]).collect()
}

/// Puts the words that were broken at the end of a line together again, where the other document has them whole or broken
/// too: `known` are the words it has.
pub(super) fn mend(text: &mut Text, body: &mut Vec<usize>, known: &HashSet<String>) {
    let mut out: Vec<usize> = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        let first = body[i];
        i += 1;
        out.push(first);
        while let Some(&next) = body.get(i) {
            let (a, b) = (&text.words[first], &text.words[next]);
            if (b.page, b.line) == (a.page, a.line) || text.words[next - 1].line == b.line {
                break;
            }
            let Some((key, shown)) = whole(a, b, known) else {
                break;
            };
            let (page, at, glyphs) = (b.page, b.at, b.glyphs.clone());
            let straight_on = a.glyphs.end == glyphs.start;
            let space = b.space;
            let word = &mut text.words[first];
            (word.key, word.text, word.space) = (key, shown, space);
            word.rest.push((page, at));
            if straight_on {
                word.glyphs.end = glyphs.end;
            }
            i += 1;
        }
    }
    *body = out;
}

/// The word that `a`, at the end of a line, and `b`, at the start of the next, are the halves of: as compared, and as
/// shown.
fn whole(a: &Word, b: &Word, known: &HashSet<String>) -> Option<(String, String)> {
    let soft = a.text.ends_with('\u{AD}');
    let cut = a.key.strip_suffix('-').or(soft.then_some(a.key.as_str()));
    let Some(cut) = cut else {
        let key = format!("{}{}", a.key, b.key);
        let long = key.len() >= LONG && key.chars().count() >= LONG && known.contains(&key);
        return long.then(|| (key, format!("{}{}", a.text, b.text)));
    };
    let letters = cut.chars().next_back().is_some_and(char::is_alphabetic)
        && b.key.chars().next().is_some_and(char::is_alphabetic);
    let text = a
        .text
        .trim_end_matches(['-', '\u{AD}', '\u{2010}', '\u{2011}']);
    let without = (format!("{cut}{}", b.key), format!("{text}{}", b.text));
    let with = (format!("{cut}-{}", b.key), format!("{text}-{}", b.text));
    // Between numbers the hyphen means something, so it stays.
    if !letters {
        return (known.contains(&with.0)).then_some(with);
    }
    [with, without].into_iter().find(|w| known.contains(&w.0))
}

/// How two words that say the same look different.
pub(super) fn looks(
    (old, a): (&Text, &Word),
    (new, b): (&Text, &Word),
    next: bool,
) -> BTreeSet<&'static str> {
    let mut out = BTreeSet::new();
    let (Some(a_shown), Some(b_shown)) = (a.shown, b.shown) else {
        return out;
    };
    if a_shown != b_shown {
        out.insert("shows");
    }
    if (a.size - b.size).abs() > 0.1 + 0.02 * a.size.max(b.size) {
        out.insert("size");
    }
    // Letters drawn another way round, or wider.
    let (x, y) = (a.along.hypot(), b.along.hypot());
    if (x - y).abs() > WIDER * x.max(y) {
        out.insert("size");
    }
    if (a.along / x.max(1e-9) - b.along / y.max(1e-9)).hypot() > WIDER || a.mirrored != b.mirrored {
        out.insert("turned");
    }
    let (x, y) = (&old.glyphs[a.glyphs.clone()], &new.glyphs[b.glyphs.clone()]);
    // A word put together from two lines has lost the hyphen's shape on one side.
    let whole = a.rest.is_empty() && b.rest.is_empty();
    if whole && (x.len() != y.len() || x.iter().zip(y).any(|(x, y)| x.shape != y.shape)) {
        out.insert("shape");
    }
    let most = LOOKS.0 + LOOKS.1 / a.pixels.min(b.pixels).max(1.0);
    let off = |x: &Look, y: &Look| {
        let bands = x.as_flattened().iter().zip(y.as_flattened());
        bands
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .map_or(0.0, f64::from)
            > most
    };
    let marked = |x: f64, y: f64| (x - y).abs() > BESIDE.0 + BESIDE.1 * x.max(y);
    // Two numbers that count pages have other digits, so only what they are filled with can be held against each other.
    if a.key != b.key {
        out.remove("shape");
        let ink = |all: &[Glyph]| all.first().and_then(|g| g.ink);
        let (from, to) = (ink(x), ink(y));
        let one = x.iter().all(|g| g.ink == from) && y.iter().all(|g| g.ink == to);
        let like = match (from, to) {
            (Some(x), Some(y)) => x.iter().zip(y).all(|(x, y)| x.abs_diff(y) <= INK),
            (x, y) => x == y,
        };
        if !one || !like || marked(a.beside, b.beside) {
            out.insert("colour");
        }
        return out;
    }
    // Colours are compared like with like.
    if whole && out.is_empty() {
        let spaces = match (next, &a.space, &b.space) {
            (true, Some(x), Some(y)) => off(&x.0, &y.0) || marked(x.1, y.1),
            _ => false,
        };
        if spaces
            || marked(a.beside, b.beside)
            || x.iter().zip(y).any(|(x, y)| off(&x.look, &y.look))
        {
            out.insert("colour");
        }
    }
    out
}
