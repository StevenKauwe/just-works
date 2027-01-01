//! The proofs are about the code as it is: these fail when either changes without the other.

use processworks_proofs::{
    MODULES, Proved, THEOREMS, digests, models, models_of, proofs, quotes, tool,
};
use std::collections::BTreeMap;

const AGAIN: &str = "Run `just processworks prove`, which writes the model again and has the proofs checked; where they \
                     no longer hold, the proofs (or the code) need work. See tools/processworks/docs/proofs.md.";

fn sources() -> Vec<(&'static str, String)> {
    let read = |m: &&'static str| {
        let path = tool().join(format!("crates/processworks/src/proved/{m}.rs"));
        (*m, std::fs::read_to_string(path).unwrap())
    };
    MODULES.iter().map(read).collect()
}

#[test]
fn the_model_is_the_code() {
    for (path, text) in models().unwrap() {
        let there = std::fs::read_to_string(tool().join("proofs").join(&path)).unwrap_or_default();
        let same = there.replace("\r\n", "\n") == text;
        assert!(
            same,
            "{} isn't what the Rust says now. {AGAIN}",
            path.display()
        );
    }
}

#[test]
fn every_proof_has_passed_as_it_is() {
    let proved = Proved::load().unwrap();
    let files = digests(&proofs().unwrap());
    let changed: Vec<_> = files
        .iter()
        .filter(|(name, digest)| proved.files.get(*name) != Some(digest))
        .map(|(name, _)| name)
        .chain(
            proved
                .files
                .keys()
                .filter(|name| !files.contains_key(*name)),
        )
        .collect();
    assert!(
        changed.is_empty(),
        "{changed:?} changed since the proofs were checked. {AGAIN}"
    );
    assert!(
        proved
            .theorems
            .keys()
            .map(String::as_str)
            .eq(sorted(THEOREMS)),
        "{AGAIN}"
    );
}

fn sorted(names: &[&'static str]) -> Vec<&'static str> {
    let mut names = names.to_vec();
    names.sort_unstable();
    names
}

#[test]
fn what_is_modelled_by_hand_is_quoted_as_it_is() {
    let files = proofs().unwrap();
    assert!(quotes(&files).unwrap() >= 2);
    // A quote of something else is noticed.
    let sum = files["src/Sum.antt"].replace(".rev()", "");
    let error = quotes(&BTreeMap::from([("Sum".to_string(), sum)])).unwrap_err();
    assert!(error.contains("sum has changed"), "{error}");
}

/// Each place where `from` stands by itself in the code of `text` (not in a comment), with `to` there.
fn each_changed(text: &str, from: &str, to: &str) -> Vec<String> {
    let mut all = Vec::new();
    for (at, _) in text.match_indices(from) {
        let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
        if !text[line..at].contains("//") {
            all.push(format!("{}{to}{}", &text[..at], &text[at + from.len()..]));
        }
    }
    all
}

#[test]
fn any_change_of_the_code_changes_the_model() {
    let sources = sources();
    let committed = models_of(&sources).unwrap();
    let changes = [
        (" + ", " - "),
        (" - ", " + "),
        (" * ", " + "),
        (" / ", " * "),
        (" <= ", " < "),
        (" < ", " <= "),
        (" && ", " || "),
        (".abs()", ""),
        ("1.0", "1.000_000_000_000_001"),
        ("0.5", "0.25"),
        ("e-", "e+"),
    ];
    let mut tried = 0;
    for (i, (module, text)) in sources.iter().enumerate() {
        for (from, to) in changes {
            for changed in each_changed(text, from, to) {
                // The guesses' own code is not in the model: whatever they give is checked.
                let guess = |t: &str| {
                    t.split_once("fn halvings")
                        .map(|t| t.1.split("\n}").next().unwrap().to_string())
                };
                // `sum` is modelled by hand, and quoted.
                let sum = |t: &str| t.split_once("pub fn sum").map(|t| t.1.to_string());
                if guess(text) != guess(&changed) || sum(text) != sum(&changed) {
                    continue;
                }
                let mut other = sources.clone();
                other[i].1 = changed;
                tried += 1;
                if let Ok(model) = models_of(&other) {
                    let same = model
                        .iter()
                        .zip(&committed)
                        .filter(|(a, _)| !a.0.ends_with("Cases.antt"))
                        .all(|(a, b)| a == b);
                    assert!(
                        !same,
                        "{module}: {from:?} to {to:?} (change {tried}) isn't noticed"
                    );
                }
            }
        }
    }
    assert!(tried > 100, "only {tried} changes");
}
