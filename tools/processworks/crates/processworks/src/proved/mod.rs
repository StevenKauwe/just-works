//! Checks of finished answers whose guarantees are proved.

pub mod balance;
pub mod bracket;
mod near;
pub mod split;

pub use near::{Near, exact, halvings, sum};
