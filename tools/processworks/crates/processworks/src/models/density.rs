//! The density at which a model written as `A(T, V, n)` has a given pressure.
//!
//! Along an isotherm the pressure of a gas rises ever more slowly up to its spinodal, and the pressure of a liquid
//! ever faster from its own. So Newton's method started thinner than any vapour climbs to the vapour's density without
//! passing it, and started dense it comes down to the liquid's. When it runs into the unstable stretch between the
//! two instead, that phase does not exist at this pressure. A bracket guards both against what isn't quite so.

use super::Phase;

/// What the search needs to know of a model, all in the model's own unit of density.
#[derive(Debug, Clone, Copy)]
pub struct Range {
    /// The density of an ordinary liquid, to start from.
    pub liquid: f64,
    /// The densest it can be.
    pub most: f64,
    /// About the density of critical points: a phase that is alone is a gas below and a liquid above.
    pub critical: f64,
}

/// Find the density of `phase` at `target = p/(RT)`, and which phase it is: the other one where only that exists.
/// `None` where the model has no stable density at all, as SAFT does for deep-frozen liquids. `isotherm` gives `p/(RT)`
/// and its derivative at a density.
pub fn density(
    target: f64,
    range: Range,
    phase: Phase,
    mut isotherm: impl FnMut(f64) -> (f64, f64),
) -> Option<(f64, Phase)> {
    let belongs = |rho: f64, phase| match phase {
        Phase::Vapor => rho < range.critical,
        Phase::Liquid => rho >= range.critical,
    };
    let other = match phase {
        Phase::Vapor => Phase::Liquid,
        Phase::Liquid => Phase::Vapor,
    };
    let first = search(target, range, phase, &mut isotherm);
    if let Some(rho) = first
        && belongs(rho, phase)
    {
        return Some((rho, phase));
    }
    match (first, search(target, range, other, &mut isotherm)) {
        // Both exist, close to a critical point: the density says nothing there.
        (Some(a), Some(b)) if (a / b - 1.0).abs() > 1e-7 => Some((a, phase)),
        (Some(a), _) => Some((a, if belongs(a, phase) { phase } else { other })),
        (None, Some(b)) => Some((b, other)),
        (None, None) => None,
    }
}

fn search(
    target: f64,
    range: Range,
    phase: Phase,
    isotherm: &mut impl FnMut(f64) -> (f64, f64),
) -> Option<f64> {
    let (mut lo, mut hi) = (0.0, range.most);
    let mut rho = match phase {
        // The ideal gas, unless that is denser than any vapour.
        Phase::Vapor => target.min(range.critical),
        Phase::Liquid => range.liquid,
    };
    for _ in 0..200 {
        let (p, slope) = isotherm(rho);
        let miss = p - target;
        if miss < 0.0 {
            lo = rho;
        } else {
            hi = rho;
        }
        let newton = rho - miss / slope;
        if slope <= 0.0 {
            match phase {
                Phase::Vapor if miss < 0.0 => return None,
                Phase::Liquid if miss > 0.0 => return None,
                _ => rho = 0.5 * (lo + hi),
            }
        } else if (newton - rho).abs() <= 1e-9 * rho {
            // The next step would be the square of this one.
            return Some(newton);
        } else if newton > lo && newton < hi {
            rho = newton;
        } else {
            rho = 0.5 * (lo + hi);
        }
        if hi - lo <= 4.0 * f64::EPSILON * hi {
            // Up against the end of the range the pressure was never reached.
            return (hi < range.most).then_some(rho);
        }
        if !p.is_finite() || !slope.is_finite() {
            return None;
        }
    }
    None
}
