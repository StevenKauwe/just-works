//! How a feed splits into vapour and liquid, by the equation of Rachford and Rice.

use super::near::{Near, exact, sum};

/// A compound: its mole fraction in the feed, and how many times larger its mole fraction is in the vapour than in the
/// liquid (its K value).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub z: f64,
    pub k: f64,
}

/// The largest K value that the check takes, and the largest vapour fraction on either side of 0: 2⁶⁰ and 2¹⁰.
const LARGEST_K: f64 = 1_152_921_504_606_846_976.0;
const LARGEST_SHARE: f64 = 1024.0;
/// How near 0 a denominator may come: 2⁻⁴¹.
const NEAREST: f64 = 4.547_473_508_864_641e-13;

fn excess(p: &Part) -> Near {
    exact(p.k) - exact(1.0)
}

/// The mole fraction in the feed over that in the liquid, where the share `beta` of the moles is vapour.
fn denominator(beta: f64, p: &Part) -> Near {
    exact(1.0) + exact(beta) * excess(p)
}

/// The sum of the vapour's mole fractions less that of the liquid's: 0 at the true split, and falling.
pub fn residual(beta: f64, parts: &[Part]) -> Near {
    sum(parts, |p| exact(p.z) * excess(p) / denominator(beta, p))
}

/// Each compound is there or not, and its denominators at both ends are well over 0.
fn sound(p: &Part, lo: f64, hi: f64) -> bool {
    exact(p.z).nonnegative()
        && (exact(1.0) - exact(p.z)).nonnegative()
        && excess(p).within(LARGEST_K)
        && (denominator(lo, p) - exact(NEAREST)).nonnegative()
        && (denominator(hi, p) - exact(NEAREST)).nonnegative()
}

/// The true vapour fraction exists, lies between `lo` and `hi`, and is the only one.
pub fn traps(parts: &[Part], lo: f64, hi: f64) -> bool {
    exact(lo).within(LARGEST_SHARE)
        && exact(hi).within(LARGEST_SHARE)
        && (exact(hi) - exact(lo)).nonnegative()
        && parts.iter().all(|p| sound(p, lo, hi))
        && residual(lo, parts).positive()
        && (-residual(hi, parts)).positive()
}
