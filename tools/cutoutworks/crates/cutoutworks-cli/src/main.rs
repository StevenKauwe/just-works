//! cutoutworks on the command line: a photo's subject on a transparent or plain background, or its mask.
use clap::{Parser, Subcommand};
use cutoutworks::{Engine, Format, ORIGINAL, Packer, Picture, Quality, Size, URL, WEIGHTS};
use jw_store::cli::Save;
use jw_store::{Spec, Store};
use serde_json::json;
use std::fs;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::Instant;

const TOOL: &str = "cutoutworks";

#[derive(Parser)]
#[command(name = "cutoutworks", version, about)]
struct Cli {
    #[command(flatten)]
    device: jw_device::cli::Device,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Cut the subject out of a photo (JPEG, PNG or WebP). Fails if nothing in it stands out.
    Cut {
        /// Photo path, store id or @name.
        input: String,
        /// Output format: png, webp-lossless, webp (lossy, with the mask kept exactly), or jpeg with --background.
        #[arg(long, default_value = "png")]
        format: Format,
        /// Quality of a JPEG or lossy WebP, from 1 to 100 [default: 90].
        #[arg(long)]
        quality: Option<u8>,
        /// Put the subject on this colour (RRGGBB) instead of on nothing.
        #[arg(long, value_parser = cutoutworks::colour, value_name = "RRGGBB")]
        background: Option<[u8; 3]>,
        /// Write the mask instead: a grey PNG, white where the subject is.
        #[arg(long, conflicts_with_all = ["format", "quality", "background"])]
        mask: bool,
        /// How closely the network looks, the side of the square the photo is squeezed to: 1024; 512, about five times
        /// as fast, which misses more of what is thin or small; or 2048, up to ten times as slow, for hair, wires and
        /// spokes in a large photo.
        #[arg(long, default_value = "1024")]
        size: Size,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        save: Save,
    },
    /// Fetch the network (625 MB, pinned), pack it into the store's cache (once) and print where it is.
    Weights,
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("cutoutworks: {error}");
        std::process::exit(1);
    }
}

const LICENCE: &str =
    "https://github.com/StevenKauwe/just-works/blob/main/tools/cutoutworks/LICENSE-weights";

/// Where the packed network is: made on the first call, from its authors' file, which is not kept.
fn weights() -> Result<PathBuf, String> {
    let store = Store::open();
    let path = store.cache_path(WEIGHTS.sha256);
    if fs::metadata(&path).is_ok_and(|m| m.len() == WEIGHTS.bytes) {
        return Ok(path);
    }
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    eprintln!(
        "cutoutworks: fetching BiRefNet-V2 from its authors, once. It has licences of its own, MIT and the DINOv3 \
         License, which rules out military, weapons and some other uses: {LICENCE}"
    );
    let original = store.fetch_pinned(URL, ORIGINAL.bytes, ORIGINAL.sha256)?;
    eprintln!("cutoutworks: packing the network to 4 bits a weight");
    let mut file = fs::File::open(&original)
        .map(|file| std::io::BufReader::with_capacity(1 << 20, file))
        .map_err(|e| failed(&original, e))?;
    let mut packer = Packer::default();
    loop {
        let bytes = file.fill_buf().map_err(|e| failed(&original, e))?;
        if bytes.is_empty() {
            break;
        }
        packer.push(bytes).map_err(|e| e.to_string())?;
        let used = bytes.len();
        file.consume(used);
    }
    let packed = packer.finish().map_err(|e| e.to_string())?;
    // Beside the original, then into its place as the store takes any pinned file.
    let made = original.with_extension(format!("packed-{}", std::process::id()));
    fs::write(&made, packed).map_err(|e| failed(&made, e))?;
    let kept = store.fetch_pinned(
        &format!("file://{}", made.display()),
        WEIGHTS.bytes,
        WEIGHTS.sha256,
    );
    for done in [made, original] {
        // Another process may have been first.
        let _ = fs::remove_file(done);
    }
    kept
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Command::Store(verb) => verb.run(TOOL),
        Command::Weights => {
            println!("{}", weights()?.display());
            Ok(())
        }
        Command::Cut {
            input,
            format,
            quality,
            background,
            mask,
            size,
            json,
            save,
        } => {
            if quality.is_some() && !format.lossy() {
                return Err(format!("{} is exact: it takes no quality", format.as_str()));
            }
            if format == Format::Jpeg && background.is_none() {
                return Err(
                    "a JPEG can't be transparent: choose png or webp, or a --background".into(),
                );
            }
            let quality = quality.unwrap_or(90);
            let (path, recorded) = Store::open().input(TOOL, "image", &input)?;
            let read =
                |p: &std::path::Path| fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
            let (kind, file, params) = if mask {
                (
                    "cutoutworks.mask",
                    "mask.png".into(),
                    json!({ "size": size.side() }),
                )
            } else {
                let mut params = json!({ "format": format.as_str(), "size": size.side() });
                if format.lossy() {
                    params["quality"] = quality.into();
                }
                if let Some([r, g, b]) = background {
                    params["background"] = format!("{r:02x}{g:02x}{b:02x}").into();
                }
                let file = format!("cutout.{}", format.extension());
                ("cutoutworks.cutout", file, params)
            };
            let mut report = json!({});
            let mut ran = None;
            let saved = save.file(
                Spec::new(kind, env!("CARGO_PKG_VERSION"), params).input(recorded),
                &file,
                |to| {
                    let photo = Picture::decode(&read(&path)?).map_err(|e| e.to_string())?;
                    let weights = weights()?;
                    let started = Instant::now();
                    let network = read(&weights)?;
                    let engine = Engine::load(network, cli.device.device);
                    let engine = pollster::block_on(engine).map_err(|e| e.to_string())?;
                    let loaded = started.elapsed();
                    let cutout = pollster::block_on(engine.cut(&photo, background, Some(size)));
                    let cutout = cutout.map_err(|e| e.to_string())?;
                    let cut = started.elapsed() - loaded;
                    let bytes = if mask {
                        cutout.mask_png()
                    } else {
                        cutout.picture.encode(format, Quality::Fixed(quality))
                    }
                    .map_err(|e| e.to_string())?;
                    let ms = |d: std::time::Duration| (d.as_secs_f64() * 1e4).round() / 10.;
                    ran = Some(engine.ran());
                    report = json!({
                        "mime": if mask { "image/png" } else { format.mime() },
                        "width": photo.width,
                        "height": photo.height,
                        "coverage": cutout.coverage,
                        "seen": cutout.seen,
                        "profile": photo.profile.as_str(),
                        "bytes": bytes.len(),
                        "load_ms": ms(loaded),
                        "cut_ms": ms(cut),
                        "device": ran,
                    });
                    fs::write(to, bytes).map_err(|e| format!("{}: {e}", to.display()))
                },
            )?;
            if !json && !saved.reused {
                eprintln!(
                    "{}×{}, {:.0}% subject; network loaded in {} ms, cut in {} ms",
                    report["width"],
                    report["height"],
                    report["coverage"].as_f64().unwrap_or(0.) * 100.,
                    report["load_ms"],
                    report["cut_ms"]
                );
                if let Some(ran) = ran {
                    eprintln!("device: {ran}");
                }
            }
            saved.print(json, report);
            Ok(())
        }
    }
}
