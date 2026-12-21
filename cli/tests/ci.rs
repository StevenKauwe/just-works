//! `just ci`, the check before every merge, with a stand-in `cargo` that prints a made-up plan: it passes only when the
//! plan was made and every check in it passed.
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
fn a_plan_that_cannot_be_made_fails() {
    let (out, text) = ci("broken", "exit 101");
    assert!(!out.status.success(), "{text}");
    assert!(!text.contains("nothing to check"), "{text}");
}

#[test]
fn an_empty_plan_passes() {
    let (out, text) = ci("empty", "exit 0");
    assert!(out.status.success(), "{text}");
    assert!(text.contains("nothing to check"), "{text}");
}

#[test]
fn every_check_runs_and_a_failure_is_named() {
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
