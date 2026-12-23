//! Redaction: a new PDF in which what was asked to go, is gone.
//!
//! Nothing is edited out of the original, because a PDF has too many places to forget (see the README). Each page is
//! drawn to pixels, the redacted boxes are painted black in the pixels, and a new file is written from those pixels
//! ([`crate::output`]) and an invisible layer of the words that can still be seen in them. A word gets into that layer
//! only if every one of its letters shows in the picture and none touches a box, so text that was hidden, covered,
//! clipped or drawn in the paper's colour doesn't come along either.
use crate::output::{self, Word};
use crate::text::{self, Drawn, Gap, Ink, Placed};
use crate::{Document, Error, Unsearchable};
use hayro::hayro_interpret::{InterpreterSettings, InterpreterWarning, TransformExt};
use hayro::kurbo::{Affine, PathEl, Point, Rect, Shape, Vec2};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// The resolutions [`Redaction::dpi`] takes.
pub const DPI: std::ops::RangeInclusive<u32> = 72..=600;
/// The most pixels on a page: a larger page is drawn at a lower resolution, which the report gives.
const MAX_PIXELS: f64 = 40e6;
const MAX_PIXEL_SIDE: f64 = 16384.0;

/// The part of the em a letter's box covers, up and down from the baseline. The box is the same for every letter of a
/// font, so its height doesn't say which letters were there; one that reaches further has its own shape added.
const ASCENT: f64 = 0.78;
const DESCENT: f64 = 0.22;
/// Text drawn invisibly over a scan sits roughly where the scan shows it: this many ems more on every side.
const SCAN_MARGIN: f64 = 0.2;
/// The same character again within this many ems is the same letter drawn twice, to look bold. (The narrowest letters
/// are about 0.22 em wide.)
const TWICE: f64 = 0.12;
/// How far a shadow or another copy of a letter may be from it, in ems, for [`copies`] to know it as one.
const COPY: f64 = 0.75;
/// How exactly, in ems, the copies of neighbouring letters are the same way off.
const SAME_WAY: f64 = 0.02;
/// How far off, in ems, the neighbour that confirms a copy may be; nearer for a pair like the two n's of "manna".
const NEIGHBOUR: f64 = 4.0;
const NEIGHBOUR_OF_PAIR: f64 = 2.0;
/// A letter with more of the same around it than this has no shadow that [`copies`] could tell from the rest.
const CROWD: usize = 256;

/// A box on a page, in points (1/72 inch) from the top left corner of the page as it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    /// 0-based.
    pub page: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What to remove, and how to write what is left.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Redaction {
    /// Everything under these boxes goes.
    pub boxes: Vec<Area>,
    /// Every place that shows one of these words or phrases goes. Case, accents, spaces, line breaks and hyphens don't
    /// matter, and a phrase is found inside longer words too.
    pub find: Vec<String>,
    /// `find` reads text, not pictures or drawings. It refuses a document with either until a person has looked at
    /// those pages and says so here.
    pub reviewed: bool,
    /// Pixels to the inch of the new pages, in [`DPI`].
    pub dpi: u32,
}

impl Default for Redaction {
    fn default() -> Self {
        Redaction {
            boxes: Vec::new(),
            find: Vec::new(),
            reviewed: false,
            dpi: 200,
        }
    }
}

/// The new PDF and what was done.
#[derive(Debug)]
pub struct Redacted {
    pub pdf: Vec<u8>,
    pub report: Report,
}

/// What was done. It repeats none of the text that was removed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    /// For each phrase of [`Redaction::find`], how many pages had it.
    pub found_on: Vec<usize>,
    pub pages: Vec<PageReport>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PageReport {
    /// Pixels to the inch: as asked, or fewer on a very large page.
    pub dpi: f64,
    /// The black boxes.
    pub boxes: Vec<Area>,
    /// Words in the new page's text.
    pub words: usize,
    /// Words outside the boxes that the new page's text leaves out, because the picture doesn't clearly show them.
    pub words_left_out: usize,
    /// What `find` could not look into on this page.
    pub unsearchable: BTreeSet<Unsearchable>,
    /// What the original has here that could not be drawn, so the new page doesn't show it.
    pub not_drawn: BTreeSet<&'static str>,
}

/// Which places of each page show the phrases, and what else is there.
struct Page {
    new: output::Page,
    report: PageReport,
    found: Vec<bool>,
}

impl Document {
    /// A new PDF without what `redaction` names. Fails, rather than return a file that may still have it, when a box
    /// is not on a page, a phrase is nowhere in the text, or (unless [`Redaction::reviewed`]) a page has something a
    /// text search can't read. Pages are drawn on every core.
    pub fn redact(&self, redaction: &Redaction) -> Result<Redacted, Error> {
        let count = self.pages();
        if redaction.boxes.is_empty() && redaction.find.is_empty() {
            return Err(Error::NothingToRedact);
        }
        if count == 0 {
            return Err(Error::Broken);
        }
        if !DPI.contains(&redaction.dpi) {
            return Err(Error::Dpi(redaction.dpi));
        }
        for (i, area) in redaction.boxes.iter().enumerate() {
            let (w, h) = self.size(area.page)?;
            let on_page = area.width > 0.0
                && area.height > 0.0
                && [area.x, area.y, area.width, area.height]
                    .iter()
                    .all(|n| n.is_finite())
                && area.x < f64::from(w)
                && area.y < f64::from(h)
                && area.x + area.width > 0.0
                && area.y + area.height > 0.0;
            if !on_page {
                return Err(Error::Area(i));
            }
        }
        let phrases: Vec<Vec<char>> = redaction.find.iter().map(|p| letters(p)).collect();
        if let Some(i) = phrases.iter().position(Vec::is_empty) {
            return Err(Error::EmptyPhrase(i));
        }

        let pages = (0..count)
            .into_par_iter()
            .map(|i| self.redact_page(i, redaction, &phrases))
            .collect::<Result<Vec<Page>, Error>>()?;

        let found_on: Vec<usize> = (0..phrases.len())
            .map(|p| pages.iter().filter(|page| page.found[p]).count())
            .collect();
        if !phrases.is_empty() && !redaction.reviewed {
            let unsearchable: Vec<_> = pages
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.report.unsearchable.is_empty())
                .map(|(i, p)| (i, p.report.unsearchable.clone()))
                .collect();
            if !unsearchable.is_empty() {
                return Err(Error::Unsearchable(unsearchable));
            }
        }
        if let Some(i) = found_on.iter().position(|&n| n == 0) {
            return Err(Error::NotFound(i));
        }

        let (new, reports): (Vec<_>, Vec<_>) = pages.into_iter().map(|p| (p.new, p.report)).unzip();
        let pdf = output::write(&new)?;
        check(&pdf, count, &phrases)?;
        Ok(Redacted {
            pdf,
            report: Report {
                found_on,
                pages: reports,
            },
        })
    }

    fn redact_page(
        &self,
        index: usize,
        redaction: &Redaction,
        phrases: &[Vec<char>],
    ) -> Result<Page, Error> {
        let size = self.size(index)?;
        let page = self.page(index)?;
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let scale = (f64::from(redaction.dpi) / 72.0)
            .min((MAX_PIXELS / (w * h)).sqrt())
            .min(MAX_PIXEL_SIDE / w.max(h));
        if w * scale < 1.0 || h * scale < 1.0 {
            return Err(Error::Thin { index });
        }

        let warnings = Arc::new(Mutex::new(BTreeSet::new()));
        let sink = warnings.clone();
        let pixmap = hayro::render(
            page,
            &RenderCache::new(),
            &InterpreterSettings {
                warning_sink: Arc::new(move |w| {
                    let what = match w {
                        InterpreterWarning::UnsupportedFont => "text in a font that can't be read",
                        InterpreterWarning::ImageDecodeFailure => "a picture that can't be decoded",
                        InterpreterWarning::UnresolvedAnnotationAppearance => {
                            "an annotation or form field without a drawing of its own"
                        }
                        _ => "something this reader doesn't know",
                    };
                    if let Ok(mut all) = sink.lock() {
                        all.insert(what);
                    }
                }),
                ..Default::default()
            },
            // Hinting and the glyph cache both move letters by part of a pixel, and the words are checked against where
            // they really are.
            &RenderSettings {
                hinting: false,
                glyph_caching: false,
                ..Default::default()
            },
            &PixmapSettings {
                x_scale: scale as f32,
                y_scale: scale as f32,
                bg_color: WHITE,
            },
        );
        let mut picture = Pixels {
            width: pixmap.width().into(),
            height: pixmap.height().into(),
            // On an opaque white background premultiplied RGBA is plain RGBA: drop the alpha.
            rgb: pixmap
                .data_as_u8_slice()
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect(),
        };
        drop(pixmap);

        let to_pixels = Affine::scale(scale) * page.initial_transform(true).to_kurbo();
        let Drawn {
            glyphs,
            unsearchable,
        } = text::read(page, self.pdf.xref(), to_pixels);
        let shown: Vec<bool> = glyphs.iter().map(|g| picture.shows(g)).collect();

        let mut areas: Vec<Rect> = redaction
            .boxes
            .iter()
            .filter(|a| a.page == index)
            .map(|a| {
                Rect::from_origin_size(
                    (a.x * scale, a.y * scale),
                    (a.width * scale, a.height * scale),
                )
            })
            .map(|r| picture.whole(r))
            .collect();

        // Taking words away can bring the two halves of a phrase together, so look again at what is left until it
        // has none.
        let mut gone = vec![false; glyphs.len()];
        let mut found = vec![false; phrases.len()];
        let mut left: Vec<usize> = (0..glyphs.len()).collect();
        let (words, words_left_out) = loop {
            let mut any = false;
            let readings = readings(&glyphs, &shown, &left, phrases);
            for (p, phrase) in phrases.iter().enumerate() {
                for hit in places(&readings, phrase) {
                    any = true;
                    found[p] = true;
                    hit.iter().for_each(|&i| gone[i] = true);
                    for r in boxes(&glyphs, &hit) {
                        let r = picture.whole(r.inflate(1.0, 1.0));
                        if r.area() > 0.0 && !areas.contains(&r) {
                            areas.push(r);
                        }
                    }
                }
            }
            let (words, left_out) = seen_words(&glyphs, &shown, &gone, &areas);
            if !any {
                break (words, left_out);
            }
            left = words.into_iter().flatten().collect();
        };

        for area in &areas {
            picture.blacken(*area);
        }
        let words: Vec<Word> = words.iter().map(|w| word(&glyphs, w)).collect();
        let not_drawn = warnings.lock().map(|w| w.clone()).unwrap_or_default();
        let report = PageReport {
            dpi: scale * 72.0,
            boxes: areas
                .iter()
                .map(|r| Area {
                    page: index,
                    x: r.x0 / scale,
                    y: r.y0 / scale,
                    width: r.width() / scale,
                    height: r.height() / scale,
                })
                .collect(),
            words: words.len(),
            words_left_out,
            unsearchable,
            not_drawn,
        };
        Ok(Page {
            new: output::Page {
                size,
                picture: output::encode(picture.width, picture.height, picture.rgb)?,
                words,
            },
            report,
            found,
        })
    }
}

/// Read the new file back: it opens, has every page, and the search that found the phrases finds none in its text.
fn check(pdf: &[u8], pages: usize, phrases: &[Vec<char>]) -> Result<(), Error> {
    let new = crate::open(pdf.to_vec()).map_err(|_| Error::Unproven)?;
    if new.pages() != pages {
        return Err(Error::Unproven);
    }
    (0..pages).into_par_iter().try_for_each(|i| {
        let page = new.page(i)?;
        let to_page = page.initial_transform(true).to_kurbo();
        let glyphs = text::read(page, new.pdf.xref(), to_page).glyphs;
        let all: Vec<usize> = (0..glyphs.len()).collect();
        let readings = readings(&glyphs, &vec![true; glyphs.len()], &all, phrases);
        phrases
            .iter()
            .all(|p| places(&readings, p).is_empty())
            .then_some(())
            .ok_or(Error::Unproven)
    })
}

/// Text as it is compared: no case, accents, ligatures, spaces, hyphens or marks that don't show, and plain quotes.
fn letters(text: &str) -> Vec<char> {
    text.nfkd()
        .flat_map(char::to_lowercase)
        .nfkd()
        .filter(|&c| {
            !(c.is_whitespace()
                || c.is_control()
                || is_combining_mark(c)
                || matches!(c, '-' | '\u{AD}' | '\u{2010}'..='\u{2015}' | '\u{2212}')
                || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}')
                || matches!(c, '\u{2060}'..='\u{206F}' | '\u{FEFF}'))
        })
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' | '\u{201B}' | '\u{02BC}' => '\'',
            '\u{201C}'..='\u{201F}' => '"',
            c => c,
        })
        .collect()
}

/// A page's letters in one order they can be read in.
struct Reading {
    text: Vec<char>,
    /// For each of `text`, which of `groups` it is from.
    from: Vec<usize>,
    /// The glyphs of each letter: more than one where it is drawn more than once.
    groups: Vec<Vec<usize>>,
}

/// The orders to look for phrases in, for the glyphs `left`: as drawn and by position on the page, with and without
/// the glyphs that don't show, with a letter drawn twice counted once and then a letter and its shadows counted once,
/// and each colour by itself.
fn readings(
    glyphs: &[Placed],
    shown: &[bool],
    left: &[usize],
    phrases: &[Vec<char>],
) -> Vec<Reading> {
    if phrases.is_empty() {
        return Vec::new();
    }
    let showing: Vec<usize> = left.iter().copied().filter(|&i| shown[i]).collect();
    let mut orders = vec![left.iter().map(|&i| vec![i]).collect::<Vec<_>>()];
    let all_show = showing.len() == left.len();
    for some in [Some(left), (!all_show).then_some(&showing[..])]
        .into_iter()
        .flatten()
    {
        let once = once(glyphs, some);
        // Letter by letter too, as a letter's shadow can lie on the next letter if that is the same.
        let single: Vec<Vec<usize>> = some.iter().map(|&i| vec![i]).collect();
        let singly = once.len() < single.len();
        for groups in [Some(&once), singly.then_some(&single)]
            .into_iter()
            .flatten()
        {
            if let Some(copies) = copies(glyphs, groups) {
                orders.push(by_position(glyphs, &copies));
                orders.push(copies);
            }
        }
        orders.push(by_position(glyphs, &once));
        orders.push(once);
    }
    let mut colors: BTreeMap<Option<[u8; 3]>, Vec<usize>> = BTreeMap::new();
    for &i in left {
        let color = match &glyphs[i].ink {
            Ink::Filled(_, color) => Some(*color),
            _ => None,
        };
        colors.entry(color).or_default().push(i);
    }
    if colors.len() > 1 {
        for some in colors.values() {
            orders.push(by_position(glyphs, &once(glyphs, some)));
        }
    }

    let letters: Vec<Vec<char>> = glyphs.iter().map(|g| letters(&g.text)).collect();
    orders
        .into_iter()
        .map(|groups| {
            let (mut text, mut from) = (Vec::new(), Vec::new());
            for (n, group) in groups.iter().enumerate() {
                text.extend(&letters[group[0]]);
                from.resize(text.len(), n);
            }
            Reading { text, from, groups }
        })
        .collect()
}

/// Every place that says `phrase`, as the glyphs that say it.
fn places(readings: &[Reading], phrase: &[char]) -> Vec<Vec<usize>> {
    // Right-to-left scripts are often drawn left to right, last letter first.
    let mut wanted = vec![phrase.to_vec()];
    let rtl = |c: &char| matches!(c, '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FEFC}');
    if phrase.iter().any(rtl) {
        wanted.push(phrase.iter().rev().copied().collect());
    }

    let mut hits = BTreeSet::new();
    for Reading { text, from, groups } in readings {
        for phrase in &wanted {
            for (at, window) in text.windows(phrase.len()).enumerate() {
                if window == phrase {
                    let (first, last) = (from[at], from[at + phrase.len() - 1]);
                    hits.insert(groups[first..=last].concat());
                }
            }
        }
    }
    hits.into_iter().collect()
}

/// The glyphs in the order given, each with the others that are the same letter in the same place.
fn once(glyphs: &[Placed], some: &[usize]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    // Letters by a grid of cells as wide as the distance that counts as the same place.
    let mut cells: HashMap<(&str, i64, i64), usize> = HashMap::new();
    for &i in some {
        let g = &glyphs[i];
        let near = (TWICE * g.up.hypot()).max(1e-6);
        let cell = |v: f64| (v / near).floor() as i64;
        let (x, y) = (cell(g.start.x), cell(g.start.y));
        let twin = (-1..=1)
            .flat_map(|dx| (-1..=1).map(move |dy| (dx, dy)))
            .filter_map(|(dx, dy)| {
                cells.get(&(g.text.as_str(), x.saturating_add(dx), y.saturating_add(dy)))
            })
            .copied()
            .find(|&n| glyphs[groups[n][0]].start.distance(g.start) <= near);
        match twin {
            Some(n) => groups[n].push(i),
            None => {
                cells.insert((&g.text, x, y), groups.len());
                groups.push(vec![i]);
            }
        }
    }
    groups
}

/// The groups with each letter's shadows and other copies put together, or None if there are none.
///
/// The same letter again close by is a copy only if a neighbour has one the same way off: a shadow is a copy of a whole
/// word. So the two n's of "manna" stay two letters. A wrong guess can make a phrase be found where it isn't quite, and
/// never hides one, as the other orders are read too.
fn copies(glyphs: &[Placed], groups: &[Vec<usize>]) -> Option<Vec<Vec<usize>>> {
    struct Pair {
        a: usize,
        b: usize,
        way: Vec2,
        em: f64,
        /// As far apart as the letter is wide: the two l's of "all", or a copy that happens to be there.
        side_by_side: bool,
    }
    /// A square of a grid.
    type Cell = (i64, i64);
    let cell = |p: Point, size: f64| -> Cell {
        ((p.x / size).floor() as i64, (p.y / size).floor() as i64)
    };
    let around = |(x, y): Cell| {
        (-1..=1).flat_map(move |dx: i64| {
            (-1..=1).map(move |dy: i64| (x.saturating_add(dx), y.saturating_add(dy)))
        })
    };
    // An odd way across the page, so that no usual shadow is square to it. Each pair goes this way, from a to b.
    let along = |p: Point| p.to_vec2().dot(Vec2::new(0.9553, 0.2955));

    // Letters of a size are kept in a grid with cells the next power of two wide, so that those a hair apart in size
    // mostly share one; both are looked in for those that don't.
    let level = |em: f64| (em * COPY).max(1e-6).log2().ceil() as i32;
    let side = |level: i32| f64::from(level).exp2();
    let levels = |em: f64| level(em * 0.97)..=level(em * 1.03);

    let mut letters: HashMap<(&str, i32, Cell), Vec<usize>> = HashMap::new();
    let mut pairs: Vec<Pair> = Vec::new();
    for (n, group) in groups.iter().enumerate() {
        let g = &glyphs[group[0]];
        let em = g.up.hypot();
        if g.text.trim().is_empty() || !(em > 0.0 && em.is_finite()) {
            continue;
        }
        let same = || {
            levels(em)
                .flat_map(|level| around(cell(g.start, side(level))).map(move |c| (level, c)))
                .filter_map(|(level, cell)| letters.get(&(g.text.as_str(), level, cell)))
        };
        if same().map(Vec::len).sum::<usize>() <= CROWD {
            for &m in same().flatten() {
                let other = &glyphs[groups[m][0]];
                let way = g.start - other.start;
                if (2.0 * SAME_WAY * em..=COPY * em).contains(&way.hypot())
                    && (g.up - other.up).hypot() <= 0.03 * em
                    && (g.along - other.along).hypot() <= 0.03 * em
                {
                    let wide = g.end - g.start;
                    let side_by_side = (way - wide).hypot().min((way + wide).hypot());
                    let (a, b, way) = if along(other.start) <= along(g.start) {
                        (m, n, way)
                    } else {
                        (n, m, -way)
                    };
                    pairs.push(Pair {
                        a,
                        b,
                        way,
                        em,
                        side_by_side: side_by_side <= SAME_WAY * em,
                    });
                }
            }
        }
        let level = level(em);
        letters
            .entry((&g.text, level, cell(g.start, side(level))))
            .or_default()
            .push(n);
    }

    let at = |p: &Pair| glyphs[groups[p.a][0]].start;
    let text = |p: &Pair| &glyphs[groups[p.a][0]].text;
    // Pairs by where they are and which way they go, so that each is held against few others.
    let wide = |level: i32| side(level) * NEIGHBOUR / COPY;
    let way = |p: &Pair| cell((p.way / p.em).to_point(), 2.0 * SAME_WAY);
    let mut near: HashMap<(i32, Cell, Cell), Vec<usize>> = HashMap::new();
    for (i, pair) in pairs.iter().enumerate() {
        let level = level(pair.em);
        near.entry((level, cell(at(pair), wide(level)), way(pair)))
            .or_default()
            .push(i);
    }
    let neighbours = |i: usize| {
        let p = &pairs[i];
        let reach = if p.side_by_side {
            NEIGHBOUR_OF_PAIR
        } else {
            NEIGHBOUR
        };
        let (near, pairs) = (&near, &pairs);
        levels(p.em)
            .flat_map(move |level| {
                around(cell(at(p), wide(level)))
                    .flat_map(move |c| around(way(p)).map(move |w| (level, c, w)))
            })
            .filter_map(move |key| near.get(&key))
            .flatten()
            .copied()
            .filter(move |&j| {
                let q = &pairs[j];
                (p.way - q.way).hypot() <= SAME_WAY * p.em && at(p).distance(at(q)) <= reach * p.em
            })
    };
    // It takes another letter to confirm the first: in a shadowed "little", the real t's and the copied ones are pairs
    // the same way off. The rest of a run like 777 follows from its neighbours.
    let mut confirmed: Vec<bool> = (0..pairs.len())
        .map(|i| neighbours(i).any(|j| text(&pairs[i]) != text(&pairs[j])))
        .collect();
    let mut next: Vec<usize> = (0..pairs.len()).filter(|&i| confirmed[i]).collect();
    while let Some(i) = next.pop() {
        for j in neighbours(i) {
            if !confirmed[j] && !pairs[j].side_by_side {
                confirmed[j] = true;
                next.push(j);
            }
        }
    }

    // Shadows of one kind are the same way off, in ems. The commonest first, each with all that are close to it.
    let mut cells: BTreeMap<Cell, Vec<&Pair>> = BTreeMap::new();
    for (pair, _) in pairs.iter().zip(&confirmed).filter(|(_, c)| **c) {
        let way = (pair.way / pair.em).to_point();
        cells.entry(cell(way, SAME_WAY)).or_default().push(pair);
    }
    if cells.is_empty() {
        return None;
    }
    let mut commonest: Vec<Cell> = cells.keys().copied().collect();
    commonest.sort_by_key(|c| std::cmp::Reverse(cells[c].len()));
    let mut kinds: Vec<Vec<&Pair>> = Vec::new();
    for c in commonest {
        let Some(some) = cells.get(&c).filter(|some| !some.is_empty()) else {
            continue;
        };
        let middle = some.iter().fold(Vec2::ZERO, |sum, p| sum + p.way / p.em) / some.len() as f64;
        let mut kind = Vec::new();
        for c in around(c) {
            if let Some(some) = cells.get_mut(&c) {
                kind.extend(
                    some.extract_if(.., |p| (p.way / p.em - middle).hypot() <= 1.5 * SAME_WAY),
                );
            }
        }
        kinds.push(kind);
    }

    // Join them. Going the way the shadow falls, a letter has one copy of a kind and a copy has none, so in a row like
    // tttt, the real tt and its shadow, two letters stay two.
    let mut first: Vec<usize> = (0..groups.len()).collect();
    fn root(first: &mut [usize], mut n: usize) -> usize {
        while first[n] != n {
            first[n] = first[first[n]];
            n = first[n];
        }
        n
    }
    for mut kind in kinds {
        kind.sort_by(|p, q| along(at(p)).total_cmp(&along(at(q))));
        let mut taken = HashSet::new();
        for pair in kind {
            if taken.contains(&pair.a) || taken.contains(&pair.b) {
                continue;
            }
            taken.extend([pair.a, pair.b]);
            let (a, b) = (root(&mut first, pair.a), root(&mut first, pair.b));
            first[a.max(b)] = a.min(b);
        }
    }
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); groups.len()];
    for (n, group) in groups.iter().enumerate() {
        out[root(&mut first, n)].extend(group);
    }
    out.retain(|group| !group.is_empty());
    // The copy that stands for the letter is the furthest one way, so the same one for a whole word whatever order
    // they are drawn in.
    let furthest = |&i: &usize| along(glyphs[i].start);
    for group in &mut out {
        let n = (0..group.len())
            .min_by(|&a, &b| furthest(&group[a]).total_cmp(&furthest(&group[b])))
            .unwrap_or_default();
        group.swap(0, n);
    }
    Some(out)
}

/// The groups line by line down the page and along each line, for text drawn out of order.
fn by_position(glyphs: &[Placed], groups: &[Vec<usize>]) -> Vec<Vec<usize>> {
    // Text in each direction is read on its own; across is how far down (for its direction) the line is.
    let mut keyed: Vec<_> = groups
        .iter()
        .map(|group| {
            let g = &glyphs[group[0]];
            let angle = g.along.atan2();
            let quarter_degrees = (angle.to_degrees() * 4.0).round();
            let (sin, cos) = (quarter_degrees / 4.0).to_radians().sin_cos();
            let across = g.start.y * cos - g.start.x * sin;
            let along = g.start.x * cos + g.start.y * sin;
            (quarter_degrees, across, along, g.up.hypot(), group)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let same_line = |a: &(f64, f64, f64, f64, _), b: &(f64, f64, f64, f64, _)| {
        a.0 == b.0 && b.1 - a.1 <= 0.3 * a.3.max(b.3)
    };
    let mut out = Vec::with_capacity(groups.len());
    for line in keyed.chunk_by_mut(same_line) {
        line.sort_by(|a, b| a.2.total_cmp(&b.2));
        out.extend(line.iter().map(|k| k.4.clone()));
    }
    out
}

/// The box around a letter: its place on the line, and its shape where that reaches further.
fn letter_box(g: &Placed) -> Rect {
    let line = [g.start, g.end]
        .iter()
        .flat_map(|&p| [p + g.up * ASCENT, p - g.up * DESCENT])
        .fold(Rect::from_points(g.start, g.end), |r, p| r.union_pt(p));
    match g.ink.bounds() {
        Some(ink) => line.union(ink),
        None if g.text.trim().is_empty() => line,
        None => {
            let margin = SCAN_MARGIN * g.up.hypot();
            line.inflate(margin, margin)
        }
    }
}

/// The boxes that cover the glyphs of one hit: one for each line, or for each letter of slanted text.
fn boxes(glyphs: &[Placed], hit: &[usize]) -> Vec<Rect> {
    let level = |g: &Placed| {
        let (x, y) = (g.along.x.abs(), g.along.y.abs());
        x.min(y) <= 1e-3 * x.max(y)
    };
    let mut out: Vec<Rect> = Vec::new();
    let mut last: Option<&Placed> = None;
    for &i in hit {
        let g = &glyphs[i];
        let r = letter_box(g);
        let joined = last.is_some_and(|p| level(p) && level(g) && text::gap(p, g) != Gap::Line);
        match out.last_mut() {
            Some(line) if joined => *line = line.union(r),
            _ => out.push(r),
        }
        last = Some(g);
    }
    out
}

/// The words the new page may say, as their glyphs: every letter shows, none is gone and none touches a box. Also how
/// many others there are that touch no box.
fn seen_words(
    glyphs: &[Placed],
    shown: &[bool],
    gone: &[bool],
    areas: &[Rect],
) -> (Vec<Vec<usize>>, usize) {
    let mut words: Vec<Vec<usize>> = Vec::new();
    let mut open = false;
    for (i, g) in glyphs.iter().enumerate() {
        if g.text.trim().is_empty() && matches!(g.ink, Ink::None) {
            open = false;
            continue;
        }
        let joined = open
            && words
                .last()
                .and_then(|w| w.last())
                .is_some_and(|&p| text::gap(&glyphs[p], g) == Gap::None);
        match words.last_mut() {
            Some(word) if joined => word.push(i),
            _ => words.push(vec![i]),
        }
        open = true;
    }
    let touched = |&i: &usize| {
        let bounds = glyphs[i].ink.bounds().unwrap_or(letter_box(&glyphs[i]));
        gone[i] || areas.iter().any(|a| a.overlaps(bounds))
    };
    words.retain(|w| !w.iter().any(touched));
    let outside = words.len();
    let plain = |c: char| !c.is_control() && c != '\u{FFFD}';
    words.retain(|w| {
        w.iter()
            .all(|&i| shown[i] && glyphs[i].text.chars().all(plain))
    });
    let left_out = outside - words.len();
    (words, left_out)
}

fn word(glyphs: &[Placed], word: &[usize]) -> Word {
    let (first, last) = (&glyphs[word[0]], &glyphs[word[word.len() - 1]]);
    let whole = |p: Point| (p.x.round() as i32, p.y.round() as i32);
    Word {
        text: word.iter().map(|&i| glyphs[i].text.as_str()).collect(),
        start: whole(first.start),
        end: whole(last.end),
        size: (first.up.hypot().round() as i32).max(1),
    }
}

/// A page as drawn.
struct Pixels {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

impl Pixels {
    /// The whole pixels a box touches.
    fn whole(&self, r: Rect) -> Rect {
        r.expand().intersect(Rect::new(
            0.0,
            0.0,
            f64::from(self.width),
            f64::from(self.height),
        ))
    }

    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width as usize + x) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    fn blacken(&mut self, area: Rect) {
        for y in area.y0 as usize..area.y1 as usize {
            let row = y * self.width as usize;
            self.rgb[(row + area.x0 as usize) * 3..(row + area.x1 as usize) * 3].fill(0);
        }
    }

    /// Whether the picture shows this letter: the pixels inside its outline have its colour, and the ones around it
    /// don't. False for anything less certain (partly covered or cut off, very faint, stroked, a pattern).
    fn shows(&self, g: &Placed) -> bool {
        let Ink::Filled(outline, color) = &g.ink else {
            return false;
        };
        let around = outline.bounding_box().expand().inflate(3.0, 3.0);
        let window = self.whole(around);
        let inner = outline.bounding_box();
        if !inner.is_finite() || self.whole(inner.expand()) != inner.expand() {
            return false;
        }
        let (x0, y0) = (window.x0 as usize, window.y0 as usize);
        let (w, h) = (window.width() as usize, window.height() as usize);
        let inside = inside(outline, window.origin(), w, h);
        let differs = |a: [u8; 3], b: [u8; 3]| {
            (0..3)
                .map(|c| a[c].abs_diff(b[c]))
                .max()
                .unwrap_or_default()
        };

        // Around the letter, but not next to it, where its edge is blended in.
        let mut paper: [Vec<u8>; 3] = Default::default();
        let mut outside = Vec::new();
        let mut letter = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let pixel = self.at(x0 + x, y0 + y);
                if inside[y * w + x] {
                    letter.push(pixel);
                    continue;
                }
                let beside = (y.saturating_sub(1)..=(y + 1).min(h - 1))
                    .any(|j| (x.saturating_sub(1)..=(x + 1).min(w - 1)).any(|i| inside[j * w + i]));
                if !beside {
                    outside.push(pixel);
                    (0..3).for_each(|c| paper[c].push(pixel[c]));
                }
            }
        }
        if letter.is_empty() || outside.is_empty() {
            return false;
        }
        let middle = outside.len() / 2;
        let paper = paper.map(|mut all| *all.select_nth_unstable(middle).1);
        let contrast = differs(*color, paper);
        let inked = |p: &&[u8; 3]| f64::from(differs(**p, *color)) < 0.6 * f64::from(contrast);
        contrast >= 24
            && letter.iter().filter(inked).count() * 4 >= letter.len() * 3
            && outside.iter().filter(inked).count() * 2 <= outside.len()
    }
}

/// Which pixels of a `w` × `h` window at `origin` have their centre inside `outline`.
fn inside(outline: &hayro::kurbo::BezPath, origin: Point, w: usize, h: usize) -> Vec<bool> {
    // How the winding number changes at each pixel, going right.
    let mut turns = vec![0i32; (w + 1) * h];
    let mut edge = |a: Point, b: Point| {
        let (top, bottom, turn) = if a.y < b.y { (a, b, 1) } else { (b, a, -1) };
        let first = (top.y - origin.y - 0.5).ceil().max(0.0) as usize;
        let end = ((bottom.y - origin.y - 0.5).ceil().max(0.0) as usize).min(h);
        for row in first..end {
            let y = row as f64 + 0.5 + origin.y;
            let x = top.x + (y - top.y) / (bottom.y - top.y) * (bottom.x - top.x);
            let column = ((x - origin.x - 0.5).ceil().max(0.0) as usize).min(w);
            turns[row * (w + 1) + column] += turn;
        }
    };
    let (mut start, mut last) = (Point::ZERO, Point::ZERO);
    hayro::kurbo::flatten(outline, 0.1, |el| match el {
        PathEl::MoveTo(p) => {
            edge(last, start);
            (start, last) = (p, p);
        }
        PathEl::LineTo(p) => {
            edge(last, p);
            last = p;
        }
        _ => {
            edge(last, start);
            last = start;
        }
    });
    edge(last, start);
    turns
        .chunks(w + 1)
        .flat_map(|row| {
            row[..w].iter().scan(0, |winding, turn| {
                *winding += turn;
                Some(*winding != 0)
            })
        })
        .collect()
}
