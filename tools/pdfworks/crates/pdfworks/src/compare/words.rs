//! The words of both documents outside their running lines: which of the one are which of the other, and what that leaves.
use super::diff::{self, Run};
use super::figure::Figure;
use super::pages::Pages;
use super::text::{self, Text};
use super::{Found, Kind, Part, Side, page, side};
use hayro::kurbo::{Rect, Vec2};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

/// A passage of this many words or more that is somewhere else, word for word, was moved.
const MOVED: usize = 8;
/// Anything else that is this far, in points, from where it stood among the [`AROUND`] nearest lines was moved.
pub(super) const STILL: f64 = 3.0;
const AROUND: usize = 8;
/// Words are only looked at if at least this many lines are there to tell.
const LINES: usize = 3;
/// On a page with more words than this, nobody looks where they stand.
const MOST_AROUND: usize = 5000;
/// How near two words can be, in points, that are the same one on the same page though the file has them in another order.
const PLACE: f64 = 1.0;

/// What the words of a document are, and what those broken at the end of a line may be.
pub(super) fn vocabulary(text: &Text, body: &[usize]) -> HashSet<String> {
    let mut known: HashSet<String> = body.iter().map(|&i| text.words[i].key.clone()).collect();
    for pair in body.windows(2) {
        let (a, b) = (&text.words[pair[0]], &text.words[pair[1]]);
        if (a.page, a.line) == (b.page, b.line) {
            continue;
        }
        let soft = a.text.ends_with('\u{AD}').then_some(a.key.as_str());
        if let Some(cut) = a.key.strip_suffix('-').or(soft) {
            known.insert(format!("{cut}{}", b.key));
            known.insert(format!("{cut}-{}", b.key));
        }
    }
    known
}

/// The words of both documents outside running lines, and which of the one are which of the other.
pub(super) struct Words<'a> {
    texts: &'a [Text; 2],
    bodies: &'a [Vec<usize>; 2],
    runs: Vec<Run>,
    /// For each word of the old body, the one it is in the new.
    pair: Vec<Option<usize>>,
    /// For each word of the new body, the one it was in the old.
    back: Vec<Option<usize>>,
    /// Passages that moved.
    moved: Vec<Run>,
}

impl<'a> Words<'a> {
    pub fn new(texts: &'a [Text; 2], bodies: &'a [Vec<usize>; 2]) -> Self {
        let mut numbers: HashMap<&str, u32> = HashMap::new();
        let keys: [Vec<u32>; 2] = [0, 1].map(|d| {
            let words = bodies[d].iter().map(|&i| texts[d].words[i].key.as_str());
            words
                .map(|key| {
                    let next = numbers.len() as u32;
                    *numbers.entry(key).or_insert(next)
                })
                .collect()
        });
        let [a, b] = &keys;
        let runs = diff::tidy(diff::diff(a, b, numbers.len()), a.len(), b.len());
        let mut out = Words {
            texts,
            bodies,
            pair: vec![None; a.len()],
            back: vec![None; b.len()],
            moved: Vec::new(),
            runs,
        };
        for r in &out.runs {
            for n in 0..r.len {
                out.pair[r.old + n] = Some(r.new + n);
                out.back[r.new + n] = Some(r.old + n);
            }
        }
        out.in_place(a, b);
        out.find_moved(a, b);
        out
    }

    /// Words that only come in another order in the file, and are the same in the same place of the same page, haven't
    /// changed.
    fn in_place(&mut self, a: &[u32], b: &[u32]) {
        let place = |d: usize, i: usize| {
            let w = &self.texts[d].words[self.bodies[d][i]];
            (w.page, w.at.x0, w.at.y0)
        };
        let cell = |v: f64| (v / (2.0 * PLACE)).floor() as i64;
        let mut at: HashMap<(u32, usize, i64, i64), usize> = HashMap::new();
        for j in (0..b.len()).filter(|&j| self.back[j].is_none()) {
            let (page, x, y) = place(1, j);
            at.insert((b[j], page, cell(x), cell(y)), j);
        }
        for (i, &key) in a.iter().enumerate() {
            if self.pair[i].is_some() {
                continue;
            }
            let (page, x, y) = place(0, i);
            let around = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy)));
            let near = around
                .map(|(dx, dy)| (key, page, cell(x) + dx, cell(y) + dy))
                .find(|key| {
                    at.get(key).is_some_and(|&j| {
                        let (_, u, v) = place(1, j);
                        (x - u).abs() <= PLACE && (y - v).abs() <= PLACE
                    })
                });
            if let Some(j) = near.and_then(|key| at.remove(&key)) {
                self.pair[i] = Some(j);
                self.back[j] = Some(i);
            }
        }
    }

    /// Passages of [`MOVED`] words or more that were taken out in one place and put in at another, if it is sure which:
    /// some [`MOVED`] words of it are nowhere else among what was taken out or put in.
    fn find_moved(&mut self, a: &[u32], b: &[u32]) {
        let free = |left: &dyn Fn(usize) -> bool, n: usize| -> Vec<usize> {
            let mut row = 0;
            (0..n)
                .filter_map(|i| {
                    row = if left(i) { row + 1 } else { 0 };
                    (row >= MOVED).then(|| i + 1 - MOVED)
                })
                .collect()
        };
        let mut once: [HashMap<&[u32], Option<usize>>; 2] = Default::default();
        let old = free(&|i| self.pair[i].is_none(), a.len());
        for &i in &old {
            let seen = once[0].entry(&a[i..i + MOVED]);
            seen.and_modify(|at| *at = None).or_insert(Some(i));
        }
        for j in free(&|j| self.back[j].is_none(), b.len()) {
            let seen = once[1].entry(&b[j..j + MOVED]);
            seen.and_modify(|at| *at = None).or_insert(Some(j));
        }
        for i in old {
            if self.pair[i].is_some() || once[0][&a[i..i + MOVED]].is_none() {
                continue;
            }
            let Some(Some(j)) = once[1].get(&a[i..i + MOVED]).copied() else {
                continue;
            };
            let fits = |i: usize, j: usize| {
                i < a.len()
                    && j < b.len()
                    && a[i] == b[j]
                    && self.pair[i].is_none()
                    && self.back[j].is_none()
            };
            if !(0..MOVED).all(|n| fits(i + n, j + n)) {
                continue;
            }
            let before = (1..=i.min(j)).take_while(|&n| fits(i - n, j - n)).count();
            let after = (MOVED..).take_while(|&n| fits(i + n, j + n)).count();
            let run = Run {
                old: i - before,
                new: j - before,
                len: before + MOVED + after,
            };
            for n in 0..run.len {
                self.pair[run.old + n] = Some(run.new + n);
                self.back[run.new + n] = Some(run.old + n);
            }
            self.moved.push(run);
        }
    }

    /// Which pages are which, by the words on them.
    pub fn pages(&self) -> Pages {
        let page = |d: usize, i: usize| self.word(d, i).page;
        let on = |runs: &[Run]| {
            let mut out: Vec<(usize, usize, usize)> = Vec::new();
            for run in runs {
                for n in 0..run.len {
                    let (p, q) = (page(0, run.old + n), page(1, run.new + n));
                    match out.last_mut().filter(|last| (last.0, last.1) == (p, q)) {
                        Some(last) => last.2 += 1,
                        None => out.push((p, q, 1)),
                    }
                }
            }
            out
        };
        let counts = [0, 1].map(|d| self.texts[d].pages.len());
        Pages::new(counts, &on(&self.runs), &on(&self.moved))
    }

    /// Whether a page has words that aren't in running lines.
    pub fn any(&self, d: usize, page: usize) -> bool {
        !self.on(d, page).is_empty()
    }

    /// How many words of the new document come before a page, to the last one that is in both.
    pub fn reached(&self, d: usize, page: usize) -> usize {
        let start = self.on(d, page).start;
        let from = |r: &Run| if d == 0 { r.old } else { r.new };
        let before = self.runs.partition_point(|r| from(r) < start);
        let last = before.checked_sub(1).map(|n| &self.runs[n]);
        last.map_or(0, |r| r.new + r.len.min(start - from(r)))
    }

    fn word(&self, d: usize, i: usize) -> &page::Word {
        &self.texts[d].words[self.bodies[d][i]]
    }

    /// The words on a page.
    fn on(&self, d: usize, page: usize) -> Range<usize> {
        let from = |p: usize| self.bodies[d].partition_point(|&i| self.texts[d].words[i].page < p);
        from(page)..from(page + 1)
    }

    /// Whether something no longer stands where it stood among the words around it. Unknown if those were laid out anew.
    /// `but` are words that aren't to be asked: its own. `least` is how many lines it takes, counted in both documents.
    pub fn strayed(
        &self,
        at: [(usize, Rect); 2],
        but: [Range<usize>; 2],
        least: usize,
    ) -> Option<bool> {
        let mut shifts = Vec::new();
        let mut known = 0;
        for (d, (page, place)) in at.into_iter().enumerate() {
            let from =
                |p: usize| self.bodies[d].partition_point(|&i| self.texts[d].words[i].page < p);
            let here = from(page)..from(page + 1);
            if here.len() > MOST_AROUND {
                return None;
            }
            let away = |i: usize| {
                let w = self.word(d, i).at;
                let x = (w.x0 - place.x1).max(place.x0 - w.x1).max(0.0);
                x.hypot((w.y0 - place.y1).max(place.y0 - w.y1).max(0.0))
            };
            // The nearest word of each line: the words of one line stay together wherever it goes.
            let mut near: Vec<(f64, usize)> = Vec::new();
            let mut line = None;
            for i in here.filter(|i| !but[d].contains(i)) {
                let (this, far) = (Some(self.word(d, i).line), away(i));
                match near.last_mut().filter(|_| line == this) {
                    Some(nearest) if nearest.0 <= far => {}
                    Some(nearest) => *nearest = (far, i),
                    None => near.push((far, i)),
                }
                line = this;
            }
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            near.truncate(AROUND);
            for (_, i) in near {
                let other = if d == 0 { self.pair[i] } else { self.back[i] };
                known += 1;
                if let Some(o) = other.filter(|&o| self.word(1 - d, o).page == at[1 - d].0) {
                    let (old, new) = if d == 0 { (i, o) } else { (o, i) };
                    shifts.push(self.word(1, new).at.origin() - self.word(0, old).at.origin());
                }
            }
        }
        if known == 0 {
            let size = |d: usize| self.texts[d].pages[at[d].0].size;
            let same = (size(0).0 - size(1).0).abs() < 1.0 && (size(0).1 - size(1).1).abs() < 1.0;
            return same.then(|| (at[1].1.origin() - at[0].1.origin()).hypot() > STILL);
        }
        if known < least {
            return None;
        }
        if shifts.is_empty() {
            return None;
        }
        let half = |of: fn(&Vec2) -> f64| {
            let mut all: Vec<f64> = shifts.iter().map(of).collect();
            let half = all.len() / 2;
            *all.select_nth_unstable_by(half, f64::total_cmp).1
        };
        let middle = Vec2::new(half(|s| s.x), half(|s| s.y));
        let as_one = shifts
            .iter()
            .filter(|s| (**s - middle).hypot() <= STILL / 2.0);
        let whole = as_one.count() + known / AROUND >= known;
        whole.then(|| (at[1].1.origin() - at[0].1.origin() - middle).hypot() > STILL)
    }

    /// Words, such as those in one cell of a table, that are still there and stand elsewhere among the others.
    fn strays(&self, found: &mut Found) {
        let shift = |i: usize, j: usize| self.word(1, j).at.origin() - self.word(0, i).at.origin();
        let mut last: Option<(usize, usize, Vec2)> = None;
        let mut i = 0;
        while i < self.pair.len() {
            let Some(j) = self.pair[i] else {
                (last, i) = (None, i + 1);
                continue;
            };
            let by = shift(i, j);
            let more = (1..)
                .take_while(|&n| {
                    self.pair.get(i + n) == Some(&Some(j + n))
                        && self.word(0, i + n).line == self.word(0, i).line
                        && self.word(1, j + n).line == self.word(1, j).line
                        && (shift(i + n, j + n) - by).hypot() <= STILL / 2.0
                })
                .count();
            let (a, b) = (self.word(0, i), self.word(1, j));
            let along = last == Some((a.page, b.page, by))
                || last.is_some_and(|(p, q, was)| {
                    (p, q) == (a.page, b.page) && (was - by).hypot() <= STILL / 2.0
                });
            let own = [i..i + 1 + more, j..j + 1 + more];
            let place = |d: usize| {
                let all = own[d].clone().map(|i| self.word(d, i).at);
                all.reduce(|a, b| a.union(b)).unwrap_or_default()
            };
            // At the start or the end of a line in one document only: it is running text that was broken elsewhere.
            let ends = |d: usize| {
                let line = self.word(d, own[d].start).line;
                let on = |i: usize| i < self.bodies[d].len() && self.word(d, i).line == line;
                let starts = own[d].start == 0 || !on(own[d].start - 1);
                (starts, !on(own[d].end))
            };
            let look = !along && ends(0) == ends(1);
            for (d, page) in [a.page, b.page].into_iter().enumerate() {
                if look && self.on(d, page).len() > MOST_AROUND {
                    let what = "where words stand: there are too many on the page";
                    found.unsure.push((d, page, what));
                }
            }
            if look
                && self.strayed(
                    [(a.page, place(0)), (b.page, place(1))],
                    own.clone(),
                    2 * LINES,
                ) == Some(true)
            {
                let [old, new] = [0, 1].map(|d| self.side(d, own[d].clone()));
                found.add(Part::Words, Kind::Moved, old, new);
            } else {
                last = Some((a.page, b.page, by));
            }
            i += 1 + more;
        }
    }

    fn side(&self, d: usize, words: impl Iterator<Item = usize>) -> Option<Side> {
        let text = &self.texts[d];
        let side = side(text, words.map(|i| self.bodies[d][i]));
        (!side.boxes.is_empty()).then_some(side)
    }

    pub fn changes(&self, found: &mut Found) {
        // Which page is which.
        let mut shared: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for (i, j) in self.pair.iter().enumerate() {
            if let Some(j) = j {
                let page = |d: usize, i: usize| self.texts[d].words[self.bodies[d][i]].page;
                *shared.entry((page(0, i), page(1, *j))).or_default() += 1;
            }
        }
        let mut most = [HashMap::new(), HashMap::new()];
        for (&(p, q), &n) in &shared {
            for (d, (from, to)) in [(p, q), (q, p)].into_iter().enumerate() {
                let best = most[d].entry(from).or_insert((n, to));
                if n > best.0 {
                    *best = (n, to);
                }
            }
        }
        found.partner = most.map(|m| m.into_iter().map(|(from, (_, to))| (from, to)).collect());

        // What lies between two runs.
        let (mut i, mut j) = (0, 0);
        let end = Run {
            old: self.pair.len(),
            new: self.back.len(),
            len: 0,
        };
        for run in self.runs.iter().chain([&end]) {
            let old = self.side(0, (i..run.old).filter(|&i| self.pair[i].is_none()));
            let new = self.side(1, (j..run.new).filter(|&j| self.back[j].is_none()));
            let kind = match (&old, &new) {
                (Some(_), Some(_)) => Some(Kind::Replaced),
                (Some(_), None) => Some(Kind::Removed),
                (None, Some(_)) => Some(Kind::Added),
                (None, None) => None,
            };
            if let Some(kind) = kind {
                found.add(Part::Words, kind, old, new);
            }
            (i, j) = (run.old + run.len, run.new + run.len);
        }
        for run in &self.moved {
            let old = self.side(0, run.old..run.old + run.len);
            let new = self.side(1, run.new..run.new + run.len);
            found.add(Part::Words, Kind::Moved, old, new);
        }

        self.strays(found);

        // Words that are still there, and look different.
        let word = |d: usize, i: usize| self.word(d, i);
        let [old, new] = self.texts;
        let looks = |i: usize| -> BTreeSet<&'static str> {
            let Some(j) = self.pair[i] else {
                return BTreeSet::new();
            };
            let next = self.pair.get(i + 1) == Some(&Some(j + 1));
            text::looks((old, word(0, i)), (new, word(1, j)), next)
        };
        let mut runs: Vec<(BTreeSet<&'static str>, Run)> = Vec::new();
        let mut i = 0;
        while i < self.pair.len() {
            let first = looks(i);
            let (Some(j), false) = (self.pair[i], first.is_empty()) else {
                i += 1;
                continue;
            };
            let more = (1..)
                .take_while(|&n| {
                    self.pair.get(i + n) == Some(&Some(j + n)) && looks(i + n) == first
                })
                .count();
            let (old, new, len) = (i, j, 1 + more);
            runs.push((first, Run { old, new, len }));
            i += len;
        }
        // What happened to most of the words, such as another font for the whole document, is one change.
        let mut counts: BTreeMap<&BTreeSet<&'static str>, usize> = BTreeMap::new();
        for (looks, run) in &runs {
            *counts.entry(looks).or_default() += run.len;
        }
        let all = self.pair.iter().flatten().count();
        let most = counts.into_iter().find(|(_, n)| 2 * n > all);
        let most = most.map(|(looks, _)| looks.clone()).unwrap_or_default();
        let (most_runs, runs): (Vec<_>, Vec<_>) =
            runs.into_iter().partition(|(looks, _)| *looks == most);
        let whole = most_runs.into_iter().map(|(_, run)| run).collect();
        let each = runs.into_iter().map(|(looks, run)| (looks, vec![run]));
        for (looks, runs) in [(most, whole)].into_iter().chain(each) {
            let old = self.side(0, runs.iter().flat_map(|r| r.old..r.old + r.len));
            let new = self.side(1, runs.iter().flat_map(|r| r.new..r.new + r.len));
            if old.is_some() {
                found.add_looks(Part::Words, Kind::Restyled, old, new, looks);
            }
        }
    }

    /// How many of the words that are still there come before a figure: those of the line above it that end last, or else
    /// of the page before.
    pub fn before(&self, d: usize, figure: &Figure) -> usize {
        let word = |i: usize| self.word(d, i);
        let count = self.bodies[d].len();
        let start = self.bodies[d].partition_point(|&i| self.texts[d].words[i].page < figure.page);
        let on_page = (start..count).take_while(|&i| word(i).page == figure.page);
        let above = |i: &usize| {
            let at = word(*i).at;
            at.y1 <= figure.at.y0 + 3.0 && at.x0 < figure.at.x1 && at.x1 > figure.at.x0
        };
        let last = on_page
            .filter(above)
            .max_by(|&i, &j| {
                let down = |i: usize| (word(i).at.y1 / 3.0).round() as i64;
                down(i).cmp(&down(j)).then(i.cmp(&j))
            })
            .map_or(start, |i| i + 1);
        if d == 0 {
            // As the place in the new document's words.
            let near = self.pair[..last].iter().rev().flatten().next();
            near.map_or(0, |j| j + 1)
        } else {
            (0..last)
                .rev()
                .find(|&j| self.back[j].is_some())
                .map_or(0, |j| j + 1)
        }
    }
}
