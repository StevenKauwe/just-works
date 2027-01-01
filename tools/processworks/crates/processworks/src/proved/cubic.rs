//! Cubic equations of state: pressures and fugacities.

use super::near::{Near, exact, sum};
use super::rates::R;

/// What a compound brings: its mole fraction, its attraction at the critical point, its critical temperature, the slope
/// of `√α`, and its own volume `b`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Kind {
    pub x: f64,
    pub a: f64,
    pub tc: f64,
    pub kappa: f64,
    pub b: f64,
}

/// Another compound, and how much of the attraction to it is left, `1 − kᵢⱼ`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Other {
    pub kind: Kind,
    pub left: f64,
}

/// A compound among all of them, itself included.
#[derive(Debug, Clone, PartialEq)]
pub struct Among {
    pub own: Kind,
    pub others: Vec<Other>,
}

/// The two numbers that tell one cubic equation from another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub d1: f64,
    pub d2: f64,
}

/// `√a (1 + κ (1 − √(T/Tc)))`, the root of a compound's attraction
fn root_pull(k: Kind, t: f64) -> Near {
    exact(k.a).sqrt()
        * (exact(1.0) + exact(k.kappa) * (exact(1.0) - (exact(t) / exact(k.tc)).sqrt()))
}

/// `Dᵢ = 2 √aᵢ Σⱼ xⱼ √aⱼ (1 − kᵢⱼ)`
fn attraction(i: &Among, t: f64) -> Near {
    exact(2.0)
        * root_pull(i.own, t)
        * sum(&i.others, |j| {
            exact(j.kind.x) * root_pull(j.kind, t) * exact(j.left)
        })
}

/// `D = ½ Σᵢ xᵢ Dᵢ`
fn attractions(all: &[Among], t: f64) -> Near {
    exact(0.5) * sum(all, |i| exact(i.own.x) * attraction(i, t))
}

/// `B = Σᵢ xᵢ bᵢ`
fn volumes(all: &[Among]) -> Near {
    sum(all, |i| exact(i.own.x) * exact(i.own.b))
}

/// `R T/(V − B) − D/((V + δ₁ B)(V + δ₂ B))`
pub fn pressure(all: &[Among], shape: Shape, t: f64, v: f64) -> Near {
    let b = volumes(all);
    exact(R) * exact(t) / (exact(v) - b)
        - attractions(all, t)
            / ((exact(v) + exact(shape.d1) * b) * (exact(v) + exact(shape.d2) * b))
}

/// A volume gives the pressure that it was solved for, but for `limit`.
pub fn fits(all: &[Among], shape: Shape, t: f64, v: f64, p: f64, limit: f64) -> bool {
    (pressure(all, shape, t, v) - exact(p)).within(limit)
}

/// `f = ln((V + δ₁ B)/(V + δ₂ B))/(R B (δ₁ − δ₂))`
fn stretch(all: &[Among], shape: Shape, v: f64) -> Near {
    let b = volumes(all);
    ((exact(v) + exact(shape.d1) * b) / (exact(v) + exact(shape.d2) * b)).ln()
        / (exact(R) * b * (exact(shape.d1) - exact(shape.d2)))
}

/// `∂f/∂B = (V/(R (V + δ₁ B)(V + δ₂ B)) − f)/B`
fn stretch_by_b(all: &[Among], shape: Shape, v: f64) -> Near {
    let b = volumes(all);
    (exact(v) / (exact(R) * (exact(v) + exact(shape.d1) * b) * (exact(v) + exact(shape.d2) * b))
        - stretch(all, shape, v))
        / b
}

/// `ln φᵢ = −ln(1 − B/V) + bᵢ (1/(V − B) − D/T ∂f/∂B) − f Dᵢ/T − ln(p V/(R T))`
pub fn ln_phi(all: &[Among], i: &Among, shape: Shape, t: f64, v: f64, p: f64) -> Near {
    let b = volumes(all);
    let by_b =
        exact(1.0) / (exact(v) - b) - attractions(all, t) * stretch_by_b(all, shape, v) / exact(t);
    -(exact(1.0) - b / exact(v)).ln() + exact(i.own.b) * by_b
        - stretch(all, shape, v) * attraction(i, t) / exact(t)
        - (exact(p) * exact(v) / (exact(R) * exact(t))).ln()
}
