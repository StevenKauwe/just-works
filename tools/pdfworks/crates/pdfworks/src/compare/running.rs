//! Running headers, footers and page numbers: lines near a page's top or bottom that come back on other pages. They are
//! taken out of the text, which then runs on from page to page, and compared on their own, each once.
use super::page::Word;
use super::pages::{On, Pages};
use super::shown::as_far;
use super::text::{self, Text};
use super::words::{STILL, Words};
use super::{Change, Found, Kind, Part, Side, rect, side};
use hayro::kurbo::Rect;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

/// This share of a page, at its top and at its bottom, can hold running lines.
const ZONE: f64 = 0.15;
/// Lines this far apart, in points, are at the same height.
const LEVEL: f64 = 1.5;
/// On this share of the pages a line is a running one even if the other document has none like it.
const OFTEN: f64 = 0.5;
/// A line is held against this many of those that say the same, if it isn't sure which of them it was.
const WAYS: usize = 8;
/// Another line this much higher or lower, in points, on the same page took a line's place.
const PLACE: f64 = 12.0;
/// What stands for any number, for one that counts the pages, and for the number of pages. No word has such a letter.
const NUMBER: char = '\u{3}';
const PAGE: &str = "\u{1}";
const PAGES: &str = "\u{2}";

/// Whether a line is at the bottom, and its words without their numbers.
type Plain = (bool, String);

pub(super) struct Line {
    pub page: usize,
    pub words: Range<usize>,
    bottom: bool,
    at: Rect,
    /// From the edge it is near.
    height: f64,
    /// Its words with [`NUMBER`] for each number, and the numbers.
    plain: String,
    numbers: Vec<u64>,
    /// The same with what each number stands for. Two lines that say this are the same line.
    says: String,
    /// How far each number that counts pages is from the page's place in the file.
    counts: Vec<i64>,
}

/// The lines near the edges of the pages.
fn lines(text: &Text) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let mut at = 0;
    for line in text
        .words
        .chunk_by(|a, b| (a.page, a.line) == (b.page, b.line))
    {
        let words = at..at + line.len();
        at = words.end;
        let page = line[0].page;
        let tall = f64::from(text.pages[page].size.1);
        let at = line.iter().map(|w| w.at).reduce(|a, b| a.union(b));
        let at = at.unwrap_or_default();
        let (top, bottom) = (at.y0, at.y1);
        let low = top > tall * (1.0 - ZONE);
        if !(low || bottom < tall * ZONE) {
            continue;
        }
        let (plain, numbers) = plain(line);
        out.push(Line {
            page,
            words,
            at,
            bottom: low,
            height: if low { tall - bottom } else { top },
            plain,
            numbers,
            says: String::new(),
            counts: Vec::new(),
        });
    }
    out
}

fn plain(words: &[Word]) -> (String, Vec<u64>) {
    let (mut plain, mut numbers) = (String::new(), Vec::new());
    for word in words {
        let mut rest = word.key.as_str();
        while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
            let (before, from) = rest.split_at(start);
            let end = from
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(from.len());
            plain += before;
            match from[..end].parse() {
                // A number of pages has no zero before it and isn't long.
                Ok(n) if end <= 5 && (end == 1 || !from.starts_with('0')) => {
                    plain.push(NUMBER);
                    numbers.push(n);
                }
                _ => plain += &from[..end],
            }
            rest = &from[end..];
        }
        plain += rest;
        plain.push(' ');
    }
    (plain, numbers)
}

/// The running lines of both documents.
pub(super) fn find(old: &Text, new: &Text) -> [Vec<Line>; 2] {
    let mut both = [lines(old), lines(new)];
    let counts = [old.pages.len(), new.pages.len()];
    let alike: [HashMap<Plain, Vec<usize>>; 2] = [0, 1].map(|d| {
        let mut alike: HashMap<_, Vec<usize>> = HashMap::new();
        for (i, l) in both[d].iter().enumerate() {
            alike
                .entry((l.bottom, l.plain.clone()))
                .or_default()
                .push(i);
        }
        alike
    });
    // How far number `k` of a line is from the page's place, if it counts the pages: so it is on three pages or more, with
    // no more than one between two of them, or on every page that has such a line.
    let counting: [HashSet<(usize, usize)>; 2] = [0, 1].map(|d| {
        let mut counting = HashSet::new();
        for like in alike[d].values() {
            for k in 0..both[d][like[0]].numbers.len() {
                let mut by: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
                for &i in like {
                    by.entry(both[d][i].off(k)).or_default().push(i);
                }
                let one = by.len() == 1;
                for lines in by.values() {
                    let page = |i: &usize| both[d][*i].page;
                    for near in lines.chunk_by(|i, j| page(j) - page(i) <= 2) {
                        let pages = near.chunk_by(|i, j| page(i) == page(j)).count();
                        if pages >= 3 || one && pages >= 2 {
                            counting.extend(near.iter().map(|&i| (i, k)));
                        }
                    }
                }
            }
        }
        counting
    });
    // What the numbers of such lines mostly count from. A line that fits it counts pages too, if it is the only one.
    let from: [HashMap<(&Plain, usize), i64>; 2] = [0, 1].map(|d| {
        let mut from = HashMap::new();
        for (key, like) in &alike[d] {
            for k in 0..both[d][like[0]].numbers.len() {
                let mut by: BTreeMap<i64, usize> = BTreeMap::new();
                for &i in like.iter().filter(|&&i| counting[d].contains(&(i, k))) {
                    *by.entry(both[d][i].off(k)).or_default() += 1;
                }
                if let Some((&off, _)) = by.iter().max_by_key(|(_, n)| **n) {
                    from.insert((key, k), off);
                }
            }
        }
        from
    });
    let said: [Vec<(String, Vec<i64>)>; 2] = [0, 1].map(|d| {
        let say = |(i, line): (usize, &Line)| {
            let key = (line.bottom, line.plain.clone());
            let (mut says, mut counts_from) = (String::new(), Vec::new());
            // What came after the last number, if that counts pages.
            let mut after: Option<String> = None;
            let mut k = 0;
            for c in line.plain.chars() {
                if c != NUMBER {
                    says.push(c);
                    if let Some(after) = &mut after {
                        after.push(c);
                    }
                    continue;
                }
                let n = line.numbers[k];
                let fits = || from[1 - d].get(&(&key, k)) == Some(&line.off(k));
                // "Page 3 of 6", "3/6", "3 von 6".
                let of = |after: &String| {
                    let letters = after.chars().filter(|c| c.is_alphanumeric()).count();
                    letters <= 3 && after.split_whitespace().count() <= 1
                };
                if counting[d].contains(&(i, k)) || fits() {
                    says += PAGE;
                    counts_from.push(line.off(k));
                    after = Some(String::new());
                } else {
                    if n == counts[d] as u64 && after.as_ref().is_some_and(of) {
                        says += PAGES;
                    } else {
                        says += &n.to_string();
                    }
                    after = None;
                }
                k += 1;
            }
            (says, counts_from)
        };
        both[d].iter().enumerate().map(say).collect()
    });
    for (lines, said) in both.iter_mut().zip(said) {
        for (line, said) in lines.iter_mut().zip(said) {
            (line.says, line.counts) = said;
        }
    }

    // What comes back at the same height, and how often.
    let back: [HashMap<(bool, String), usize>; 2] = [0, 1].map(|d| {
        let mut places: HashMap<(bool, &str), Vec<(f64, usize)>> = HashMap::new();
        for l in &both[d] {
            let places = places.entry((l.bottom, &l.says)).or_default();
            places.push((l.height, l.page));
        }
        let mut back = HashMap::new();
        for ((bottom, says), mut places) in places {
            places.sort_by(|a, b| a.0.total_cmp(&b.0));
            let level = places.chunk_by(|a, b| b.0 - a.0 <= LEVEL);
            let pages = level.map(|l| l.iter().map(|p| p.1).collect::<BTreeSet<_>>().len());
            let most = pages.max().unwrap_or_default();
            if most > 1 {
                back.insert((bottom, says.to_string()), most);
            }
        }
        back
    });
    // Heights that have one on most pages: another line there is a running one too, if only on that page.
    let slots: [Vec<(bool, f64)>; 2] = [0, 1].map(|d| {
        let mut out = Vec::new();
        for bottom in [false, true] {
            let mut places: Vec<(f64, usize)> = both[d]
                .iter()
                .filter(|l| l.bottom == bottom && back[d].contains_key(&(bottom, l.says.clone())))
                .map(|l| (l.height, l.page))
                .collect();
            places.sort_by(|a, b| a.0.total_cmp(&b.0));
            for level in places.chunk_by(|a, b| b.0 - a.0 <= LEVEL) {
                let pages: BTreeSet<usize> = level.iter().map(|p| p.1).collect();
                if pages.len() >= 3 && pages.len() as f64 >= OFTEN * counts[d] as f64 {
                    out.push((bottom, level[level.len() / 2].0));
                }
            }
        }
        out
    });
    let strong = |d: usize, l: &Line, key: &(bool, String)| {
        back[d]
            .get(key)
            .is_some_and(|&n| n as f64 >= OFTEN * counts[d] as f64)
            || slots[d]
                .iter()
                .any(|s| s.0 == l.bottom && (s.1 - l.height).abs() <= LEVEL)
    };
    let sure: [HashSet<(bool, String)>; 2] = [0, 1].map(|d| {
        let keyed = both[d].iter().map(|l| (l, (l.bottom, l.says.clone())));
        keyed
            .filter(|(l, key)| {
                strong(d, l, key) || back[d].contains_key(key) && back[1 - d].contains_key(key)
            })
            .map(|(_, key)| key)
            .collect()
    });
    both.map(|lines| {
        let running = |l: &Line| {
            let key = (l.bottom, l.says.clone());
            sure.iter().any(|s| s.contains(&key))
        };
        lines.into_iter().filter(running).collect()
    })
}

impl Line {
    /// How far number `k` is from the page's place.
    fn off(&self, k: usize) -> i64 {
        self.numbers[k] as i64 - self.page as i64
    }

    fn key(&self) -> (bool, &str) {
        (self.bottom, &self.says)
    }

    fn words<'t>(&self, text: &'t Text) -> &'t [Word] {
        &text.words[self.words.clone()]
    }
}

const ANEW: &str = "whether what comes back near the edge of pages is on the right ones, since the text is laid out anew";
const STANDS: &str =
    "where a header or footer stands, since the page or the text on it is laid out anew";

/// Lines by their number, on the two sides of a difference.
type Lines = [BTreeSet<usize>; 2];

/// Holds the running lines of every page against those of the page it was.
struct Running<'a> {
    texts: &'a [Text; 2],
    lines: &'a [Vec<Line>; 2],
    words: &'a Words<'a>,
    pages: &'a Pages,
    found: &'a mut Found,
    /// Lines that the other document doesn't have on that page.
    left: Lines,
    /// The same that stand elsewhere, and that look different, by the first of their kind.
    moved: BTreeMap<usize, Lines>,
    restyled: BTreeMap<usize, (Lines, BTreeSet<&'static str>)>,
}

/// What became of the running lines.
pub(super) fn changes(
    texts: &[Text; 2],
    lines: &[Vec<Line>; 2],
    words: &Words<'_>,
    pages: &Pages,
    found: &mut Found,
) {
    let mut kinds: BTreeMap<(bool, &str), [Vec<usize>; 2]> = BTreeMap::new();
    for d in [0, 1] {
        for (i, line) in lines[d].iter().enumerate() {
            kinds.entry(line.key()).or_default()[d].push(i);
        }
    }
    let mut running = Running {
        texts,
        lines,
        words,
        pages,
        found,
        left: Lines::default(),
        moved: BTreeMap::new(),
        restyled: BTreeMap::new(),
    };
    for like in kinds.values() {
        running.kind(like);
    }
    running.tell(&kinds);
}

impl Running<'_> {
    /// Lines that say the same, in the order of the pages.
    fn kind(&mut self, like: &[Vec<usize>; 2]) {
        if like.iter().any(Vec::is_empty) {
            for d in [0, 1] {
                self.left[d].extend(&like[d]);
            }
            return;
        }
        let of_page = [0, 1].map(|d: usize| -> HashMap<usize, &[usize]> {
            let pages = like[d].chunk_by(|&i, &j| self.lines[d][i].page == self.lines[d][j].page);
            pages.map(|l| (self.lines[d][l[0]].page, l)).collect()
        });
        let on = |d: usize, page: usize| of_page[d].get(&page).copied().unwrap_or_default();
        let counts =
            [0, 1].map(|d| -> On { of_page[d].iter().map(|(p, l)| (*p, l.len())).collect() });
        let checked = self.pages.check([&counts[0], &counts[1]]);
        for d in [0, 1] {
            self.unsure(d, &checked.unsure[d], ANEW);
            for &page in &checked.wrong[d] {
                let there = self.pages.with(d, page).iter();
                let other = there.max_by_key(|&&p| on(1 - d, p).len());
                let other = other.map_or(&[][..], |&p| on(1 - d, p));
                let (own, theirs) = match d {
                    0 => self.apart([on(0, page), other]).1.into(),
                    _ => {
                        let [a, b] = self.apart([other, on(1, page)]).1;
                        (b, a)
                    }
                };
                self.left[d].extend(own);
                self.left[1 - d].extend(theirs);
            }
        }

        let raw = [0, 1].map(|d: usize| {
            let lines = like[d].iter().map(|&i| (&self.lines[d][i].numbers, i));
            lines.collect::<HashMap<_, _>>()
        });
        // Every line against the one it was.
        let first = like[1][0];
        for (&page, old) in &of_page[0] {
            if let Some(other) = self.pages.held(0, page) {
                for (i, j) in self.apart([old, on(1, other)]).0 {
                    self.pair(first, i, j);
                    // The letters of a number against the same number, wherever that is now.
                    let (a, b) = (&self.lines[0][i].numbers, &self.lines[1][j].numbers);
                    if let Some(&like) = raw[0].get(b).filter(|_| a != b)
                        && self.looks([like, j]).contains("shape")
                    {
                        self.restyle(first, [i, j], BTreeSet::from(["shape"]));
                    }
                }
            }
        }
        let steady = [0, 1].map(|d| {
            let line = |i: &usize| &self.lines[d][*i];
            let size = |l: &Line| self.texts[d].pages[l.page].size;
            let a = line(&like[d][0]);
            let b = like[d].iter().map(line);
            b.into_iter()
                .all(|b| as_far(a.at, b.at, [size(a), size(b)]))
        });
        let starts = [0, 1].map(|d| -> BTreeSet<&[i64]> {
            let lines = like[d].iter().map(|&i| &self.lines[d][i].counts[..]);
            lines.collect()
        });
        for d in [0, 1] {
            let ways = || {
                let all = &like[1 - d];
                all.iter().step_by(all.len() / WAYS + 1).chain(all.last())
            };
            for &i in &like[d] {
                let line = &self.lines[d][i];
                if self.pages.held(d, line.page).is_some() {
                    continue;
                }
                let there = self.pages.with(d, line.page).iter();
                let mut others: Vec<usize> = there
                    .flat_map(|&p| on(1 - d, p).iter().take(WAYS).copied())
                    .collect();
                others.extend(ways());
                others.extend(raw[1 - d].get(&line.numbers));
                self.among(d, i, &others, first, steady == [true; 2], &starts);
            }
        }
    }

    fn unsure(&mut self, d: usize, pages: &[usize], what: &'static str) {
        self.found
            .unsure
            .extend(pages.iter().map(|&p| (d, p, what)));
    }

    /// Lines of two pages that say the same: those that stand in the same place are the same ones, then the rest in turn.
    /// Also those that are left.
    fn apart(&self, both: [&[usize]; 2]) -> (Vec<(usize, usize)>, [Vec<usize>; 2]) {
        let at = |d: usize, i: usize| self.lines[d][i].at.origin();
        let cell = |v: f64| (v / STILL).floor() as i64;
        let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for &j in both[1].iter().rev() {
            let at = at(1, j);
            cells.entry((cell(at.x), cell(at.y))).or_default().push(j);
        }
        let mut pairs = Vec::new();
        let mut left: Vec<usize> = Vec::new();
        for &i in both[0] {
            let (x, y) = (cell(at(0, i).x), cell(at(0, i).y));
            let around = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (x + dx, y + dy)));
            let near = around
                .filter_map(|c| cells.get(&c).and_then(|all| all.last()).map(|&j| (c, j)))
                .map(|(c, j)| ((at(1, j) - at(0, i)).hypot(), c))
                .filter(|(far, _)| *far <= STILL)
                .min_by(|a, b| a.0.total_cmp(&b.0));
            match near.and_then(|(_, c)| cells.get_mut(&c)?.pop()) {
                Some(j) => pairs.push((i, j)),
                None => left.push(i),
            }
        }
        let mut right: Vec<usize> = cells.into_values().flatten().collect();
        right.sort_unstable();
        let both = left.len().min(right.len());
        pairs.extend(left.drain(..both).zip(right.drain(..both)));
        (pairs, [left, right])
    }

    /// A line and the one it was, on pages that are the same.
    fn pair(&mut self, kind: usize, i: usize, j: usize) {
        let (a, b) = (&self.lines[0][i], &self.lines[1][j]);
        if a.counts != b.counts && a.numbers != b.numbers {
            self.left[0].insert(i);
            self.left[1].insert(j);
            return;
        }
        match self.stands(a.page, a.at, b.page, b.at) {
            Some(true) => {}
            Some(false) => {
                let moved = self.moved.entry(kind).or_default();
                moved[0].insert(i);
                moved[1].insert(j);
            }
            None => {
                self.unsure(0, &[a.page], STANDS);
                self.unsure(1, &[b.page], STANDS);
            }
        }
        let looks = self.looks([i, j]);
        self.restyle(kind, [i, j], looks);
    }

    /// Whether something stands where it did, on pages that are the same: as far from the edges, or from the words around
    /// it.
    fn stands(&self, p: usize, a: Rect, q: usize, b: Rect) -> Option<bool> {
        let sizes = [self.texts[0].pages[p].size, self.texts[1].pages[q].size];
        if as_far(a, b, sizes)
            || self.words.strayed([(p, a), (q, b)], [0..0, 0..0], 1) == Some(false)
        {
            return Some(true);
        }
        (sizes[0] == sizes[1]).then_some(false)
    }

    /// A line on a page that was laid out anew, and those it can have been.
    fn among(
        &mut self,
        d: usize,
        i: usize,
        others: &[usize],
        kind: usize,
        steady: bool,
        starts: &[BTreeSet<&[i64]>; 2],
    ) {
        let line = &self.lines[d][i];
        let other = |j: &usize| &self.lines[1 - d][*j];
        let way = |j: usize| if d == 0 { [i, j] } else { [j, i] };
        let counts = |l: &Line| l.counts == line.counts || l.numbers == line.numbers;
        if !others.iter().map(other).any(counts) {
            if starts.iter().any(|s| s.len() > 1) {
                self.unsure(d, &[line.page], ANEW);
            } else {
                self.left[d].insert(i);
                return;
            }
        }
        let size = |d: usize, l: &Line| self.texts[d].pages[l.page].size;
        let as_it_was = |l: &Line| as_far(l.at, line.at, [size(1 - d, l), size(d, line)]);
        if !others.iter().map(other).any(as_it_was) {
            let resized = size(1 - d, other(&others[0])) != size(d, line);
            if steady && !resized {
                let moved = self.moved.entry(kind).or_default();
                let [i, j] = way(others[0]);
                moved[0].insert(i);
                moved[1].insert(j);
            } else {
                self.unsure(d, &[line.page], STANDS);
            }
        }
        let looks = others.iter().map(|&j| (self.looks(way(j)), j));
        if let Some((looks, j)) = looks.min_by_key(|(l, _)| l.len()) {
            self.restyle(kind, way(j), looks);
        }
    }

    fn looks(&self, [i, j]: [usize; 2]) -> BTreeSet<&'static str> {
        let [old, new] = self.texts;
        let (a, b) = (self.lines[0][i].words(old), self.lines[1][j].words(new));
        let both = a.iter().zip(b).enumerate();
        both.flat_map(|(n, (x, y))| {
            let next = a.get(n + 1).zip(b.get(n + 1));
            let next = next.is_some_and(|(x, y)| x.key == y.key);
            text::looks((old, x), (new, y), next)
        })
        .collect()
    }

    fn restyle(&mut self, kind: usize, [i, j]: [usize; 2], looks: BTreeSet<&'static str>) {
        if !looks.is_empty() {
            let (lines, all) = self.restyled.entry(kind).or_default();
            lines[0].insert(i);
            lines[1].insert(j);
            all.extend(looks);
        }
    }

    /// Lines as they are reported: every text there is among them, and where each is.
    fn side(&self, d: usize, lines: &BTreeSet<usize>) -> Option<Side> {
        let mut all = Side::default();
        let mut texts = BTreeSet::new();
        for &i in lines {
            let one = side(&self.texts[d], self.lines[d][i].words.clone());
            all.boxes.extend(one.boxes);
            if texts.insert(one.text.clone()) {
                if !all.text.is_empty() {
                    all.text += " | ";
                }
                all.text += &one.text;
            }
        }
        (!all.boxes.is_empty()).then_some(all)
    }

    /// Lines that are in the text now, away from the edge, or were.
    fn in_the_text(&mut self) {
        for d in [0, 1] {
            let kind = [Kind::Added, Kind::Removed][d];
            let mut words: HashMap<String, Vec<usize>> = HashMap::new();
            for (n, (_, c)) in self.found.changes.iter().enumerate() {
                let side = if d == 0 { &c.new } else { &c.old };
                if let Some(side) = side
                    .as_ref()
                    .filter(|_| (c.part, c.kind) == (Part::Words, kind))
                {
                    words.entry(side.text.clone()).or_default().push(n);
                }
            }
            let mut gone = HashSet::new();
            for i in self.left[d].clone() {
                let line = &self.lines[d][i];
                let side_of = |c: &Change| if d == 0 { c.new.clone() } else { c.old.clone() };
                let text = side(&self.texts[d], line.words.clone());
                let with = self.pages.with(d, line.page);
                let Some(all) = words.get_mut(&text.text) else {
                    continue;
                };
                let on = |n: &usize| {
                    let side = side_of(&self.found.changes[*n].1);
                    side.is_some_and(|s| with.contains(&s.boxes[0].page))
                };
                let Some(n) = all.iter().position(on).map(|n| all.swap_remove(n)) else {
                    continue;
                };
                let Some(there) = side_of(&self.found.changes[n].1) else {
                    continue;
                };
                let (page, at) = (there.boxes[0].page, rect(&there.boxes[0]));
                let (here, other) = ((line.page, line.at), (page, at));
                let (a, b) = if d == 0 { (here, other) } else { (other, here) };
                let held = self.pages.held(d, line.page).is_some();
                self.left[d].remove(&i);
                gone.insert(n);
                if !held {
                    self.unsure(0, &[a.0], ANEW);
                    self.unsure(1, &[b.0], ANEW);
                } else if self.stands(a.0, a.1, b.0, b.1) != Some(true) {
                    let (a, b) = if d == 0 { (text, there) } else { (there, text) };
                    self.found.add(Part::Running, Kind::Moved, Some(a), Some(b));
                }
            }
            let mut n = 0;
            self.found.changes.retain(|_| {
                n += 1;
                !gone.contains(&(n - 1))
            });
        }
    }

    fn tell(mut self, kinds: &BTreeMap<(bool, &str), [Vec<usize>; 2]>) {
        self.in_the_text();

        // What is at the other edge now.
        let mut by: BTreeMap<(usize, &str), Vec<usize>> = BTreeMap::new();
        for &j in &self.left[1] {
            let line = &self.lines[1][j];
            by.entry((line.page, &line.says)).or_default().push(j);
        }
        let gone_over = |l: &Line| {
            let none = |bottom: bool, d: usize| {
                kinds
                    .get(&(bottom, &*l.says))
                    .is_none_or(|k| k[d].is_empty())
            };
            none(l.bottom, 1) && none(!l.bottom, 0)
        };
        let mut over: BTreeMap<&str, Lines> = BTreeMap::new();
        for i in self.left[0].clone() {
            let a = &self.lines[0][i];
            let across = self.pages.with(0, a.page).iter().find_map(|&q| {
                let there = by.get_mut(&(q, &a.says))?;
                let n = there
                    .iter()
                    .position(|&j| self.lines[1][j].bottom != a.bottom)?;
                Some(there.swap_remove(n))
            });
            let Some(j) = across else {
                continue;
            };
            let b = &self.lines[1][j];
            self.left[0].remove(&i);
            self.left[1].remove(&j);
            if self.pages.held(0, a.page).is_some() || gone_over(a) {
                let both = over.entry(&a.says).or_default();
                both[0].insert(i);
                both[1].insert(j);
            } else {
                self.unsure(0, &[a.page], ANEW);
                self.unsure(1, &[b.page], ANEW);
            }
        }
        // All of them are there now, if they moved with the edge they are at.
        for both in over.values_mut() {
            for d in [0, 1] {
                let Some(&i) = both[d].first() else {
                    continue;
                };
                if gone_over(&self.lines[0][*both[0].first().unwrap_or(&0)]) {
                    let all = &kinds[&self.lines[d][i].key()][d];
                    for i in all {
                        if self.left[d].remove(i) {
                            both[d].insert(*i);
                        }
                    }
                }
            }
        }

        // What took the place of another.
        let mut free: BTreeMap<(usize, bool), Vec<usize>> = BTreeMap::new();
        for &j in &self.left[1] {
            let line = &self.lines[1][j];
            free.entry((line.page, line.bottom)).or_default().push(j);
        }
        let mut replaced: BTreeMap<[(bool, &str); 2], Lines> = BTreeMap::new();
        for i in self.left[0].clone() {
            let a = &self.lines[0][i];
            let far = |j: usize| {
                let b = &self.lines[1][j];
                let down = (a.height - b.height).abs();
                (down <= PLACE).then(|| (down.round(), (a.at.x0 - b.at.x0).abs()))
            };
            let with = self.pages.with(0, a.page).iter();
            let near = with
                .flat_map(|&q| {
                    let there = free.get(&(q, a.bottom)).into_iter().flatten().enumerate();
                    there.filter_map(move |(n, &j)| Some((far(j)?, (q, n))))
                })
                .min_by(|a, b| a.0.0.total_cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)));
            let Some(j) =
                near.and_then(|(_, (q, n))| Some(free.get_mut(&(q, a.bottom))?.swap_remove(n)))
            else {
                continue;
            };
            self.left[0].remove(&i);
            self.left[1].remove(&j);
            let both = replaced
                .entry([a.key(), self.lines[1][j].key()])
                .or_default();
            both[0].insert(i);
            both[1].insert(j);
        }
        // The same on pages that have no like: there are more of them, or fewer.
        for d in [0, 1] {
            let mut by: HashMap<(bool, &str), [(bool, &str); 2]> = HashMap::new();
            for keys in replaced.keys() {
                by.entry(keys[d]).or_insert(*keys);
            }
            for i in self.left[d].clone() {
                let line = &self.lines[d][i];
                let Some(keys) = by.get(&line.key()) else {
                    continue;
                };
                if self.pages.held(d, line.page).is_none()
                    && let Some(both) = replaced.get_mut(keys)
                {
                    self.left[d].remove(&i);
                    both[d].insert(i);
                }
            }
        }

        let mut told = Vec::new();
        let mut single: BTreeMap<(usize, (bool, &str)), Lines> = BTreeMap::new();
        for d in [0, 1] {
            for &i in &self.left[d] {
                let lines = single.entry((d, self.lines[d][i].key())).or_default();
                lines[d].insert(i);
            }
        }
        let none = BTreeSet::new;
        told.extend(replaced.values().map(|l| (Kind::Replaced, l, none())));
        told.extend(over.values().map(|l| (Kind::Moved, l, none())));
        told.extend(self.moved.values().map(|l| (Kind::Moved, l, none())));
        for ((d, _), lines) in &single {
            told.push(([Kind::Removed, Kind::Added][*d], lines, none()));
        }
        for (lines, looks) in self.restyled.values() {
            told.push((Kind::Restyled, lines, looks.clone()));
        }
        let told: Vec<_> = told
            .into_iter()
            .map(|(kind, l, looks)| (kind, self.side(0, &l[0]), self.side(1, &l[1]), looks))
            .collect();
        for (kind, old, new, looks) in told {
            self.found.add_looks(Part::Running, kind, old, new, looks);
        }
    }
}
