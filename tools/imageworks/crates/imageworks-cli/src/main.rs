//! ImageWorks on the command line.
use clap::{Parser, Subcommand};
use imageworks::{Format, Options, Quality};
use jw_store::cli::Save;
use jw_store::{Spec, Store};
use serde_json::json;
use std::fs;

const TOOL: &str = "imageworks";

#[derive(Parser)]
#[command(name = "imageworks", version, about)]
struct Cli {
    #[command(flatten)]
    device: jw_device::cli::Device,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Fit a still picture inside a box without enlarging it.
    Fit {
        /// Picture path, store id or @name.
        input: String,
        #[arg(long, default_value_t = 2048)]
        width: u32,
        #[arg(long, default_value_t = 2048)]
        height: u32,
        /// Output format (jpeg, png, webp or webp-lossless).
        #[arg(long, default_value = "jpeg")]
        format: Format,
        /// Quality of a JPEG or lossy WebP, from 1 to 100 [default: 80].
        #[arg(long, conflicts_with = "target")]
        quality: Option<u8>,
        /// Search for a quality that looks just this close to the fitted picture: medium, high, very-high,
        /// visually-lossless, or an SSIMULACRA2 score from 0 to 100.
        #[arg(long, value_parser = Quality::target)]
        target: Option<Quality>,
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
    if let Err(error) = run(Cli::parse()) {
        eprintln!("imageworks: {error}");
        std::process::exit(1);
    }
}

fn size(n: usize) -> String {
    if n < 1000 {
        format!("{n} B")
    } else {
        format!("{:.1} kB", n as f64 / 1000.)
    }
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Command::Store(verb) => verb.run(TOOL),
        Command::Fit {
            input,
            width,
            height,
            format,
            quality,
            target,
            json,
            save,
        } => {
            if !format.lossy() && (quality.is_some() || target.is_some()) {
                return Err(format!("{} is exact: it takes no quality", format.as_str()));
            }
            let quality = target.unwrap_or(Quality::Fixed(quality.unwrap_or(80)));
            let ran = imageworks::device(cli.device.device)?;
            let (path, recorded) = Store::open().input(TOOL, "image", &input)?;
            let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let fitted = imageworks::fit(
                &bytes,
                &Options {
                    max_width: width,
                    max_height: height,
                    format,
                    quality,
                },
            )
            .map_err(|e| e.to_string())?;
            let mut params = json!({
                "width": width,
                "height": height,
                "format": format.as_str(),
            });
            match quality {
                _ if !format.lossy() => {}
                Quality::Fixed(q) => params["quality"] = q.into(),
                Quality::Target(t) => params["target"] = t.into(),
            }
            let saved = save.file(
                Spec::new("imageworks.image", env!("CARGO_PKG_VERSION"), params).input(recorded),
                &format!("image.{}", format.extension()),
                |path| {
                    fs::write(path, &fitted.bytes).map_err(|e| format!("{}: {e}", path.display()))
                },
            )?;
            let report = json!({
                "format": format.as_str(),
                "mime": format.mime(),
                "width": fitted.width,
                "height": fitted.height,
                "source_width": fitted.source_width,
                "source_height": fitted.source_height,
                "orientation": fitted.orientation,
                "profile": fitted.profile.as_str(),
                "quality": fitted.quality,
                "target": fitted.judged.map(|j| j.target),
                "score": fitted.judged.map(|j| j.score),
                "target_met": fitted.judged.map(|j| j.met()),
                "bytes_in": bytes.len(),
                "bytes_out": fitted.bytes.len(),
                "device": ran,
            });
            saved.print(json, report);
            if !json {
                eprintln!(
                    "{}×{} → {}×{} {}, {} → {}",
                    fitted.source_width,
                    fitted.source_height,
                    fitted.width,
                    fitted.height,
                    format.as_str(),
                    size(bytes.len()),
                    size(fitted.bytes.len())
                );
                if let (Some(quality), Some(j)) = (fitted.quality, fitted.judged) {
                    let met = if j.met() { "meets" } else { "misses" };
                    eprintln!(
                        "quality {quality}: scores {:.2}, which {met} the target of {}",
                        j.score, j.target
                    );
                }
                eprintln!("device: {ran}");
            }
            Ok(())
        }
    }
}
