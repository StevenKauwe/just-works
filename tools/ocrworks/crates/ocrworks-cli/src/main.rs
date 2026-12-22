//! ocrworks on the command line: the text in photos and scans, and the pinned network weights it reads with.
use clap::{Parser, Subcommand};
use jw_store::Store;
use serde_json::json;
use std::fs;
use std::time::Instant;

const TOOL: &str = "ocrworks";

#[derive(Parser)]
#[command(name = "ocrworks", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the text in an image (PNG, JPEG or WebP), a line of output for each line found.
    Read {
        /// Image path, store id or @name.
        input: String,
        /// Print the lines with their words and boxes as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        device: jw_device::cli::Device,
    },
    /// Fetch the pinned network weights into the store's cache (once) and print where they are.
    Weights {
        /// Print the paths as JSON.
        #[arg(long)]
        json: bool,
    },
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("ocrworks: {error}");
        std::process::exit(1);
    }
}

fn fetch(weights: &ocrworks::Weights) -> Result<std::path::PathBuf, String> {
    jw_store::fetch_pinned(weights.url, weights.bytes, weights.sha256)
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Command::Store(verb) => verb.run(TOOL),
        Command::Weights { json } => {
            let detection = fetch(&ocrworks::DETECTION)?;
            let recognition = fetch(&ocrworks::RECOGNITION)?;
            if json {
                println!(
                    "{}",
                    json!({"detection": detection, "recognition": recognition})
                );
            } else {
                println!("{}\n{}", detection.display(), recognition.display());
            }
            Ok(())
        }
        Command::Read {
            input,
            json,
            device,
        } => {
            let ran = ocrworks::device(device.device)?;
            let (path, _) = Store::open().input(TOOL, "image", &input)?;
            let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let image = ocrworks::Image::decode(&bytes).map_err(|e| e.to_string())?;
            let read = |w: &ocrworks::Weights| {
                let p = fetch(w)?;
                fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))
            };
            let started = Instant::now();
            let engine =
                ocrworks::Engine::new(read(&ocrworks::DETECTION)?, read(&ocrworks::RECOGNITION)?)
                    .map_err(|e| e.to_string())?;
            let loaded = started.elapsed();
            let page = engine.read(&image).map_err(|e| e.to_string())?;
            let read_in = started.elapsed() - loaded;
            let ms = |d: std::time::Duration| (d.as_secs_f64() * 1e4).round() / 10.0;
            if json {
                // The page as JavaScript gets it, and the times.
                let mut report = json!(page);
                report["text"] = json!(page.text());
                report["device"] = json!(ran);
                report["load_ms"] = json!(ms(loaded));
                report["read_ms"] = json!(ms(read_in));
                println!("{report}");
            } else {
                println!("{}", page.text());
                eprintln!(
                    "{} lines from a {}×{} image; networks loaded in {} ms, read in {} ms",
                    page.lines.len(),
                    page.width,
                    page.height,
                    ms(loaded),
                    ms(read_in)
                );
                eprintln!("device: {ran}");
            }
            Ok(())
        }
    }
}
