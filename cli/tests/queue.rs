//! `jw queue` on a scratch home: a command run with a ticket, its exit status, and an empty queue after.
use std::path::Path;
use std::process::{Command, Output};

fn jw(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_jw"))
        .args(args)
        .env("JW_QUEUE_HOME", home)
        .output()
        .unwrap()
}

#[test]
fn run_status_and_json() {
    let home = std::env::temp_dir().join(format!("jw-queue-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let ok = jw(&home, &["queue", "run", "encode", "--", "true"]);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    // a queued command that queues for the same lane itself runs inside the outer turn (it would wait for ever
    // behind it otherwise); a held lane says so to the inner one
    let jw_bin = env!("CARGO_BIN_EXE_jw");
    let nested = jw(
        &home,
        &[
            "queue", "run", "gpu", "--", jw_bin, "queue", "run", "gpu", "--", "true",
        ],
    );
    assert!(
        nested.status.success(),
        "{}",
        String::from_utf8_lossy(&nested.stderr)
    );
    let failed = jw(&home, &["queue", "run", "gpu", "--", "false"]);
    assert!(!failed.status.success());
    assert!(
        !jw(&home, &["queue", "run", "cpu", "--", "true"])
            .status
            .success(),
        "no such lane"
    );
    let status = String::from_utf8(jw(&home, &["queue"]).stdout).unwrap();
    for lane in ["gpu", "encode", "transcribe"] {
        assert!(status.contains(&format!("{lane:<11} free")), "{status}");
    }
    assert_eq!(
        String::from_utf8(jw(&home, &["queue", "--json"]).stdout)
            .unwrap()
            .trim(),
        "[]"
    );
    let _ = std::fs::remove_dir_all(&home);
}
