//! sheetworks: run a workbook plugin over cells, plan write-back, check a plugin. JSON in, JSON out; results go to
//! the store like every just-works tool's.
use clap::{Parser, Subcommand};
use jw_store::cli::Save;
use jw_store::{Spec, Store};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const TOOL: &str = "sheetworks";

#[derive(Parser)]
#[command(
    name = "sheetworks",
    version,
    about = "Workbook cells in, typed rows out."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a plugin over a workbook's cells: the rows, knobs, results and every cell that could not be read.
    Run {
        /// The plugin (sheetworks.plugin/1): a file, id or @name.
        #[arg(long)]
        plugin: String,
        /// The workbook's cells (sheetworks.cells/1): a file, id or @name.
        #[arg(long)]
        cells: String,
        #[command(flatten)]
        save: Save,
        /// Print one JSON object instead of the result's id.
        #[arg(long)]
        json: bool,
    },
    /// Plan the cells that show a list of updates ([{entity, key, field, value}]).
    Plan {
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        cells: String,
        #[arg(long)]
        updates: String,
        #[command(flatten)]
        save: Save,
        #[arg(long)]
        json: bool,
    },
    /// Plan the cells that show every assumed knob in its column: what a first import writes.
    Overlay {
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        cells: String,
        #[command(flatten)]
        save: Save,
        #[arg(long)]
        json: bool,
    },
    /// Check a plugin; exits 1 and lists what is wrong when anything is.
    Check { plugin: PathBuf },
    #[command(subcommand)]
    Store(jw_store::cli::Verb),
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Make one JSON result in the store from text inputs, and print it.
fn make(
    kind: &str,
    inputs: &[(&str, &str)],
    save: &Save,
    json: bool,
    f: impl FnOnce(&[String]) -> Result<String, String>,
) -> Result<(), String> {
    let store = Store::open();
    let mut spec = Spec::new(kind, env!("CARGO_PKG_VERSION"), json!({}));
    let mut texts = Vec::new();
    for (role, arg) in inputs {
        let (path, input) = store.input(TOOL, role, arg)?;
        spec = spec.input(input);
        texts.push(read(&path)?);
    }
    let out = f(&texts)?;
    let value: Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    let report = summary(&value);
    let saved = save.file(spec, "result.json", |path| {
        std::fs::write(path, &out).map_err(|e| format!("{}: {e}", path.display()))
    })?;
    let mut report = report;
    report["output"] = saved.path.to_string_lossy().into();
    saved.print(json, report);
    Ok(())
}

/// A short report: how many rows per table, writes and problems.
fn summary(v: &Value) -> Value {
    let count = |k: &str| v.get(k).and_then(Value::as_array).map_or(0, Vec::len);
    let tables: Value = v
        .get("tables")
        .and_then(Value::as_array)
        .map(|ts| {
            ts.iter()
                .map(|t| {
                    (
                        t["entity"].as_str().unwrap_or("").to_string(),
                        json!(t["rows"].as_array().map_or(0, Vec::len)),
                    )
                })
                .collect::<serde_json::Map<_, _>>()
                .into()
        })
        .unwrap_or(Value::Null);
    json!({"tables": tables, "writes": count("writes"), "problems": count("problems")})
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Run {
            plugin,
            cells,
            save,
            json,
        } => make(
            "sheetworks.extract",
            &[("plugin", &plugin), ("cells", &cells)],
            &save,
            json,
            |t| sheetworks::run_json(&t[0], &t[1]),
        ),
        Command::Plan {
            plugin,
            cells,
            updates,
            save,
            json,
        } => make(
            "sheetworks.writes",
            &[
                ("plugin", &plugin),
                ("cells", &cells),
                ("updates", &updates),
            ],
            &save,
            json,
            |t| sheetworks::plan_json(&t[0], &t[1], &t[2]),
        ),
        Command::Overlay {
            plugin,
            cells,
            save,
            json,
        } => make(
            "sheetworks.writes",
            &[("plugin", &plugin), ("cells", &cells)],
            &save,
            json,
            |t| sheetworks::overlay_json(&t[0], &t[1]),
        ),
        Command::Check { plugin } => read(&plugin).and_then(|p| {
            let problems = sheetworks::check_json(&p);
            println!(
                "{}",
                json!({"ok": problems.is_empty(), "problems": problems})
            );
            if problems.is_empty() {
                Ok(())
            } else {
                Err(format!("{} problem(s)", problems.len()))
            }
        }),
        Command::Store(verb) => verb.run(TOOL),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sheetworks: {e}");
            ExitCode::FAILURE
        }
    }
}
