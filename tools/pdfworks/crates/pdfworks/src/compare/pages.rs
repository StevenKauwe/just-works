//! Which pages of one document are which of the other, by the text that runs through them, and whether what comes back
//! from page to page is on the same ones.
use std::collections::{BTreeMap, BTreeSet};

/// Fewer words than this that two pages share don't make them the same, unless they share none with any other.
const FEW: usize = 3;

/// Any of the pages between two others can be any of those there now, but not one further off than this.
const NEAR: usize = 16;

/// How often something is on each page that it is on.
pub(super) type On = BTreeMap<usize, usize>;

pub(super) struct Pages {
    /// For each page of the old and of the new document, the pages of the other that it is on. None if it was added or
    /// removed, and several if the text was laid out anew.
    with: [Vec<Vec<usize>>; 2],
    /// Whether there are as many pages, and none became another by number.
    stayed: bool,
}

/// The pages of both documents where something isn't as often as it was.
#[derive(Default)]
pub(super) struct Checked {
    pub wrong: [Vec<usize>; 2],
    /// The same, but it can't be told: the text was laid out anew, and the pages it is on now differ in this.
    pub unsure: [Vec<usize>; 2],
}

impl Pages {
    /// From the passages both have, in order, and those that moved: an old page, a new page and how many words of it.
    pub fn new(
        counts: [usize; 2],
        runs: &[(usize, usize, usize)],
        moved: &[(usize, usize, usize)],
    ) -> Self {
        let mut shared: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for &(p, q, n) in runs {
            *shared.entry((p, q)).or_default() += n;
        }
        let mut all = [BTreeMap::new(), BTreeMap::new()];
        for (&(p, q), n) in &shared {
            *all[0].entry(p).or_insert(0) += n;
            *all[1].entry(q).or_insert(0) += n;
        }
        let mut with = counts.map(|n| vec![Vec::new(); n]);
        for (&(p, q), &n) in &shared {
            if n >= FEW || n == all[0][&p] || n == all[1][&q] {
                with[0][p].push(q);
                with[1][q].push(p);
            }
        }
        let in_order = [0, 1].map(|d: usize| -> Vec<bool> {
            let there: &Vec<Vec<usize>> = &with[d];
            there.iter().map(|w| !w.is_empty()).collect()
        });
        for &(p, q, _) in moved {
            if !in_order[0][p] && !in_order[1][q] && !with[0][p].contains(&q) {
                with[0][p].push(q);
                with[1][q].push(p);
            }
        }
        // Pages without words that are still there, by where they are between the others: one by one if there are as many,
        // else any of them may be any.
        let gaps = [0, 1].map(|d: usize| {
            let mut gaps: BTreeMap<Option<usize>, Vec<usize>> = BTreeMap::new();
            let mut last = None;
            for page in 0..counts[d] {
                if in_order[d][page] {
                    last = Some(page);
                } else if with[d][page].is_empty() {
                    gaps.entry(last).or_default().push(page);
                }
            }
            gaps
        });
        for (after, old) in &gaps[0] {
            let after = after.and_then(|p| with[0][p].iter().max().copied());
            let Some(new) = gaps[1].get(&after) else {
                continue;
            };
            let alike = old.len() == new.len();
            for (i, &p) in old.iter().enumerate() {
                let at = i * new.len() / old.len();
                let near = match alike {
                    true => i..i + 1,
                    false => at.saturating_sub(NEAR)..new.len().min(at + NEAR + 1),
                };
                for &q in &new[near] {
                    with[0][p].push(q);
                    with[1][q].push(p);
                }
            }
        }
        let mut out = Pages {
            with,
            stayed: false,
        };
        out.stayed =
            counts[0] == counts[1] && (0..counts[0]).all(|p| out.held(0, p).is_none_or(|q| q == p));
        out
    }

    /// The pages of the other document that a page is on.
    pub fn with(&self, d: usize, page: usize) -> &[usize] {
        &self.with[d][page]
    }

    /// The one page it is on, if nothing else is on that.
    pub fn held(&self, d: usize, page: usize) -> Option<usize> {
        match self.with[d][page][..] {
            [other] if self.with[1 - d][other].len() == 1 => Some(other),
            _ => None,
        }
    }

    /// Whether something is as often on each page as on the page it was. Only looks at pages it is on, and those they were,
    /// so that many things on a few pages each are quick.
    pub fn check(&self, on: [&On; 2]) -> Checked {
        let mut out = Checked::default();
        if self.same_rule(on) {
            return out;
        }
        for d in [0, 1] {
            let was = on[1 - d].keys().flat_map(|&p| &self.with[1 - d][p]);
            let pages: BTreeSet<usize> = on[d].keys().chain(was).copied().collect();
            for page in pages {
                let n = often(on[d], page);
                let with = self.with[d][page].iter();
                let there: BTreeSet<usize> = with.map(|&p| often(on[1 - d], p)).collect();
                if there.is_empty() {
                    // A page that was added or removed has what the ones beside it have.
                    let beside = [page.checked_sub(1), Some(page + 1)];
                    let mut beside = beside.into_iter().flatten();
                    if n > 0 && !beside.any(|b| often(on[d], b) == n) {
                        out.wrong[d].push(page);
                    }
                } else if !there.contains(&n) {
                    out.wrong[d].push(page);
                } else if there.len() > 1 {
                    out.unsure[d].push(page);
                }
            }
        }
        out
    }

    /// Whether it is on the pages of both documents by the same rule: on all, on all but the first or the last if those
    /// are the same pages, or on every other; or on the same pages by number, if none of them became another.
    fn same_rule(&self, on: [&On; 2]) -> bool {
        if self.stayed && on[0] == on[1] {
            return true;
        }
        let counts = [self.with[0].len(), self.with[1].len()];
        let [Some(last_a), Some(last_b)] = counts.map(|n| n.checked_sub(1)) else {
            return false;
        };
        let first = often(on[0], 0) == often(on[1], 0) && self.with[0][0].contains(&0);
        let last =
            often(on[0], last_a) == often(on[1], last_b) && self.with[0][last_a].contains(&last_b);
        for (skip, drop) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            if skip == 1 && !first || drop == 1 && !last || counts[0].min(counts[1]) <= skip + drop
            {
                continue;
            }
            // How often it is on every other page, from the first and from the second: None if that differs.
            let turns = [0, 1].map(|d| {
                let (from, to) = (skip, counts[d] - drop);
                [0, 1].map(|odd| {
                    let pages = (to - from + 1 - odd) / 2;
                    let mut here = on[d]
                        .range(from..to)
                        .filter(|(p, _)| (*p - from) % 2 == odd);
                    let Some((_, &n)) = here.next() else {
                        return Some(0);
                    };
                    let more = here.try_fold(1, |all, (_, m)| (*m == n).then_some(all + 1));
                    (more == Some(pages)).then_some(n)
                })
            });
            let [[Some(a), Some(b)], [Some(c), Some(d)]] = turns else {
                continue;
            };
            let least = counts[0].min(counts[1]) - skip - drop;
            // One page has no second to tell by.
            let one = |even, odd, n: usize| n - skip - drop == 1 || even == odd;
            let all = a == c && one(a, b, counts[0]) && one(c, d, counts[1]);
            if all || least >= 4 && (a, b) == (c, d) {
                return true;
            }
        }
        false
    }
}

fn often(on: &On, page: usize) -> usize {
    on.get(&page).copied().unwrap_or(0)
}
