//! Wilson's equation, UNIQUAC and UNIFAC. All three are the same energy of surfaces in contact,
//!
//! `Gᴱ/RT = −Σₖ Aₖ ln(Σₗ Aₗ Λₖₗ / Σₗ Aₗ)`,
//!
//! with `Aₖ` the surface of kind `k` in the mixture: the moles themselves for Wilson (J. Am. Chem. Soc. 86, 127, 1964),
//! the molecules' surfaces for UNIQUAC (Abrams and Prausnitz, AIChE J. 21, 116, 1975), those of the groups they are
//! made of for UNIFAC (Fredenslund, Jones and Prausnitz, AIChE J. 21, 1086, 1975), where the energy of the pure
//! compounds is taken off. The last two add Staverman and Guggenheim's entropy of mixing shapes and sizes.

use super::nrtl::gaps;
use super::{Excess, Law, reset};
use crate::models::{Props, Want};
use crate::{Error, Result};
use std::cell::RefCell;

/// A UNIFAC group: the main group whose interactions it has, its volume and its surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Group {
    pub main: u16,
    pub r: f64,
    pub q: f64,
}

/// An excess energy of surfaces in contact: [`Surface::wilson`], [`Surface::uniquac`] or [`Surface::unifac`].
#[derive(Debug, Clone)]
pub struct Surface {
    name: &'static str,
    n: usize,
    /// Kinds of surface.
    kinds: usize,
    /// The volume `rᵢ` and surface `qᵢ` of each molecule, for the entropy of mixing; empty for Wilson.
    r: Vec<f64>,
    q: Vec<f64>,
    /// `(kind, surface)` of each compound.
    area: Vec<Vec<(usize, f64)>>,
    /// `ln Λₖₗ`, row by row.
    ln_lambda: Vec<Option<Law>>,
}

#[derive(Default)]
struct Scratch {
    /// `Pₖᵢ = Σₗ Λₖₗ aᵢₗ`: how a surface `k` takes to the compound `i`, row by row, and its derivative.
    p: Vec<f64>,
    p_t: Vec<f64>,
    /// Row `k` of `Λ` and its derivative.
    row: Vec<(f64, f64)>,
    amount: Vec<f64>,
    v: Vec<f64>,
    f: Vec<f64>,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

fn positive(values: &[f64], what: &str) -> Result<()> {
    if values.iter().all(|v| v.is_finite() && *v > 0.0) {
        Ok(())
    } else {
        Err(Error::input(format!("{what} must be more than zero")))
    }
}

impl Surface {
    /// Wilson's equation for `n` compounds, every pair still missing: [`Surface::set`] takes `ln Λᵢⱼ`, which is
    /// `ln(Vⱼ/Vᵢ) − (λᵢⱼ − λᵢᵢ)/(R T)`. It can't split a liquid in two.
    pub fn wilson(n: usize) -> Self {
        Surface {
            name: "wilson",
            r: Vec::new(),
            q: Vec::new(),
            ..Self::own(n, vec![1.0; n])
        }
    }

    /// UNIQUAC for molecules of volumes `r` and surfaces `q`, every pair still missing: [`Surface::set`] takes
    /// `ln τᵢⱼ = −(uᵢⱼ − uⱼⱼ)/(R T)`.
    pub fn uniquac(r: Vec<f64>, q: Vec<f64>) -> Result<Self> {
        if r.len() != q.len() {
            return Err(Error::input("UNIQUAC needs as many r as q"));
        }
        positive(&r, "UNIQUAC's r")?;
        positive(&q, "UNIQUAC's q")?;
        Ok(Surface {
            r,
            ..Self::own(q.len(), q)
        })
    }

    /// Each compound its own kind of surface.
    fn own(n: usize, q: Vec<f64>) -> Self {
        let mut ln_lambda = vec![None; n * n];
        for i in 0..n {
            ln_lambda[i * n + i] = Some(Law::default());
        }
        Surface {
            name: "uniquac",
            n,
            kinds: n,
            r: Vec::new(),
            area: q.iter().enumerate().map(|(i, q)| vec![(i, *q)]).collect(),
            q,
            ln_lambda,
        }
    }

    /// Set both interactions of a pair, for Wilson or UNIQUAC in their own notation.
    pub fn set(&mut self, i: usize, j: usize, ij: Law, ji: Law) {
        // UNIQUAC writes its sums over the first index.
        let (ij, ji) = if self.name == "wilson" {
            (ij, ji)
        } else {
            (ji, ij)
        };
        self.ln_lambda[i * self.kinds + j] = Some(ij);
        self.ln_lambda[j * self.kinds + i] = Some(ji);
    }

    /// Original UNIFAC. Each molecule is a list of groups (its place in `groups`, and how many); `ln_psi(m, n)` is
    /// `ln Ψₘₙ = −aₘₙ/T` between two main groups, `None` where it isn't known.
    pub fn unifac(
        groups: &[Group],
        molecules: &[Vec<(usize, f64)>],
        ln_psi: impl Fn(u16, u16) -> Option<Law>,
    ) -> Result<Self> {
        if molecules.iter().flatten().any(|(g, _)| *g >= groups.len()) {
            return Err(Error::input("a molecule has a group that is not there"));
        }
        let total = |f: fn(&Group) -> f64| -> Vec<f64> {
            molecules
                .iter()
                .map(|m| m.iter().map(|(g, count)| count * f(&groups[*g])).sum())
                .collect()
        };
        // Only groups in use, those of one main group together.
        let mut mains: Vec<u16> = molecules
            .iter()
            .flatten()
            .map(|(g, _)| groups[*g].main)
            .collect();
        mains.sort_unstable();
        mains.dedup();
        let area = molecules
            .iter()
            .map(|m| {
                let mut area: Vec<(usize, f64)> = Vec::new();
                for (g, count) in m {
                    let kind = mains.binary_search(&groups[*g].main).unwrap_or_default();
                    let q = count * groups[*g].q;
                    match area.iter_mut().find(|(k, _)| *k == kind) {
                        Some((_, a)) => *a += q,
                        None => area.push((kind, q)),
                    }
                }
                area
            })
            .collect();
        let ln_lambda = mains
            .iter()
            .flat_map(|k| mains.iter().map(move |l| (*k, *l)))
            .map(|(k, l)| {
                if k == l {
                    Some(Law::default())
                } else {
                    ln_psi(l, k)
                }
            })
            .collect();
        Ok(Surface {
            name: "unifac",
            n: molecules.len(),
            kinds: mains.len(),
            r: total(|g| g.r),
            q: total(|g| g.q),
            area,
            ln_lambda,
        })
    }

    fn fill(&self, t: f64, x: &[f64], want: Want, out: &mut Props, w: &mut Scratch) {
        let (n, slopes, hessian) = (self.n, want >= Want::Slopes, want >= Want::Hessian);
        reset(out, n, want);
        w.amount.clear();
        w.amount.resize(self.kinds, 0.0);
        let mut total = 0.0;
        for (x, area) in x.iter().zip(&self.area) {
            for (k, a) in area {
                w.amount[*k] += x * a;
                total += x * a;
            }
        }
        if !self.r.is_empty() {
            self.shapes(x, want, out, w);
        }
        let surface = |i: usize| -> f64 { self.area[i].iter().map(|(_, a)| a).sum() };
        w.p.clear();
        w.p_t.clear();
        for laws in self.ln_lambda.chunks_exact(self.kinds) {
            w.row.clear();
            w.row.extend(laws.iter().map(|law| {
                let (ln, slope) = law.unwrap_or_default().at(t);
                let value = ln.exp();
                (value, value * slope)
            }));
            for area in &self.area {
                let (mut p, mut p_t) = (0.0, 0.0);
                for (l, a) in area {
                    p += a * w.row[*l].0;
                    p_t += a * w.row[*l].1;
                }
                w.p.push(p);
                w.p_t.push(p_t);
            }
        }
        for i in 0..n {
            out.ln_phi[i] += surface(i);
        }
        for (k, (p, p_t)) in w.p.chunks_exact(n).zip(w.p_t.chunks_exact(n)).enumerate() {
            let s: f64 = x.iter().zip(p).map(|(x, p)| x * p).sum();
            let s_t: f64 = x.iter().zip(p_t).map(|(x, p)| x * p).sum();
            let ratio = w.amount[k] / s;
            for i in 0..n {
                out.ln_phi[i] -= ratio * p[i];
                if slopes {
                    out.dt[i] -= ratio * (p_t[i] - p[i] * s_t / s);
                }
                if hessian {
                    for (j, other) in p.iter().enumerate() {
                        out.dn[i * n + j] += ratio * p[i] * other / s;
                    }
                }
            }
            for i in 0..n {
                let Some((_, a)) = self.area[i].iter().find(|(l, _)| *l == k) else {
                    continue;
                };
                // Against the same surface in the pure compound.
                out.ln_phi[i] += a * (p[i] * total / (surface(i) * s)).ln();
                if slopes {
                    out.dt[i] += a * (p_t[i] / p[i] - s_t / s);
                }
                if hessian {
                    for (j, p) in p.iter().enumerate() {
                        out.dn[i * n + j] -= a * p / s;
                        out.dn[j * n + i] -= a * p / s;
                    }
                }
            }
        }
        if hessian {
            for i in 0..n {
                for j in 0..n {
                    out.dn[i * n + j] += surface(i) * surface(j) / total;
                }
            }
        }
    }

    /// The part that comes from the shapes of the molecules, with a coordination number of 10.
    fn shapes(&self, x: &[f64], want: Want, out: &mut Props, w: &mut Scratch) {
        let mean = |of: &[f64]| -> f64 { x.iter().zip(of).map(|(x, v)| x * v).sum() };
        let (r, q) = (mean(&self.r), mean(&self.q));
        w.v.clear();
        w.f.clear();
        for i in 0..self.n {
            let (v, f) = (self.r[i] / r, self.q[i] / q);
            out.ln_phi[i] += 1.0 - v + v.ln() - 5.0 * self.q[i] * (1.0 - v / f + (v / f).ln());
            w.v.push(v);
            w.f.push(f);
        }
        if want >= Want::Hessian {
            for i in 0..self.n {
                for j in 0..self.n {
                    out.dn[i * self.n + j] += (1.0 - w.v[i]) * (1.0 - w.v[j])
                        - 5.0 * q * (w.f[i] - w.v[i]) * (w.f[j] - w.v[j]);
                }
            }
        }
    }
}

impl Excess for Surface {
    fn name(&self) -> &str {
        self.name
    }

    fn size(&self) -> usize {
        self.n
    }

    fn missing(&self) -> Vec<[usize; 2]> {
        let known = |i: usize, j: usize| {
            !self.area[i].is_empty()
                && !self.area[j].is_empty()
                && self.area[i].iter().all(|(k, _)| {
                    self.area[j].iter().all(|(l, _)| {
                        self.ln_lambda[k * self.kinds + l].is_some()
                            && self.ln_lambda[l * self.kinds + k].is_some()
                    })
                })
        };
        let mut all = gaps(self.n, known);
        all.extend((0..self.n).filter(|i| !known(*i, *i)).map(|i| [i, i]));
        all
    }

    fn splits_liquids(&self) -> bool {
        self.name != "wilson"
    }

    fn ln_gamma(&self, t: f64, x: &[f64], want: Want, out: &mut Props) {
        SCRATCH.with_borrow_mut(|s| self.fill(t, x, want, out, s));
    }
}
