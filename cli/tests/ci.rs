//! What `just ci`, the check before every merge, relies on. First `just ci` itself, with a stand-in `cargo` that prints a made-up plan: it passes only when the
//! plan was made and every check in it passed. One test, case after case: on Linux a script can't run while another
//! thread's new process still holds it open for writing. Then the workspace's targets.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

/// Run `just ci` with a `cargo` whose body is `script`.
fn ci(name: &str, script: &str) -> (Output, String) {
    let bin = std::env::temp_dir().join(format!("jw-ci-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&bin).unwrap();
    let cargo = bin.join("cargo");
    std::fs::write(&cargo, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap();
    let out = Command::new("just")
        .arg("ci")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())
        .env("PATH", format!("{}:{path}", bin.display()))
        .output()
        .unwrap();
    std::fs::remove_dir_all(&bin).unwrap();
    let text = String::from_utf8_lossy(&[&out.stdout[..], &out.stderr[..]].concat()).into_owned();
    (out, text)
}

#[test]
fn passes_only_when_the_plan_was_made_and_every_check_passed() {
    let (out, text) = ci("broken", "exit 101");
    assert!(!out.status.success(), "{text}");
    assert!(!text.contains("nothing to check"), "{text}");

    let (out, text) = ci("empty", "exit 0");
    assert!(out.status.success(), "{text}");
    assert!(text.contains("nothing to check"), "{text}");

    let (out, text) = ci("passes", "echo 'echo one'; echo 'echo two'");
    assert!(out.status.success(), "{text}");
    assert!(text.contains("ci: passed"), "{text}");
    assert!(
        text.contains("\none\n") && text.contains("\ntwo\n"),
        "{text}"
    );

    let (out, text) = ci(
        "fails",
        "echo 'echo one'; echo 'test 1 = 2'; echo 'echo three'",
    );
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("ci: failed: test 1 = 2"), "{text}");
    assert!(!text.contains("\nthree\n"), "{text}");
}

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
