//! The flag every just-works command line shares, so that all of them choose a device the same way.

use crate::Choice;

/// `--device`: flatten it into a command line's top-level arguments (`#[command(flatten)] device: Device`). It is
/// global, so it goes before or after the subcommand.
#[derive(clap::Args, Clone, Copy, Debug, Default)]
pub struct Device {
    /// Where the heavy work runs: auto (the GPU when there is a real one and the job gains from it, else the CPU),
    /// cpu (every core) or gpu (an error without one). What ran is reported.
    #[arg(long, global = true, value_enum, default_value_t = Choice::Auto)]
    pub device: Choice,
}
