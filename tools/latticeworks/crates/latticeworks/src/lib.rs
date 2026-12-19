//! LatticeWorks. Variables are zero-based indices. Every objective is minimized.
//! `check` is independent of the search and accepts arbitrary assignments.
mod check;
mod cp;
mod lp;
mod model;
mod search;
pub use check::check;
pub use model::*;
pub use search::{Observer, solve, solve_hinted, solve_with};

/// Why every solve runs on the CPU; the native CLI and the browser builds report it as their device choice.
/// See the hardware measurements in the tool README.
pub const CPU_ONLY: &str =
    "sparse row passes with synchronous GPU readback measured slower than CPU";
