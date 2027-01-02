//! `pdfworks searchable`: OCRWorks reads the scanned pages, and PDFWorks adds what it read.
use crate::read;
use jw_store::Spec;
use jw_store::cli::Save;
use pdfworks::{Outcome, PageWords, ReadLine, ReadWord, SearchablePage};
use serde_json::json;
use std::fs;

pub fn run(input: &str, json: bool, device: jw_device::Choice, save: &Save) -> Result<(), String> {
    let ran = ocrworks::device(device)?;
    let (doc, recorded) = read("pdf", input)?;
    let unread = doc.unread().map_err(|e| e.to_string())?;
    let mut words = Vec::new();
    if !unread.is_empty() {
        let engine = engine()?;
        for (n, &page) in unread.iter().enumerate() {
            eprintln!("reading page {} ({} of {})", page + 1, n + 1, unread.len());
            match doc.scan(page) {
                Ok(scan) => words.push(read_page(&engine, page, scan)?),
                // The others can still be read, and the report says of this one that it wasn't.
                Err(e) => eprintln!("page {} can't be drawn: {e}", page + 1),
            }
        }
    }
    let new = doc.searchable(&words).map_err(|e| e.to_string())?;
    // What was read depends on the reader too.
    let params = json!({"reader": format!("ocrworks {}", ocrworks::VERSION)});
    let saved = save.file(
        Spec::new("pdfworks.searchable", env!("CARGO_PKG_VERSION"), params).input(recorded),
        "searchable.pdf",
        |path| fs::write(path, &new.pdf).map_err(|e| format!("{}: {e}", path.display())),
    )?;
    let mut report = json!(new.report);
    report["device"] = json!(ran);
    saved.print(json, report);
    if !json {
        for (i, page) in new.report.pages.iter().enumerate() {
            eprintln!("page {}: {}", i + 1, said(page));
        }
        eprintln!(
            "{} bytes, {} before",
            new.report.bytes_out, new.report.bytes_in
        );
        eprintln!("device: {ran}");
    }
    Ok(())
}

fn engine() -> Result<ocrworks::Engine, String> {
    let weights = |w: &ocrworks::Weights| {
        let path = jw_store::fetch_pinned(w.url, w.bytes, w.sha256)?;
        fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    };
    let (find, read) = (
        weights(&ocrworks::DETECTION)?,
        weights(&ocrworks::RECOGNITION)?,
    );
    ocrworks::Engine::new(find, read).map_err(|e| e.to_string())
}

fn read_page(
    engine: &ocrworks::Engine,
    page: usize,
    scan: pdfworks::Scan,
) -> Result<PageWords, String> {
    let (width, height) = (scan.width, scan.height);
    let image = ocrworks::Image::from_rgba(width, height, scan.rgba);
    let found = image
        .and_then(|image| engine.read(&image))
        .map_err(|e| format!("page {}: {e}", page + 1))?;
    let word = |w: ocrworks::Word| ReadWord {
        text: w.text,
        confidence: Some(w.confidence),
        corners: w.corners,
    };
    let lines = found.lines.into_iter().map(|line| ReadLine {
        words: line.words.into_iter().map(word).collect(),
    });
    Ok(PageWords {
        page,
        width,
        height,
        lines: lines.collect(),
    })
}

fn said(page: &SearchablePage) -> String {
    let mut said = match page.outcome {
        Outcome::Added => format!("{} words added", page.words),
        Outcome::Text => "left alone: it has real text".into(),
        Outcome::Hidden => "left alone: it has hidden text already, of unknown quality".into(),
        Outcome::Empty => "left alone: it is blank, or has only rules and boxes".into(),
        Outcome::Already => "nothing to add: all that was read is there as text".into(),
        Outcome::Nothing => "NOT searchable: no words were found".into(),
        Outcome::Unread => "NOT searchable: it was not read".into(),
        Outcome::TooLarge => "NOT searchable: it takes too much memory to draw".into(),
    };
    if let Some(sure) = page.confidence {
        said += &format!(
            ", {:.1}% sure on average, {} under 97%",
            100.0 * sure,
            page.unsure
        );
    }
    if page.already > 0 {
        said += &format!("; {} left out, as the page has text there", page.already);
    }
    if page.pictures_not_read {
        said += "; its pictures were NOT read, so words in them are not searchable";
    }
    if !page.not_drawn.is_empty() {
        let what: Vec<&str> = page.not_drawn.iter().copied().collect();
        said += &format!("; not read: {}", what.join(", "));
    }
    said
}
