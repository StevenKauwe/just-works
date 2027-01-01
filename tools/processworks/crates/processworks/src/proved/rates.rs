//! Reactions: rate laws, what they make, and chemical equilibrium.

use super::near::{Near, exact, sum};

/// The gas constant, J/(mol K).
pub const R: f64 = 8.314_462_618_153_24;

/// Arrhenius' law with a power of the temperature: `k Tⁿ exp(−E/(R T))`.
pub fn constant(k: f64, n: f64, energy: f64, t: f64) -> Near {
    exact(k) * exact(t).powf(exact(n)) * (-exact(energy) / (exact(R) * exact(t))).exp()
}

/// Something that a rate depends on: its concentration (or what stands for it), and the power it comes in with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Order {
    pub amount: f64,
    pub order: f64,
}

/// The logarithm of the product of powers.
fn powers(orders: &[Order]) -> Near {
    sum(orders, |o| exact(o.order) * exact(o.amount).ln())
}

/// A rate by the law of mass action, in one direction.
pub fn rate(k: f64, n: f64, energy: f64, t: f64, orders: &[Order]) -> Near {
    constant(k, n, energy, t) * powers(orders).exp()
}

/// A substance in a reaction: how many of it are made (below zero where used up), the logarithm of its activity, and its
/// chemical potential at the standard state, J/mol.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Taking {
    pub number: f64,
    pub ln_activity: f64,
    pub potential: f64,
}

/// The logarithm of the equilibrium constant: `−ΔG°/(R T)`.
pub fn ln_k(all: &[Taking], t: f64) -> Near {
    -sum(all, |s| exact(s.number) * exact(s.potential)) / (exact(R) * exact(t))
}

/// The reaction stands still: its activities' quotient is the equilibrium constant, but for a factor whose logarithm is
/// `limit`.
pub fn settled(all: &[Taking], t: f64, limit: f64) -> bool {
    (sum(all, |s| exact(s.number) * exact(s.ln_activity)) - ln_k(all, t)).within(limit)
}
