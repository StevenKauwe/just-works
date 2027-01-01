//! The shape of a flowsheet: which units belong to the same recycle, and the fewest streams to guess so that the rest
//! can be worked out one unit after another.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// From one node to another, by number.
pub(crate) type Edge = (usize, usize);

/// The nodes `0..n` in groups that lie on common cycles (strongly connected components, Tarjan 1972), every group
/// before the ones it feeds.
pub(crate) fn components(n: usize, edges: &[Edge]) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new(); n];
    for (a, b) in edges {
        out[*a].push(*b);
    }
    let (mut index, mut low) = (vec![usize::MAX; n], vec![0; n]);
    let (mut stack, mut on_stack) = (Vec::new(), vec![false; n]);
    let mut groups = Vec::new();
    let mut count = 0;
    for root in 0..n {
        if index[root] != usize::MAX {
            continue;
        }
        // Each entry: a node and how many of its edges have been followed. No recursion: a chain can be long.
        let mut calls = vec![(root, 0)];
        while let Some((v, next)) = calls.last_mut() {
            let v = *v;
            if *next == 0 {
                index[v] = count;
                low[v] = count;
                count += 1;
                stack.push(v);
                on_stack[v] = true;
            }
            if let Some(&w) = out[v].get(*next) {
                *next += 1;
                if index[w] == usize::MAX {
                    calls.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
                continue;
            }
            calls.pop();
            if let Some((parent, _)) = calls.last() {
                low[*parent] = low[*parent].min(low[v]);
            }
            if low[v] == index[v] {
                let at = stack.iter().rposition(|w| *w == v).unwrap_or(0);
                let mut group = stack.split_off(at);
                group.iter().for_each(|w| on_stack[*w] = false);
                group.sort_unstable();
                groups.push(group);
            }
        }
    }
    groups.reverse();
    groups
}

/// How much searching to do for the fewest streams before settling for the best found.
const EFFORT: usize = 20_000_000;

/// The fewest edges to cut so that no cycle is left, as places in `edges`, in order.
///
/// This is the smallest feedback vertex set of the graph whose vertices are the streams. Contractions that lose
/// nothing (Levy and Low 1988) empty it for nearly every real flowsheet; what is left is searched by branch and bound,
/// exactly unless it is very large.
pub(crate) fn tear(n: usize, edges: &[Edge]) -> Vec<usize> {
    let mut leaving = vec![Vec::new(); n];
    for (e, (from, _)) in edges.iter().enumerate() {
        leaving[*from].push(e);
    }
    let mut cycles = Cycles {
        into: vec![BTreeSet::new(); edges.len()],
        out: vec![BTreeSet::new(); edges.len()],
        live: (0..edges.len()).collect(),
    };
    for (e, (_, to)) in edges.iter().enumerate() {
        for next in &leaving[*to] {
            cycles.out[e].insert(*next);
            cycles.into[*next].insert(e);
        }
    }
    let mut search = Search {
        best: None,
        effort: EFFORT,
    };
    search.go(cycles, Vec::new());
    let mut best = search.best.unwrap_or_default();
    best.sort_unstable();
    best
}

#[derive(Clone)]
struct Cycles {
    into: Vec<BTreeSet<usize>>,
    out: Vec<BTreeSet<usize>>,
    live: BTreeSet<usize>,
}

impl Cycles {
    fn remove(&mut self, v: usize) {
        for p in std::mem::take(&mut self.into[v]) {
            self.out[p].remove(&v);
        }
        for s in std::mem::take(&mut self.out[v]) {
            self.into[s].remove(&v);
        }
        self.live.remove(&v);
    }

    /// Take `v` out for good without cutting it: what led to it now leads on.
    fn bypass(&mut self, v: usize) {
        let (into, out) = (self.into[v].clone(), self.out[v].clone());
        self.remove(v);
        for p in &into {
            for s in &out {
                self.out[*p].insert(*s);
                self.into[*s].insert(*p);
            }
        }
    }

    /// Everything that can be decided without a choice. Cuts are added to `cut`.
    fn reduce(&mut self, cut: &mut Vec<usize>) {
        let mut again = true;
        while again {
            again = false;
            for v in self.live.iter().copied().collect::<Vec<_>>() {
                if self.out[v].contains(&v) {
                    cut.push(v);
                    self.remove(v);
                } else if self.into[v].len() <= 1 || self.out[v].len() <= 1 {
                    // On no cycle, or every cycle through it also goes through its one neighbour.
                    self.bypass(v);
                } else {
                    continue;
                }
                again = true;
            }
        }
    }

    /// The vertices of a shortest cycle through `v`.
    fn cycle(&self, v: usize) -> Option<Vec<usize>> {
        let mut from = BTreeMap::new();
        let mut queue = VecDeque::from([v]);
        while let Some(a) = queue.pop_front() {
            for &b in &self.out[a] {
                if b == v {
                    let mut path = vec![a];
                    while let Some(&p) = path.last().and_then(|last| from.get(last)) {
                        path.push(p);
                    }
                    return Some(path);
                }
                if let Entry::Vacant(e) = from.entry(b) {
                    e.insert(a);
                    queue.push_back(b);
                }
            }
        }
        None
    }

    /// Cycles that share nothing: at least that many cuts are needed.
    fn at_least(&self) -> usize {
        let mut rest = self.clone();
        let mut count = 0;
        while let Some(cycle) = rest
            .live
            .iter()
            .filter_map(|v| rest.cycle(*v))
            .min_by_key(Vec::len)
        {
            cycle.iter().for_each(|v| rest.remove(*v));
            count += 1;
        }
        count
    }
}

struct Search {
    best: Option<Vec<usize>>,
    effort: usize,
}

impl Search {
    fn go(&mut self, mut left: Cycles, mut cut: Vec<usize>) {
        left.reduce(&mut cut);
        if self.beaten_by(cut.len()) {
            return;
        }
        // Where the most paths meet.
        let Some(&v) = left.live.iter().max_by_key(|v| {
            let paths = left.into[**v].len() * left.out[**v].len();
            (paths, std::cmp::Reverse(**v))
        }) else {
            self.best = Some(cut);
            return;
        };
        let links: usize = left.live.iter().map(|v| left.out[*v].len()).sum();
        let cost = left.live.len() * links;
        if self.best.is_some()
            && (self.effort < cost || self.beaten_by(cut.len() + left.at_least()))
        {
            return;
        }
        self.effort = self.effort.saturating_sub(cost);
        let mut with = left.clone();
        with.remove(v);
        let mut cut_v = cut.clone();
        cut_v.push(v);
        self.go(with, cut_v);
        if self.effort > cost {
            left.bypass(v);
            self.go(left, cut);
        }
    }

    fn beaten_by(&self, count: usize) -> bool {
        self.best.as_ref().is_some_and(|b| count >= b.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flowsheet::tests::Random;

    fn has_cycle(n: usize, edges: &[Edge], cut: impl Fn(usize) -> bool) -> bool {
        let kept: Vec<Edge> = edges
            .iter()
            .enumerate()
            .filter(|(e, _)| !cut(*e))
            .map(|(_, e)| *e)
            .collect();
        components(n, &kept).len() < n || kept.iter().any(|(a, b)| a == b)
    }

    fn random_edges(random: &mut Random, n: usize, m: usize) -> Vec<Edge> {
        (0..m).map(|_| (random.below(n), random.below(n))).collect()
    }

    #[test]
    fn cuts_as_few_streams_as_trying_every_set_does() {
        let mut random = Random::new(3);
        let mut most = 0;
        for _ in 0..600 {
            let n = 2 + random.below(6);
            let m = 2 + random.below(13);
            let edges = random_edges(&mut random, n, m);
            let fewest = (0u32..1 << m)
                .filter(|set| !has_cycle(n, &edges, |e| set >> e & 1 == 1))
                .map(u32::count_ones)
                .min()
                .unwrap() as usize;
            let found = tear(n, &edges);
            assert!(!has_cycle(n, &edges, |e| found.contains(&e)), "{edges:?}");
            assert_eq!(found.len(), fewest, "{edges:?}");
            most = most.max(fewest);
        }
        assert!(most >= 4, "the graphs were too easy: {most}");
    }

    #[test]
    fn groups_come_before_what_they_feed_and_hold_whole_cycles() {
        let mut random = Random::new(5);
        for _ in 0..300 {
            let n = 1 + random.below(9);
            let m = random.below(16);
            let edges = random_edges(&mut random, n, m);
            let mut reach = vec![vec![false; n]; n];
            edges.iter().for_each(|(a, b)| reach[*a][*b] = true);
            for k in 0..n {
                for i in 0..n {
                    for j in 0..n {
                        reach[i][j] |= reach[i][k] && reach[k][j];
                    }
                }
            }
            let mut place = vec![usize::MAX; n];
            for (g, group) in components(n, &edges).iter().enumerate() {
                group.iter().for_each(|v| place[*v] = g);
            }
            for i in 0..n {
                for j in (0..n).filter(|j| *j != i) {
                    assert_eq!(place[i] == place[j], reach[i][j] && reach[j][i]);
                    assert!(!reach[i][j] || place[i] <= place[j]);
                }
            }
        }
    }

    #[test]
    fn a_long_chain_and_a_dense_knot_end() {
        let chain: Vec<Edge> = (0..100_000).map(|i| (i, i + 1)).collect();
        assert_eq!(components(100_001, &chain).len(), 100_001);
        let mut random = Random::new(7);
        let knot = random_edges(&mut random, 30, 120);
        let cut = tear(30, &knot);
        assert!(!has_cycle(30, &knot, |e| cut.contains(&e)));
    }
}
