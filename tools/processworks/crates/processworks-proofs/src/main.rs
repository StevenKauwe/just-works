//! `just processworks prove`: writes the models again from the Rust, and has the proofs checked. With `--strength` it finds
//! out which changes of the code the proofs wouldn't notice.

use processworks_proofs::{checker::prove, strength::strength};
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let done = match arguments.split_first() {
        None => prove(),
        Some((first, modules)) if first == "--strength" => strength(modules),
        Some((other, _)) => Err(format!("{other}? There is only --strength [MODULE ...]")),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
