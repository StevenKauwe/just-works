//! Private bounded dual simplex for min c'x, l <= Ax <= u. Keep the row
//! activities y=Ax as bounded variables. A dictionary is x_B = D x_N, with
//! one nonbasic slot per original column. Tightening bounds preserves reduced
//! costs, so a child can reuse the entire parent basis.
use crate::{Domain, Stats};
pub(crate) mod blocks;

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub terms: Vec<(usize, i128)>,
    pub lo: i128,
    pub hi: i128,
}
impl Row {
    pub fn range(&self, vars: &[Domain]) -> (i128, i128) {
        self.terms.iter().fold((0, 0), |(lo, hi), &(v, c)| {
            let d = vars[v];
            let (a, b) = (c * d.lo as i128, c * d.hi as i128);
            (lo + a.min(b), hi + a.max(b))
        })
    }
}

type Sparse = Vec<(usize, f64)>;
const EPS: f64 = 1e-8;
const TINY: f64 = 1e-12;
const MAX_DATA: i128 = 1 << 42;
const SCALE: i128 = 1_000_000;
/// The most nonzeros a dictionary may hold.
const MAX_TERMS: usize = 2_000_000;

#[derive(PartialEq, Eq, Debug)]
pub(crate) enum Status {
    Optimal,
    Infeasible,
    Limit,
    Numerical,
}

/// Exact Lagrangian lower bound. The residual costs price a unit of
/// movement from the cheapest endpoint of each original variable and row.
pub(crate) struct Certificate {
    pub bound: i128,
    cost: Vec<i128>,
    scaled: i128,
}
impl Certificate {
    pub fn tight(&self, value: i64) -> bool {
        self.scaled == value as i128 * SCALE
    }
    /// Tighten a domain at a given objective cutoff (including the cutoff).
    pub fn restrict(&self, idx: usize, domain: &mut Domain, limit: i64) -> bool {
        let r = self.cost[idx];
        if r == 0 {
            return false;
        }
        let gap = limit as i128 * SCALE - self.scaled;
        if gap < 0 {
            return false;
        }
        let delta = gap / r.abs();
        if delta >= domain.hi as i128 - domain.lo as i128 {
            return false;
        }
        if r > 0 {
            domain.hi = (domain.lo as i128 + delta) as i64;
        } else {
            domain.lo = (domain.hi as i128 - delta) as i64;
        }
        true
    }
}

pub(crate) struct Simplex {
    d: Vec<Sparse>,
    basic: Vec<usize>,
    nonbasic: Vec<usize>,
    upper: Vec<bool>,
    rc: Vec<f64>,
    x: Vec<f64>,
    bounds: Vec<Domain>,
    cost: Vec<i128>,
    fresh: bool,
    /// Filled in past [`MAX_TERMS`]: a pivot now costs more than the search it
    /// would guide, and every later solve would pay it again. Give this one up.
    pub dense: bool,
}

impl Simplex {
    pub fn new(vars: &[Domain], rows: &[Row], cost: &[i128]) -> Option<Self> {
        let n = vars.len();
        let mut bounds = vars.to_vec();
        if cost.iter().any(|c| c.abs() > MAX_DATA)
            || vars
                .iter()
                .any(|a| (a.lo as i128).abs().max((a.hi as i128).abs()) > MAX_DATA)
        {
            return None;
        }
        let mut d = Vec::with_capacity(rows.len());
        for row in rows {
            let (lo, hi) = row.range(vars);
            if lo.abs().max(hi.abs()) > MAX_DATA
                || row.terms.iter().any(|(_, c)| c.abs() > MAX_DATA)
            {
                return None;
            }
            let (l, h) = (lo.max(row.lo), hi.min(row.hi));
            if l > h {
                return None;
            }
            bounds.push(Domain {
                lo: l as i64,
                hi: h as i64,
            });
            d.push(row.terms.iter().map(|&(v, c)| (v, c as f64)).collect());
        }
        Some(Self {
            d,
            basic: (n..n + rows.len()).collect(),
            nonbasic: (0..n).collect(),
            upper: cost.iter().map(|&c| c < 0).collect(),
            rc: cost.iter().map(|&c| c as f64).collect(),
            x: vec![0.; bounds.len()],
            bounds,
            cost: cost.to_vec(),
            fresh: true,
            dense: false,
        })
    }

    fn recompute(&mut self) {
        for (j, &v) in self.nonbasic.iter().enumerate() {
            let d = self.bounds[v];
            self.x[v] = if self.upper[j] { d.hi } else { d.lo } as f64;
        }
        for (&v, row) in self.basic.iter().zip(&self.d) {
            self.x[v] = row.iter().map(|&(j, c)| c * self.x[self.nonbasic[j]]).sum()
        }
    }

    /// Replace basic b by nonbasic q. Substitute the solved pivot equation
    /// into every dependent row and the objective, leaving b at its bound.
    fn pivot(&mut self, i: usize, j: usize, p: f64, at_hi: bool) -> bool {
        let b = self.basic[i];
        let q = self.nonbasic[j];
        let a = self.bounds[b];
        let target = if at_hi { a.hi } else { a.lo } as f64;
        let dx = (target - self.x[b]) / p;
        self.x[b] = target;
        self.x[q] += dx;
        let mut row = std::mem::take(&mut self.d[i]);
        for (k, v) in &mut row {
            *v = if *k == j { 1. / p } else { -*v / p };
        }
        let price = self.rc[j];
        self.rc[j] = 0.;
        for &(k, v) in &row {
            self.rc[k] += v * price;
        }
        for (r, other) in self.d.iter_mut().enumerate() {
            if let Ok(pos) = other.binary_search_by_key(&j, |&(k, _)| k) {
                let factor = other[pos].1;
                self.x[self.basic[r]] += factor * dx;
                other[pos].1 = 0.;
                *other = add_scaled(other, &row, factor);
            }
        }
        self.d[i] = row;
        self.upper[j] = at_hi;
        std::mem::swap(&mut self.basic[i], &mut self.nonbasic[j]);
        self.x[q].is_finite()
    }

    /// Crash on disjoint unit-cost packing rows. Pricing such a row at -1
    /// makes all its original columns free to start at zero reduced cost.
    fn crash(&mut self, stats: &mut Stats, stop: &mut impl FnMut() -> bool) -> bool {
        let n = self.cost.len();
        let mut used = vec![false; n];
        let mut sets = Vec::new();
        let mut incidence = vec![Vec::new(); n];
        for (i, row) in self.d.iter().enumerate() {
            for &(j, _) in row {
                incidence[j].push(i)
            }
            if self.bounds[n + i].hi == 1
                && !row.is_empty()
                && row.iter().all(|&(j, c)| {
                    c == 1.
                        && (self.cost[j] == -1 || (self.cost[j] == 0 && self.bounds[n + i].lo == 1))
                        && !used[j]
                        && self.bounds[j].lo == 0
                        && self.bounds[j].hi <= 1
                })
            {
                if !row.iter().any(|&(j, _)| self.bounds[j].hi == 1) {
                    continue;
                }
                let vs: Vec<_> = row
                    .iter()
                    .map(|&(j, _)| {
                        used[j] = true;
                        j
                    })
                    .collect();
                sets.push((i, vs));
            }
        }
        sets.sort_by_key(|(_, vs)| vs.len());
        let mut load = vec![0usize; self.d.len()];
        for (i, vs) in sets {
            if stop() {
                return false;
            }
            let j = *vs
                .iter()
                .filter(|&&v| self.bounds[v].hi == 1)
                .min_by_key(|&&v| {
                    (
                        self.cost[v],
                        incidence[v].iter().map(|&r| load[r]).sum::<usize>(),
                    )
                })
                .unwrap();
            for &r in &incidence[j] {
                load[r] += 1;
            }
            for k in vs {
                self.upper[k] = false;
            }
            self.pivot(i, j, 1., true);
            stats.pivots += 1;
        }
        true
    }

    pub fn optimize(
        &mut self,
        vars: &[Domain],
        rows: &[Row],
        stats: &mut Stats,
        mut stop: impl FnMut() -> bool,
    ) -> Status {
        stats.lp_solves += 1;
        self.bounds[..vars.len()].copy_from_slice(vars);
        if !self.fresh {
            for (hi, &r) in self.upper.iter_mut().zip(&self.rc) {
                if r.abs() > EPS {
                    *hi = r < 0.;
                }
            }
        }
        if self.fresh {
            if !self.crash(stats, &mut stop) {
                return Status::Limit;
            }
            self.fresh = false;
        }
        self.recompute();
        let mut counts = vec![0u32; self.x.len()];
        let mut delta = vec![0.; self.nonbasic.len()];
        let mut penalty = vec![0.; self.nonbasic.len()];
        let mut tied = vec![];
        let max_iter = 200 + 8 * (self.basic.len() + self.nonbasic.len());
        for iter in 0..max_iter {
            if stop() {
                return Status::Limit;
            }
            if iter % 128 == 127 {
                if self.d.iter().map(Vec::len).sum::<usize>() > MAX_TERMS {
                    self.dense = true;
                    return Status::Limit;
                }
                self.recompute();
            }
            let mut leave = None;
            let mut best = f64::INFINITY;
            for (i, &v) in self.basic.iter().enumerate() {
                let x = self.x[v];
                if !x.is_finite() {
                    return Status::Numerical;
                }
                let b = self.bounds[v];
                let hi = x > b.hi as f64 + EPS;
                if hi || x < (b.lo as f64) - EPS {
                    let score = if iter < max_iter / 2 {
                        self.d[i].len() as f64
                    } else {
                        v as f64
                    };
                    if score < best {
                        best = score;
                        leave = Some((i, hi))
                    }
                }
            }
            let Some((i, hi)) = leave else {
                return if self.valid(rows) {
                    Status::Optimal
                } else {
                    Status::Numerical
                };
            };
            let sign = if hi { -1. } else { 1. };
            let mut ratio = f64::INFINITY;
            tied.clear();
            let mut tiny = false;
            for &(j, a) in &self.d[i] {
                let v = self.nonbasic[j];
                let b = self.bounds[v];
                if b.lo == b.hi {
                    continue;
                }
                let dir = if self.upper[j] { -1. } else { 1. };
                let rate = sign * dir * a;
                if rate <= 0. {
                    continue;
                }
                if rate < EPS {
                    tiny = true;
                    continue;
                }
                let price = self.rc[j] * dir;
                if !price.is_finite() || price < -EPS {
                    return Status::Numerical;
                }
                let r = price.max(0.) / rate;
                if r < ratio {
                    ratio = r;
                    tied.clear();
                }
                if r == ratio {
                    tied.push((j, a));
                }
            }
            // Among ratio ties, prefer a pivot that repairs the most
            // primal infeasibility, accounting for its effect on other rows.
            let estimate = iter < max_iter / 2 && tied.len() > 1;
            if estimate {
                let excess = |v: usize, x: f64| {
                    let d = self.bounds[v];
                    (d.lo as f64 - x).max(x - d.hi as f64).max(0.)
                };
                let b = self.basic[i];
                let dx = sign * excess(b, self.x[b]);
                for &(j, a) in &tied {
                    delta[j] = dx / a;
                    let v = self.nonbasic[j];
                    penalty[j] = excess(v, self.x[v] + delta[j]);
                }
                for (r, terms) in self.d.iter().enumerate() {
                    if r == i {
                        continue;
                    }
                    let v = self.basic[r];
                    let old = excess(v, self.x[v]);
                    for &(k, a) in terms {
                        if delta[k] != 0. {
                            penalty[k] += excess(v, self.x[v] + delta[k] * a) - old;
                        }
                    }
                }
                for &(j, _) in &tied {
                    delta[j] = 0.;
                }
            }
            let enter = tied.iter().copied().min_by(|&(j, _), &(k, _)| {
                let key = |j: usize| {
                    let v = self.nonbasic[j];
                    (counts[v], (v as u32).wrapping_mul(2654435761))
                };
                if estimate {
                    penalty[j]
                        .total_cmp(&penalty[k])
                        .then_with(|| key(j).cmp(&key(k)))
                } else {
                    self.nonbasic[j].cmp(&self.nonbasic[k])
                }
            });
            let Some((j, p)) = enter else {
                // Numerics can erase a tiny coefficient. Search never prunes
                // from an LP infeasibility report alone.
                return if tiny {
                    Status::Numerical
                } else {
                    Status::Infeasible
                };
            };
            counts[self.nonbasic[j]] += 1;
            if !self.pivot(i, j, p, hi) {
                return Status::Numerical;
            }
            stats.pivots += 1;
        }
        Status::Limit
    }

    fn prices(&self) -> Vec<f64> {
        let n = self.cost.len();
        let mut prices = vec![0.; self.basic.len()];
        for (&v, &r) in self.nonbasic.iter().zip(&self.rc) {
            if v >= n {
                prices[v - n] = r
            }
        }
        prices
    }
    fn valid(&self, rows: &[Row]) -> bool {
        let n = self.cost.len();
        let mut reduced: Vec<_> = self.cost.iter().map(|&c| c as f64).collect();
        for (i, (row, p)) in rows.iter().zip(self.prices()).enumerate() {
            let mut y = 0.;
            for &(v, a) in &row.terms {
                y += self.x[v] * a as f64;
                reduced[v] -= p * a as f64;
            }
            if (y - self.x[n + i]).abs() > EPS {
                return false;
            }
            reduced.push(p);
        }
        self.x
            .iter()
            .zip(&self.bounds)
            .zip(reduced)
            .all(|((&x, d), r)| {
                x.is_finite()
                    && r.is_finite()
                    && x >= d.lo as f64 - EPS
                    && x <= d.hi as f64 + EPS
                    && (r >= -EPS || x >= d.hi as f64 - EPS)
                    && (r <= EPS || x <= d.lo as f64 + EPS)
            })
    }
    pub fn candidate(&self) -> Vec<i64> {
        self.x[..self.cost.len()]
            .iter()
            .map(|x| x.round() as i64)
            .collect()
    }
    /// For ANY prices p, c'x = (c-A'p)'x + p'y. Rounded prices can only
    /// weaken this bound. Rebuild every product and sum exactly, including
    /// the box minimum, or decline to certify on overflow.
    pub fn certify(&self, rows: &[Row]) -> Option<Certificate> {
        let mut cost: Vec<_> = self.cost.iter().map(|&c| c * SCALE).collect();
        for (row, p) in rows.iter().zip(self.prices()) {
            if !p.is_finite() || p.abs() > 1e12 {
                return None;
            }
            let w = (p * SCALE as f64).round() as i128;
            for &(v, a) in &row.terms {
                cost[v] = cost[v].checked_sub(a.checked_mul(w)?)?;
            }
            cost.push(w);
        }
        let mut scaled = 0i128;
        for (&r, d) in cost.iter().zip(&self.bounds) {
            let end = if r < 0 { d.hi } else { d.lo };
            scaled = scaled.checked_add(r.checked_mul(end as i128)?)?;
        }
        if scaled.unsigned_abs() > (i128::MAX / 2) as u128 || cost.contains(&i128::MIN) {
            return None;
        }
        Some(Certificate {
            cost,
            bound: -(-scaled).div_euclid(SCALE),
            scaled,
        })
    }
}

fn add_scaled(a: &Sparse, b: &Sparse, f: f64) -> Sparse {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(a.len().max(b.len()));
    while i < a.len() || j < b.len() {
        if j == b.len() || i < a.len() && a[i].0 < b[j].0 {
            out.push(a[i]);
            i += 1;
            continue;
        }
        let (k, y) = b[j];
        j += 1;
        let mut val = f * y;
        if i < a.len() && a[i].0 == k {
            val += a[i].1;
            i += 1;
        }
        if val.abs() > TINY {
            out.push((k, val))
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line(a: i128, b: i128, lo: i128, hi: i128) -> Row {
        Row {
            terms: [(0, a), (1, b)]
                .into_iter()
                .filter(|(_, c)| *c != 0)
                .collect(),
            lo,
            hi,
        }
    }
    #[test]
    fn fractional_optimum_warm_start_and_infeasible_child() {
        let mut d = [Domain { lo: 0, hi: 5 }; 2];
        let rows = [line(2, 1, 0, 4), line(1, 2, 0, 4)];
        let mut s = Simplex::new(&d, &rows, &[-1, -1]).unwrap();
        let mut stats = Stats::default();
        assert_eq!(s.optimize(&d, &rows, &mut stats, || false), Status::Optimal);
        assert!((s.x[0] + s.x[1] - 8. / 3.).abs() < EPS);
        assert_eq!(s.certify(&rows).unwrap().bound, -2);
        let pivots = stats.pivots;
        assert!(pivots > 0);
        assert_eq!(s.optimize(&d, &rows, &mut stats, || false), Status::Optimal);
        assert_eq!(pivots, stats.pivots);
        d[0].hi = 1;
        assert_eq!(s.optimize(&d, &rows, &mut stats, || false), Status::Optimal);
        assert!((s.x[0] + s.x[1] - 2.5).abs() < EPS);
        d[1].lo = 3;
        assert_eq!(
            s.optimize(&d, &rows, &mut stats, || false),
            Status::Infeasible
        );
        d[0].hi = 5;
        d[1].lo = 0;
        assert_eq!(s.optimize(&d, &rows, &mut stats, || false), Status::Optimal);
        assert!((s.x[0] + s.x[1] - 8. / 3.).abs() < EPS);
    }
    #[test]
    fn status_and_numerical_guards() {
        let vars = [Domain::BOOL; 2];
        let rows = [line(1, 1, 0, 1), line(2, 2, 0, 2)];
        let mut s = Simplex::new(&vars, &rows, &[-1, -1]).unwrap();
        let mut stats = Stats::default();
        assert_eq!(s.optimize(&vars, &rows, &mut stats, || true), Status::Limit);
        assert_eq!(
            s.optimize(&vars, &rows, &mut stats, || false),
            Status::Optimal
        );
        assert_eq!(s.certify(&rows).unwrap().bound, -1);
        s.x[0] = f64::NAN;
        assert!(!s.valid(&rows));
        s.d[0][0].1 = f64::INFINITY;
        assert_eq!(
            s.optimize(&vars, &rows, &mut stats, || false),
            Status::Numerical
        );
        assert!(Simplex::new(&vars, &[line(MAX_DATA + 1, 0, 0, 1)], &[1, 1]).is_none());
        assert!(Simplex::new(&vars, &[], &[MAX_DATA + 1, 1]).is_none());
    }
    #[test]
    fn perturbed_prices_still_give_valid_integer_bound() {
        let vars = [Domain { lo: -4, hi: 6 }; 2];
        let rows = [line(2, -3, -2, 3), line(-1, 1, -3, 4)];
        let mut s = Simplex::new(&vars, &rows, &[7, -5]).unwrap();
        assert_eq!(
            s.optimize(&vars, &rows, &mut Stats::default(), || false),
            Status::Optimal
        );
        for r in &mut s.rc {
            *r += 0.023456789
        }
        let cert = s.certify(&rows).unwrap();
        for x in -4..=6i128 {
            for y in -4..=6i128 {
                if (-2..=3).contains(&(2 * x - 3 * y)) && (-3..=4).contains(&(y - x)) {
                    let cost = 7 * x - 5 * y;
                    assert!(cert.bound <= cost);
                    for (i, v) in [x, y].into_iter().enumerate() {
                        let mut b = vars[i];
                        cert.restrict(i, &mut b, cost as i64);
                        assert!((b.lo as i128..=b.hi as i128).contains(&v));
                    }
                }
            }
        }
    }

    // Independent geometric oracle. Intersect all pairs of boundary lines
    // (including box edges), and test every resulting vertex.
    #[test]
    fn compare_vertices_in_two_dimensions() {
        let mut seed = 243u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) % 11) as i128 - 5
        };
        let vars = [Domain { lo: -3, hi: 4 }; 2];
        for case in 0..600 {
            let mut lines = vec![(1., 0., -3.), (1., 0., 4.), (0., 1., -3.), (0., 1., 4.)];
            let mut rows = vec![];
            for _ in 0..4 {
                let (a, b, c) = (next(), next(), next());
                if a == 0 && b == 0 {
                    continue;
                }
                let (lo, hi) = (c, c + next().abs() + 1);
                rows.push(line(a, b, lo, hi));
                for t in [lo, hi] {
                    lines.push((a as f64, b as f64, t as f64))
                }
            }
            let cost = [next(), next()];
            let mut best = f64::INFINITY;
            for &(a, b, c) in &lines {
                for &(d, e, f) in &lines {
                    let det = a * e - b * d;
                    if det == 0. {
                        continue;
                    }
                    let x = (c * e - b * f) / det;
                    let y = (a * f - c * d) / det;
                    if lines.as_chunks::<2>().0.iter().all(|pair| {
                        let (u, v, t) = pair[0];
                        (t - EPS..=pair[1].2 + EPS).contains(&(u * x + v * y))
                    }) {
                        best = best.min(cost[0] as f64 * x + cost[1] as f64 * y)
                    }
                }
            }
            let Some(mut s) = Simplex::new(&vars, &rows, &cost) else {
                assert!(!best.is_finite());
                continue;
            };
            let status = s.optimize(&vars, &rows, &mut Stats::default(), || false);
            if best.is_finite() {
                assert_eq!(status, Status::Optimal, "case {case}");
                let value = cost[0] as f64 * s.x[0] + cost[1] as f64 * s.x[1];
                assert!((value - best).abs() < EPS, "case {case}");
                assert!(s.certify(&rows).unwrap().bound as f64 <= (best + EPS).ceil());
            } else {
                assert_eq!(status, Status::Infeasible, "case {case}")
            }
        }
    }
}
