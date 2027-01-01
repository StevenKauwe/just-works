//! Chemical processes worked out on the device: phase equilibrium, unit operations and whole flowsheets.
//!
//! Everything inside is SI and molar: K, Pa, mol, J, m³, kg. Enthalpy and entropy are measured from the ideal gas of
//! each compound at 298.15 K and 101325 Pa (chemical reactions add the enthalpies of formation themselves).
//!
//! Use at your own risk: it is provided as is, with no warranty and no guarantee of any result or performance. It is for
//! studies and learning, not for designing or running real equipment. The full text is in DISCLAIMER.md.

pub mod chemsep;
mod choke;
pub mod compounds;
mod dual;
pub mod dynamics;
mod error;
pub mod expression;
pub mod fit;
pub mod flash;
pub mod flowsheet;
pub mod hydrates;
pub mod interactions;
pub mod models;
pub mod numeric;
pub mod oil;
pub mod proved;
pub mod quantity;
pub mod reactions;
pub mod salts;
pub mod solids;
pub mod study;
mod suggest;
pub mod transport;
pub mod units;

pub use compounds::{Compound, Curve};
pub use error::{Error, Result};
pub use expression::{Condition, Expression, Path, Relation};
pub use flash::{Equilibrium, Kind, PhaseAt};
pub use flowsheet::{Flowsheet, Solution};
pub use models::{Model, Phase, Props};
pub use units::{Outcome, Stream, Unit};

/// The gas constant, J/(mol K) (exact since 2019).
pub const R: f64 = 8.314_462_618_153_24;
/// Where enthalpy and entropy are zero for the ideal gas: K and Pa.
pub const T_REF: f64 = 298.15;
pub const P_REF: f64 = 101_325.0;
