//! JSON in, JSON out. Keep the executable usable without a network or store.
use clap::{Parser, Subcommand};
use jw_device::cli::Device;
use jw_device::{Choice, Ran};
use latticeworks::{Hint, Limits, Model};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(name = "lattice", version, about)]
struct Cli {
    #[command(flatten)]
    device: Device,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Minimize the objectives in order, or find any feasible assignment.
    Solve {
        model: PathBuf,
        #[arg(long, default_value_t = 0)]
        seed: u64,
        #[arg(long)]
        time_ms: Option<u64>,
        #[arg(long)]
        max_nodes: Option<u64>,
        #[arg(long)]
        threads: Option<usize>,
        /// JSON array of one integer or null per variable, in model order.
        #[arg(long, value_name = "FILE")]
        hint: Option<PathBuf>,
    },
    /// Check a solution object or a raw array of values. Recompute all tiers.
    Check { model: PathBuf, assignment: PathBuf },
}
fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}
fn model(path: PathBuf) -> Result<Model, String> {
    serde_json::from_slice(&read(&path)?).map_err(|e| e.to_string())
}

fn run(cli: Cli) -> Result<Value, String> {
    let mut ran = ran_on(cli.device.device, 1)?;
    let mut result = match cli.command {
        Command::Solve {
            model: path,
            seed,
            time_ms,
            max_nodes,
            threads,
            hint,
        } => {
            let limits = Limits {
                seed,
                time_ms,
                max_nodes,
                threads,
            };
            let model = model(path)?;
            let hint = hint
                .map(|path| {
                    let bytes = read(&path)?;
                    serde_json::from_slice::<Hint>(&bytes)
                        .map_err(|e| format!("{}: {e}", path.display()))
                })
                .transpose()?;
            let solution = latticeworks::solve_hinted(&model, limits, hint.as_ref(), &mut ())?;
            ran = ran_on(cli.device.device, solution.stats.workers)?;
            json!(solution)
        }
        Command::Check {
            model: path,
            assignment,
        } => {
            let a: Value =
                serde_json::from_slice(&read(&assignment)?).map_err(|e| e.to_string())?;
            let x: Vec<i64> = serde_json::from_value(a.get("values").cloned().unwrap_or(a))
                .map_err(|e| e.to_string())?;
            json!({"valid":true,"objectives":latticeworks::check(&model(path)?,&x)?})
        }
    };
    result["device"] = json!(ran);
    Ok(result)
}
fn main() {
    match run(Cli::parse()) {
        Ok(v) => println!("{v}"),
        Err(e) => {
            eprintln!("lattice: {e}");
            std::process::exit(1)
        }
    }
}

fn ran_on(choice: Choice, workers: usize) -> Result<Ran, String> {
    match choice {
        Choice::Auto => Ok(Ran::cpu(workers, latticeworks::CPU_ONLY)),
        Choice::Cpu => Ok(Ran::cpu(workers, "asked for")),
        Choice::Gpu => Err(format!(
            "LatticeWorks has no GPU solve path: {}",
            latticeworks::CPU_ONLY
        )),
    }
}
