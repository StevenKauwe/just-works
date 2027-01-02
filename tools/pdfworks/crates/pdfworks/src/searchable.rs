//! Scans made searchable: the words somebody else read on a page, put on it invisibly where they are printed.
//!
//! The file stays as it is, to the byte. What is new is added at its end, as programs do when they save a change: a font,
//! the words of each page, and the page's own dictionary once more, which now names both. The words come first in a
//! page's drawing instructions, where nothing has moved or turned the page yet, and the scan is drawn after them.
//!
//! This reads no pictures. [`Document::unread`] says which pages need reading, [`Document::scan`] draws one for a reader
//! (OCRWorks, or any other that says where each word is), and [`Document::searchable`] takes what it read.
use crate::graph::{self, Appended, Graph};
use crate::output::{self, Codes};
use crate::text::{self, Drawn, Ink, Placed, Unsearchable};
use crate::{Document, Error, pixels, shrink};
use hayro::hayro_interpret::TransformExt;
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Object};
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, Point, Rect, Vec2};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

/// Pictures over this share of a page make it a scan, whatever text it has besides.
const SCAN: f64 = 0.5;
/// Pictures over this share of a page that is left alone are reported as not read. A business card is 7% of a letter page,
/// and a logo of 2 by 3/4 inches 1.6%.
const WORTH_SAYING: f64 = 0.03;
/// A page whose pictures are smaller than that is drawn at this many pixels to the inch at least.
const LEAST_DPI: f64 = 200.0;
/// The most pixels a page is drawn with: a letter page at 430 to the inch. More doesn't help a reader.
const MOST_PIXELS: f64 = 16e6;
const LONGEST: f64 = 16384.0;
/// The page's text is marked on a grid this many cells across its longer side, to see where a read word would repeat it.
const CELLS: f64 = 1024.0;
/// A read word is there already when this share of it lies on text of up to this many times its height.
const ALREADY: f64 = 0.4;
const TALLER: f32 = 3.0;
/// Pictures looked at to see what they hide: a scan can come in strips of a few rows each.
const MOST_COVERING: usize = 4096;
/// A word its reader is less sure of than this is counted in [`SearchablePage::unsure`]. OCRWorks is nearly always sure:
/// of 22,300 words in made-up scans this counts 2%, and 60% of its mistakes are among them. 0.8 found 1% of them.
const SURE: f32 = 0.97;
/// How far a letter reaches above and below its baseline, in ems: what the invisible font says of itself.
const DESCENT: f64 = 0.2;
/// A line this many degrees from level, or from upright, is written as if it were: see [`Line::of`].
const LEVEL: f64 = 5.0;
/// How far a word may be off its own baseline, in heights of the line, to share that of the word before.
const DRIFT: f64 = 0.2;
/// The least room between two words, in heights, taken from both where a reader's boxes touch: pdf.js leaves a space out
/// that is narrower than 0.1.
const GAP: f64 = 0.12;
/// How far below the end of a line the next one starts at least, in heights: see [`keep_apart`].
const APART: f64 = 0.55;
/// The most words on a page, and letters in one. A newspaper page has some 10,000 words.
const MOST_WORDS: usize = 200_000;
const MOST_LETTERS: usize = 1_000;

/// A page drawn for a reader: rows of red, green, blue and an alpha of 255, from the top left of the page as shown.
pub struct Scan {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// What a reader found on a page. OCRWorks' own result, as JSON, reads as one once it has its `page`.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct PageWords {
    /// 0-based.
    pub page: usize,
    /// The size of the picture that was read, which shows the whole page: what the corners are measured in.
    pub width: u32,
    pub height: u32,
    /// In reading order.
    pub lines: Vec<ReadLine>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ReadLine {
    pub words: Vec<ReadWord>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ReadWord {
    pub text: String,
    /// From 0 to 1, if the reader says.
    #[serde(default)]
    pub confidence: Option<f32>,
    /// Top left, top right, bottom right and bottom left *as it reads*, from the picture's top left corner.
    pub corners: [[f32; 2]; 4],
}

/// The searchable PDF, and what became of each page.
#[derive(Debug)]
pub struct Searchable {
    pub pdf: Vec<u8>,
    pub report: SearchableReport,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SearchableReport {
    pub bytes_in: usize,
    pub bytes_out: usize,
    /// No page got a word, so the PDF is the original, byte for byte.
    pub unchanged: bool,
    pub pages: Vec<SearchablePage>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SearchablePage {
    pub outcome: Outcome,
    /// Words added.
    pub words: usize,
    /// Words that were read where the page has real text, and left out.
    pub already: usize,
    /// How sure the reader was of the words added, on average, if it said.
    pub confidence: Option<f32>,
    /// And of how many it was less than 0.97 sure.
    pub unsure: usize,
    /// The page was left alone ([`Outcome::Text`] or [`Outcome::Hidden`]) and has pictures large enough to hold words,
    /// 3% of it or more. **Nobody read them: words in them are not searchable.** With hidden text, only pictures that have
    /// no text on them count.
    pub pictures_not_read: bool,
    /// What the page shows that couldn't be drawn for the reader.
    pub not_drawn: BTreeSet<&'static str>,
}

/// What became of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Words were read on it, and are there now.
    Added,
    /// Left alone: its text is real. Words in any picture on it are not searchable: see
    /// [`SearchablePage::pictures_not_read`].
    Text,
    /// Left alone: it has hidden text, as a scan that was made searchable before does. How good that is wasn't checked.
    Hidden,
    /// Left alone: it is blank, or has nothing but rules and boxes.
    Empty,
    /// It was read, and everything found was there as text already.
    Already,
    /// It was read, and **nothing was found**: it is not searchable.
    Nothing,
    /// It needs reading, and nobody gave words for it: it is not searchable.
    Unread,
    /// It needs reading, and the file asks for more memory than drawing it may take: it is not searchable.
    TooLarge,
}

/// What a page is before anything is done to it.
struct Seen {
    /// [`Outcome::Unread`] if it needs reading.
    outcome: Outcome,
    /// See [`SearchablePage::pictures_not_read`].
    pictures_not_read: bool,
    drawn: Drawn,
}

/// A picture in its own pixels.
fn sides(picture: &text::Shown) -> Rect {
    Rect::new(0.0, 0.0, picture.width.into(), picture.height.into())
}

/// The text a page shows, and the text it holds without showing it: drawn invisibly, or under a picture.
fn seen(drawn: Drawn, size: (f32, f32)) -> Seen {
    let page = Rect::new(0.0, 0.0, size.0.into(), size.1.into());
    // What a picture covers of the page.
    let share = |p: &text::Shown| {
        let whole = sides(p);
        let inside = p.at.transform_rect_bbox(whole).intersect(page).area();
        let share = inside.min(p.at.determinant().abs() * whole.area()) / page.area();
        if share.is_finite() { share } else { 0.0 }
    };
    let pictures: f64 = drawn.pictures.iter().map(share).sum();
    let scan = pictures > SCAN;

    // A file can have more small pictures than there is time to look at for every letter.
    let covering: Vec<(usize, Affine, Rect)> = drawn
        .pictures
        .iter()
        .filter(|p| p.covers && p.at.determinant().is_normal())
        .map(|p| (p.after, p.at.inverse(), sides(p)))
        .take(MOST_COVERING)
        .collect();
    let middle = |g: &Placed| g.start.midpoint(g.end) + 0.3 * g.up;
    let under = |i: usize, g: &Placed| {
        let middle = middle(g);
        let over = |(after, back, whole): &(usize, Affine, Rect)| {
            *after > i && whole.contains(*back * middle)
        };
        covering.iter().any(over)
    };
    let (mut shown, mut hidden, mut unread) = (false, false, 0usize);
    let mut read = 0usize;
    for (i, glyph) in drawn.glyphs.iter().enumerate() {
        if glyph.unread() {
            unread += 1;
        } else if glyph.text.chars().any(char::is_alphanumeric) {
            read += 1;
            // Once both are known there is no need to look at every letter.
            if !(shown && hidden) {
                let hides = matches!(glyph.ink, Ink::None) || under(i, glyph);
                hidden |= hides;
                shown |= !hides;
            }
        }
    }
    let outcome = if hidden && (scan || !shown) {
        Outcome::Hidden
    } else if drawn.glyphs.is_empty() && drawn.unsearchable.is_empty() {
        Outcome::Empty
    } else if !shown || scan || unread > read {
        Outcome::Unread
    } else {
        Outcome::Text
    };
    let pictures_not_read = match outcome {
        // All of them together, as a scan can come in strips.
        Outcome::Text => pictures >= WORTH_SAYING,
        Outcome::Hidden => {
            let bare = |p: &text::Shown| {
                let (back, whole) = (p.at.inverse(), sides(p));
                let on = |g: &Placed| whole.contains(back * middle(g));
                !drawn.glyphs.iter().any(on)
            };
            let large = drawn.pictures.iter().filter(|p| share(p) >= WORTH_SAYING);
            large.take(MOST_COVERING).any(bare)
        }
        _ => false,
    };
    Seen {
        outcome,
        pictures_not_read,
        drawn,
    }
}

impl Document {
    /// The pages (0-based) whose words are only in a picture or drawing, so that a reader is needed: give each
    /// [`Document::scan`] to one, and all it found to [`Document::searchable`]. An error says now, before anything is read,
    /// that the file can't be changed: it is protected, signed or damaged.
    pub fn unread(&self) -> Result<Vec<usize>, Error> {
        let graph = self.changeable()?;
        Appended::to(&self.pdf, &graph)?;
        let needed: Vec<bool> = (0..self.pages())
            .into_par_iter()
            .map(|i| Ok(self.seen(i)?.outcome == Outcome::Unread))
            .collect::<Result<_, Error>>()?;
        Ok((0..needed.len()).filter(|&i| needed[i]).collect())
    }

    /// Page `index` (0-based) drawn for a reader: as sharp as the scan on it, in at most 16 million pixels.
    pub fn scan(&self, index: usize) -> Result<Scan, Error> {
        if self.together()?.is_none() {
            return Err(Error::Unpacks);
        }
        let size = self.size(index)?;
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let drawn = self.seen(index)?.drawn;
        let scale = sharpness(&drawn, (w, h), unit(self.page(index)?))
            .min((MOST_PIXELS / (w * h)).sqrt())
            .min(LONGEST / w.max(h));
        if (w * scale).round() < 1.0 || (h * scale).round() < 1.0 {
            return Err(Error::Thin { index });
        }
        let side = |n: f64| (n * scale).round() as u16;
        let (picture, _) =
            pixels::draw_part(self.page(index)?, scale, Vec2::ZERO, side(w), side(h));
        let rgba = picture.rgb.as_chunks::<3>().0.iter();
        Ok(Scan {
            width: picture.width,
            height: picture.height,
            rgba: rgba.flat_map(|&[r, g, b]| [r, g, b, 255]).collect(),
        })
    }

    /// The same PDF with these words added where they are printed, invisible: to search, select and copy. Every byte of
    /// the original stays, as the beginning of the new file, and every page looks the same. Words for a page that needed
    /// no reading aren't used. The new file is read back before it is returned.
    pub fn searchable(&self, read: &[PageWords]) -> Result<Searchable, Error> {
        let graph = self.changeable()?;
        let together = self.together()?;
        let mut words: HashMap<usize, &PageWords> = HashMap::new();
        for page in read {
            page.check(self.pages())?;
            if words.insert(page.page, page).is_some() {
                let why = "there are two sets of them";
                return Err(Error::Words {
                    index: page.page,
                    why,
                });
            }
        }

        let done: Vec<(SearchablePage, Vec<Line>)> = (0..self.pages())
            .into_par_iter()
            .map(|i| self.place(i, words.get(&i).copied(), together.is_some()))
            .collect::<Result<_, Error>>()?;
        let (mut pages, lines): (Vec<SearchablePage>, Vec<Vec<Line>>) = done.into_iter().unzip();

        let original = self.pdf.data().as_ref();
        let pdf = match lines.iter().all(Vec::is_empty) {
            true => original.to_vec(),
            false => self.append(&graph, &lines)?,
        };
        self.prove(&pdf, &lines, together, &mut pages)?;
        Ok(Searchable {
            report: SearchableReport {
                bytes_in: original.len(),
                bytes_out: pdf.len(),
                unchanged: pdf.len() == original.len(),
                pages,
            },
            pdf,
        })
    }

    /// What the file holds, if it may be changed at all.
    fn changeable(&self) -> Result<Graph<'_>, Error> {
        Graph::read(&self.pdf)
    }

    fn together(&self) -> Result<Option<usize>, Error> {
        let asked = || shrink::drawn_together(&self.pdf);
        self.together.get_or_init(asked).clone()
    }

    fn seen(&self, index: usize) -> Result<Seen, Error> {
        let page = self.page(index)?;
        let Ok(size) = self.size(index) else {
            return Ok(Seen {
                outcome: Outcome::TooLarge,
                pictures_not_read: false,
                drawn: Drawn::default(),
            });
        };
        let drawn = text::read(
            page,
            self.pdf.xref(),
            page.initial_transform(true).to_kurbo(),
        );
        Ok(seen(drawn, size))
    }

    /// What becomes of a page, and the lines it gets.
    fn place(
        &self,
        index: usize,
        words: Option<&PageWords>,
        drawable: bool,
    ) -> Result<(SearchablePage, Vec<Line>), Error> {
        let Seen {
            outcome,
            pictures_not_read,
            drawn,
        } = self.seen(index)?;
        let words = match (outcome, words) {
            (Outcome::Unread, Some(words)) => words,
            (Outcome::Unread, None) if !drawable => {
                return Ok((SearchablePage::new(Outcome::TooLarge), Vec::new()));
            }
            _ => {
                let page = SearchablePage {
                    pictures_not_read,
                    ..SearchablePage::new(outcome)
                };
                return Ok((page, Vec::new()));
            }
        };
        let size = self.size(index)?;
        let scale = (
            f64::from(size.0) / f64::from(words.width),
            f64::from(size.1) / f64::from(words.height),
        );
        let to_page = Affine::scale_non_uniform(scale.0, scale.1);
        let to_user = self
            .page(index)?
            .initial_transform(true)
            .to_kurbo()
            .inverse();
        let there = Marked::with(&drawn.glyphs, size);

        let mut page = SearchablePage::new(Outcome::Nothing);
        let mut lines = Vec::new();
        let (mut sum, mut said) = (0.0, 0usize);
        for line in &words.lines {
            let mut kept = Vec::new();
            for word in &line.words {
                let text = plain(&word.text);
                if text.is_empty() {
                    continue;
                }
                let corners = word
                    .corners
                    .map(|[x, y]| to_page * Point::new(x.into(), y.into()));
                if there.has(&corners) {
                    page.already += 1;
                    continue;
                }
                if let Some(sure) = word.confidence {
                    sum += f64::from(sure);
                    said += 1;
                    page.unsure += usize::from(sure < SURE);
                }
                kept.push((text, corners.map(|c| to_user * c)));
            }
            lines.extend(Line::of(kept));
        }
        keep_apart(&mut lines);
        // Less those of a line with no length or height, which is nowhere.
        page.words = lines.iter().map(|l: &Line| l.words.len()).sum();
        page.confidence = (said > 0).then(|| (sum / said as f64) as f32);
        if page.words > 0 {
            page.outcome = Outcome::Added;
        } else if page.already > 0 {
            page.outcome = Outcome::Already;
        }
        Ok((page, lines))
    }

    /// The file with these lines on its pages.
    fn append(&self, graph: &Graph<'_>, lines: &[Vec<Line>]) -> Result<Vec<u8>, Error> {
        let mut file = Appended::to(&self.pdf, graph)?;
        let texts = lines.iter().flatten().flat_map(|l| &l.words);
        let chars = texts.flat_map(|w| w.text.chars()).chain([' ']);
        let codes = output::codes(chars)?;
        let font = output::font(&codes, |object| file.add(object))?;
        for (index, lines) in lines.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
            let page = self.page(index)?;
            let id = page.raw().obj_id().ok_or(Error::Unsure)?;
            let resources = resources(page.raw());
            let fonts = resources.get::<Dict<'_>>("Font").unwrap_or_default();
            if ![page.raw(), &resources, &fonts]
                .into_iter()
                .all(graph::sure)
            {
                return Err(Error::Unsure);
            }
            let name = (0..)
                .map(|n| format!("Words{n}"))
                .find(|name| !fonts.contains_key(name))
                .ok_or(Error::Unsure)?;
            let size = page.base_dimensions();
            let content = content(lines, &codes, &name, size.0.max(size.1));
            let content = file.add(output::text_stream(&content)?);

            let mut with = b"/Resources".to_vec();
            let mut all = b"/Font".to_vec();
            let ours = format!("/{name} {font} 0 R");
            graph::write_entries(&mut all, &fonts, &[], ours.as_bytes());
            graph::write_entries(&mut with, &resources, &["Font"], &all);
            with.extend(format!("/Contents[{content} 0 R").bytes());
            for part in contents(page.raw()) {
                with.push(b' ');
                graph::write_same(&mut with, &part);
            }
            with.push(b']');
            file.replace(id, page.raw(), &["Resources", "Contents"], &with);
        }
        file.finish()
    }

    /// Read the new file back: it begins with the old one, and every page has the size, looks and text it had, and the
    /// new words before that. Notes what of the pages that were read couldn't be drawn.
    fn prove(
        &self,
        pdf: &[u8],
        lines: &[Vec<Line>],
        together: Option<usize>,
        pages: &mut [SearchablePage],
    ) -> Result<(), Error> {
        let old = self.pdf.data().as_ref();
        let new = crate::open(pdf.to_vec()).map_err(|_| Error::Unproven)?;
        if !pdf.starts_with(old) || new.pages() != self.pages() {
            return Err(Error::Unproven);
        }
        let outcomes: Vec<Outcome> = pages.iter().map(|p| p.outcome).collect();
        let one = |i: usize| -> Result<BTreeSet<&'static str>, Error> {
            if new.size(i) != self.size(i) {
                return Err(Error::Unproven);
            }
            let words: String = lines[i].iter().map(Line::text).collect();
            let text = |doc: &Document| -> Result<String, Error> {
                let drawn = text::read(doc.page(i)?, doc.pdf.xref(), Affine::IDENTITY);
                Ok(drawn.glyphs.into_iter().map(|g| g.text).collect())
            };
            if text(&new)? != words.clone() + &text(self)? {
                return Err(Error::Unproven);
            }
            let read = matches!(
                outcomes[i],
                Outcome::Added | Outcome::Already | Outcome::Nothing
            );
            if !read || together.is_none() {
                return Ok(BTreeSet::new());
            }
            let scale =
                pixels::scale(self.size(i)?, CHECKED_DPI).min(CHECKED / longest(self.size(i)?));
            let (before, not_drawn) = pixels::draw(self.page(i)?, scale);
            let same = words.is_empty() || pixels::draw(new.page(i)?, scale).0.rgb == before.rgb;
            same.then_some(not_drawn).ok_or(Error::Unproven)
        };
        // Fewer pages at once the larger the pictures, so that memory stays bounded on any number of cores.
        let all: Vec<usize> = (0..pages.len()).collect();
        for some in all.chunks(together.unwrap_or(1)) {
            let found: Vec<_> = some.par_iter().map(|&i| one(i)).collect::<Result<_, _>>()?;
            for (&i, not_drawn) in some.iter().zip(found) {
                pages[i].not_drawn = not_drawn;
            }
        }
        Ok(())
    }
}

/// Pages are compared at this many pixels to the inch, or with this many along the longer side if that is fewer.
const CHECKED_DPI: f64 = 96.0;
const CHECKED: f64 = 2000.0;

fn longest(size: (f32, f32)) -> f64 {
    size.0.max(size.1).into()
}

impl SearchablePage {
    fn new(outcome: Outcome) -> Self {
        SearchablePage {
            outcome,
            words: 0,
            already: 0,
            confidence: None,
            unsure: 0,
            pictures_not_read: false,
            not_drawn: BTreeSet::new(),
        }
    }
}

impl PageWords {
    /// Whether all of it is sane: a reader is somebody else's program.
    fn check(&self, pages: usize) -> Result<(), Error> {
        let index = self.page;
        if index >= pages {
            return Err(Error::NoPage { index, pages });
        }
        let refuse = |why| Err(Error::Words { index, why });
        if self.width == 0 || self.height == 0 {
            return refuse("the picture they were read in has no size");
        }
        let words = || self.lines.iter().flat_map(|l| &l.words);
        if words().count() > MOST_WORDS {
            return refuse("there are more than 200,000");
        }
        // A little outside is where the box of a word at the edge ends.
        let (w, h) = (self.width as f32, self.height as f32);
        let inside = |[x, y]: [f32; 2]| (-w..=2.0 * w).contains(&x) && (-h..=2.0 * h).contains(&y);
        if !words().all(|w| w.corners.into_iter().all(inside)) {
            return refuse("a corner isn't on the picture");
        }
        if !words().all(|w| w.confidence.is_none_or(|c| (0.0..=1.0).contains(&c))) {
            return refuse("a confidence isn't from 0 to 1");
        }
        if words().any(|w| w.text.chars().count() > MOST_LETTERS) {
            return refuse("one has more than 1,000 letters");
        }
        Ok(())
    }
}

/// A word as it goes in: single spaces, and nothing that isn't a character of its own.
fn plain(text: &str) -> String {
    let shown: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|&c| c != '\u{FFFD}')
        .collect();
    shown.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Points to the inch a page's units stand for, 72 unless it says otherwise.
fn unit(page: &Page<'_>) -> f64 {
    let unit: f64 = page.raw().get::<f32>("UserUnit").unwrap_or(1.0).into();
    match unit.is_finite() && unit > 0.0 {
        true => unit,
        false => 1.0,
    }
}

/// Pixels to a unit of the page: those of the finest picture that makes it a scan, which can lie in layers, the letters
/// finer than the paper behind them. What the page says its size is doesn't matter to a scan, and is often wrong. At
/// least [`LEAST_DPI`] where no picture is most of the page, or something is drawn besides.
fn sharpness(drawn: &Drawn, (w, h): (f64, f64), unit: f64) -> f64 {
    let least = LEAST_DPI / 72.0 * unit;
    let area = |p: &text::Shown| p.at.determinant().abs() * sides(p).area();
    let own = |p: &text::Shown| p.at.determinant().abs().sqrt().recip();
    let placed = || drawn.pictures.iter().filter(|p| area(p).is_normal());
    let whole = placed().filter(|p| area(p) > SCAN * w * h).map(own);
    let only = drawn
        .unsearchable
        .iter()
        .all(|what| *what == Unsearchable::Pictures);
    match whole.max_by(f64::total_cmp) {
        Some(finest) if only => finest,
        Some(finest) => finest.max(least),
        None => placed()
            .max_by(|a, b| area(a).total_cmp(&area(b)))
            .map_or(least, |largest| own(largest).max(least)),
    }
}

/// Where a page's visible text is, on a grid: in each cell how high the smallest letter over it is.
struct Marked {
    cell: f64,
    across: usize,
    heights: Vec<f32>,
}

impl Marked {
    fn with(glyphs: &[Placed], size: (f32, f32)) -> Self {
        let cell = longest(size) / CELLS;
        let cells = |side: f32| (f64::from(side) / cell).ceil().clamp(1.0, CELLS) as usize;
        let (across, down) = (cells(size.0), cells(size.1));
        let mut heights = vec![f32::INFINITY; across * down];
        let page = Rect::new(0.0, 0.0, size.0.into(), size.1.into());
        for g in glyphs {
            let real = !g.unread() && !matches!(g.ink, Ink::None);
            let along = g.end - g.start;
            let around = Affine::new([along.x, along.y, g.up.x, g.up.y, g.start.x, g.start.y]);
            if !real || !around.determinant().is_normal() {
                continue;
            }
            // From under its baseline to the top of a capital.
            let shape = Rect::new(0.0, -DESCENT, 1.0, 1.0 - DESCENT);
            let bounds = around.transform_rect_bbox(shape).intersect(page);
            if bounds.area() <= 0.0 {
                continue;
            }
            let back = around.inverse();
            let height = g.up.hypot() as f32;
            let to = |n: f64, most: usize| ((n / cell) as usize).min(most - 1);
            for y in to(bounds.y0, down)..=to(bounds.y1, down) {
                for x in to(bounds.x0, across)..=to(bounds.x1, across) {
                    let middle = Point::new(x as f64 + 0.5, y as f64 + 0.5);
                    let at = back * (middle.to_vec2() * cell).to_point();
                    let cell = &mut heights[y * across + x];
                    if shape.contains(at) {
                        *cell = cell.min(height);
                    }
                }
            }
        }
        Marked {
            cell,
            across,
            heights,
        }
    }

    /// Whether the page has text of its own where this word is. Letters far larger than it are something else: a word
    /// across the whole page, with the scan under it.
    fn has(&self, corners: &[Point; 4]) -> bool {
        const LOOKS: usize = 20;
        let [tl, tr, br, bl] = *corners;
        let (left, right) = (tl.midpoint(bl), tr.midpoint(br));
        let height = (tl - bl).hypot() as f32;
        let on = (0..LOOKS).filter(|&i| {
            let at = left.lerp(right, (i as f64 + 0.5) / LOOKS as f64);
            let (x, y) = (at.x / self.cell, at.y / self.cell);
            let inside = x >= 0.0 && y >= 0.0 && (x as usize) < self.across;
            let cell = self.heights.get(y as usize * self.across + x as usize);
            inside && cell.is_some_and(|&letter| letter <= TALLER * height)
        });
        on.count() as f64 >= ALREADY * LOOKS as f64
    }
}

/// A line of words in the page's own coordinates, before any /Rotate.
struct Line {
    /// The direction it is written in and the one up from it, of length 1.
    along: Vec2,
    up: Vec2,
    /// How high it is, which is the size of its font.
    height: f64,
    words: Vec<Placing>,
}

struct Placing {
    text: String,
    /// Where its baseline starts.
    from: Point,
    /// How far it reaches from there, and how far the next word starts.
    width: f64,
    next: f64,
}

impl Line {
    /// The words of one line with their corners: top left, top right, bottom right, bottom left. They share a direction
    /// and a height, so that selecting them gives an even bar, and each keeps its own two ends.
    ///
    /// Viewers only put words together to a line when it is exactly level: pdf.js and PDFKit break one that is a tenth of a
    /// degree off after every word or two. So a line up to [`LEVEL`] off is written level, and steps up or down where it has
    /// drifted by more than [`DRIFT`]: pdf.js, PDFium and others take that for the same line, PDFKit starts a new one.
    fn of(words: Vec<(String, [Point; 4])>) -> Option<Line> {
        let (first, last) = (words.first()?.1, words.last()?.1);
        let middle = |a: Point, b: Point| a.midpoint(b);
        let across =
            |from: &[Point; 4], to: &[Point; 4]| middle(to[1], to[2]) - middle(from[0], from[3]);
        let whole = across(&first, &last);
        let own = across(&first, &first);
        // Words that don't follow each other leave the line to its first one.
        let lies = if whole.dot(own) >= 0.0 { whole } else { own };
        if !lies.hypot2().is_normal() {
            return None;
        }
        let lies = lies.normalize();
        let mut stands = Vec2::new(-lies.y, lies.x);
        let mirrored = (first[0] - first[3]).dot(stands) < 0.0;
        if mirrored {
            stands = -stands;
        }
        let quarter = match lies.x.abs() > lies.y.abs() {
            true => Vec2::new(lies.x.signum(), 0.0),
            false => Vec2::new(0.0, lies.y.signum()),
        };
        let level = lies.dot(quarter) > LEVEL.to_radians().cos();
        let along = if level { quarter } else { lies };
        let up = Vec2::new(-along.y, along.x) * if mirrored { -1.0 } else { 1.0 };

        let depths = || {
            words
                .iter()
                .flat_map(|w| w.1)
                .map(|c| c.to_vec2().dot(stands))
        };
        let bottom = depths().fold(f64::MAX, f64::min);
        let height = depths().fold(f64::MIN, f64::max) - bottom;
        if !height.is_normal() {
            return None;
        }
        let base = bottom + DESCENT * height;
        // Text only goes on from where the last word ended, and a word has some width.
        let (least, gap) = (height / 50.0, GAP * height);
        let mut placed: Vec<(f64, Placing)> = Vec::new();
        let mut stood: Option<f64> = None;
        for (text, corners) in words {
            let [tl, tr, br, bl] = corners.map(|c| c.to_vec2().dot(along));
            let mut from = tl.min(bl);
            if let Some((start, last)) = placed.last_mut() {
                let lacks = gap - (from - (*start + last.width));
                if lacks > 0.0 {
                    last.width = (last.width - 0.5 * lacks).max(0.75 * last.width);
                    from = *start + last.width + gap;
                }
            }
            let to = tr.max(br).max(from + least);
            // Where the line is, half way along the word.
            let center = middle(corners[0], corners[2]).to_vec2();
            let on = (center + (base - center.dot(stands)) * stands).dot(up);
            let on = *stood.insert(
                stood
                    .filter(|at| (at - on).abs() <= DRIFT * height)
                    .unwrap_or(on),
            );
            placed.push((
                from,
                Placing {
                    text,
                    from: (from * along + on * up).to_point(),
                    width: to - from,
                    next: 0.0,
                },
            ));
        }
        for i in 1..placed.len() {
            placed[i - 1].1.next = placed[i].0 - placed[i - 1].0;
        }
        Some(Line {
            along,
            up,
            height,
            words: placed.into_iter().map(|p| p.1).collect(),
        })
    }

    /// What a reader of the file finds: a space between words, and none at the end.
    fn text(&self) -> String {
        let words: Vec<&str> = self.words.iter().map(|w| w.text.as_str()).collect();
        words.join(" ")
    }
}

/// On a page that hangs to the right by a degree or two, one line ends as high as the next one starts. pdf.js and PDFium
/// then take both for one line, and PDFium mixes their words. So the last word of the one and the first of the other are
/// moved apart, each by a quarter of their height or so at most. pdf.js then breaks the line, and PDFium at least keeps the
/// words in order, with a space between.
fn keep_apart(lines: &mut [Line]) {
    for i in 1..lines.len() {
        let (above, below) = lines.split_at_mut(i);
        let (a, b) = (&mut above[i - 1], &mut below[0]);
        let (Some(last), Some(first)) = (a.words.last_mut(), b.words.first_mut()) else {
            continue;
        };
        let way = last.from - first.from;
        // The next one goes on to the right of it, as the cells of a table do, or is written another way.
        if way.dot(a.along) <= 0.0 || a.along.dot(b.along) < 0.99 {
            continue;
        }
        let high = way.dot(a.up);
        let lacks = APART * a.height.max(b.height) - high.abs();
        if lacks > 0.0 {
            let half = 0.5 * lacks.copysign(high) * a.up;
            last.from += half;
            first.from -= half;
        }
    }
}

/// The instructions that write `lines`, invisibly, on a page whose longer side is `side`.
fn content(lines: &[Line], codes: &Codes, font: &str, side: f32) -> String {
    // A thousandth of a point on a letter page, and as fine for its size on any other.
    let digits = (5 - side.max(1e-3).log10().floor() as i32).clamp(0, 9) as usize;
    let mut out = String::from("q BT 3 Tr\n");
    for line in lines {
        let (height, along, up) = (line.height, line.along, line.up);
        out += &format!("/{font} {height:.digits$} Tf\n");
        for word in &line.words {
            let matrix = [along.x, along.y, up.x, up.y].map(|n| match n == n.trunc() {
                true => format!("{}", n as i32),
                false => format!("{n:.6}"),
            });
            // Each letter is as wide as the font is high, so this much of that makes the text end where the word does.
            let write = |text: &str, width: f64| {
                let natural = height * text.chars().count() as f64;
                let text = output::coded(text, codes);
                format!("{:.4} Tz <{text}> Tj\n", 100.0 * width / natural)
            };
            let Point { x, y } = word.from;
            out += &format!("{} {x:.digits$} {y:.digits$} Tm ", matrix.join(" "));
            out += &write(&word.text, word.width);
            if word.next > 0.0 {
                out += &write(" ", word.next - word.width);
            }
        }
    }
    out + "ET Q\n"
}

/// A page's resources, its own or those of the nearest branch of the page tree that has some.
fn resources<'a>(page: &Dict<'a>) -> Dict<'a> {
    const DEEPEST: usize = 64;
    let mut at = Some(page.clone());
    for _ in 0..DEEPEST {
        let Some(dict) = at else { break };
        if let Some(own) = dict.get::<Dict<'a>>("Resources") {
            return own;
        }
        at = dict.get::<Dict<'a>>("Parent");
    }
    Dict::default()
}

/// The streams a page is drawn by, as the file refers to them.
fn contents<'a>(page: &Dict<'a>) -> Vec<MaybeRef<Object<'a>>> {
    match (
        page.get_raw::<Object<'a>>("Contents"),
        page.get::<Array<'a>>("Contents"),
    ) {
        (_, Some(parts)) => parts.raw_iter().collect(),
        (Some(one), None) if page.get::<Object<'a>>("Contents").is_some() => vec![one],
        _ => Vec::new(),
    }
}
