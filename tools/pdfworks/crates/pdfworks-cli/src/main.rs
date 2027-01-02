//! pdfworks on the command line: a PDF's text, page thumbnails saved as `pdfworks.thumbnail`, redacted PDFs saved as
//! `pdfworks.redacted`, smaller ones as `pdfworks.shrunk`, what two PDFs differ in as `pdfworks.comparison`, and scans with
//! their words as `pdfworks.searchable`.
mod compare;
mod searchable;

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
    /// Write a new PDF without what is under some boxes or says some phrases. It is made of pictures of the pages and
    /// the words still seen in them; nothing else of the original is in it.
    Redact {
        /// PDF path, store id or @name.
        input: String,
        /// A box to blank, in points from the page's top left corner as shown: PAGE:X,Y,WIDTH,HEIGHT (pages from 1).
        #[arg(long = "box", value_name = "PAGE:X,Y,W,H", value_parser = area, allow_hyphen_values = true)]
        boxes: Vec<pdfworks::Area>,
        /// A word or phrase to blank wherever the text has it, whatever its case, accents, spaces and hyphens.
        #[arg(long, value_name = "PHRASE")]
        find: Vec<String>,
        /// You have looked at the pages with pictures or drawings, which --find can't read.
        #[arg(long)]
        reviewed: bool,
        /// Pixels to the inch of the new pages, 72 to 600.
        #[arg(long, default_value_t = 200)]
        dpi: u32,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        device: jw_device::cli::Device,
        #[command(flatten)]
        save: Save,
    },
    /// Write the same PDF in fewer bytes: the same pages, text, fonts, links, form fields, bookmarks and tags, and
    /// pictures that still look the same. This is not redaction: hidden content may stay.
    Shrink {
        /// PDF path, store id or @name.
        input: String,
        /// The most pixels to the inch a picture keeps, where it is shown largest: 72 to 1200.
        #[arg(long, default_value_t = 200)]
        dpi: u32,
        /// How close each picture must look to the original: medium, high, very-high, visually-lossless or a score
        /// from 0 to 100.
        #[arg(long, value_parser = pdfworks::target, default_value = "very-high")]
        target: f64,
        /// Keep every pixel as it is, and only pack the file and its 1-bit pictures better.
        #[arg(long, conflicts_with_all = ["dpi", "target"])]
        lossless: bool,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        device: jw_device::cli::Device,
        #[command(flatten)]
        save: Save,
    },
    /// Say what is different in a newer version of a PDF, and mark it on pictures of the pages: text wherever it went,
    /// and everything else that shows.
    Compare {
        /// The older PDF: a path, store id or @name.
        old: String,
        /// The newer one.
        new: String,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        device: jw_device::cli::Device,
        #[command(flatten)]
        save: Save,
    },
    /// Read the scanned pages of a PDF (OCR, on this machine) and add their words where they are printed, invisible, to
    /// search, select and copy. Nothing of the original changes: the words are added at its end. Pages with real text
    /// and pages that are searchable already are left alone.
    Searchable {
        /// PDF path, store id or @name.
        input: String,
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

/// PAGE:X,Y,WIDTH,HEIGHT.
fn area(s: &str) -> Result<pdfworks::Area, String> {
    let parse = || {
        let (page, sides) = s.split_once(':')?;
        let sides: Vec<f64> = sides
            .split(',')
            .map(|n| n.trim().parse().ok())
            .collect::<Option<_>>()?;
        let [x, y, width, height] = sides[..] else {
            return None;
        };
        Some(pdfworks::Area {
            page: page.trim().parse::<usize>().ok()?.checked_sub(1)?,
            x,
            y,
            width,
            height,
        })
    };
    parse().ok_or_else(|| "a box is PAGE:X,Y,WIDTH,HEIGHT, such as 1:72,90,200,14".into())
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("pdfworks: {error}");
        std::process::exit(1);
    }
}

fn read(role: &str, input: &str) -> Result<(pdfworks::Document, jw_store::Input), String> {
    let (path, recorded) = Store::open().input(TOOL, role, input)?;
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
            let (doc, _) = read("pdf", &input)?;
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
            let (doc, recorded) = read("pdf", &input)?;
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
        Command::Redact {
            input,
            boxes,
            find,
            reviewed,
            dpi,
            json,
            device,
            save,
        } => {
            let ran = pdfworks::redaction_device(device.device)?;
            let (doc, recorded) = read("pdf", &input)?;
            // The store keeps these: how much was asked for, not the words that had to go.
            let params = json!({"boxes": boxes.len(), "phrases": find.len(), "dpi": dpi});
            let new = doc
                .redact(&pdfworks::Redaction {
                    boxes,
                    find,
                    reviewed,
                    dpi,
                })
                .map_err(|e| e.to_string())?;
            let saved = save.file(
                Spec::new("pdfworks.redacted", env!("CARGO_PKG_VERSION"), params).input(recorded),
                "redacted.pdf",
                |path| fs::write(path, &new.pdf).map_err(|e| format!("{}: {e}", path.display())),
            )?;
            let mut report = json!(new.report);
            // Pages are counted from 1 on the command line.
            for page in report["pages"].as_array_mut().into_iter().flatten() {
                for area in page["boxes"].as_array_mut().into_iter().flatten() {
                    area["page"] = json!(area["page"].as_u64().unwrap_or_default() + 1);
                }
            }
            report["bytes_out"] = json!(new.pdf.len());
            report["device"] = json!(ran);
            saved.print(json, report);
            if !json {
                summary(&new);
                eprintln!("device: {ran}");
            }
            Ok(())
        }
        Command::Shrink {
            input,
            dpi,
            target,
            lossless,
            json,
            device,
            save,
        } => {
            let ran = pdfworks::shrinking_device(device.device)?;
            let (doc, recorded) = read("pdf", &input)?;
            let options = pdfworks::Shrinking {
                dpi,
                target,
                lossless,
            };
            let params = match lossless {
                true => json!({"lossless": true}),
                false => json!({"dpi": dpi, "target": target}),
            };
            let new = doc.shrink(&options).map_err(|e| e.to_string())?;
            let saved = save.file(
                Spec::new("pdfworks.shrunk", env!("CARGO_PKG_VERSION"), params).input(recorded),
                "smaller.pdf",
                |path| fs::write(path, &new.pdf).map_err(|e| format!("{}: {e}", path.display())),
            )?;
            let mut report = json!(new.report);
            report["device"] = json!(ran);
            saved.print(json, report);
            if !json {
                shrunk(&new.report);
                eprintln!("device: {ran}");
            }
            Ok(())
        }
        Command::Compare {
            old,
            new,
            json,
            device,
            save,
        } => compare::run(&old, &new, json, device.device, &save),
        Command::Searchable {
            input,
            json,
            device,
            save,
        } => searchable::run(&input, json, device.device, &save),
    }
}

fn shrunk(report: &pdfworks::ShrinkReport) {
    if report.unchanged {
        eprintln!(
            "already as small as this makes it: the original, {} bytes",
            report.bytes_in
        );
    } else {
        eprintln!(
            "{} bytes, {:.0}% of {}",
            report.bytes_out,
            100.0 * report.bytes_out as f64 / report.bytes_in as f64,
            report.bytes_in
        );
    }
    let mut notes = vec![
        format!(
            "{} coded again ({} of 1 bit, exactly the same; {} with fewer pixels)",
            report.recoded, report.exact, report.resized
        ),
        format!("{} small already", report.small_already),
    ];
    for (why, n) in &report.left_alone {
        notes.push(format!("{n} left alone: {why}"));
    }
    if report.pictures > 0 {
        eprintln!("{} pictures: {}", report.pictures, notes.join("; "));
    }
    if report.put_back > 0 {
        eprintln!(
            "{} pictures put back as they were: with new ones a page looked different",
            report.put_back
        );
    }
    if let (Some(part), false) = (&report.pdf_a, report.unchanged) {
        eprintln!("it says it is a PDF/A-{part}: whether it still is was not checked");
    }
}

fn summary(new: &pdfworks::Redacted) {
    for (i, n) in new.report.found_on.iter().enumerate() {
        eprintln!("phrase {}: on {n} pages", i + 1);
    }
    for (i, page) in new.report.pages.iter().enumerate() {
        let join = |all: Vec<String>| all.join(", ");
        let mut notes = vec![format!("{} boxes", page.boxes.len())];
        if page.words_left_out > 0 {
            notes.push(format!(
                "{} words that don't clearly show are left out of its text",
                page.words_left_out
            ));
        }
        if !page.unsearchable.is_empty() {
            let what = page.unsearchable.iter().map(|w| w.to_string()).collect();
            notes.push(format!("has {}", join(what)));
        }
        if !page.not_drawn.is_empty() {
            let what = page.not_drawn.iter().map(|w| w.to_string()).collect();
            notes.push(format!("without {}", join(what)));
        }
        eprintln!("page {}: {}", i + 1, notes.join("; "));
    }
    eprintln!("{} pages, {} bytes", new.report.pages.len(), new.pdf.len());
}
