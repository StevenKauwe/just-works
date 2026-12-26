//! What `just ci`, the check before every merge, relies on. First `just ci` itself, with a stand-in `cargo` that prints a
//! made-up plan and says how the formatting is: it passes only when the plan was made and every check passed, and only a
//! pass goes to `jw record` (the stand-in only repeats it; cli/tests/gate.rs tests what it does). One test,
//! case after case: on Linux a script can't run while another thread's new process still holds it open for writing. Then
//! the workspace's targets.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

/// Run `just ci` with a `cargo` that runs `fmt` for `cargo fmt --all --check` and `plan` for `jw affected`.
fn ci(name: &str, fmt: &str, plan: &str) -> (Output, String) {
    ci_recording(name, fmt, plan, 0)
}

/// The same, with `jw record` ending as `record` says.
fn ci_recording(name: &str, fmt: &str, plan: &str, record: u8) -> (Output, String) {
    let bin = std::env::temp_dir().join(format!("jw-ci-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&bin).unwrap();
    let cargo = bin.join("cargo");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n'fmt --all --check') {fmt} ;;\n*' affected '*) {plan} ;;\n*' snapshot') echo abc ;;\n*' record '*) echo \"record $*\"; exit {record} ;;\n*) exit 9 ;;\nesac\n"
    );
    std::fs::write(&cargo, script).unwrap();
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
    let (out, text) = ci("broken", "exit 0", "exit 101");
    assert!(!out.status.success(), "{text}");
    assert!(!text.contains("record"), "{text}");
    assert!(!text.contains("nothing to check"), "{text}");

    // Nothing to check doesn't look at the formatting either.
    let (out, text) = ci("empty", "exit 1", "exit 0");
    assert!(out.status.success(), "{text}");
    assert!(text.contains("nothing to check"), "{text}");
    assert!(
        text.contains("record --base origin/main --start abc"),
        "{text}"
    );

    let (out, text) = ci("passes", "exit 0", "echo 'echo one'; echo 'echo two'");
    assert!(out.status.success(), "{text}");
    assert!(text.contains("ci: passed"), "{text}");
    assert!(
        text.contains("\none\n") && text.contains("\ntwo\n"),
        "{text}"
    );
    // The commit read before the checks is still the one handed over after them.
    assert!(text.contains("--start abc --seconds"), "{text}");
    assert!(
        text.contains("--ran cargo fmt --all --check\necho one\necho two"),
        "{text}"
    );

    // Recording going wrong doesn't fail a pass, and says it was not recorded.
    let (out, text) = ci_recording("unrecorded", "exit 0", "echo 'echo one'", 101);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("ci: not recorded: jw record failed"),
        "{text}"
    );

    // Formatting is wrong: no check starts.
    let (out, text) = ci("format", "exit 1", "echo 'echo one'");
    assert!(!out.status.success(), "{text}");
    assert!(!text.contains("\none\n"), "{text}");
    assert!(!text.contains("record"), "{text}");
    assert!(text.contains("ci: not run: echo one\n"), "{text}");
    assert!(text.contains("again: cargo fmt --all --check\n"), "{text}");

    // The first failure stops the run, which ends with that check's command and the checks left out.
    let (out, text) = ci(
        "fails",
        "exit 0",
        "echo 'echo one'; echo 'test 1 = 2'; echo 'echo three'; echo 'echo four'",
    );
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("\none\n"), "{text}");
    assert!(!text.contains("\nthree\n"), "{text}");
    assert!(!text.contains("ci: passed"), "{text}");
    assert!(!text.contains("record"), "{text}");
    assert!(
        text.contains(
            "ci: not run: echo three\nci: not run: echo four\nci: failed; to run just this check again: test 1 = 2\n"
        ),
        "{text}"
    );

    // The last check fails: nothing was left out.
    let (out, text) = ci("last", "exit 0", "echo 'test 1 = 2'");
    assert!(!out.status.success(), "{text}");
    assert!(!text.contains("not run"), "{text}");
    assert!(text.contains("again: test 1 = 2\n"), "{text}");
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
