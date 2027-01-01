//! The chain rule for Helmholtz energies written with a few mixture variables.
//!
//! SAFT-like models give `Φ = Aʳ/(V k T)` as a function of the densities `ρᵢ = nᵢ/V` and the temperature, mostly
//! through a few sums over the compounds (packing fractions, attraction). A model works out those variables with their
//! derivatives and the derivatives of `Φ` by them; [`Reduced::finish`] puts together every derivative by temperature,
//! volume and amounts.

use super::Want;
use super::helmholtz::Derivatives;
use crate::dual::Dual;

/// `Φ(y(ρ, T), ρ, T)` with `K` mixture variables `y`, term by term. Everything is a sum that the terms add to.
#[derive(Debug, Clone)]
pub struct Reduced<const K: usize> {
    /// `Φ` and its derivatives by the variables.
    pub phi: Dual<K>,
    /// `∂y/∂T`
    pub y_t: [f64; K],
    /// `∂y/∂ρᵢ` and `∂²y/∂ρᵢ∂T`
    pub y_n: Vec<[f64; K]>,
    pub y_nt: Vec<[f64; K]>,
    /// What depends on the temperature beside the variables: `∂Φ/∂T` and `∂²Φ/∂y∂T`.
    pub t: f64,
    pub yt: [f64; K],
    /// What depends on the densities beside the variables: `∂Φ/∂ρᵢ`, `∂²Φ/∂ρᵢ∂T`, `∂²Φ/∂ρᵢ∂y` and `∂²Φ/∂ρᵢ∂ρⱼ`.
    /// The last also takes `∂Φ/∂y ∂²y/∂ρᵢ∂ρⱼ`.
    pub n: Vec<f64>,
    pub nt: Vec<f64>,
    pub ny: Vec<[f64; K]>,
    pub nn: Vec<f64>,
}

impl<const K: usize> Default for Reduced<K> {
    fn default() -> Self {
        Reduced {
            phi: Dual::constant(0.0),
            y_t: [0.0; K],
            y_n: Vec::new(),
            y_nt: Vec::new(),
            t: 0.0,
            yt: [0.0; K],
            n: Vec::new(),
            nt: Vec::new(),
            ny: Vec::new(),
            nn: Vec::new(),
        }
    }
}

fn dot<const K: usize>(a: &[f64; K], b: &[f64; K]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn zeros<T: Clone>(v: &mut Vec<T>, n: usize, zero: T) {
    v.clear();
    v.resize(n, zero);
}

impl<const K: usize> Reduced<K> {
    /// Start again for `n` compounds.
    pub fn clear(&mut self, n: usize) {
        self.phi = Dual::constant(0.0);
        self.y_t = [0.0; K];
        self.t = 0.0;
        self.yt = [0.0; K];
        self.y_n.clear();
        self.y_nt.clear();
        zeros(&mut self.n, n, 0.0);
        zeros(&mut self.nt, n, 0.0);
        zeros(&mut self.ny, n, [0.0; K]);
        zeros(&mut self.nn, n * n, 0.0);
    }

    /// Add a term in some of the variables, named by `at`.
    pub fn add<const M: usize>(&mut self, at: [usize; M], term: &Dual<M>) {
        self.phi.v += term.v;
        for a in 0..M {
            self.phi.d[at[a]] += term.d[a];
            for b in 0..M {
                self.phi.h[at[a]][at[b]] += term.h[a][b];
            }
        }
    }

    /// Add `factor` times the variable `by`, whose value is `y`.
    pub fn add_times<const M: usize>(
        &mut self,
        at: [usize; M],
        factor: &Dual<M>,
        by: usize,
        y: f64,
    ) {
        self.add(at, &(*factor * y));
        self.phi.d[by] += factor.v;
        for (a, slope) in at.into_iter().zip(factor.d) {
            self.phi.h[a][by] += slope;
            self.phi.h[by][a] += slope;
        }
    }

    /// Add `weight` times a term in two variables and, last, the temperature itself.
    pub fn add_with_t(&mut self, at: [usize; 2], term: &Dual<3>, weight: f64) {
        self.phi.v += weight * term.v;
        self.t += weight * term.d[2];
        for a in 0..2 {
            self.phi.d[at[a]] += weight * term.d[a];
            self.yt[at[a]] += weight * term.h[a][2];
            for b in 0..2 {
                self.phi.h[at[a]][at[b]] += weight * term.h[a][b];
            }
        }
    }

    /// The derivatives for one mole at the densities `rho`, whose unit makes `per_volume` of its volumes out of one
    /// m³/mol.
    pub fn finish(&self, rho: &[f64], per_volume: f64, want: Want, out: &mut Derivatives) {
        let n = rho.len();
        let total: f64 = rho.iter().sum();
        let slopes = &self.phi.d;
        out.n.clear();
        out.n
            .extend((0..n).map(|i| self.n[i] + dot(slopes, &self.y_n[i])));
        out.v = (self.phi.v - rho.iter().zip(&out.n).map(|(r, f)| r * f).sum::<f64>()) * per_volume;
        if want < Want::Slopes {
            return;
        }
        let times = |y: &[f64; K]| -> [f64; K] { std::array::from_fn(|a| dot(&self.phi.h[a], y)) };
        let mut by_t = times(&self.y_t);
        by_t.iter_mut().zip(&self.yt).for_each(|(b, t)| *b += t);
        out.nt.clear();
        out.nt.extend((0..n).map(|i| {
            self.nt[i]
                + dot(&self.y_n[i], &by_t)
                + dot(&self.ny[i], &self.y_t)
                + dot(slopes, &self.y_nt[i])
        }));
        let phi_t = self.t + dot(slopes, &self.y_t);
        out.tv = (phi_t - rho.iter().zip(&out.nt).map(|(r, f)| r * f).sum::<f64>()) * per_volume;
        zeros(&mut out.nn, n * n, 0.0);
        zeros(&mut out.nv, n, 0.0);
        for j in 0..n {
            let mut right = times(&self.y_n[j]);
            right.iter_mut().zip(&self.ny[j]).for_each(|(r, e)| *r += e);
            for i in 0..=j {
                let second =
                    self.nn[i * n + j] + dot(&self.y_n[i], &right) + dot(&self.ny[i], &self.y_n[j]);
                out.nn[i * n + j] = second * total;
                out.nn[j * n + i] = second * total;
                out.nv[i] -= second * rho[j] * total * per_volume;
                if i != j {
                    out.nv[j] -= second * rho[i] * total * per_volume;
                }
            }
        }
        out.vv = -rho.iter().zip(&out.nv).map(|(r, f)| r * f).sum::<f64>() * per_volume;
    }
}
