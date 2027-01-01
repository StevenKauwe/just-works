//! `just processworks prove`: writes the models again from the Rust, and has the proofs checked.

use std::process::ExitCode;

fn main() -> ExitCode {
    match processworks_proofs::checker::prove() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
