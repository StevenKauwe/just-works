//! __tool__ on the command line. Tidy a text file and save it as `__tool__.text` in the just-works store.

use clap::{Parser, Subcommand};
use jw_store::cli::Save;
use jw_store::{Spec, Store};
use serde_json::json;

const TOOL: &str = "__tool__";

#[derive(Parser)]
#[command(name = TOOL, version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Remove the spaces and tabs at the ends of a text file's lines.
    Tidy {
        /// Text file path, store id or @name.
        input: String,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        save: Save,
    },
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

fn main() {
    if let Err(error) = run(Cli::parse().command) {
        eprintln!("{TOOL}: {error}");
        std::process::exit(1);
    }
}

fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Store(verb) => verb.run(TOOL),
        Command::Tidy { input, json, save } => {
            let (path, recorded) = Store::open().input(TOOL, "text", &input)?;
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let tidy = __ident__::tidy(&text);
            let kind = format!("{TOOL}.text");
            let saved = save.file(
                Spec::new(&kind, env!("CARGO_PKG_VERSION"), json!({})).input(recorded),
                "text.txt",
                |path| std::fs::write(path, &tidy).map_err(|e| format!("{}: {e}", path.display())),
            )?;
            saved.print(
                json,
                json!({ "bytes_in": text.len(), "bytes_out": tidy.len() }),
            );
            Ok(())
        }
    }
}
