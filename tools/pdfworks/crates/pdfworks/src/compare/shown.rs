//! The figures of both documents: which of the one are which of the other, and what that leaves.
use super::figure::{self, Again, Figure};
use super::pages::{On, Pages};
use super::text::{Text, batches};
use super::words::{STILL, Words};
use super::{Change, Found, Kind, Part, Side, area, diff, rect};
use crate::{Area, Document, Error};
use hayro::kurbo::Rect;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// A figure with this many words or more between where it was and where it is, was moved, even if the text around it is
/// laid out anew.
const FIGURE_MOVED: usize = 30;
/// Parts of figures that came or went, this near to each other in points, are one: the words between them cut them up.
const TOGETHER: f64 = 15.0;
/// Figures are looked for among this many of the nearest, and fewer once that is this many to draw again in all.
const NEAR: usize = 8;
const MOST_TRIED: usize = 4000;

/// The figures one was held against, and where each looks different.
type Tried = Vec<(usize, Vec<Rect>)>;

/// Figures that are the same, in the same place on two pages or more: a logo, a rule under the header.
struct Shown<'a> {
    first: &'a Figure,
    again: Vec<&'a Figure>,
}

impl Shown<'_> {
    fn side(&self) -> Side {
        let all = [self.first].into_iter().chain(self.again.iter().copied());
        Side {
            text: String::new(),
            boxes: all.map(|f| area(f.page, f.at)).collect(),
        }
    }
    /// How often it is on each page.
    fn on(&self) -> On {
        let mut on = On::from([(self.first.page, 1)]);
        let again = self.again.iter();
        again.for_each(|f| *on.entry(f.page).or_default() += 1);
        on
    }
}

fn shown(text: &Text) -> Vec<Shown<'_>> {
    let mut out: Vec<Shown<'_>> = Vec::new();
    let mut at: HashMap<(u64, i64, i64), usize> = HashMap::new();
    for f in &text.figures {
        let key = (f.hash, f.at.x0.round() as i64, f.at.y0.round() as i64);
        match at.get(&key) {
            Some(&n) => out[n].again.push(f),
            None => {
                at.insert(key, out.len());
                out.push(Shown {
                    first: f,
                    again: Vec::new(),
                });
            }
        }
    }
    out
}

pub(super) fn changes(
    docs: [&Document; 2],
    texts: &[Text; 2],
    words: &Words<'_>,
    pages: &Pages,
    found: &mut Found,
) -> Result<(), Error> {
    let [old, new] = [shown(&texts[0]), shown(&texts[1])];
    let mut numbers: HashMap<u64, u32> = HashMap::new();
    let mut number = |all: &[Shown<'_>]| -> Vec<u32> {
        all.iter()
            .map(|s| {
                let next = numbers.len() as u32;
                *numbers.entry(s.first.hash).or_insert(next)
            })
            .collect()
    };
    let (a, b) = (number(&old), number(&new));
    let runs = diff::diff(&a, &b, numbers.len());
    let mut pair: Vec<Option<usize>> = vec![None; a.len()];
    let mut had = vec![false; b.len()];
    for r in &runs {
        for n in 0..r.len {
            (pair[r.old + n], had[r.new + n]) = (Some(r.new + n), true);
        }
    }

    // The rest are drawn again, larger, to see whether those of one size are the same picture: with the nearest of one
    // size, by where they are among the figures, and page by page, as the figures of a page are drawn together.
    let left: Vec<usize> = (0..a.len()).filter(|&i| pair[i].is_none()).collect();
    let free: Vec<usize> = (0..b.len()).filter(|&j| !had[j]).collect();
    let most = NEAR.min(MOST_TRIED / left.len().max(1));
    let by_page: Vec<&[usize]> = left
        .chunk_by(|&i, &n| old[i].first.page == old[n].first.page)
        .collect();
    let costs: Vec<f64> = by_page
        .iter()
        .map(|on| figure::cost(texts[0].pages[old[on[0]].first.page].size))
        .collect();
    let try_page = |on: &[usize]| -> Result<Vec<Tried>, Error> {
        let mut again = Again::new(docs);
        let try_one = |&i: &usize| {
            let f = old[i].first;
            let before = pair[..i].iter().rev().flatten().next().map_or(0, |j| j + 1);
            let mut near: Vec<usize> = Vec::new();
            if most > 0 {
                near.extend(free.iter().filter(|&&j| figure::one_size(f, new[j].first)));
            }
            near.sort_by_key(|j| j.abs_diff(before));
            near.truncate(most);
            let with = |j: usize| Ok((j, again.differences(f, new[j].first)?));
            near.into_iter().map(with).collect()
        };
        on.iter().map(try_one).collect()
    };
    let mut tried = Vec::with_capacity(left.len());
    for some in batches(&costs, rayon::current_num_threads()) {
        let some: Vec<_> = by_page[some]
            .par_iter()
            .map(|on| try_page(on))
            .collect::<Result<_, Error>>()?;
        tried.extend(some.into_iter().flatten());
    }
    for (&i, tried) in left.iter().zip(&tried) {
        let found = tried.iter().find(|(j, p)| p.is_empty() && !had[*j]);
        if let Some(&(j, _)) = found {
            (pair[i], had[j]) = (Some(j), true);
        }
    }

    // What takes the place of another: on the page that is the same by its words, over the same spot, or of one size and
    // next in line.
    let partner = found.partner[0].clone();
    let page_of = |p: usize| partner.get(&p).copied().unwrap_or(p);
    let mut on_page: HashMap<usize, Vec<usize>> = HashMap::new();
    for &j in &free {
        on_page.entry(new[j].first.page).or_default().push(j);
    }
    let mut replaced = Vec::new();
    for (&i, tried) in left.iter().zip(&tried) {
        if pair[i].is_some() {
            continue;
        }
        let f = old[i].first;
        let covers = |g: &Figure| {
            let both = f.at.intersect(g.at);
            let both = both.width().max(0.0) * both.height().max(0.0);
            both / (f.at.area() + g.at.area() - both).max(f64::EPSILON)
        };
        let on = |page: usize| on_page.get(&page).into_iter().flatten();
        let over = on(page_of(f.page))
            .chain(on(f.page))
            .filter(|&&j| !had[j])
            .map(|&j| (covers(new[j].first), j))
            .filter(|(c, _)| *c > 0.3)
            .max_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, j)| j);
        let next = || tried.iter().map(|(j, _)| *j).find(|&j| !had[j]);
        let Some(j) = over.or_else(next) else {
            continue;
        };
        had[j] = true;
        let places = tried.iter().find(|(n, _)| *n == j).map(|(_, p)| p.clone());
        replaced.push((i, j, places.unwrap_or_default()));
    }
    for (i, j, places) in &replaced {
        let (mut before, mut after) = (old[*i].side(), new[*j].side());
        // Only the parts that differ, if it isn't all of it.
        let (f, g) = (old[*i].first, new[*j].first);
        let parts: f64 = places.iter().map(Rect::area).sum();
        if !places.is_empty() && parts < 0.5 * g.at.area() && old[*i].again.is_empty() {
            let back = f.at.origin() - g.at.origin();
            before.boxes = places.iter().map(|r| area(f.page, *r + back)).collect();
            after.boxes = places.iter().map(|r| area(g.page, *r)).collect();
        }
        found.add(Part::Figure, Kind::Replaced, Some(before), Some(after));
    }
    let gone: HashSet<usize> = replaced.iter().map(|r| r.0).collect();
    let pairs: Vec<(usize, usize)> = (0..a.len()).filter_map(|i| Some((i, pair[i]?))).collect();
    let in_order: HashSet<usize> = diff::rising(&pairs).into_iter().map(|p| p.0).collect();
    for &(i, j) in &pairs {
        let (f, g) = (&old[i], &new[j]);
        let (p, q) = (f.first, g.first);
        let sizes = [texts[0].pages[p.page].size, texts[1].pages[q.page].size];
        let (resized, as_far) = (sizes[0] != sizes[1], as_far(p.at, q.at, sizes));
        let unsure = |found: &mut Found| {
            let what = "where a figure stands, since the text around it is laid out anew";
            found.unsure.extend([(0, p.page, what), (1, q.page, what)]);
        };
        let moved = if f.again.is_empty() && g.again.is_empty() {
            let between = || words.before(0, p).abs_diff(words.before(1, q));
            match words.strayed([(p.page, p.at), (q.page, q.at)], [0..0, 0..0], 1) {
                Some(strayed) => strayed && !(resized && as_far),
                // At the same place of what is the same page by its words.
                None if as_far && page_of(p.page) == q.page => {
                    if between() > 0 {
                        unsure(found);
                    }
                    false
                }
                None if !in_order.contains(&i) || between() >= FIGURE_MOVED => true,
                None => {
                    if between() > 0 {
                        unsure(found);
                    }
                    false
                }
            }
        } else {
            let on = [f.on(), g.on()];
            let checked = pages.check([&on[0], &on[1]]);
            let same = checked.wrong.iter().all(Vec::is_empty);
            let what = "whether a figure is on the right pages, since the text is laid out anew";
            for (d, unsure) in checked.unsure.iter().enumerate() {
                let unsure = unsure.iter().filter(|_| same);
                found.unsure.extend(unsure.map(|&p| (d, p, what)));
            }
            if same && !as_far && resized {
                unsure(found);
            }
            !same || !resized && !as_far
        };
        if moved {
            found.add(Part::Figure, Kind::Moved, Some(f.side()), Some(g.side()));
        }
    }
    let gone = (0..a.len()).filter(|i| pair[*i].is_none() && !gone.contains(i));
    for side in together(gone.map(|i| old[i].side()).collect()) {
        found.add(Part::Figure, Kind::Removed, Some(side), None);
    }
    let come = (0..b.len()).filter(|&j| !had[j]);
    for side in together(come.map(|j| new[j].side()).collect()) {
        found.add(Part::Figure, Kind::Added, None, Some(side));
    }
    Ok(())
}

/// Whether something is as far from the left or the right edge or the middle of its page as it was, and from the top, the
/// bottom or the middle.
pub(super) fn as_far(a: Rect, b: Rect, sizes: [(f32, f32); 2]) -> bool {
    let near = |a: (f64, f64), b: (f64, f64), wide: [f32; 2]| {
        let more = f64::from(wide[1]) - f64::from(wide[0]);
        let by = [
            b.0 - a.0,
            b.1 - a.1 - more,
            (b.0 + b.1 - a.0 - a.1 - more) / 2.0,
        ];
        by.iter().any(|by| by.abs() <= STILL)
    };
    near((a.x0, a.x1), (b.x0, b.x1), [sizes[0].0, sizes[1].0])
        && near((a.y0, a.y1), (b.y0, b.y1), [sizes[0].1, sizes[1].1])
}

/// Joins what is on one page and [`TOGETHER`] or nearer.
fn together(sides: Vec<Side>) -> Vec<Side> {
    let mut out: Vec<Side> = Vec::new();
    for mut side in sides {
        let near = |a: &Area, b: &Area| {
            let both = rect(a).inflate(TOGETHER, TOGETHER).intersect(rect(b));
            a.page == b.page && both.width() >= 0.0 && both.height() >= 0.0
        };
        // Those that come back on other pages stay as they are.
        let once = |s: &Side| s.boxes.iter().all(|b| b.page == s.boxes[0].page);
        if once(&side) {
            let touches = |o: &mut Side| {
                once(o)
                    && o.boxes
                        .iter()
                        .any(|a| side.boxes.iter().any(|b| near(a, b)))
            };
            let joined: Vec<Side> = out.extract_if(.., touches).collect();
            let more = joined.into_iter().flat_map(|s| s.boxes);
            side.boxes = more.chain(side.boxes).collect();
        }
        out.push(side);
    }
    out
}

/// Words that only look different since a figure lies over or under them are part of that change.
pub(super) fn fold(changes: &mut Vec<((usize, i64), Change)>) {
    let colour = |c: &Change| {
        (c.part, c.kind) == (Part::Words, Kind::Restyled) && c.looks.iter().eq(["colour"].iter())
    };
    let words: Vec<_> = changes.extract_if(.., |(_, c)| colour(c)).collect();
    'words: for (at, word) in words {
        for (_, figure) in changes.iter_mut().filter(|(_, c)| c.part == Part::Figure) {
            for (own, other) in [(&word.new, &mut figure.new), (&word.old, &mut figure.old)] {
                let (Some(own), Some(other)) = (own, other) else {
                    continue;
                };
                let touch = |a: &Area, b: &Area| {
                    let both = rect(a).inflate(STILL, STILL).intersect(rect(b));
                    a.page == b.page && both.width() > 0.0 && both.height() > 0.0
                };
                if own
                    .boxes
                    .iter()
                    .all(|a| other.boxes.iter().any(|b| touch(a, b)))
                {
                    other.boxes.extend(&own.boxes);
                    continue 'words;
                }
            }
        }
        changes.push((at, word));
    }
}
