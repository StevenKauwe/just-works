//! Running headers, footers and page numbers: lines near a page's top or bottom that come back on other pages. They are
//! taken out of the text, which then runs on from page to page, and compared on their own, each once.
use super::page::Word;
use super::text::Text;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

/// This share of a page, at its top and at its bottom, can hold running lines.
const ZONE: f64 = 0.15;
/// Lines this far apart, in points, are at the same height.
const LEVEL: f64 = 1.5;
/// On this share of the pages a line is a running one even if the other document has none like it.
const OFTEN: f64 = 0.5;
/// What stands for a number that counts the pages, and for the number of pages.
const PAGE: &str = "\u{1}";
const PAGES: &str = "\u{2}";

pub(super) struct Line {
    pub page: usize,
    pub words: Range<usize>,
    bottom: bool,
    /// From the edge it is near.
    height: f64,
    /// Its words with `#` for each number, and the numbers.
    plain: String,
    numbers: Vec<u64>,
    /// The same with what each number stands for. Two lines that say this are the same line.
    pub says: String,
    /// How far the first number that counts pages is from the page's place in the file.
    first: Option<i64>,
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
        let (top, bottom) = line.iter().fold((f64::MAX, f64::MIN), |(t, b), w| {
            (t.min(w.at.y0), b.max(w.at.y1))
        });
        let low = top > tall * (1.0 - ZONE);
        if !(low || bottom < tall * ZONE) {
            continue;
        }
        let (plain, numbers) = plain(line);
        out.push(Line {
            page,
            words,
            bottom: low,
            height: if low { tall - bottom } else { top },
            plain,
            numbers,
            says: String::new(),
            first: None,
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
                    plain.push('#');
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
    let alike: [HashMap<(bool, String), Vec<usize>>; 2] = [0, 1].map(|d| {
        let mut alike: HashMap<_, Vec<usize>> = HashMap::new();
        for (i, l) in both[d].iter().enumerate() {
            alike
                .entry((l.bottom, l.plain.clone()))
                .or_default()
                .push(i);
        }
        alike
    });
    // How far number `k` of a line is from the page's place, if it counts the pages: a line like it on one of the next
    // two pages is as many higher.
    let counting = |d: usize, i: usize, k: usize| -> Option<i64> {
        let lines: &Vec<Line> = &both[d];
        let line = &lines[i];
        let like = &alike[d][&(line.bottom, line.plain.clone())];
        let off = |l: &Line| l.numbers[k] as i64 - l.page as i64;
        let n = like.partition_point(|&j| j < i);
        let near = &like[n.saturating_sub(4)..(n + 5).min(like.len())];
        near.iter()
            .map(|&j| &lines[j])
            .any(|l| (1..=2).contains(&l.page.abs_diff(line.page)) && off(l) == off(line))
            .then(|| off(line))
    };
    let said: Vec<Vec<(String, Option<i64>)>> = [0, 1]
        .map(|d| {
            let other = 1 - d;
            let mut theirs: HashMap<(bool, &str, usize), Option<i64>> = HashMap::new();
            let say = |i: usize, theirs: &mut HashMap<_, _>| {
                let line: &Line = &both[d][i];
                let like = alike[other].get(&(line.bottom, line.plain.clone()));
                let mut first = None;
                let mut says = String::new();
                let mut k = 0;
                for c in line.plain.chars() {
                    if c != '#' || k >= line.numbers.len() {
                        says.push(c);
                        continue;
                    }
                    let n = line.numbers[k];
                    let off = n as i64 - line.page as i64;
                    // Alone in its document, it counts pages if the one like it in the other does, from the same start.
                    let counted = counting(d, i, k).or_else(|| {
                        let alone = alike[d][&(line.bottom, line.plain.clone())].len() == 1;
                        let theirs = *theirs
                            .entry((line.bottom, line.plain.as_str(), k))
                            .or_insert_with(|| like?.iter().find_map(|&j| counting(other, j, k)));
                        theirs.filter(|&t| alone && t == off)
                    });
                    let all = |d: usize, n: u64| n == counts[d] as u64;
                    let total = || {
                        all(d, n)
                            && like.is_some_and(|like| {
                                let first = &both[other][like[0]];
                                all(other, first.numbers[k])
                            })
                    };
                    if counted.is_some() {
                        says += PAGE;
                        first = first.or(counted);
                    } else if total() {
                        says += PAGES;
                    } else {
                        says += &n.to_string();
                    }
                    k += 1;
                }
                (says, first)
            };
            (0..both[d].len()).map(|i| say(i, &mut theirs)).collect()
        })
        .into();
    for (lines, said) in both.iter_mut().zip(said) {
        for (line, (says, first)) in lines.iter_mut().zip(said) {
            (line.says, line.first) = (says, first);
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

/// Lines of one document that say the same, by where they are and in the order they first come.
pub(super) struct Group<'a> {
    pub lines: Vec<&'a Line>,
}

impl Group<'_> {
    pub fn first(&self) -> &Line {
        self.lines[0]
    }
    pub fn pages(&self) -> BTreeSet<usize> {
        self.lines.iter().map(|l| l.page).collect()
    }
    fn key(&self) -> (bool, &str) {
        (self.first().bottom, &self.first().says)
    }
}

fn groups(lines: &[Line]) -> Vec<Group<'_>> {
    let mut by: BTreeMap<(bool, &str), Vec<&Line>> = BTreeMap::new();
    for l in lines {
        by.entry((l.bottom, &l.says)).or_default().push(l);
    }
    let mut out: Vec<Group<'_>> = by.into_values().map(|lines| Group { lines }).collect();
    out.sort_by_key(|g| (g.first().page, g.first().words.start));
    out
}

/// What became of the running lines.
pub(super) struct Compared<'a> {
    /// In both. The first of the three says whether they are on other pages now, or count from another number.
    pub both: Vec<(bool, Group<'a>, Group<'a>)>,
    /// Another one in the same place.
    pub replaced: Vec<(Group<'a>, Group<'a>)>,
    pub removed: Vec<Group<'a>>,
    pub added: Vec<Group<'a>>,
}

pub(super) fn compare<'a>(lines: &'a [Vec<Line>; 2], pages: [usize; 2]) -> Compared<'a> {
    let mut out = Compared {
        both: Vec::new(),
        replaced: Vec::new(),
        removed: Vec::new(),
        added: Vec::new(),
    };
    let old = groups(&lines[0]);
    let mut new: Vec<Option<Group<'a>>> = groups(&lines[1]).into_iter().map(Some).collect();
    let at: HashMap<(bool, String), usize> = new
        .iter()
        .enumerate()
        .filter_map(|(n, g)| g.as_ref().map(|g| (g.key().0, g.key().1, n)))
        .map(|(bottom, says, n)| ((bottom, says.to_string()), n))
        .collect();
    let mut left = Vec::new();
    for g in old {
        let same = at.get(&(g.key().0, g.key().1.to_string()));
        match same.and_then(|&n| new[n].take()) {
            Some(h) => {
                let elsewhere = !same_pages(&g.pages(), pages[0], &h.pages(), pages[1])
                    || g.first().first.is_some() && start(&g) != start(&h);
                out.both.push((elsewhere, g, h));
            }
            None => left.push(g),
        }
    }
    // What is left at about the same height was put in the other's place.
    let mut new: Vec<Group<'a>> = new.into_iter().flatten().collect();
    for g in left {
        let far = |h: &Group<'_>| (h.first().height - g.first().height).abs();
        let near = new
            .iter()
            .enumerate()
            .filter(|(_, h)| h.first().bottom == g.first().bottom && far(h) <= 8.0 * LEVEL)
            .min_by(|a, b| far(a.1).total_cmp(&far(b.1)))
            .map(|(n, _)| n);
        match near {
            Some(n) => out.replaced.push((g, new.remove(n))),
            None => out.removed.push(g),
        }
    }
    out.added = new;
    out
}

/// What most of the page numbers in a group count from.
fn start(g: &Group<'_>) -> Option<i64> {
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    for first in g.lines.iter().filter_map(|l| l.first) {
        *counts.entry(first).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by_key(|&(first, n)| (n, first))
        .map(|(first, _)| first)
}

/// Whether what is on pages `a` of one document is on the like pages `b` of another, which can have more or fewer
/// pages: on all of both, on all but the first, on the first few, on every other, and so on.
pub(super) fn same_pages(
    a: &BTreeSet<usize>,
    of_a: usize,
    b: &BTreeSet<usize>,
    of_b: usize,
) -> bool {
    let turns = |on: &BTreeSet<usize>, pages: usize, from: usize, step: usize| {
        let mut turns: Vec<bool> = (from..pages)
            .step_by(step)
            .map(|p| on.contains(&p))
            .collect();
        turns.dedup();
        turns
    };
    let alike = |from, step| turns(a, of_a, from, step) == turns(b, of_b, from, step);
    alike(0, 1) || alike(0, 2) && alike(1, 2)
}

impl Line {
    /// As many of a group's lines look different enough from each other.
    pub fn words<'t>(&self, text: &'t Text) -> &'t [Word] {
        &text.words[self.words.clone()]
    }
}
