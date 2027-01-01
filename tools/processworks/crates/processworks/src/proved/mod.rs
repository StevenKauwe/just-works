//! Checks of finished answers whose guarantees are proved.

pub mod activity;
pub mod balance;
pub mod bracket;
pub mod cubic;
pub mod curves;
pub mod linear;
mod near;
pub mod phases;
pub mod rates;
pub mod rule;
pub mod split;
pub mod tables;

pub use near::{Near, exact, sum};

const _: () = assert!(rates::R == crate::R);
