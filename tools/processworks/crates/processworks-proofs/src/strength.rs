//! Whether the theorems say all that matters: changes the code in hundreds of places, one at a time, writes the model of
//! each, and has the proofs checked against it. A change that every proof still holds for is one that they say nothing
//! about: either it can do no harm, or a theorem is missing.

use crate::checker::{project, rattle};
use crate::translate::Result;
use crate::{MODULES, models_of, sources, tool};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const CHANGES: &[(&str, &str)] = &[
    (" + ", " - "),
    (" - ", " + "),
    (" * ", " + "),
    (" / ", " * "),
    (" && ", " || "),
    (" <= ", " >= "),
    (" < ", " > "),
    (".abs()", ""),
    (".sqrt()", ""),
    (".exp()", ""),
    (".ln()", ""),
    ("-(", "("),
    ("-exact", "exact"),
    ("0.5", "0.25"),
    ("1.0", "1.25"),
    ("2.0", "3.0"),
];

/// Functions of the root finder that say where a step goes: that changes how soon a root is found, not that it is one.
const HARMLESS: &[&str] = &["bracket", "stepped", "interpolated", "next"];

/// Functions that the proofs have a model of their own for, beside a quote of the code.
const QUOTED: &[&str] = &["logarithm", "halvings", "sum", "equations", "lines"];

pub struct Change {
    /// Which of the sources it is in.
    pub module: usize,
    /// The file, the line and the change, for people.
    pub what: String,
    /// The source with the change.
    pub text: String,
}

/// The name of the function that the code at `at` is in.
fn function(text: &str, at: usize) -> &str {
    let start = text[..at].rfind("fn ").map_or(at, |i| i + 3);
    let name = text[start..].split(|c: char| !c.is_alphanumeric() && c != '_');
    name.into_iter().next().unwrap_or_default()
}

/// `sources` with each place where one of `swaps` can be made changed by itself, but for those in the functions `but`, and in
/// those that are quoted.
pub fn changes(sources: &[(&str, String)], swaps: &[(&str, &str)], but: &[&str]) -> Vec<Change> {
    let mut all = Vec::new();
    for (module, (name, text)) in sources.iter().enumerate() {
        for (from, to) in swaps {
            for (at, _) in text.match_indices(from) {
                let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
                let inside = function(text, at);
                if text[line..at].contains("//")
                    || but.contains(&inside)
                    || QUOTED.contains(&inside)
                {
                    continue;
                }
                let changed = format!("{}{to}{}", &text[..at], &text[at + from.len()..]);
                let number = text[..at].matches('\n').count() + 1;
                all.push(Change {
                    module,
                    what: format!("{name}.rs:{number}:{} {from:?} to {to:?}", at - line + 1),
                    text: changed,
                });
            }
        }
    }
    all
}

/// Whether the proofs, in the folder `root`, still pass with the model of this code.
fn passes(sources: &[(&str, String)], rattle: &Path, root: &Path) -> Result<bool> {
    let Ok(models) = models_of(sources) else {
        return Ok(false); // no model, no proof
    };
    for (path, text) in models {
        let at = root.join(&path);
        // The examples are of the code as it is.
        if !path.ends_with("Cases.antt")
            && std::fs::read_to_string(&at).map_err(|e| e.to_string())? != text
        {
            std::fs::write(at, text).map_err(|e| e.to_string())?;
        }
    }
    let out = Command::new(rattle.join("antt/target/release/antt"))
        .arg("check")
        .arg(root.join("src"))
        .env("ANTT_CACHE_DIR", root.join("cache"))
        .output()
        .map_err(|e| e.to_string())?;
    Ok(out.status.success())
}

/// A copy of the proofs without the examples
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let (entry, to) = (entry?, to);
        let at = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &at)?;
        } else if entry.file_name() == "Lib.antt" {
            let text = std::fs::read_to_string(entry.path())?;
            std::fs::write(at, text.replace("mod Cases\n", ""))?;
        } else if entry.file_name() != "Cases.antt" {
            std::fs::copy(entry.path(), at)?;
        }
    }
    Ok(())
}

/// Print each change in `modules` (all of them if none is named) that no proof notices; an error if there is one.
pub fn strength(modules: &[String]) -> Result<()> {
    if let Some(m) = modules.iter().find(|m| !MODULES.contains(&m.as_str())) {
        return Err(format!("there is no {m}: there are {}", MODULES.join(", ")));
    }
    let (sources, rattle) = (sources()?, rattle()?);
    let mut all = changes(&sources, CHANGES, HARMLESS);
    all.retain(|c| modules.is_empty() || modules.iter().any(|m| m == MODULES[c.module]));
    println!("{} changes", all.len());
    let scratch = rattle.join(format!("antt/target/strength-{}", std::process::id()));
    let (next, unnoticed) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let worker = |number: usize| -> Result<()> {
        let root = scratch.join(number.to_string());
        copy(&tool().join("proofs/src"), &root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(root.join("antt-project.json"), project(&rattle))
            .map_err(|e| e.to_string())?;
        if !passes(&sources, &rattle, &root)? {
            return Err("the proofs don't pass as they are: run `just processworks prove`".into());
        }
        while let Some(change) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
            let mut changed = sources.clone();
            changed[change.module].1.clone_from(&change.text);
            if passes(&changed, &rattle, &root)? {
                unnoticed.fetch_add(1, Ordering::Relaxed);
                println!("no proof notices {}", change.what);
            }
        }
        // It was the changes that broke them, not something on the way.
        if passes(&sources, &rattle, &root)? {
            Ok(())
        } else {
            Err("the proofs no longer pass as they are".into())
        }
    };
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let worker = &worker;
    let result = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..cores.min(8))
            .map(|n| scope.spawn(move || worker(n)))
            .collect();
        workers.into_iter().try_for_each(|w| {
            w.join()
                .unwrap_or_else(|_| Err("a worker stopped".to_string()))
        })
    });
    std::fs::remove_dir_all(&scratch).map_err(|e| e.to_string())?;
    result?;
    match unnoticed.into_inner() {
        0 => {
            println!("every one breaks a proof");
            Ok(())
        }
        n => Err(format!("{n} changes that no proof notices")),
    }
}
