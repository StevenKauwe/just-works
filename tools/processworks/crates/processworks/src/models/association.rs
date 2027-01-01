//! Hydrogen bonds: Wertheim's first-order theory as SAFT and CPA use it (Chapman et al., Ind. Eng. Chem. Res. 29
//! (1990) 1709), for any mixture of bonding sites.
//!
//! The fractions `X` of sites that are not bonded make Michelsen and Hendriks's function
//! `Q = Σ mₛ (ln Xₛ − Xₛ + 1) − ½ ΣΣ mₛ mₜ Xₛ Xₜ Δₛₜ` stationary (Fluid Phase Equilibria 180 (2001) 165), with `mₛ` the
//! density of site `s` and `Δₛₜ` the strength of a bond. `Q` is then the association energy `Φ`, its first derivatives
//! need no derivative of `X`, and its second ones only a linear system.

use super::reduced::Reduced;
use crate::dual::Dual;
use crate::numeric;

/// The bonding sites of a molecule, by the names of Huang and Radosz (Ind. Eng. Chem. Res. 29 (1990) 2284).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    /// One site that bonds with any other: carboxylic acids, as pairs.
    OneA,
    /// One acceptor and one donor: alcohols, amines.
    TwoB,
    /// Two acceptors and one donor.
    ThreeB,
    /// Two acceptors and two donors: water, glycols.
    FourC,
    /// One acceptor alone: bonds only with other molecules' donors, as carbon dioxide does with water.
    Acceptor,
    /// Any number of donors and acceptors.
    Sites { donors: u8, acceptors: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Acceptor,
    Donor,
    Both,
}

impl Scheme {
    /// Each kind of site and how many a molecule has.
    fn sites(self) -> impl Iterator<Item = (Role, f64)> {
        let (acceptors, donors) = match self {
            Scheme::OneA => (0, 0),
            Scheme::TwoB => (1, 1),
            Scheme::ThreeB => (2, 1),
            Scheme::FourC => (2, 2),
            Scheme::Acceptor => (1, 0),
            Scheme::Sites { donors, acceptors } => (acceptors, donors),
        };
        let both = u8::from(self == Scheme::OneA);
        [
            (Role::Both, both),
            (Role::Acceptor, acceptors),
            (Role::Donor, donors),
        ]
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(role, count)| (role, f64::from(count)))
    }
}

/// How a compound bonds with itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bonding {
    pub scheme: Scheme,
    /// The energy of a bond over `k` (or over `R`, per mole), K.
    pub energy: f64,
    /// Its volume relative to the molecule's: `κ` in SAFT, `β` in CPA.
    pub volume: f64,
}

#[derive(Debug, Clone)]
struct Site {
    compound: usize,
    /// How many of them a molecule has.
    count: f64,
}

/// Two kinds of sites that bond with each other.
#[derive(Debug, Clone)]
struct Pair {
    sites: (usize, usize),
    compounds: (usize, usize),
    energy: f64,
    volume: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Association {
    sites: Vec<Site>,
    pairs: Vec<Pair>,
}

/// Buffers, and the last solution: where the next search starts.
#[derive(Debug, Default)]
pub struct Work {
    /// Per pair, the strength without the contact value, and its derivative by temperature.
    strength: Vec<(f64, f64)>,
    /// `Δ`, row by row.
    delta: Vec<f64>,
    /// `Δ` of every pair with its derivatives: along an isotherm, and by everything.
    line: Vec<Dual<1>>,
    full: Vec<Dual<3>>,
    /// Site densities and free fractions.
    m: Vec<f64>,
    x: Vec<f64>,
    matrix: Vec<f64>,
    step: Vec<f64>,
    /// `Σₜ mₜ Xₜ ∂Δₛₜ` by the two variables and temperature.
    by: Vec<[f64; 3]>,
    /// The right-hand sides of the linear system, one row of sites per compound and a last one for temperature.
    right: Vec<f64>,
}

impl Association {
    /// The sites of a mixture. Bonds between different compounds have the mean of their energies and the geometric mean
    /// of their volumes, or what `cross` sets for a pair `(i, j, energy, volume)`. `size` gives the volume that the
    /// relative volume of a bond is multiplied with.
    pub fn new(
        bonding: &[Option<Bonding>],
        cross: &[(usize, usize, f64, f64)],
        size: impl Fn(usize, usize) -> f64,
    ) -> Self {
        let mut sites = Vec::new();
        let mut roles = Vec::new();
        for (compound, b) in bonding.iter().enumerate() {
            for (role, count) in b.iter().flat_map(|b| b.scheme.sites()) {
                sites.push(Site { compound, count });
                roles.push(role);
            }
        }
        let mut pairs = Vec::new();
        for s in 0..sites.len() {
            for t in s..sites.len() {
                if roles[s] == roles[t] && roles[s] != Role::Both {
                    continue;
                }
                let (i, j) = (sites[s].compound, sites[t].compound);
                let set = cross
                    .iter()
                    .rev()
                    .find(|(a, b, ..)| (*a, *b) == (i, j) || (*a, *b) == (j, i));
                let (energy, volume) = match (set, &bonding[i], &bonding[j]) {
                    (Some((_, _, energy, volume)), ..) => (*energy, *volume),
                    (None, Some(a), Some(b)) => {
                        (0.5 * (a.energy + b.energy), (a.volume * b.volume).sqrt())
                    }
                    _ => continue,
                };
                if energy > 0.0 && volume > 0.0 {
                    pairs.push(Pair {
                        sites: (s, t),
                        compounds: (i, j),
                        energy,
                        volume: volume * size(i, j),
                    });
                }
            }
        }
        Association { sites, pairs }
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// Get ready for a temperature and a composition.
    pub fn prepare(&self, t: f64, work: &mut Work) {
        work.strength.clear();
        work.strength.extend(self.pairs.iter().map(|p| {
            let grown = (p.energy / t).exp_m1();
            (
                p.volume * grown,
                -p.volume * p.energy / (t * t) * (grown + 1.0),
            )
        }));
        work.x.clear();
    }

    /// Solve for the free fractions at the densities `rho` of the compounds and the strengths `delta` of the pairs.
    /// `false` if that fails.
    fn balance<const N: usize>(
        &self,
        rho: impl Fn(usize) -> f64,
        delta: &[Dual<N>],
        work: &mut Work,
    ) -> bool {
        let n = self.sites.len();
        work.m.clear();
        work.m
            .extend(self.sites.iter().map(|s| rho(s.compound) * s.count));
        work.delta.clear();
        work.delta.resize(n * n, 0.0);
        for (pair, delta) in self.pairs.iter().zip(delta) {
            let (s, t) = pair.sites;
            work.delta[s * n + t] = delta.v;
            work.delta[t * n + s] = delta.v;
        }
        self.solve(work)
    }

    /// Solve for the free fractions at the site densities and strengths in `work`. `false` if that fails.
    fn solve(&self, work: &mut Work) -> bool {
        let n = self.sites.len();
        let Work {
            delta,
            m,
            x,
            matrix,
            step,
            ..
        } = work;
        let bound = |x: &[f64], s: usize| -> f64 {
            (0..n).map(|t| m[t] * x[t] * delta[s * n + t]).sum::<f64>()
        };
        if x.len() != n {
            // Exact for one compound with as many donors as acceptors.
            x.clear();
            x.extend((0..n).map(|s| {
                let all: f64 = (0..n).map(|t| m[t] * delta[s * n + t]).sum();
                2.0 / (1.0 + (1.0 + 4.0 * all).sqrt())
            }));
        }
        // Newton's method on Q, with a Hessian that keeps every step uphill (Michelsen, Ind. Eng. Chem. Res. 45 (2006)
        // 8449).
        for _ in 0..100 {
            matrix.clear();
            step.clear();
            let mut error = 0.0f64;
            for s in 0..n {
                let one = 1.0 + bound(x, s);
                error = error.max((x[s] * one - 1.0).abs());
                step.push(1.0 / x[s] - one);
                for t in 0..n {
                    let own = if s == t { one / x[s] } else { 0.0 };
                    matrix.push(own + m[t] * delta[s * n + t]);
                }
            }
            if error < 1e-15 {
                return true;
            }
            if !numeric::solve(matrix, step) {
                return false;
            }
            for (x, step) in x.iter_mut().zip(step.iter()) {
                *x = (*x + step).max(0.2 * *x);
            }
            // The error after this step is the square of the one before.
            if error < 1e-8 {
                return true;
            }
        }
        false
    }

    /// Replace the first `rows` rows `b` of `work.right` by `L⁻¹ X√m b`, where `L Lᵀ` is the system's matrix: the scalar
    /// product of two rows is then what the free fractions' own change adds to a second derivative.
    fn respond(&self, work: &mut Work, rows: usize) -> bool {
        let n = self.sites.len();
        let Work {
            delta,
            m,
            x,
            matrix,
            step,
            right,
            ..
        } = work;
        step.clear();
        step.extend(m.iter().zip(x.iter()).map(|(m, x)| x * m.sqrt()));
        matrix.clear();
        matrix.resize(n * n, 0.0);
        for s in 0..n {
            for t in 0..=s {
                let own = if s == t { 1.0 } else { 0.0 };
                let done: f64 = (0..t).map(|k| matrix[s * n + k] * matrix[t * n + k]).sum();
                let left = own + step[s] * step[t] * delta[s * n + t] - done;
                matrix[s * n + t] = if s == t {
                    if left <= 0.0 {
                        return false;
                    }
                    left.sqrt()
                } else {
                    left / matrix[t * n + t]
                };
            }
        }
        for row in right.chunks_exact_mut(n).take(rows) {
            for s in 0..n {
                let done: f64 = (0..s).map(|k| matrix[s * n + k] * row[k]).sum();
                row[s] = (row[s] * step[s] - done) / matrix[s * n + s];
            }
        }
        true
    }

    /// `Φ` and its first two derivatives by the total density `rho` at the composition `x`. `contact` gives the contact
    /// value for two compounds along the same line. Not a number if the bonds can't be balanced.
    pub fn along(
        &self,
        rho: f64,
        x: &[f64],
        contact: impl Fn(usize, usize) -> Dual<1>,
        work: &mut Work,
    ) -> Dual<1> {
        let n = self.sites.len();
        let mut slopes = std::mem::take(&mut work.line);
        slopes.clear();
        slopes.extend(
            self.pairs
                .iter()
                .zip(&work.strength)
                .map(|(pair, s)| contact(pair.compounds.0, pair.compounds.1) * s.0),
        );
        if !self.balance(|i| rho * x[i], &slopes, work) {
            return Dual::constant(f64::NAN);
        }
        let mut out = Dual::constant(0.0);
        for (m, x) in work.m.iter().zip(&work.x) {
            out.v += m * (x.ln() + 0.5 * (1.0 - x));
            out.d[0] += m * x.ln() / rho;
        }
        work.right.clear();
        work.right.resize(n, 0.0);
        for (pair, delta) in self.pairs.iter().zip(&slopes) {
            let (s, t) = pair.sites;
            let (ms, mt) = (work.m[s] * work.x[s], work.m[t] * work.x[t]);
            let both = if s == t { 0.5 } else { 1.0 } * ms * mt;
            out.d[0] -= both * delta.d[0];
            out.h[0][0] -=
                both * (2.0 * delta.v / (rho * rho) + 4.0 * delta.d[0] / rho + delta.h[0][0]);
            let b = delta.v / rho + delta.d[0];
            work.right[s] += mt * b;
            if s != t {
                work.right[t] += ms * b;
            }
        }
        work.line = slopes;
        if !self.respond(work, 1) {
            return Dual::constant(f64::NAN);
        }
        out.h[0][0] += work.right.iter().map(|u| u * u).sum::<f64>();
        out
    }

    /// Add `Φ` and all its derivatives at the densities `rho`. `contact` gives the contact value for two compounds by the
    /// two variables named in `at` and by temperature; the derivatives of those variables must be in `out` already.
    /// `false` if the bonds can't be balanced.
    pub fn add<const K: usize>(
        &self,
        rho: &[f64],
        at: [usize; 2],
        contact: impl Fn(usize, usize) -> Dual<3>,
        second: bool,
        out: &mut Reduced<K>,
        work: &mut Work,
    ) -> bool {
        let n = self.sites.len();
        let compounds = rho.len();
        let mut slopes = std::mem::take(&mut work.full);
        slopes.clear();
        slopes.extend(self.pairs.iter().zip(&work.strength).map(|(pair, s)| {
            let mut by_t = Dual::constant(s.0);
            by_t.d[2] = s.1;
            contact(pair.compounds.0, pair.compounds.1) * by_t
        }));
        if !self.balance(|i| rho[i], &slopes, work) {
            return false;
        }
        for (site, (m, x)) in self.sites.iter().zip(work.m.iter().zip(&work.x)) {
            out.phi.v += m * (x.ln() + 1.0 - x);
            out.n[site.compound] += site.count * x.ln();
        }
        work.by.clear();
        work.by.resize(n, [0.0; 3]);
        for (pair, delta) in self.pairs.iter().zip(&slopes) {
            let (s, t) = pair.sites;
            let (ms, mt) = (work.m[s] * work.x[s], work.m[t] * work.x[t]);
            let half = if s == t { 0.5 } else { 1.0 };
            out.add_with_t(at, delta, -half * ms * mt);
            for a in 0..3 {
                work.by[s][a] += mt * delta.d[a];
                if s != t {
                    work.by[t][a] += ms * delta.d[a];
                }
            }
        }
        work.full = slopes;
        if !second {
            return true;
        }
        work.right.clear();
        work.right.resize(n * (compounds + 1), 0.0);
        for (s, site) in self.sites.iter().enumerate() {
            let (i, own) = (site.compound, site.count * work.x[s]);
            let by = &work.by[s];
            out.nt[i] -= own * by[2];
            for a in 0..2 {
                out.ny[i][at[a]] -= own * by[a];
            }
            for (t, other) in self.sites.iter().enumerate() {
                let b = other.count * work.x[t] * work.delta[s * n + t];
                out.nn[i * compounds + other.compound] -= own * b;
                work.right[other.compound * n + s] += b;
            }
            let chain = |y: &[f64; K]| y[at[0]] * by[0] + y[at[1]] * by[1];
            for j in 0..compounds {
                work.right[j * n + s] += chain(&out.y_n[j]);
            }
            work.right[compounds * n + s] = by[2] + chain(&out.y_t);
        }
        if !self.respond(work, compounds + 1) {
            return false;
        }
        let row = |i: usize| &work.right[i * n..(i + 1) * n];
        let dot =
            |i: usize, j: usize| -> f64 { row(i).iter().zip(row(j)).map(|(a, b)| a * b).sum() };
        for i in 0..compounds {
            out.nt[i] += dot(i, compounds);
            for j in 0..compounds {
                out.nn[i * compounds + j] += dot(i, j);
            }
        }
        true
    }
}
