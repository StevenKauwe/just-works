//! Renon and Prausnitz's non-random two-liquid model (AIChE J. 14, 135, 1968).

use super::{Excess, Law, reset};
use crate::models::{Props, Want};
use std::cell::RefCell;

/// The parameters of one pair: `τᵢⱼ`, `τⱼᵢ` and the non-randomness `α`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NrtlPair {
    pub tau_ij: Law,
    pub tau_ji: Law,
    pub alpha: f64,
}

/// `ln γᵢ = Σⱼ xⱼ Gⱼᵢ τⱼᵢ / Sᵢ + Σⱼ xⱼ Gᵢⱼ/Sⱼ (τᵢⱼ − Σₖ xₖ Gₖⱼ τₖⱼ/Sⱼ)`, `Gᵢⱼ = exp(−α τᵢⱼ)`, `Sⱼ = Σₖ xₖ Gₖⱼ`.
#[derive(Debug, Clone)]
pub struct Nrtl {
    n: usize,
    /// `τᵢⱼ` and `α`, row by row.
    pairs: Vec<Option<(Law, f64)>>,
}

#[derive(Default)]
struct Scratch {
    /// `Gᵢⱼ`, `τᵢⱼ` and their derivatives by temperature.
    g: Vec<f64>,
    g_t: Vec<f64>,
    tau: Vec<f64>,
    tau_t: Vec<f64>,
    s: Vec<f64>,
    /// `Eᵢⱼ = Gᵢⱼ (τᵢⱼ − qⱼ)/Sⱼ`, `qⱼ = Σₖ xₖ Gₖⱼ τₖⱼ/Sⱼ`
    e: Vec<f64>,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

impl Nrtl {
    /// For `n` compounds, with every pair still missing.
    pub fn new(n: usize) -> Self {
        Nrtl {
            n,
            pairs: vec![None; n * n],
        }
    }

    pub fn set(&mut self, i: usize, j: usize, pair: NrtlPair) {
        self.pairs[i * self.n + j] = Some((pair.tau_ij, pair.alpha));
        self.pairs[j * self.n + i] = Some((pair.tau_ji, pair.alpha));
    }
}

/// Every pair that `known` has nothing for.
pub(super) fn gaps(n: usize, known: impl Fn(usize, usize) -> bool) -> Vec<[usize; 2]> {
    (0..n)
        .flat_map(|i| (i + 1..n).map(move |j| [i, j]))
        .filter(|[i, j]| !known(*i, *j))
        .collect()
}

impl Excess for Nrtl {
    fn name(&self) -> &str {
        "nrtl"
    }

    fn size(&self) -> usize {
        self.n
    }

    fn missing(&self) -> Vec<[usize; 2]> {
        gaps(self.n, |i, j| self.pairs[i * self.n + j].is_some())
    }

    fn ln_gamma(&self, t: f64, x: &[f64], want: Want, out: &mut Props) {
        SCRATCH.with_borrow_mut(|s| self.fill(t, x, want, out, s));
    }
}

impl Nrtl {
    fn fill(&self, t: f64, x: &[f64], want: Want, out: &mut Props, w: &mut Scratch) {
        let n = self.n;
        for v in [&mut w.g, &mut w.g_t, &mut w.tau, &mut w.tau_t] {
            v.clear();
        }
        for (k, pair) in self.pairs.iter().enumerate() {
            let (law, alpha) = if k % (n + 1) == 0 {
                Default::default()
            } else {
                pair.unwrap_or_default()
            };
            let (tau, tau_t) = law.at(t);
            let g = (-alpha * tau).exp();
            w.g.push(g);
            w.g_t.push(-alpha * tau_t * g);
            w.tau.push(tau);
            w.tau_t.push(tau_t);
        }
        reset(out, n, want);
        w.s.clear();
        w.e.clear();
        w.e.resize(n * n, 0.0);
        for j in 0..n {
            let (mut s, mut c, mut s_t, mut c_t) = (0.0, 0.0, 0.0, 0.0);
            for (k, x) in x.iter().enumerate() {
                let at = k * n + j;
                s += x * w.g[at];
                c += x * w.g[at] * w.tau[at];
                s_t += x * w.g_t[at];
                c_t += x * (w.g_t[at] * w.tau[at] + w.g[at] * w.tau_t[at]);
            }
            let q = c / s;
            let q_t = (c_t - q * s_t) / s;
            out.ln_phi[j] += q;
            for i in 0..n {
                let at = i * n + j;
                let e = w.g[at] * (w.tau[at] - q) / s;
                w.e[at] = e;
                out.ln_phi[i] += x[j] * e;
                if want >= Want::Slopes {
                    let e_t =
                        (w.g_t[at] * (w.tau[at] - q) + w.g[at] * (w.tau_t[at] - q_t) - e * s_t) / s;
                    out.dt[i] += x[j] * e_t;
                }
            }
            if want >= Want::Slopes {
                out.dt[j] += q_t;
            }
            w.s.push(s);
        }
        if want < Want::Hessian {
            return;
        }
        for i in 0..n {
            for j in 0..=i {
                let mut d = w.e[i * n + j] + w.e[j * n + i];
                for (m, x) in x.iter().enumerate() {
                    let (a, b) = (i * n + m, j * n + m);
                    d -= x * (w.g[a] * w.e[b] + w.e[a] * w.g[b]) / w.s[m];
                }
                out.dn[i * n + j] = d;
                out.dn[j * n + i] = d;
            }
        }
    }
}
