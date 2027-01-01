//! How phases flow: density, viscosity, surface tension and wall friction.
//!
//! Mixtures: a gas by Wilke's rule (J. Chem. Phys. 18, 1950, 517), raised at high density after Jossi, Stiel and
//! Thodos (AIChE J. 8, 1962, 59); a liquid by Arrhenius's rule, `ln μ = Σ x ln μᵢ`, without the effect of pressure;
//! surface tension as the mean by moles, a compound above its critical temperature counting as none.

use crate::models::molar_mass;
use crate::{Error, Kind, Model, PhaseAt, Result};

/// Standard gravity, m/s².
pub const GRAVITY: f64 = 9.80665;

/// kg/m³
pub fn density(model: &dyn Model, phase: &PhaseAt) -> f64 {
    molar_mass(model.compounds(), &phase.x) / phase.v
}

/// Pa s, at the temperature `t`.
pub fn viscosity(model: &dyn Model, t: f64, phase: &PhaseAt) -> Result<f64> {
    let critical: f64 = present(model, phase).map(|(c, x)| c.tc * x).sum();
    // Above its critical temperature even a dense phase is reckoned from the gas.
    if phase.kind == Kind::Vapor || t > critical {
        gas_viscosity(model, t, phase)
    } else {
        let mut ln = 0.0;
        for (c, x) in present(model, phase) {
            ln += x * c.need(&c.liquid_viscosity, "liquid viscosity")?.at(t).ln();
        }
        Ok(ln.exp())
    }
}

fn present<'a>(
    model: &'a dyn Model,
    phase: &'a PhaseAt,
) -> impl Iterator<Item = (&'a crate::Compound, f64)> + Clone {
    let pairs = model.compounds().iter().zip(phase.x.iter().copied());
    pairs.filter(|(_, x)| *x > 0.0)
}

fn gas_viscosity(model: &dyn Model, t: f64, phase: &PhaseAt) -> Result<f64> {
    let mut parts = Vec::new();
    for (c, x) in present(model, phase) {
        let mu = c.need(&c.gas_viscosity, "gas viscosity")?.at(t);
        parts.push((x, mu, c.molar_mass));
    }
    let mut thin = 0.0;
    for &(x, mu, m) in &parts {
        let sum: f64 = parts
            .iter()
            .map(|&(xj, muj, mj)| {
                let top = 1.0 + (mu / muj).sqrt() * (mj / m).powf(0.25);
                xj * top * top / (8.0 * (1.0 + m / mj)).sqrt()
            })
            .sum();
        thin += x * mu / sum;
    }
    // Jossi, Stiel and Thodos with Kay's critical constants, less its value at no density, so that a thin gas keeps
    // the viscosity it has. Their unit of viscosity: Pc^(2/3) M^(1/2) / Tc^(1/6) in atm, g/mol and K, in 1e-7 Pa s.
    let mean = |f: fn(&crate::Compound) -> f64| -> f64 {
        present(model, phase).map(|(c, x)| x * f(c)).sum()
    };
    let (tc, pc, vc) = (mean(|c| c.tc), mean(|c| c.pc), mean(|c| c.vc));
    if vc <= 0.0 {
        return Err(Error::Missing {
            compound: present(model, phase)
                .find(|(c, _)| c.vc <= 0.0)
                .map_or_else(String::new, |(c, _)| c.name.clone()),
            what: "critical volume",
        });
    }
    let unit = 1e-7 * (pc / 101_325.0).powf(2.0 / 3.0) * (1e3 * mean(|c| c.molar_mass)).sqrt()
        / tc.powf(1.0 / 6.0);
    let r = (vc / phase.v).min(3.0);
    let poly = 1.0230 + r * (0.23364 + r * (0.58533 + r * (-0.40758 + r * 0.093324)));
    Ok(thin + unit * (poly.powi(4) - 1.0230f64.powi(4)))
}

/// N/m, at the temperature `t`.
pub fn surface_tension(model: &dyn Model, t: f64, phase: &PhaseAt) -> Result<f64> {
    let mut sum = 0.0;
    for (c, x) in present(model, phase) {
        if t < c.tc {
            let curve = c.need(&c.surface_tension, "surface tension")?;
            sum += x * curve.at(t).max(0.0);
        }
    }
    if sum > 0.0 {
        Ok(sum)
    } else {
        Err(Error::OutOfRange(format!(
            "a liquid without surface tension at {t:.2} K"
        )))
    }
}

/// Darcy's friction factor in a pipe of the given relative roughness: Churchill's equation (Chem. Eng. 84, 1977, 91),
/// one formula from laminar to rough turbulent flow, without a jump between them.
pub fn friction_factor(reynolds: f64, roughness: f64) -> f64 {
    let a = -2.457 * ((7.0 / reynolds).powf(0.9) + 0.27 * roughness).ln();
    let b = 37_530.0 / reynolds;
    8.0 * ((8.0 / reynolds).powi(12) + (a.powi(16) + b.powi(16)).powf(-1.5)).powf(1.0 / 12.0)
}
