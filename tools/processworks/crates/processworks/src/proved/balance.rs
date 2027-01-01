//! Nothing is lost and nothing comes from nowhere: material, atoms and energy over units and over whole plants.

use super::near::{Near, exact, sum};

/// Something that a phase of a stream carries: the stream's mol/s, the phase's share of them, and how much of the thing
/// there is in a mole of it (a mole fraction, or J/mol).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Carried {
    pub flow: f64,
    pub share: f64,
    pub per_mole: f64,
}

/// What is made of something for each of something else: mol/s of a compound made, and its atoms of an element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Made {
    pub rate: f64,
    pub holds: f64,
}

/// What all of it comes to.
fn carried(by: &[Carried]) -> Near {
    sum(by, |c| exact(c.flow) * exact(c.share) * exact(c.per_mole))
}

/// What goes out, less what comes in and what is `added` in between: 0 where nothing is lost.
pub fn missing(inlets: &[Carried], outlets: &[Carried], added: &[f64]) -> Near {
    carried(outlets) - carried(inlets) - sum(added, |a| exact(*a))
}

/// Nothing is lost but for `limit`.
pub fn balances(inlets: &[Carried], outlets: &[Carried], added: &[f64], limit: f64) -> bool {
    missing(inlets, outlets, added).within(limit)
}

/// The atoms of one element that reactions make out of nothing.
pub fn atoms(made: &[Made]) -> Near {
    sum(made, |m| exact(m.rate) * exact(m.holds))
}

/// Reactions make no atoms but for `limit`.
pub fn keeps_atoms(made: &[Made], limit: f64) -> bool {
    atoms(made).within(limit)
}

/// Heat that is added, and the temperature that it is added at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heat {
    pub heat: f64,
    pub t: f64,
}

/// The entropy that comes out of nowhere between inlets and outlets: what the heat doesn't bring.
pub fn arisen(inlets: &[Carried], outlets: &[Carried], heats: &[Heat]) -> Near {
    carried(outlets) - carried(inlets) - sum(heats, |h| exact(h.heat) / exact(h.t))
}

/// Entropy doesn't fall, but for `limit`.
pub fn spends(inlets: &[Carried], outlets: &[Carried], heats: &[Heat], limit: f64) -> bool {
    (arisen(inlets, outlets, heats) + exact(limit)).nonnegative()
}
