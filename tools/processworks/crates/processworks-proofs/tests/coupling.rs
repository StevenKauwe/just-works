//! The proofs are about the code as it is: these fail when either changes without the other.

use processworks_proofs::strength::changes;
use processworks_proofs::{
    Proved, THEOREMS, digests, models, models_of, proofs, quotes, sources, tool,
};
use std::collections::BTreeMap;

const AGAIN: &str = "Run `just processworks prove`, which writes the model again and has the proofs checked; where they \
                     no longer hold, the proofs (or the code) need work. See tools/processworks/docs/proofs.md.";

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

#[test]
fn any_change_of_the_code_changes_the_model() {
    let sources = sources().unwrap();
    let committed = models_of(&sources).unwrap();
    let swaps = [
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
    let changes = changes(&sources, &swaps, &[]);
    assert!(changes.len() > 300, "only {} changes", changes.len());
    for change in changes {
        let mut other = sources.clone();
        other[change.module].1 = change.text;
        // No model at all is noticed too.
        if let Ok(model) = models_of(&other) {
            let same = model
                .iter()
                .zip(&committed)
                .filter(|(a, _)| !a.0.ends_with("Cases.antt"))
                .all(|(a, b)| a == b);
            assert!(!same, "{} isn't noticed", change.what);
        }
    }
}
