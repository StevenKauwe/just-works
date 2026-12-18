use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use image::{Rgb, RgbImage};
use impression::{Options, compare};
use serde_json::Value;

const PROFILE: &str = "sargent-profile.json";

fn stripes(phase: u32) -> RgbImage {
    RgbImage::from_fn(48, 32, |x, y| {
        Rgb(if (x + y + phase) % 4 < 2 {
            [196, 58, 46]
        } else {
            [42, 90, 146]
        })
    })
}

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "impression-compare-profile-{}-{name}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        stripes(0).save(dir.join("reference.png")).unwrap();
        stripes(1).save(dir.join("painting.png")).unwrap();
        fs::write(
            dir.join(PROFILE),
            include_bytes!("../../../docs/handling/sargent.json"),
        )
        .unwrap();
        Self(dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_impression"))
            .current_dir(&self.0)
            .args(["compare", "reference.png", "painting.png"])
            .args(args)
            .output()
            .unwrap()
    }

    fn stdout(&self, args: &[&str]) -> Vec<u8> {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn expect_profile_error(&self, args: &[&str], path: &str, reason: &str) {
        let output = self.run(args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains(&format!("--profile {path}:")) && stderr.contains(reason),
            "{args:?}: {stderr}"
        );
        assert!(output.stdout.is_empty());
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn sargent_profile_matches_an_explicit_twelve_degrees() {
    let fixture = Fixture::new("sargent");
    let actual = fixture.stdout(&["--profile", PROFILE]);
    assert!(
        actual == fixture.stdout(&["--view-deg", "12"]),
        "Sargent profile stdout differs from --view-deg 12"
    );
    let report: Value = serde_json::from_slice(&actual).unwrap();
    let default: Value = serde_json::from_slice(&fixture.stdout(&[])).unwrap();
    assert_eq!(report["view_deg"], 12.0);
    assert_ne!(report["colour"], default["colour"]);
}

#[test]
fn view_deg_overrides_profile_in_either_order() {
    let fixture = Fixture::new("override");
    let expected = fixture.stdout(&["--view-deg", "20"]);
    for args in [
        ["--profile", PROFILE, "--view-deg", "20"],
        ["--view-deg", "20", "--profile", PROFILE],
    ] {
        let actual = fixture.stdout(&args);
        assert!(
            actual == expected,
            "{} should match --view-deg 20 (reported view_deg {})",
            args.join(" "),
            serde_json::from_slice::<Value>(&actual).unwrap()["view_deg"]
        );
    }
}

#[test]
fn no_flags_print_the_original_thirty_degree_report() {
    let fixture = Fixture::new("default");
    let report = compare(
        &stripes(0),
        &stripes(1),
        &Options {
            view_deg: 30.0,
            grid: 6,
        },
    )
    .unwrap();
    let expected = format!("{}\n", serde_json::to_string_pretty(&report).unwrap());
    assert!(
        fixture.stdout(&[]) == expected.as_bytes(),
        "default compare stdout changed"
    );
}

#[test]
fn profile_accepts_other_versions_and_ignores_extra_fields() {
    let fixture = Fixture::new("version");
    let profile =
        r#"{"format":"handling-profile/2","view_deg":12.5,"grid":1,"other":{"view_deg":1e999}}"#;
    fs::write(fixture.0.join("other.json"), profile).unwrap();
    assert!(
        fixture.stdout(&["--profile", "other.json"]) == fixture.stdout(&["--view-deg", "12.5"])
    );
}

#[test]
fn repeated_view_deg_uses_the_last_value_and_repeated_profile_is_an_error() {
    let fixture = Fixture::new("duplicates");
    assert!(
        fixture.stdout(&["--view-deg", "12", "--view-deg", "20"])
            == fixture.stdout(&["--view-deg", "20"])
    );
    fixture.expect_profile_error(
        &["--profile", PROFILE, "--profile", PROFILE],
        PROFILE,
        "more than once",
    );
}

#[test]
fn invalid_profiles_name_the_flag_and_path() {
    let fixture = Fixture::new("errors");
    let cases = [
        ("absent.json", None, ""),
        ("syntax.json", Some("{"), "line"),
        ("array.json", Some(r#"["handling-profile/1",12]"#), "object"),
        (
            "format.json",
            Some(r#"{"format":"other/1","view_deg":12}"#),
            "format",
        ),
        (
            "numeric-format.json",
            Some(r#"{"format":1,"view_deg":12}"#),
            "format",
        ),
        ("missing-format.json", Some(r#"{"view_deg":12}"#), "format"),
        (
            "missing-angle.json",
            Some(r#"{"format":"handling-profile/1"}"#),
            "view_deg",
        ),
        (
            "zero.json",
            Some(r#"{"format":"handling-profile/1","view_deg":0}"#),
            "view_deg",
        ),
        (
            "negative.json",
            Some(r#"{"format":"handling-profile/1","view_deg":-12}"#),
            "view_deg",
        ),
        (
            "string.json",
            Some(r#"{"format":"handling-profile/1","view_deg":"12"}"#),
            "view_deg",
        ),
        (
            "overflow.json",
            Some(r#"{"format":"handling-profile/1","view_deg":1e999}"#),
            "out of range",
        ),
    ];
    for (path, contents, reason) in cases {
        if let Some(contents) = contents {
            fs::write(fixture.0.join(path), contents).unwrap();
        }
        fixture.expect_profile_error(&["--profile", path], path, reason);
    }
    fixture.expect_profile_error(
        &["--view-deg", "20", "--profile", "string.json"],
        "string.json",
        "view_deg",
    );
}
