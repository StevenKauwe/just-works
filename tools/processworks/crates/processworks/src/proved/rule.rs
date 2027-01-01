//! Rules that step through time and add up curves: what their constants have to be.

use super::near::{Near, exact, sum};

/// A point of a rule and its weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Node {
    pub x: f64,
    pub w: f64,
}

/// `xⁿ`
fn times(x: Near, n: u32) -> Near {
    if n == 0 {
        exact(1.0)
    } else {
        times(x, n - 1) * x
    }
}

/// What the rule makes of `xⁿ`.
fn moment(rule: &[Node], n: u32) -> Near {
    sum(rule, |p| exact(p.w) * times(exact(p.x), n))
}

/// The integral of `xⁿ`, which is `above / under`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Integral {
    pub n: u32,
    pub above: f64,
    pub under: f64,
}

/// The rule gives each of these integrals, but for `limit`.
pub fn adds_up(rule: &[Node], integrals: &[Integral], limit: f64) -> bool {
    integrals
        .iter()
        .all(|i| (moment(rule, i.n) - exact(i.above) / exact(i.under)).within(limit))
}

/// What a stage takes from another's slope: the weight, and the time of that other stage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Link {
    pub a: f64,
    pub c: f64,
}

/// A stage of a Runge-Kutta method: its time within the step, its weight in the step, and what it is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    pub b: f64,
    pub c: f64,
    pub links: Vec<Link>,
}

fn slopes(s: &Stage, n: u32) -> Near {
    sum(&s.links, |l| exact(l.a) * times(exact(l.c), n))
}

/// A stage gets `y' = 1` and `y' = 2 t` right, but for `limit`.
fn second(s: &Stage, limit: f64) -> bool {
    (slopes(s, 0) - exact(s.c)).within(limit)
        && (slopes(s, 1) - exact(0.5) * exact(s.c) * exact(s.c)).within(limit)
}

/// Every stage is of second order, and the last condition for the whole step to be of fourth order holds, `Σ bᵢ aᵢⱼ cⱼ² = 1/12`,
/// but for `limit`. The others are that the step adds up the first three powers: [`adds_up`].
pub fn fourth(stages: &[Stage], limit: f64) -> bool {
    stages.iter().all(|s| second(s, limit))
        && (sum(stages, |s| exact(s.b) * slopes(s, 2)) - exact(1.0) / exact(12.0)).within(limit)
}
