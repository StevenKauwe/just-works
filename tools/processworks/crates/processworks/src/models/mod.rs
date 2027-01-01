//! Property models. A model gives the fugacity coefficients of a phase and their derivatives; everything else
//! (enthalpy, entropy, stability, equilibrium) follows from them here and in [`crate::flash`], the same way for every
//! model, so a model can't be inconsistent with itself.

pub mod activity;
pub mod association;
mod build;
pub mod cpa;
pub mod cubic;
mod density;
pub mod gerg;
pub mod helmholtz;
pub mod pcsaft;
mod reduced;
pub mod steam;

use crate::{Compound, R, Result};
pub use build::{KINDS, build};

/// Which root a model should take where it has two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    Vapor,
    Liquid,
}

/// How much of [`Props`] to work out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Want {
    /// `ln_phi` and `volume`.
    Fugacity,
    /// Also `dt` and `dp`.
    Slopes,
    /// Also `dn`.
    Hessian,
}

/// One phase at a temperature, pressure and composition. A buffer: models fill it, callers reuse it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Props {
    /// `ln φᵢ`
    pub ln_phi: Vec<f64>,
    /// `∂ ln φᵢ/∂T` at constant pressure and composition, 1/K.
    pub dt: Vec<f64>,
    /// `∂ ln φᵢ/∂p` at constant temperature and composition, 1/Pa.
    pub dp: Vec<f64>,
    /// `n ∂ ln φᵢ/∂nⱼ` at constant temperature and pressure, row by row: symmetric, and every row times the
    /// composition is zero.
    pub dn: Vec<f64>,
    /// Molar volume, m³/mol: what the phase takes up, with any volume translation.
    pub volume: f64,
    /// The phase the state is really in: a model with one root here says which one it is.
    pub root: Option<Phase>,
}

/// The pressure (Pa) at which something boils, between two temperatures (K).
#[derive(Debug, Clone, Copy)]
pub struct BoilingLine {
    pub from: f64,
    pub to: f64,
    pub pressure: fn(f64) -> f64,
}

/// A property model bound to its compounds. Compositions are mole fractions in the order of [`Model::compounds`].
pub trait Model: Send + Sync {
    /// Its short name, as in a flowsheet file: `"pr"`, `"nrtl"` ...
    fn name(&self) -> &str;

    fn compounds(&self) -> &[Compound];

    /// Fill `out` for the phase at `t` (K), `p` (Pa) and composition `x` (sums to 1; zeros allowed). A model with a
    /// single root there returns it for either phase and says which it is in `out.root`; a model whose two phases are
    /// different equations (activity coefficients) has both everywhere and leaves `out.root` as the one asked for.
    fn props(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        phase: Phase,
        want: Want,
        out: &mut Props,
    ) -> Result<()>;

    /// Whether two liquids can form in this model.
    fn splits_liquids(&self) -> bool {
        true
    }

    /// A salt: a compound that never leaves the liquid, in a model of it and one other.
    fn salt(&self) -> Option<usize> {
        None
    }

    /// For a model that has one root everywhere, the line on which its two phases meet: the liquid on it and above, the
    /// vapour below.
    fn boiling_line(&self) -> Option<BoilingLine> {
        None
    }

    /// The temperatures (K) it has answers for at pressure `p`: searches stay inside.
    fn temperatures(&self, _p: f64) -> (f64, f64) {
        (1.0, 2e4)
    }

    /// The gas constant it was fitted with, J/(mol K): an equation with an older one keeps it, so that its enthalpies
    /// are the published ones.
    fn gas_constant(&self) -> f64 {
        R
    }

    /// Ideal-gas enthalpy (J/mol) and entropy (J/(mol K)) of the mixture `x`. Only a model with its own reference
    /// (steam tables) replaces it.
    fn ideal_gas(&self, t: f64, p: f64, x: &[f64]) -> Result<(f64, f64)> {
        let (mut h, mut s) = (0.0, 0.0);
        for (c, &x) in self.compounds().iter().zip(x) {
            if x > 0.0 {
                let (hi, si) = c.ideal_gas(t, p)?;
                h += x * hi;
                s += x * (si - R * x.ln());
            }
        }
        Ok((h, s))
    }

    /// Enthalpy (J/mol) and entropy (J/(mol K)) of a phase whose `props` (with slopes) are worked out.
    fn heat(&self, t: f64, p: f64, x: &[f64], props: &Props) -> Result<(f64, f64)> {
        departure(self, t, p, x, props)
    }
}

/// Enthalpy and entropy from the fugacity coefficients and their slopes (Gibbs and Helmholtz): [`Model::heat`].
fn departure<M: Model + ?Sized>(
    model: &M,
    t: f64,
    p: f64,
    x: &[f64],
    props: &Props,
) -> Result<(f64, f64)> {
    let r = model.gas_constant();
    let (h, s) = model.ideal_gas(t, p, x)?;
    let (mut g_res, mut slope) = (0.0, 0.0);
    for ((&x, &ln_phi), &dt) in x.iter().zip(&props.ln_phi).zip(&props.dt) {
        if x > 0.0 {
            g_res += x * ln_phi;
            slope += x * dt;
        }
    }
    let h_res = -r * t * t * slope;
    Ok((h + h_res, s + h_res / t - r * g_res))
}

/// kg/mol of the mixture `x`.
pub fn molar_mass(compounds: &[Compound], x: &[f64]) -> f64 {
    compounds.iter().zip(x).map(|(c, x)| c.molar_mass * x).sum()
}

/// `dn` by differences, for a model that has no closed form for it: `ln_phi` gives `ln φ` at a composition.
pub fn dn_by_differences(
    x: &[f64],
    out: &mut Vec<f64>,
    mut ln_phi: impl FnMut(&[f64], &mut Vec<f64>) -> Result<()>,
) -> Result<()> {
    let n = x.len();
    out.clear();
    out.resize(n * n, 0.0);
    let (mut up, mut down, mut y) = (Vec::new(), Vec::new(), vec![0.0; n]);
    for j in 0..n {
        let h = 1e-5 * x[j].max(1e-2);
        let low = if x[j] > h { h } else { 0.0 };
        for (step, into) in [(h, &mut up), (-low, &mut down)] {
            for (i, y) in y.iter_mut().enumerate() {
                *y = (x[i] + if i == j { step } else { 0.0 }) / (1.0 + step);
            }
            ln_phi(&y, into)?;
        }
        for i in 0..n {
            out[i * n + j] = (up[i] - down[i]) / (h + low);
        }
    }
    for i in 0..n {
        for j in 0..i {
            let mean = 0.5 * (out[i * n + j] + out[j * n + i]);
            out[i * n + j] = mean;
            out[j * n + i] = mean;
        }
    }
    Ok(())
}

/// Checks any model against itself by differences. Every model's tests call it.
#[doc(hidden)]
pub fn check_consistency(model: &dyn Model, t: f64, p: f64, x: &[f64], phase: Phase, tol: f64) {
    let n = x.len();
    let at = |t: f64, p: f64, x: &[f64], want| {
        let mut out = Props::default();
        model.props(t, p, x, phase, want, &mut out).unwrap();
        out
    };
    let here = at(t, p, x, Want::Hessian);
    let close = |a: f64, b: f64, scale: f64, what: String| {
        assert!(
            (a - b).abs() <= tol * (scale + a.abs().max(b.abs())),
            "{} at {t} K, {p} Pa, {x:?}, {phase:?}: {what}: {a} but by differences {b}",
            model.name()
        );
    };
    let (ht, hp) = (1e-4 * t, 1e-4 * p);
    let (hot, cold) = (
        at(t + ht, p, x, Want::Fugacity),
        at(t - ht, p, x, Want::Fugacity),
    );
    let (high, low) = (
        at(t, p + hp, x, Want::Fugacity),
        at(t, p - hp, x, Want::Fugacity),
    );
    for i in 0..n {
        let by_t = (hot.ln_phi[i] - cold.ln_phi[i]) / (2.0 * ht);
        close(here.dt[i] * t, by_t * t, 1e-2, format!("d ln phi[{i}]/dT"));
        let by_p = (high.ln_phi[i] - low.ln_phi[i]) / (2.0 * hp);
        close(here.dp[i] * p, by_p * p, 1e-2, format!("d ln phi[{i}]/dp"));
    }
    for j in 0..n {
        let h = 1e-5 * x[j].max(1e-3);
        let shifted = |step: f64| -> Vec<f64> {
            (0..n)
                .map(|i| (x[i] + if i == j { step } else { 0.0 }) / (1.0 + step))
                .collect()
        };
        let up = at(t, p, &shifted(h), Want::Fugacity);
        let down = at(t, p, &shifted(-h), Want::Fugacity);
        for i in 0..n {
            let by_n = (up.ln_phi[i] - down.ln_phi[i]) / (2.0 * h);
            close(
                here.dn[i * n + j],
                by_n,
                1e-2,
                format!("n d ln phi[{i}]/dn[{j}]"),
            );
        }
        // Gibbs and Duhem.
        let sum: f64 = (0..n).map(|i| x[i] * here.dn[i * n + j]).sum();
        close(sum, 0.0, 1e-2, format!("Gibbs-Duhem for {j}"));
    }
}
