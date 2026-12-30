//! The command line: what it prints, what it exits with, and what it keeps.
#[path = "../../meshworks/tests/made/mod.rs"]
mod made;

use made::*;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A folder of its own for one test, with a store in it.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("meshworks-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Place(dir)
    }
    fn part(&self, name: &str, part: Part) {
        std::fs::write(self.0.join(name), stl(&part)).unwrap();
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_meshworks"))
            .args(args)
            .current_dir(&self.0)
            .env("JUST_WORKS_HOME", self.0.join("store"))
            .output()
            .unwrap()
    }
    fn json(&self, args: &[&str], code: i32) -> Value {
        let out = self.run(args);
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

fn bridge(gap: f64) -> Part {
    [
        block([0.0; 3], [2.0, 10.0, 10.0]),
        block([2.0 + gap, 0.0, 0.0], [4.0 + gap, 10.0, 10.0]),
        block([0.0, 0.0, 10.0], [4.0 + gap, 10.0, 12.0]),
    ]
    .concat()
}

#[test]
fn the_exit_code_says_how_it_went() {
    let here = Place::new("codes");
    here.part("good.stl", bridge(8.0));
    here.part("long.stl", bridge(16.0));
    here.part("far.stl", bridge(30.0));
    for (args, code) in [
        (vec!["check", "good.stl"], 0),
        (vec!["check", "good.stl", "--strict"], 0),
        (vec!["check", "long.stl"], 0),
        (vec!["check", "long.stl", "--strict"], 3),
        (vec!["check", "long.stl", "--strict", "--bridge", "20"], 0),
        (vec!["check", "far.stl"], 3),
        (vec!["check", "missing.stl"], 1),
        (vec!["check", "good.stl", "--device", "gpu"], 1),
        (vec!["check", "good.stl", "--layer-height", "0"], 1),
        (vec!["check"], 2),
    ] {
        let out = here.run(&args);
        assert_eq!(
            out.status.code(),
            Some(code),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let out = here.run(&["check", "far.stl"]);
    let said = String::from_utf8(out.stderr).unwrap();
    assert!(
        said.contains("34.0 × 10.0 × 12.0 mm, 36 triangles, watertight, 60 layers"),
        "{said}"
    );
    assert!(
        said.contains("Spans a gap of 30.0 mm, 10.0 mm up"),
        "{said}"
    );
    assert!(said.contains("[x 2.0 to 32.0, y 0.0 to 10.0]"), "{said}");
    std::fs::write(here.0.join("words.stl"), "hello").unwrap();
    let out = here.run(&["check", "words.stl"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("not an STL or a 3MF"));
}

#[test]
fn notes_of_one_kind_are_one_line() {
    let here = Place::new("notes");
    // Two short bridges, and one that is too long.
    let mut part = bridge(4.0);
    for (gap, at) in [(6.0, 20.0), (16.0, 40.0)] {
        part.extend(bridge(gap).iter().map(|p| [p[0], p[1] + at, p[2]]));
    }
    here.part("three.stl", part);
    let said = String::from_utf8(here.run(&["check", "three.stl"]).stderr).unwrap();
    let bridges: Vec<&str> = said.lines().filter(|l| l.contains(" bridge ")).collect();
    assert_eq!(bridges.len(), 2, "{said}");
    assert!(bridges[0].contains("Spans a gap of 16.0 mm"), "{said}");
    assert!(
        bridges[1].contains("2 gaps short enough to print; span 4.00 to 6.00 mm, 10.0 to 10.2 mm up [x 2.0 to 8.0, y 0.0 to 30.0]"),
        "{said}"
    );
    let report = here.json(&["check", "three.stl", "--json"], 0);
    let all = report["findings"].as_array().unwrap();
    assert_eq!(all.iter().filter(|f| f["kind"] == "bridge").count(), 3);
}

#[test]
fn a_report_is_kept_and_found_again() {
    let here = Place::new("kept");
    here.part("long.stl", bridge(16.0));
    let first = here.json(
        &[
            "check",
            "long.stl",
            "--json",
            "--name",
            "beam",
            "--out",
            "report.json",
        ],
        0,
    );
    assert_eq!(
        (&first["verdict"], &first["reused"]),
        (&"warnings".into(), &false.into())
    );
    assert_eq!(first["device"]["kind"], "cpu");
    assert_eq!(first["findings"][0]["kind"], "bridge");
    assert!((first["findings"][0]["span"].as_f64().unwrap() - 16.0).abs() < 0.01);
    let id = first["id"].as_str().unwrap();
    assert!(id.starts_with("meshworks.report:"), "{id}");
    // The same part and options again: the same report, whole, and the same exit code.
    let mut again = here.json(&["check", "long.stl", "--json", "--strict"], 3);
    assert_eq!(again["reused"], true);
    again["reused"] = false.into();
    assert_eq!(again, first);
    let other = here.json(&["check", "long.stl", "--json", "--bridge", "20"], 0);
    assert_ne!(other["id"], first["id"]);
    let file: Value =
        serde_json::from_slice(&std::fs::read(here.0.join("report.json")).unwrap()).unwrap();
    assert_eq!(file["findings"], first["findings"]);
    let shown = here.run(&["show", "@beam"]);
    assert!(String::from_utf8_lossy(&shown.stdout).contains(id));
    // Without the store.
    let alone = here.json(
        &[
            "check",
            "long.stl",
            "--json",
            "--no-store",
            "--out",
            "alone.json",
        ],
        0,
    );
    assert_eq!(alone["id"], Value::Null);
    assert!(here.0.join("alone.json").exists());
}
