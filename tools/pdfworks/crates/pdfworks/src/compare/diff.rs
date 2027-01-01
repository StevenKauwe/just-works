//! What two long lists have in common, in order, in close to linear time whatever is in them.
//!
//! Patience diff: what each list has exactly once is matched first, the longest run of those that is in the same order
//! in both splits the lists, and each part is done the same way. What has nothing of its own left goes to Myers'
//! algorithm, which here gives up looking for the fewest edits after [`MOST_EDITS`]: it keeps the furthest it came and
//! starts again from there. So a list of `n` costs at most about `n` × [`DEEPEST`] + `n` × [`MOST_EDITS`] steps.

const DEEPEST: usize = 12;
const MOST_EDITS: usize = 400;

/// `len` items from `old` on in the one list are the same as those from `new` on in the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Run {
    pub old: usize,
    pub new: usize,
    pub len: usize,
}

/// The runs that `a` and `b` share, in order, neither touching nor overlapping the next in both lists. `kinds` is more
/// than any item.
pub(super) fn diff(a: &[u32], b: &[u32], kinds: usize) -> Vec<Run> {
    let mut runs = Vec::new();
    // For each kind of item, how often and where it is in the part being looked at.
    let mut seen = vec![Seen::default(); kinds];
    let mut parts = vec![(0..a.len(), 0..b.len(), 0)];
    while let Some((mut x, mut y, depth)) = parts.pop() {
        let same = |(i, j): &(usize, usize)| a[*i] == b[*j];
        let head = x.clone().zip(y.clone()).take_while(same).count();
        runs.push(Run {
            old: x.start,
            new: y.start,
            len: head,
        });
        (x.start, y.start) = (x.start + head, y.start + head);
        let tail = x
            .clone()
            .rev()
            .zip(y.clone().rev())
            .take_while(same)
            .count();
        (x.end, y.end) = (x.end - tail, y.end - tail);
        runs.push(Run {
            old: x.end,
            new: y.end,
            len: tail,
        });
        if x.is_empty() || y.is_empty() {
            continue;
        }

        for i in x.clone() {
            let s = &mut seen[a[i] as usize];
            (s.in_a, s.at_a) = (s.in_a.saturating_add(1), i);
        }
        for j in y.clone() {
            let s = &mut seen[b[j] as usize];
            (s.in_b, s.at_b) = (s.in_b.saturating_add(1), j);
        }
        let once: Vec<(usize, usize)> = x
            .clone()
            .filter_map(|i| {
                let s = seen[a[i] as usize];
                (s.in_a == 1 && s.in_b == 1).then_some((i, s.at_b))
            })
            .collect();
        x.clone()
            .for_each(|i| seen[a[i] as usize] = Seen::default());
        y.clone()
            .for_each(|j| seen[b[j] as usize] = Seen::default());
        if once.is_empty() || depth == DEEPEST {
            myers(a, b, x, y, &mut runs);
            continue;
        }
        let (mut i, mut j) = (x.start, y.start);
        for (at_a, at_b) in rising(&once) {
            parts.push((i..at_a, j..at_b, depth + 1));
            runs.push(Run {
                old: at_a,
                new: at_b,
                len: 1,
            });
            (i, j) = (at_a + 1, at_b + 1);
        }
        parts.push((i..x.end, j..y.end, depth + 1));
    }
    runs.retain(|r| r.len > 0);
    runs.sort_unstable_by_key(|r| r.old);
    joined(runs)
}

#[derive(Clone, Copy, Default)]
struct Seen {
    in_a: u32,
    in_b: u32,
    at_a: usize,
    at_b: usize,
}

fn joined(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs {
        match out.last_mut() {
            Some(last) if last.old + last.len == run.old && last.new + last.len == run.new => {
                last.len += run.len;
            }
            _ => out.push(run),
        }
    }
    out
}

/// The most of `pairs` (rising in the first number) that rise in the second too.
pub(super) fn rising(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    // For each length, the pair that ends a rising row of it with the smallest second number; and who came before whom.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![usize::MAX; pairs.len()];
    for (n, pair) in pairs.iter().enumerate() {
        let length = ends.partition_point(|&e| pairs[e].1 < pair.1);
        if length > 0 {
            before[n] = ends[length - 1];
        }
        match ends.get_mut(length) {
            Some(end) => *end = n,
            None => ends.push(n),
        }
    }
    let mut out = Vec::with_capacity(ends.len());
    let mut at = ends.last().copied().unwrap_or(usize::MAX);
    while let Some(pair) = pairs.get(at) {
        out.push(*pair);
        at = before[at];
    }
    out.reverse();
    out
}

/// Myers' O(ND) algorithm over two parts that differ at both ends.
fn myers(
    a: &[u32],
    b: &[u32],
    mut x: std::ops::Range<usize>,
    mut y: std::ops::Range<usize>,
    runs: &mut Vec<Run>,
) {
    while !x.is_empty() && !y.is_empty() {
        let (n, m) = (x.len() as isize, y.len() as isize);
        let (a, b) = (&a[x.clone()], &b[y.clone()]);
        // How far along `a` each diagonal (its place in `a` less its place in `b`) was reached with 0, 1, 2 ... edits;
        // a round of `d` edits reaches the diagonals -d, -d + 2 ... d.
        let mut rounds: Vec<Vec<isize>> = Vec::new();
        let (mut edits, mut diagonal) = (0isize, 0isize);
        let mut furthest = -1;
        'search: for d in 0..=MOST_EDITS as isize {
            let mut round = Vec::with_capacity(d as usize + 1);
            let last = rounds.last();
            let reached = |k: isize| -> isize {
                let at = (k + d - 1) / 2;
                match last {
                    Some(last) if (1 - d..d).contains(&k) => last[at as usize],
                    _ => isize::MIN,
                }
            };
            let mut end = None;
            for k in (-d..=d).step_by(2) {
                // One more of `b`, or one more of `a`, whichever is further.
                let (down, right) = (reached(k + 1), reached(k - 1).saturating_add(1));
                let mut i = if d == 0 { 0 } else { down.max(right) };
                // Off the edge: no way through here.
                if i < 0 || i > n || i - k > m || i - k < 0 {
                    round.push(isize::MIN);
                    continue;
                }
                while i < n && i - k < m && a[i as usize] == b[(i - k) as usize] {
                    i += 1;
                }
                round.push(i);
                if 2 * i - k > furthest {
                    (furthest, edits, diagonal) = (2 * i - k, d, k);
                }
                if i == n && i - k == m {
                    end = Some(k);
                }
            }
            rounds.push(round);
            if let Some(k) = end {
                (edits, diagonal) = (d, k);
                break 'search;
            }
        }
        // Back the way it came.
        let at = |d: isize, k: isize| -> isize {
            if k.abs() > d {
                return isize::MIN;
            }
            rounds[d as usize][((k + d) / 2) as usize]
        };
        let stop = at(edits, diagonal);
        let (to_x, to_y) = (stop as usize, (stop - diagonal) as usize);
        let (mut d, mut k, mut i) = (edits, diagonal, stop);
        loop {
            let (from, came) = if d == 0 {
                (0, k)
            } else {
                let (down, right) = (at(d - 1, k + 1), at(d - 1, k - 1).saturating_add(1));
                if down >= right {
                    (down, k + 1)
                } else {
                    (right, k - 1)
                }
            };
            runs.push(Run {
                old: x.start + from as usize,
                new: y.start + (from - k) as usize,
                len: (i - from) as usize,
            });
            if d == 0 {
                break;
            }
            (d, k) = (d - 1, came);
            i = at(d, k);
        }
        (x.start, y.start) = (x.start + to_x, y.start + to_y);
    }
}

/// `runs` without the few words that two larger changes happen to have between them: "red small box" to "blue large
/// bag" reads better than three changes around words that only look kept.
pub(super) fn tidy(runs: Vec<Run>, old: usize, new: usize) -> Vec<Run> {
    const FEW: usize = 4;
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for (n, run) in runs.iter().enumerate() {
        let (i, j) = out
            .last()
            .map_or((0, 0), |r| (r.old + r.len, r.new + r.len));
        let (next_old, next_new) = runs.get(n + 1).map_or((old, new), |r| (r.old, r.new));
        let before = (run.old - i).max(run.new - j);
        let after = (next_old - run.old - run.len).max(next_new - run.new - run.len);
        if run.len <= FEW && 2 * run.len <= before.min(after) {
            continue;
        }
        out.push(*run);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small generator, so that a failure is the same one every time.
    struct Chance(u64);
    impl Chance {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) % n
        }
    }

    /// The runs are common to both, in order; returns how many items they hold.
    fn sound(a: &[u32], b: &[u32], runs: &[Run]) -> usize {
        let (mut i, mut j) = (0, 0);
        for r in runs {
            assert!(r.len > 0 && r.old >= i && r.new >= j, "{runs:?}");
            assert!(i == 0 || r.old > i || r.new > j, "two runs that touch");
            assert_eq!(a[r.old..r.old + r.len], b[r.new..r.new + r.len]);
            (i, j) = (r.old + r.len, r.new + r.len);
        }
        runs.iter().map(|r| r.len).sum()
    }

    /// The most two lists can have in common, the slow way.
    fn most(a: &[u32], b: &[u32]) -> usize {
        let mut row = vec![0; b.len() + 1];
        for x in a {
            let mut corner = 0;
            for (j, y) in b.iter().enumerate() {
                let up = row[j + 1];
                row[j + 1] = if x == y { corner + 1 } else { up.max(row[j]) };
                corner = up;
            }
        }
        row[b.len()]
    }

    #[test]
    fn small_lists_of_every_kind() {
        let mut chance = Chance(7);
        for round in 0..4000 {
            let kinds = 1 + round % 12;
            let mut list = || -> Vec<u32> {
                let n = chance.below(24);
                (0..n).map(|_| chance.below(kinds) as u32).collect()
            };
            let (a, b) = (list(), list());
            sound(&a, &b, &diff(&a, &b, kinds as usize));
            // Without the patience step it is Myers', which finds the most there is.
            let mut runs = Vec::new();
            myers(&a, &b, 0..a.len(), 0..b.len(), &mut runs);
            runs.retain(|r| r.len > 0);
            runs.sort_by_key(|r| (r.old, r.new));
            assert_eq!(sound(&a, &b, &joined(runs)), most(&a, &b), "{a:?} {b:?}");
        }
    }

    #[test]
    fn edits_apart_are_found_exactly() {
        let mut chance = Chance(11);
        for _ in 0..50 {
            let a: Vec<u32> = (0..3000).map(|_| chance.below(300) as u32).collect();
            let mut b = a.clone();
            // Every hundredth item becomes one that isn't there.
            (50..3000).step_by(100).for_each(|i| b[i] = 300);
            assert_eq!(sound(&a, &b, &diff(&a, &b, 301)), 3000 - 30);
        }
    }

    /// Steps rather than seconds would be surer, but these are far apart: the worst of them takes a fraction of a second,
    /// and a quadratic one minutes.
    #[test]
    fn long_lists_take_no_longer_than_their_length() {
        let n = 400_000u32;
        let mut chance = Chance(5);
        let mut words = |kinds: u64| -> Vec<u32> {
            // Common ones far more often than rare ones, as in writing.
            (0..n)
                .map(|_| (chance.below(kinds) * chance.below(kinds) / kinds) as u32)
                .collect()
        };
        let (a, b) = (words(30_000), words(30_000));
        let two: Vec<u32> = (0..n).map(|_| chance.below(2) as u32).collect();
        let count: Vec<u32> = (0..n).collect();
        let third: Vec<u32> = (0..n).map(|i| if i % 3 == 0 { n + i } else { i }).collect();
        let cases = [
            ("nothing in common", &a, &b),
            ("every third item changed", &count, &third),
            ("turned round", &a, &a.iter().rev().copied().collect()),
            (
                "two kinds of item",
                &two,
                &two.iter().rev().copied().collect(),
            ),
            (
                "one kind, and one fewer",
                &vec![0; n as usize],
                &vec![0; n as usize - 1],
            ),
        ];
        for (what, a, b) in cases {
            let start = std::time::Instant::now();
            let kept = sound(a, b, &diff(a, b, 2 * n as usize));
            println!("{what}: {:.2?}, {kept} kept", start.elapsed());
            assert!(start.elapsed().as_secs() < 30, "{what}");
        }
    }
}
