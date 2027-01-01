//! Phases in equilibrium: every compound is somewhere, mole fractions add up to one, and fugacities are the same.

use super::near::{Near, exact, sum};

/// How much of a phase there is, and the mole fraction of a compound in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Share {
    pub phase: f64,
    pub x: f64,
}

/// A compound of the feed: its mole fraction there, and where it went.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub z: f64,
    pub shares: Vec<Share>,
}

/// What the phases hold of each compound is what the feed has, but for `limit`.
pub fn places(compounds: &[Placed], limit: f64) -> bool {
    compounds
        .iter()
        .all(|c| (sum(&c.shares, |s| exact(s.phase) * exact(s.x)) - exact(c.z)).within(limit))
}

/// Fractions add up to one, but for `limit`.
pub fn whole(fractions: &[f64], limit: f64) -> bool {
    (sum(fractions, |x| exact(*x)) - exact(1.0)).within(limit)
}

/// A compound in two phases: its mole fraction and the logarithm of its fugacity coefficient in each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Both {
    pub x: f64,
    pub ln_phi: f64,
    pub x_other: f64,
    pub ln_phi_other: f64,
}

/// The logarithm of a fugacity over the pressure.
pub fn escape(x: f64, ln_phi: f64) -> Near {
    exact(x).ln() + exact(ln_phi)
}

/// Each compound has the same fugacity in both phases, but for a factor whose logarithm is `limit`.
pub fn equal(compounds: &[Both], limit: f64) -> bool {
    compounds.iter().all(|c| {
        exact(c.x).positive()
            && exact(c.x_other).positive()
            && (escape(c.x, c.ln_phi) - escape(c.x_other, c.ln_phi_other)).within(limit)
    })
}
