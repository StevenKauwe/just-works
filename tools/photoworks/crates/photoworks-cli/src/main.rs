//! photoworks on the command line. Scrub a photo and save it as `photoworks.photo` in the just-works store.
use clap::{Parser, Subcommand};
use jw_store::cli::Save;
use jw_store::{Spec, Store};
use photoworks::Format;
use serde_json::json;
use std::fs;

const TOOL: &str = "photoworks";

#[derive(Parser)]
#[command(name = "photoworks", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Remove metadata from a JPEG, PNG or WebP without re-encoding it.
    Scrub {
        /// Photo path, store id or @name.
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
        eprintln!("photoworks: {error}");
        std::process::exit(1);
    }
}

fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Store(verb) => verb.run(TOOL),
        Command::Scrub { input, json, save } => {
            let (path, recorded) = Store::open().input(TOOL, "photo", &input)?;
            let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let clean = photoworks::scrub(&bytes).map_err(|e| e.to_string())?;
            let ext = match clean.format {
                Format::Jpeg => "jpg",
                Format::Png => "png",
                Format::Webp => "webp",
            };
            let saved = save.file(
                Spec::new("photoworks.photo", env!("CARGO_PKG_VERSION"), json!({})).input(recorded),
                &format!("photo.{ext}"),
                |path| {
                    fs::write(path, &clean.bytes).map_err(|e| format!("{}: {e}", path.display()))
                },
            )?;
            let report = json!({
                "format": clean.format.as_str(),
                "mime": clean.format.mime(),
                "orientation": clean.orientation,
                "location": clean.location,
                "removed": clean.removed.iter().map(|r| json!({"kind": r.kind.as_str(), "bytes": r.bytes})).collect::<Vec<_>>(),
                "bytes_in": bytes.len(),
                "bytes_out": clean.bytes.len(),
            });
            saved.print(json, report);
            if !json {
                if clean.removed.is_empty() {
                    eprintln!("nothing to remove");
                } else {
                    let parts = clean
                        .removed
                        .iter()
                        .map(|r| {
                            if r.bytes < 1000 {
                                format!("{} {} B", r.kind, r.bytes)
                            } else {
                                format!("{} {:.1} kB", r.kind, r.bytes as f64 / 1000.0)
                            }
                        })
                        .collect::<Vec<_>>();
                    let location = if clean.location {
                        "; location removed"
                    } else {
                        ""
                    };
                    eprintln!("removed {}{location}", parts.join(", "));
                }
            }
            Ok(())
        }
    }
}
