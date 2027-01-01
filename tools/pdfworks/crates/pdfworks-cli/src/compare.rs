//! `pdfworks compare OLD NEW`.
use crate::{TOOL, read};
use jw_store::Spec;
use jw_store::cli::Save;
use pdfworks::{Change, Comparison, Kind, Note, Part, Side, Verdict};
use serde::Serialize;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

/// The most words of a change that the summary shows.
const SHOWN: usize = 12;

pub fn run(
    old: &str,
    new: &str,
    json: bool,
    device: jw_device::Choice,
    save: &Save,
) -> Result<(), String> {
    let ran = pdfworks::comparing_device(device)?;
    let ((old, one), (new, other)) = (read("old", old)?, read("new", new)?);
    let found = old.compare(&new).map_err(|e| e.to_string())?;
    let mut report = json!(found);
    from_one(&mut report);
    report["device"] = json!(ran);
    let spec = Spec::new(
        &format!("{TOOL}.comparison"),
        env!("CARGO_PKG_VERSION"),
        json!({}),
    );
    let saved = save.folder(spec.input(one).input(other), |folder| {
        let write = |name: &str, bytes: &[u8]| {
            let path = folder.join(name);
            fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
        };
        fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", Path::display(folder)))?;
        write("report.json", format!("{report:#}\n").as_bytes())?;
        match old.marked(&new, &found).map_err(|e| e.to_string())? {
            Some(pdf) => write("marked.pdf", &pdf),
            None => Ok(()),
        }
    })?;
    if json {
        // It was compared again even if the store had it, so there is a report either way.
        report["id"] = json!(saved.id);
        report["reused"] = json!(saved.reused);
        println!("{report}");
    } else {
        saved.print(false, Value::Null);
        summary(&found);
        eprintln!("device: {ran}");
    }
    Ok(())
}

/// Pages are counted from 1 on the command line.
fn from_one(value: &mut Value) {
    match value {
        Value::Object(all) => {
            for (name, value) in all {
                match value.as_u64().filter(|_| name == "page") {
                    Some(page) => *value = json!(page + 1),
                    None => from_one(value),
                }
            }
        }
        Value::Array(all) => all.iter_mut().for_each(from_one),
        _ => {}
    }
}

fn summary(found: &Comparison) {
    for change in &found.changes {
        eprintln!("{}", line(change));
    }
    notes("compared only by how it looks", &found.only_seen);
    notes("not compared", &found.not_compared);
    let n = found.changes.len();
    eprintln!(
        "{}",
        match found.verdict {
            Verdict::Identical => "the two files are the same, byte for byte".into(),
            Verdict::Same =>
                "no difference: every word and everything that shows is the same".into(),
            Verdict::NoneFound =>
                "no difference found, but not everything could be read: see the pages above".into(),
            Verdict::Different =>
                format!("{n} {}", if n == 1 { "difference" } else { "differences" }),
        }
    );
}

fn notes<T: Serialize>(how: &str, notes: &[Note<T>]) {
    for note in notes {
        let what = json!(note.what);
        let what = what
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        eprintln!(
            "{how}, {} page {}: {}",
            if note.new { "new" } else { "old" },
            note.page + 1,
            what.collect::<Vec<_>>().join(", ")
        );
    }
}

fn line(change: &Change) -> String {
    let what = |side: &Side| {
        let words: Vec<&str> = side.text.split(' ').collect();
        match (change.part, words.len()) {
            (Part::Words | Part::Running, n) if n > SHOWN => {
                format!("“{} …” ({n} words)", words[..SHOWN].join(" "))
            }
            (Part::Words | Part::Running, _) => format!("“{}”", side.text),
            (Part::Figure, _) => "a picture or drawing".into(),
            (Part::Page, _) => "blank pages".into(),
            (Part::Paper, _) => "a colour of paper".into(),
        }
    };
    let on = |side: &Side| {
        let mut pages: Vec<usize> = side.boxes.iter().map(|b| b.page + 1).collect();
        pages.dedup();
        match pages[..] {
            [] => String::new(),
            [page] => format!("page {page}"),
            [first, .., last] => format!("pages {first} to {last}"),
        }
    };
    let (kind, looks) = match change.kind {
        Kind::Added => ("added", String::new()),
        Kind::Removed => ("removed", String::new()),
        Kind::Replaced => ("replaced", String::new()),
        Kind::Moved => ("moved", String::new()),
        Kind::Restyled => {
            let looks: Vec<&str> = change.looks.iter().copied().collect();
            ("looks different", format!(" ({})", looks.join(", ")))
        }
    };
    let place = match (&change.old, &change.new) {
        (Some(old), Some(new)) => format!("old {}, new {}", on(old), on(new)),
        (Some(old), None) => format!("old {}", on(old)),
        (None, Some(new)) => format!("new {}", on(new)),
        (None, None) => String::new(),
    };
    let what = match (&change.old, &change.new) {
        (Some(old), Some(new)) if what(old) != what(new) => {
            format!("{} by {}", what(old), what(new))
        }
        (Some(side), _) | (None, Some(side)) => what(side),
        (None, None) => String::new(),
    };
    let running = match change.part {
        Part::Running => " in a header or footer",
        _ => "",
    };
    format!("{place}: {kind}{looks}{running}: {what}")
}
