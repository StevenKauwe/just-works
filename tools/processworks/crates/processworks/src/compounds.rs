//! Pure compounds: constants, the curves that depend on temperature, and the built-in database of them.

mod curve;
mod database;

pub use curve::{Curve, Form};
pub use database::{all, find, search};
pub(crate) use database::{extra, number};

use crate::{Error, R, Result, T_REF};
use serde_json::{Value, json};

/// One pure compound. SI and molar throughout; what a source doesn't give is `None`, never a stand-in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Compound {
    pub name: String,
    pub cas: String,
    pub formula: String,
    /// kg/mol
    pub molar_mass: f64,
    /// Critical temperature (K), pressure (Pa) and volume (m³/mol), and the acentric factor.
    pub tc: f64,
    pub pc: f64,
    pub vc: f64,
    pub omega: f64,
    /// Normal boiling and melting points, K.
    pub tb: Option<f64>,
    pub tm: Option<f64>,
    /// Ideal gas at 298.15 K and 1 bar: enthalpy (J/mol) and Gibbs energy (J/mol) of formation.
    pub h_formation: Option<f64>,
    pub g_formation: Option<f64>,
    /// Vapour pressure, Pa.
    pub vapor_pressure: Option<Curve>,
    /// Ideal-gas heat capacity, J/(mol K).
    pub cp_gas: Option<Curve>,
    /// Saturated liquid density, mol/m³.
    pub liquid_density: Option<Curve>,
    /// Heat of vaporisation, J/mol.
    pub vaporization: Option<Curve>,
    /// Viscosities, Pa s.
    pub liquid_viscosity: Option<Curve>,
    pub gas_viscosity: Option<Curve>,
    /// Thermal conductivities, W/(m K).
    pub liquid_conductivity: Option<Curve>,
    pub gas_conductivity: Option<Curve>,
    /// Surface tension, N/m.
    pub surface_tension: Option<Curve>,
    /// Which of these to take with care: a critical volume that is an estimate, a critical temperature or pressure more
    /// than 1.5 % or 8 % from the handbooks, a vapour pressure that is somewhere more than 15 % from them, an enthalpy
    /// or Gibbs energy of formation more than 10 kJ/mol from them, a heat capacity by Joback's groups, and other
    /// properties that no open source has and a general equation estimates.
    pub doubtful: Vec<&'static str>,
    /// The oil this is a cut of, if it is one.
    pub oil: Option<crate::oil::Part>,
}

impl Compound {
    /// What names it and its basic constants, in SI.
    pub fn to_json(&self) -> Value {
        json!({"name": self.name, "cas": self.cas, "formula": self.formula, "molar_mass": self.molar_mass,
               "tc": self.tc, "pc": self.pc, "omega": self.omega, "tb": self.tb, "tm": self.tm,
               "doubtful": self.doubtful})
    }

    /// The curve, or an error saying this compound has none.
    pub fn need<'a>(&self, curve: &'a Option<Curve>, what: &'static str) -> Result<&'a Curve> {
        curve.as_ref().ok_or_else(|| Error::Missing {
            compound: self.name.clone(),
            what,
        })
    }

    /// Wilson's estimate of `ln K` at `t` and `p`: where every equilibrium calculation starts.
    pub fn wilson_ln_k(&self, t: f64, p: f64) -> f64 {
        (self.pc / p).ln() + 5.373 * (1.0 + self.omega) * (1.0 - self.tc / t)
    }

    /// Ideal-gas enthalpy (J/mol) and entropy (J/(mol K)) at `t` and `p`.
    pub fn ideal_gas(&self, t: f64, p: f64) -> Result<(f64, f64)> {
        let cp = self.need(&self.cp_gas, "ideal-gas heat capacity")?;
        Ok((
            cp.integral(T_REF, t),
            cp.integral_over_t(T_REF, t) - R * (p / crate::P_REF).ln(),
        ))
    }
}

/// What is to be taken with care in each of `compounds`, by name, for a result's `doubtful`.
pub(crate) fn doubts(compounds: &[Compound]) -> Value {
    let marked = compounds.iter().filter(|c| !c.doubtful.is_empty());
    let marked = marked.map(|c| (c.name.clone(), json!(c.doubtful)));
    Value::Object(marked.collect())
}
