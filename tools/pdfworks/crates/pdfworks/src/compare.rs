//! Comparing two PDFs: what was added, removed, replaced, moved or given another look, wherever it is in either.
//!
//! [`page`] reads each page into words, with the look of every letter, and [`figure`]s, which are everything else that
//! shows. [`running`] takes out headers, footers and page numbers. The words that are left run on from page to page, and
//! [`diff`] finds what two such streams share. What can't be read or drawn is said, never passed over: see [`Verdict`].
mod diff;
mod figure;
mod marked;
mod page;
mod pages;
mod running;
mod shown;
mod text;
mod words;

use crate::{Area, Document, Error, Unsearchable, shrink};
use hayro::kurbo::Rect;
use pages::{On, Pages};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use text::Text;
use words::Words;

/// Colours of paper this far apart, of 255, are the same.
const PAPER: u8 = 4;
/// What comparing two PDFs comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// The two files are the same, byte for byte.
    Identical,
    /// Every word was read and everything that shows was compared, and there is no difference.
    Same,
    /// No difference was found, but some pages have something that was compared only by how it looks, or not at all:
    /// see [`Comparison::only_seen`] and [`Comparison::not_compared`].
    NoneFound,
    /// See [`Comparison::changes`].
    Different,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Added,
    Removed,
    Replaced,
    /// The same, in another place among the words, or on other pages.
    Moved,
    /// The same words, looking different: [`Change::looks`] says how.
    Restyled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Words,
    /// A header, a footer or a page number, given once for all its pages.
    Running,
    /// A picture, a stamp, a signature, a drawing or a rule.
    Figure,
    /// A blank page.
    Page,
    /// The colour of the paper.
    Paper,
}

/// One difference.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub kind: Kind,
    pub part: Part,
    /// How words look different: `size`, `turned`, `shape` (another font, or letters that are drawn as others), `colour`
    /// (or something over, under or through them) and `shows` (they can be seen in only one of the two).
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub looks: BTreeSet<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old: Option<Side>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<Side>,
}

/// One document's side of a difference.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Side {
    /// Its words. Empty for anything else. If running lines differ from page to page, as page numbers do, each of them
    /// once, with ` | ` between.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Where it is, a box for each line.
    pub boxes: Vec<Area>,
}

/// Something about one page of one of the two documents.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Note<T> {
    pub new: bool,
    /// 0-based.
    pub page: usize,
    pub what: BTreeSet<T>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Comparison {
    pub verdict: Verdict,
    /// How many pages and words each has.
    pub pages: [usize; 2],
    pub words: [usize; 2],
    /// Down the new document, with what was removed where it would have been.
    pub changes: Vec<Change>,
    /// Pages with something that can hold words which aren't read here: a picture or a scan, a drawing, letters whose
    /// font doesn't say what they are. It was compared by how it looks.
    pub only_seen: Vec<Note<Unsearchable>>,
    /// Pages with something that wasn't compared.
    pub not_compared: Vec<Note<&'static str>>,
}

impl Document {
    /// What is different in `new`. Pages are read on every core.
    pub fn compare(&self, new: &Document) -> Result<Comparison, Error> {
        if self.pdf.data().as_ref() == new.pdf.data().as_ref() {
            return Ok(Comparison {
                verdict: Verdict::Identical,
                pages: [self.pages(); 2],
                words: [0; 2],
                changes: Vec::new(),
                only_seen: Vec::new(),
                not_compared: Vec::new(),
            });
        }
        let docs = [self, new];
        let together = docs.map(|d| shrink::drawn_together(&d.pdf));
        let drawn = together.iter().all(|t| matches!(t, Ok(Some(_))));
        let mut read = Vec::new();
        for (doc, together) in docs.into_iter().zip(together) {
            read.push(text::read(doc, drawn, together?.unwrap_or(usize::MAX))?);
        }
        let Ok(mut texts) = <[Text; 2]>::try_from(read) else {
            return Err(Error::Broken);
        };
        let lines = running::find(&texts[0], &texts[1]);
        let mut bodies = [0, 1].map(|d| text::body(&texts[d], &lines[d]));
        let known = [0, 1].map(|d| words::vocabulary(&texts[d], &bodies[d]));
        for d in [0, 1] {
            text::mend(&mut texts[d], &mut bodies[d], &known[1 - d]);
        }

        let words = Words::new(&texts, &bodies);
        let mut found = Found::default();
        words.changes(&mut found);
        let pages = words.pages();
        running::changes(&texts, &lines, &words, &pages, &mut found);
        shown::changes(docs, &texts, &words, &pages, &mut found)?;
        page_changes(&texts, &words, &pages, &mut found);
        for (d, page, what) in &found.unsure {
            texts[*d].pages[*page].lost.insert(what);
        }
        shown::fold(&mut found.changes);
        found.changes.sort_by_key(|(at, c)| (*at, c.part, c.kind));
        let changes: Vec<Change> = found.changes.into_iter().map(|(_, c)| c).collect();

        let notes = || [(false, &texts[0]), (true, &texts[1])];
        let only_seen: Vec<_> = notes()
            .into_iter()
            .flat_map(|(new, t)| t.pages.iter().enumerate().map(move |(i, p)| (new, i, p)))
            .filter(|(_, _, p)| !p.unread.is_empty())
            .map(|(new, page, p)| Note {
                new,
                page,
                what: p.unread.clone(),
            })
            .collect();
        let not_compared: Vec<_> = notes()
            .into_iter()
            .flat_map(|(new, t)| t.pages.iter().enumerate().map(move |(i, p)| (new, i, p)))
            .filter(|(_, _, p)| !p.lost.is_empty())
            .map(|(new, page, p)| Note {
                new,
                page,
                what: p.lost.clone(),
            })
            .collect();
        let verdict = match (
            changes.is_empty(),
            only_seen.is_empty() && not_compared.is_empty(),
        ) {
            (false, _) => Verdict::Different,
            (true, true) => Verdict::Same,
            (true, false) => Verdict::NoneFound,
        };
        Ok(Comparison {
            verdict,
            pages: docs.map(Document::pages),
            words: [0, 1].map(|d| texts[d].words.len()),
            changes,
            only_seen,
            not_compared,
        })
    }

    /// A PDF to look at a comparison in: pictures of the pages that have a difference, the old beside the new, with what
    /// is different marked. None if nothing is.
    pub fn marked(
        &self,
        new: &Document,
        comparison: &Comparison,
    ) -> Result<Option<Vec<u8>>, Error> {
        marked::write(self, new, comparison)
    }
}

/// Differences, each with where it goes in the report: a page and a height on it, in the new document or else the old.
#[derive(Default)]
struct Found {
    changes: Vec<((usize, i64), Change)>,
    /// For a page of the old document the page of the new that most of its words are on, and the other way.
    partner: [HashMap<usize, usize>; 2],
    /// What couldn't be told, on which page of which document.
    unsure: Vec<(usize, usize, &'static str)>,
}

impl Found {
    fn add(&mut self, part: Part, kind: Kind, old: Option<Side>, new: Option<Side>) {
        self.add_looks(part, kind, old, new, BTreeSet::new());
    }

    fn add_looks(
        &mut self,
        part: Part,
        kind: Kind,
        old: Option<Side>,
        new: Option<Side>,
        looks: BTreeSet<&'static str>,
    ) {
        let first = |s: &Option<Side>| s.as_ref().and_then(|s| s.boxes.first().copied());
        let at = match (first(&new), first(&old)) {
            (Some(a), _) => (a.page, a.y as i64),
            (None, Some(a)) => (
                self.partner[0].get(&a.page).copied().unwrap_or(a.page),
                a.y as i64,
            ),
            _ => (0, 0),
        };
        let change = Change {
            kind,
            part,
            looks,
            old,
            new,
        };
        self.changes.push((at, change));
    }
}

/// The text of some words and where they are, a box for each line.
fn side(text: &Text, words: impl Iterator<Item = usize>) -> Side {
    let mut side = Side::default();
    let mut last: Option<(usize, usize)> = None;
    for i in words {
        let word = &text.words[i];
        let (before, after) = (side.text.chars().next_back(), word.text.chars().next());
        let close = |c: Option<char>| c.is_some_and(page::unspaced);
        if !side.text.is_empty() && !(close(before) && close(after)) {
            side.text.push(' ');
        }
        side.text += &word.text;
        let next_to = last == Some((word.line, i.wrapping_sub(1)));
        match side.boxes.last_mut().filter(|_| next_to) {
            Some(area) => *area = self::area(area.page, rect(area).union(word.at)),
            None => side.boxes.push(area(word.page, word.at)),
        }
        last = Some((word.line, i));
        for (page, at) in &word.rest {
            side.boxes.push(area(*page, *at));
            last = None;
        }
    }
    side
}

fn area(page: usize, r: Rect) -> Area {
    Area {
        page,
        x: r.x0,
        y: r.y0,
        width: r.width(),
        height: r.height(),
    }
}

fn rect(a: &Area) -> Rect {
    Rect::from_origin_size((a.x, a.y), (a.width, a.height))
}

/// Blank pages and the paper's colour.
fn page_changes(texts: &[Text; 2], words: &Words<'_>, pages: &Pages, found: &mut Found) {
    let whole = |d: usize, page: usize| {
        let (w, h) = texts[d].pages[page].size;
        area(page, Rect::new(0.0, 0.0, w.into(), h.into()))
    };
    // Pages with nothing of their own, by the words they come after.
    let mut often: HashMap<u64, usize> = HashMap::new();
    for text in texts {
        let on: BTreeSet<_> = text.figures.iter().map(|f| (f.hash, f.page)).collect();
        let mut here: HashMap<u64, usize> = HashMap::new();
        on.iter().for_each(|f| *here.entry(f.0).or_default() += 1);
        for (hash, n) in here {
            let most = often.entry(hash).or_default();
            *most = n.max(*most);
        }
    }
    let mut blank = [0, 1].map(|d| -> BTreeMap<usize, Vec<Area>> {
        let text = &texts[d];
        let mut own: Vec<bool> = text.pages.iter().map(|p| !p.lost.is_empty()).collect();
        let once = text.figures.iter().filter(|f| often[&f.hash] < 2);
        once.for_each(|f| own[f.page] = true);
        let mut blank: BTreeMap<usize, Vec<Area>> = BTreeMap::new();
        for page in (0..own.len()).filter(|&p| !own[p] && !words.any(d, p)) {
            let after = words.reached(d, page);
            blank.entry(after).or_default().push(whole(d, page));
        }
        blank
    });
    for (after, old) in &mut blank[0].clone() {
        // As many of both after the same words are the same.
        let new = blank[1].entry(*after).or_default();
        let both = old.len().min(new.len());
        new.drain(..both);
        blank[0].insert(*after, old.split_off(both));
    }
    let side = |boxes: &[Area]| {
        (!boxes.is_empty()).then(|| Side {
            text: String::new(),
            boxes: boxes.to_vec(),
        })
    };
    let [old, new] = blank.map(|b| side(&b.into_values().flatten().collect::<Vec<_>>()));
    let kind = match (&old, &new) {
        (Some(_), Some(_)) => Some(Kind::Moved),
        (Some(_), None) => Some(Kind::Removed),
        (None, Some(_)) => Some(Kind::Added),
        (None, None) => None,
    };
    if let Some(kind) = kind {
        found.add(Part::Page, kind, old, new);
    }

    // Every colour of paper, as the first like it.
    let mut colors: Vec<[u8; 3]> = Vec::new();
    let on_paper = [0, 1].map(|d| -> Vec<Option<usize>> {
        let papers = texts[d].pages.iter().map(|p| p.paper);
        papers
            .map(|paper| {
                let paper = paper?;
                let like = |c: &[u8; 3]| (0..3).all(|n| c[n].abs_diff(paper[n]) <= PAPER);
                Some(colors.iter().position(like).unwrap_or_else(|| {
                    colors.push(paper);
                    colors.len() - 1
                }))
            })
            .collect()
    });
    if texts
        .iter()
        .any(|t| t.pages.iter().any(|p| p.paper.is_none()))
    {
        return;
    }
    for color in 0..colors.len() {
        let on = [0, 1].map(|d| -> On {
            let all = on_paper[d].iter().enumerate();
            let these = all.filter(|(_, c)| **c == Some(color));
            these.map(|(p, _)| (p, 1)).collect()
        });
        let checked = pages.check([&on[0], &on[1]]);
        let what = "whether pages have the paper they had, since the text is laid out anew";
        for d in [0, 1] {
            let unsure = checked.unsure[d].iter();
            found.unsure.extend(unsure.map(|&p| (d, p, what)));
        }
        if checked.wrong.iter().any(|w| !w.is_empty()) {
            let areas = |d: usize| side(&on[d].keys().map(|&p| whole(d, p)).collect::<Vec<_>>());
            let (a, b) = (areas(0), areas(1));
            let kind = match (&a, &b) {
                (None, _) => Kind::Added,
                (_, None) => Kind::Removed,
                _ => Kind::Moved,
            };
            found.add(Part::Paper, kind, a, b);
        }
    }
}
