//! Activity coefficients by Renon and Prausnitz's non-random two-liquid model.

use super::near::{Near, exact, sum};

/// A molecule `k` about a molecule `j`: the mole fraction of `k`, and the pair's `τₖⱼ` and `α`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct About {
    pub x: f64,
    pub tau: f64,
    pub alpha: f64,
}

/// `Gₖⱼ = exp(−α τₖⱼ)`
fn weight(tau: f64, alpha: f64) -> Near {
    (-(exact(alpha) * exact(tau))).exp()
}

/// `Sⱼ = Σₖ xₖ Gₖⱼ`
fn crowd(about: &[About]) -> Near {
    sum(about, |k| exact(k.x) * weight(k.tau, k.alpha))
}

/// `Cⱼ = Σₖ xₖ Gₖⱼ τₖⱼ`
fn pull(about: &[About]) -> Near {
    sum(about, |k| {
        exact(k.x) * weight(k.tau, k.alpha) * exact(k.tau)
    })
}

/// Another molecule `j` and how molecule `i` is about it: the mole fraction of `j`, `τᵢⱼ` and `α`, and all that is about
/// `j`.
#[derive(Debug, Clone, PartialEq)]
pub struct Centre {
    pub x: f64,
    pub tau: f64,
    pub alpha: f64,
    pub about: Vec<About>,
}

/// `ln γᵢ = Cᵢ/Sᵢ + Σⱼ xⱼ Gᵢⱼ/Sⱼ (τᵢⱼ − Cⱼ/Sⱼ)`
pub fn ln_gamma(own: &[About], centres: &[Centre]) -> Near {
    pull(own) / crowd(own)
        + sum(centres, |j| {
            exact(j.x) * weight(j.tau, j.alpha) / crowd(&j.about)
                * (exact(j.tau) - pull(&j.about) / crowd(&j.about))
        })
}
