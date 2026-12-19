//! pdfworks on the command line: a PDF's text, and page thumbnails saved as `pdfworks.thumbnail`.
use clap::{Parser, Subcommand};
use jw_store::cli::Save;
use jw_store::{Spec, Store};
use serde_json::json;
use std::fs;

const TOOL: &str = "pdfworks";

#[derive(Parser)]
#[command(name = "pdfworks", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the text of every page (or one), a form feed between pages.
    Text {
        /// PDF path, store id or @name.
        input: String,
        /// Only this page, counted from 1.
        #[arg(long)]
        page: Option<usize>,
        /// Print the pages as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Render a page as a PNG that fits a box.
    Thumbnail {
        /// PDF path, store id or @name.
        input: String,
        /// The page, counted from 1.
        #[arg(long, default_value_t = 1)]
        page: usize,
        #[arg(long, default_value_t = 256)]
        width: u32,
        #[arg(long, default_value_t = 256)]
        height: u32,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        device: jw_device::cli::Device,
        #[command(flatten)]
        save: Save,
    },
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("pdfworks: {error}");
        std::process::exit(1);
    }
}

fn read(input: &str) -> Result<(pdfworks::Document, jw_store::Input), String> {
    let (path, recorded) = Store::open().input(TOOL, "pdf", input)?;
    let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((pdfworks::open(bytes).map_err(|e| e.to_string())?, recorded))
}

/// A page counted from 1, as an index.
fn index(page: usize) -> Result<usize, String> {
    page.checked_sub(1).ok_or("pages are counted from 1".into())
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Command::Store(verb) => verb.run(TOOL),
        Command::Text { input, page, json } => {
            let (doc, _) = read(&input)?;
            let pages = match page {
                Some(page) => vec![index(page)?],
                None => (0..doc.pages()).collect(),
            };
            let texts = pages
                .iter()
                .map(|&i| doc.text(i).map_err(|e| e.to_string()))
                .collect::<Result<Vec<_>, _>>()?;
            if json {
                let pages: Vec<_> = pages
                    .iter()
                    .zip(&texts)
                    .map(|(i, text)| json!({"page": i + 1, "text": text}))
                    .collect();
                println!("{}", json!({"pages": doc.pages(), "text": pages}));
            } else {
                println!("{}", texts.join("\n\u{c}\n"));
            }
            Ok(())
        }
        Command::Thumbnail {
            input,
            page,
            width,
            height,
            json,
            device,
            save,
        } => {
            let ran = pdfworks::device(device.device)?;
            let (doc, recorded) = read(&input)?;
            let thumb = doc
                .thumbnail(index(page)?, width, height)
                .map_err(|e| e.to_string())?;
            let params = json!({"page": page, "width": width, "height": height});
            let saved = save.file(
                Spec::new("pdfworks.thumbnail", env!("CARGO_PKG_VERSION"), params).input(recorded),
                &format!("page-{page}.png"),
                |path| fs::write(path, &thumb.png).map_err(|e| format!("{}: {e}", path.display())),
            )?;
            let report = json!({
                "page": page,
                "pages": doc.pages(),
                "width": thumb.width,
                "height": thumb.height,
                "bytes_out": thumb.png.len(),
                "device": ran,
            });
            saved.print(json, report);
            if !json {
                eprintln!(
                    "page {page} of {}: {}×{} PNG, {} bytes",
                    doc.pages(),
                    thumb.width,
                    thumb.height,
                    thumb.png.len()
                );
                eprintln!("device: {ran}");
            }
            Ok(())
        }
    }
}
