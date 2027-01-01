//! One page as it is compared: its words, each with how its letters look, and its figures, which are everything else
//! that shows. Nothing of the size of the page's pixels is kept.
use super::figure::{self, Figure};
use crate::pixels::{self, Inked, Pixels};
use crate::text::{self, Drawn, Gap, Ink, Placed};
use crate::{Document, Error, Unsearchable};
use hayro::hayro_interpret::TransformExt;
use hayro::kurbo::{Affine, Point, Rect, Shape, Vec2};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;

/// Pages are drawn at this many pixels to the inch.
pub(super) const DPI: f64 = 144.0;
/// The bands a letter's look is taken in, in ems up from the baseline: where an underline goes, the bottom of a letter,
/// its middle, where a line through it goes too, and the top of a large one. Few letters end at an edge between two.
const BANDS: [(f64, f64); 4] = [(-0.25, -0.04), (-0.04, 0.2), (0.2, 0.58), (0.58, 0.95)];
/// Two words on a line this many ems apart or less have a space between them, which has a look too.
const SPACE: f64 = 3.0;

const NO_SIZE: &str = "how the page looks: it has no usable size";

/// The mean colour of each of the [`BANDS`].
pub(super) type Look = [[u8; 3]; BANDS.len()];

pub(super) struct Page {
    /// In points.
    pub size: (f32, f32),
    pub words: Vec<Word>,
    pub glyphs: Vec<Glyph>,
    pub figures: Vec<Figure>,
    /// The colour most of it has where there are no words, if it was drawn.
    pub paper: Option<[u8; 3]>,
    /// What can show words that can't be read here.
    pub unread: BTreeSet<Unsearchable>,
    /// What couldn't be compared at all.
    pub lost: BTreeSet<&'static str>,
}

pub(super) struct Word {
    /// As it is shown in the report.
    pub text: String,
    /// As it is compared: without what doesn't show, and with the shape of every letter that has no character.
    pub key: String,
    pub page: usize,
    /// The line it is on, counted from the top of the document in the order drawn.
    pub line: usize,
    /// In points from the page's top left corner.
    pub at: Rect,
    /// Where the rest of it is, if it was broken at the end of a line: a page and a place.
    pub rest: Vec<(usize, Rect)>,
    /// Font size in points, and in the pixels it was drawn at.
    pub size: f64,
    pub pixels: f64,
    /// Which way its letters go on the page, as long as they are wide for their size.
    pub along: Vec2,
    pub mirrored: bool,
    /// Which of the document's glyphs.
    pub glyphs: Range<usize>,
    /// Whether most of its letters can be seen on the page. Unknown if the page wasn't drawn.
    pub shown: Option<bool>,
    /// How much shows around its letters that isn't theirs, such as an underline or a dot: in square ems of black on
    /// white.
    pub beside: f64,
    /// The look of the space after it, if the next word is on the same line and both show, and what shows in it.
    pub space: Option<(Look, f64)>,
}

#[derive(Clone, Copy)]
pub(super) struct Glyph {
    pub shape: u64,
    pub look: Look,
    /// The colour it is filled with, if it is simply filled.
    pub ink: Option<[u8; 3]>,
}

/// How many pixels a page of `size` points is drawn with.
pub(super) fn pixels(size: (f32, f32)) -> f64 {
    let scale = pixels::scale(size, DPI);
    f64::from(size.0) * scale * f64::from(size.1) * scale
}

/// Reads page `index`; `drawn` is false if it is to be read without being drawn.
pub(super) fn read(doc: &Document, index: usize, drawn: bool) -> Result<Page, Error> {
    let page = doc.page(index)?;
    let mut out = Page {
        size: (0.0, 0.0),
        words: Vec::new(),
        glyphs: Vec::new(),
        figures: Vec::new(),
        paper: None,
        unread: BTreeSet::new(),
        lost: BTreeSet::new(),
    };
    // hayro has a size for a page that says it has none, and then draws nothing on it.
    let says = page.intersected_crop_box();
    let usable = says.width() >= 1.0 && says.height() >= 1.0;
    let Ok(size) = doc.size(index) else {
        out.lost.insert(NO_SIZE);
        return Ok(out);
    };
    out.size = size;
    let scale = pixels::scale(size, DPI);
    if scale < 1.0 {
        out.lost
            .insert("what is small: the page is too large to draw at its size");
    }
    let small = !usable || f64::from(size.0.min(size.1)) * scale < 1.0;
    let to_pixels = Affine::scale(scale) * page.initial_transform(true).to_kurbo();
    let xref = doc.pdf.xref();
    let Drawn {
        mut glyphs,
        unsearchable,
        ..
    } = match drawn {
        true => text::read_shapes(page, xref, to_pixels),
        false => text::read(page, xref, to_pixels),
    };
    out.unread = unsearchable;
    for g in &mut glyphs {
        if let Ink::Filled(outline, _) = &mut g.ink {
            *outline = pixels::straight(outline);
        }
    }
    let picture = if drawn && !small {
        let (picture, lost) = pixels::draw(page, scale);
        out.lost.extend(lost);
        Some(picture)
    } else {
        out.lost.insert(if drawn {
            NO_SIZE
        } else {
            "how pages look: a picture in the file asks for too much memory"
        });
        None
    };

    words(&glyphs, picture.as_ref(), index, &mut out);
    if let Some(picture) = picture {
        let holes = holes(&glyphs, &mut out);
        let (paper, figures) = figure::find(&picture, &holes, index, scale);
        out.paper = Some(paper);
        out.figures = figures;
    }
    for word in &mut out.words {
        word.at = word.at.scale_from_origin(1.0 / scale);
        word.size /= scale;
    }
    Ok(out)
}

/// Joins the glyphs into words, in pixels.
fn words(glyphs: &[Placed], picture: Option<&Pixels>, page: usize, out: &mut Page) {
    let mut last: Option<&Placed> = None;
    let mut line = 0;
    let mut open = false;
    let mut seen = 0;
    for g in glyphs {
        if !(g.start.is_finite() && g.end.is_finite() && g.up.is_finite()) {
            out.lost.insert("text with no usable place");
            continue;
        }
        let blank = g.text.trim().is_empty();
        if blank && matches!(g.ink, Ink::None) {
            open = false;
            continue;
        }
        let key = key(g, blank);
        if key.is_empty() {
            continue;
        }
        let gap = last.map_or(Gap::Line, |p| text::gap(p, g));
        line += usize::from(gap == Gap::Line && last.is_some());
        let alone = |g: &Placed| g.text.chars().any(unspaced);
        let joined = open && gap == Gap::None && !alone(g) && !last.is_some_and(alone);
        let shown = picture.map(|p| shows(p, g));
        let em = g.up.hypot();
        let number = out.glyphs.len();
        out.glyphs.push(Glyph {
            shape: g.shape,
            look: picture.map_or(Look::default(), |p| look(p, g.start, g.end - g.start, g.up)),
            ink: match &g.ink {
                Ink::Filled(_, color) => Some(*color),
                _ => None,
            },
        });
        let text = if blank { "\u{FFFD}" } else { &*g.text };
        match out.words.last_mut().filter(|_| joined) {
            Some(word) => {
                word.text += text;
                word.key += &key;
                word.at = word.at.union(place(g));
                word.size = word.size.max(em);
                word.pixels = word.size;
                word.glyphs.end = number + 1;
            }
            None => {
                seen = 0;
                out.words.push(Word {
                    text: text.into(),
                    key,
                    page,
                    line,
                    at: place(g),
                    rest: Vec::new(),
                    size: em,
                    pixels: em,
                    along: g.along / em.max(1e-9),
                    mirrored: g.along.cross(g.up) > 0.0,
                    glyphs: number..number + 1,
                    shown: None,
                    beside: 0.0,
                    space: None,
                });
            }
        }
        if let (Some(shown), Some(word)) = (shown, out.words.last_mut()) {
            seen += usize::from(shown);
            word.shown = Some(2 * seen >= word.glyphs.len());
        }
        (last, open) = (Some(g), true);
    }
    for word in &mut out.words {
        if !word.key.is_ascii() {
            word.key = word.key.nfc().collect();
        }
    }
    if let Some(picture) = picture {
        around(glyphs, picture, out);
    }
}

/// What a glyph is compared by: its text without what never shows and with ligatures taken apart, or its shape if it
/// has no character.
fn key(g: &Placed, blank: bool) -> String {
    let shape = || format!("\u{FFFD}{:x}.", g.shape);
    if blank || g.unread() {
        return shape();
    }
    let mut out = String::with_capacity(g.text.len());
    for c in g.text.chars() {
        match c {
            '\u{FB00}'..='\u{FB06}' => out.extend(c.nfkd()),
            '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' => {}
            '\u{2060}'..='\u{206F}' | '\u{FEFF}' => {}
            // Radicals, which some fonts give for the letters that look like them.
            '\u{2E80}'..='\u{2FDF}' => out.extend(c.nfkd()),
            '\u{2010}' | '\u{2011}' => out.push('-'),
            c if c.is_whitespace() || c.is_control() => {}
            c => out.push(c),
        }
    }
    // Something is drawn there, whatever its font says.
    if out.is_empty() && !matches!(g.ink, Ink::None) {
        return shape();
    }
    out
}

/// Scripts written without spaces, where a line can break after any letter: each is a word.
pub(super) fn unspaced(c: char) -> bool {
    matches!(c, '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}' | '\u{20000}'..='\u{3FFFF}')
}

/// A letter's place on its line.
fn place(g: &Placed) -> Rect {
    band(g.start, g.end, g.up)
}

/// The box around the [`BANDS`] over a stretch of baseline.
fn band(start: Point, end: Point, up: Vec2) -> Rect {
    let (low, high) = (BANDS[0].0, BANDS[BANDS.len() - 1].1);
    Rect::from_points(start + up * low, end + up * high)
        .union(Rect::from_points(start + up * high, end + up * low))
}

/// Whether a letter can be seen: see [`Pixels::shows`], and for one that isn't simply filled, whether anything is there.
fn shows(picture: &Pixels, g: &Placed) -> bool {
    let Ink::Other(bounds) = &g.ink else {
        return picture.shows(g);
    };
    // With what is around it: a letter can be one box of ink.
    let area = picture.whole(bounds.inflate(1.0, 1.0));
    let (mut low, mut high) = ([255u8; 3], [0u8; 3]);
    for y in area.y0 as usize..area.y1 as usize {
        for x in area.x0 as usize..area.x1 as usize {
            let p = picture.at(x, y);
            (0..3).for_each(|c| (low[c], high[c]) = (low[c].min(p[c]), high[c].max(p[c])));
        }
    }
    (0..3).any(|c| high[c].saturating_sub(low[c]) >= 24)
}

/// The mean colours over a stretch of baseline, `along` from `start`, for a font whose em is `up`.
fn look(picture: &Pixels, start: Point, along: Vec2, up: Vec2) -> Look {
    let steps = |length: f64| (3.0 * length).ceil().clamp(3.0, 96.0);
    let across = steps(along.hypot());
    // Level, as nearly all text is: each pixel once, for as many of the steps as fall on it.
    if along.y == 0.0 && up.x == 0.0 {
        let columns = falls(start.x, along.x, across, picture.width);
        return BANDS.map(|(low, high)| {
            let down = steps((high - low) * up.hypot());
            let from = start.y + up.y * low;
            let rows = falls(from, up.y * (high - low), down, picture.height);
            let (mut sum, mut count) = ([0u32; 3], 0);
            for &(y, n) in &rows {
                for &(x, m) in &columns {
                    let p = picture.at(x, y);
                    (0..3).for_each(|c| sum[c] += n * m * u32::from(p[c]));
                    count += n * m;
                }
            }
            sum.map(|s| s.checked_div(count).unwrap_or(255) as u8)
        });
    }
    BANDS.map(|(low, high)| {
        let down = steps((high - low) * up.hypot());
        let (mut sum, mut count) = ([0u32; 3], 0);
        for v in 0..down as u32 {
            let row = start + up * (low + (high - low) * (f64::from(v) + 0.5) / down);
            for u in 0..across as u32 {
                let p = row + along * ((f64::from(u) + 0.5) / across);
                let inside = p.x >= 0.0
                    && p.y >= 0.0
                    && p.x < f64::from(picture.width)
                    && p.y < f64::from(picture.height);
                if inside {
                    let p = picture.at(p.x as usize, p.y as usize);
                    (0..3).for_each(|c| sum[c] += u32::from(p[c]));
                    count += 1;
                }
            }
        }
        sum.map(|s| s.checked_div(count).unwrap_or(255) as u8)
    })
}

/// The pixels below `end` that the middles of `steps` steps along a line fall on, each with how many.
fn falls(start: f64, length: f64, steps: f64, end: u32) -> Vec<(usize, u32)> {
    let mut all: Vec<(usize, u32)> = Vec::new();
    for n in 0..steps as u32 {
        let at = start + length * ((f64::from(n) + 0.5) / steps);
        if at >= 0.0 && at < f64::from(end) {
            match all.last_mut().filter(|last| last.0 == at as usize) {
                Some(last) => last.1 += 1,
                None => all.push((at as usize, 1)),
            }
        }
    }
    all
}

fn level(g: &Placed) -> bool {
    let (x, y) = (g.along.x.abs(), g.along.y.abs());
    x.min(y) <= 1e-3 * x.max(y)
}

/// The glyphs that [`words`] numbered.
fn counted(glyphs: &[Placed]) -> Vec<&Placed> {
    glyphs
        .iter()
        .filter(|g| g.start.is_finite() && g.end.is_finite() && g.up.is_finite())
        .filter(|g| {
            let blank = g.text.trim().is_empty();
            !(blank && matches!(g.ink, Ink::None)) && !key(g, blank).is_empty()
        })
        .collect()
}

/// What shows beside the letters of each word, and in the space after it if it has one.
fn around(glyphs: &[Placed], picture: &Pixels, out: &mut Page) {
    let letters = glyphs.iter().filter_map(|g| match &g.ink {
        Ink::None => None,
        Ink::Filled(outline, _) => Some(Cow::Borrowed(outline)),
        Ink::Other(bounds) => Some(Cow::Owned(bounds.to_path(0.1))),
    });
    let letters = Inked::new(picture, letters);
    let glyphs = counted(glyphs);
    for n in 0..out.words.len() {
        let a = &out.words[n];
        if a.shown != Some(true) {
            continue;
        }
        let em = a.size.max(1.0);
        let p = glyphs[a.glyphs.end - 1];
        if glyphs[a.glyphs.clone()].iter().all(|g| level(g)) {
            out.words[n].beside = beside(picture, &letters, a.at) / (em * em);
        }
        let (a, Some(b)) = (&out.words[n], out.words.get(n + 1)) else {
            continue;
        };
        let g = glyphs[b.glyphs.start];
        let way = g.start - p.end;
        let near = way.hypot() <= SPACE * p.up.hypot() && way.dot(p.along) > 0.0;
        if a.line == b.line && near && level(p) && b.shown == Some(true) {
            let all = beside(picture, &letters, band(p.end, g.start, p.up)) / (em * em);
            out.words[n].space = Some((look(picture, p.end, way, p.up), all));
        }
    }
}

/// How far the pixels in an area that no letter touches are from the commonest colour there, in pixels of black on white.
fn beside(picture: &Pixels, letters: &Inked, area: Rect) -> f64 {
    let area = picture.whole(area);
    let mut free = Vec::new();
    for y in area.y0 as usize..area.y1 as usize {
        for x in area.x0 as usize..area.x1 as usize {
            if !letters.has(x, y) {
                free.push(picture.at(x, y));
            }
        }
    }
    let paper = pixels::commonest(&free);
    let off = |p: &[u8; 3]| (0..3).fold(0, |m, c| m.max(p[c].abs_diff(paper[c])));
    free.iter().map(|p| f64::from(off(p)) / 255.0).sum()
}

/// Where words are seen, in pixels: what is there is looked at word by word, so it is no figure.
fn holes(glyphs: &[Placed], out: &mut Page) -> Vec<Rect> {
    let glyphs = counted(glyphs);
    let mut holes = Vec::new();
    for word in out.words.iter().filter(|w| w.shown == Some(true)) {
        let of = &glyphs[word.glyphs.clone()];
        let straight = of.iter().all(|g| level(g));
        if straight {
            holes.push(word.at);
        }
        for ink in of.iter().filter_map(|g| g.ink.bounds()) {
            // The edge of a letter is blended into the pixels around it.
            let ink = ink.inflate(1.0, 1.0);
            if !straight || word.at.union(ink) != word.at {
                holes.push(ink);
            }
        }
        if word.space.is_some() {
            let (p, next) = (of[of.len() - 1], glyphs[word.glyphs.end]);
            holes.push(band(p.end, next.start, p.up));
        }
    }
    holes
}
