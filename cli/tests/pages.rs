//! The pages `cargo doc` makes for the workspace's crates.

use std::process::Command;

/// `cargo doc` writes a binary and another package's library of one name to the same pages, at the same time, and now
/// and then fails (cargo#6313). Such a binary says `doc = false`. (Within one package cargo leaves the binary out.)
#[test]
fn no_binary_documents_over_a_library() {
    let out = Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(out.status.success());
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    // Each documented target: its package, whether it is a binary, and its pages' folder, where `-` is `_`.
    let mut targets = Vec::new();
    for p in meta["packages"].as_array().unwrap() {
        for t in p["targets"].as_array().unwrap() {
            if t["doc"] == true {
                let pages = t["name"].as_str().unwrap().replace('-', "_");
                targets.push((p["name"].as_str().unwrap(), t["kind"][0] == "bin", pages));
            }
        }
    }
    assert!(targets.iter().any(|t| !t.1));
    let clashing: Vec<&str> = targets
        .iter()
        .filter(|(package, bin, pages)| {
            *bin && targets
                .iter()
                .any(|(other, is_bin, theirs)| !is_bin && other != package && theirs == pages)
        })
        .map(|t| t.0)
        .collect();
    assert!(
        clashing.is_empty(),
        "add `doc = false` to the binary of: {clashing:?}"
    );
}
