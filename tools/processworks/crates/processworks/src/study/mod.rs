//! Many solutions of one flowsheet: how results change with its settings, and which settings are best.

mod optimize;
mod sqp;
mod sweep;

pub use optimize::{Goal, Optimum, Step, optimize};
pub use sweep::{Influence, Row, Sweep, Vary, grid, one_at_a_time};
