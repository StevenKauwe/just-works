use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use image::{Rgb, RgbImage};
use serde_json::Value;

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str, image: RgbImage) -> Self {
        let dir =
            std::env::temp_dir().join(format!("impression-sample-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        image.save(dir.join("painting.png")).unwrap();
        Self(dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_impression"))
            .current_dir(&self.0)
            .args(["sample", "painting.png"])
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn repeated_sample_writes_identical_json_and_one_terminal_line_per_area() {
    let image = RgbImage::from_fn(240, 200, |x, y| Rgb([x as u8, y as u8, (x ^ y) as u8]));
    let fixture = Fixture::new("determinism", image);
    let args = [
        "0,0,240,200",
        "-1,0,2,4",
        "--against",
        "painting.png",
        "--grid",
        "2x2",
        "--json",
        "report.json",
    ];
    let first = fixture.run(&args);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let second = fixture.run(&args);
    assert!(second.status.success());
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(
        first.stdout,
        fs::read(fixture.0.join("report.json")).unwrap()
    );
    let report: Value = serde_json::from_slice(&first.stdout).unwrap();
    let areas = report["areas"].as_array().unwrap();
    assert_eq!(areas.len(), 2);
    assert_eq!(areas[0]["pixels"], 48_000);
    assert_eq!(areas[0]["image"]["cluster_stride"], 2);
    assert_eq!(areas[0]["image"]["clusters"].as_array().unwrap().len(), 3);
    assert_eq!(areas[0]["image"], areas[0]["against"]);
    assert_eq!(areas[0]["delta_e"], 0.0);
    assert_eq!(areas[1]["pixels"], 8);
    assert_eq!(areas[1]["image"]["cluster_stride"], 1);
    let stderr = String::from_utf8(first.stderr).unwrap();
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), areas.len());
    for (line, text) in lines.iter().zip(&args[..2]) {
        assert!(
            line.starts_with(&format!("{text}  L "))
                && line.contains("±")
                && line.contains(" | against L ")
                && line.ends_with("ΔE 0.0"),
            "{line}"
        );
    }
    let spaced = "0,0,\n1,1";
    let plain = fixture.run(&[spaced, "--clusters", "0"]);
    assert!(plain.status.success());
    assert_eq!(String::from_utf8(plain.stderr).unwrap().lines().count(), 1);
    let report: Value = serde_json::from_slice(&plain.stdout).unwrap();
    let area = &report["areas"][0];
    assert_eq!(area["area"], spaced);
    assert!(
        area.get("against").is_none()
            && area.get("delta_e").is_none()
            && area["image"].get("grid").is_none()
    );
    assert!(area["image"]["clusters"].as_array().unwrap().is_empty());
}

#[test]
fn malformed_sample_arguments_exit_one_and_explain_the_error() {
    let fixture = Fixture::new("errors", RgbImage::new(4, 4));
    let cases: &[(&[&str], &[&str])] = &[
        (&["2,0,2,1"], &["2,0,2,1", "x1 > x0"]),
        (&["0,0,1,-2"], &["0,0,1,-2", "y1 > y0"]),
        (&["poly:1,2;2,3"], &["poly:1,2;2,3", "at least 3 points"]),
        (&["0,0,1,1", "4,4,8,8"], &["4,4,8,8", "no pixels"]),
        (&["0,0,0.5,0.5"], &["0,0,0.5,0.5", "no pixels"]),
        (&["0,0,1,1", "--clusters", "9"], &["--clusters", "0 to 8"]),
        (&["0,0,whoops,1"], &["bad number", "whoops"]),
        (&["0,0,NaN,1"], &["finite coordinate"]),
        (&["0,0,1,1", "--typo"], &["unknown flag", "--typo"]),
        (&["0,0,1,1", "--grid", "1x33"], &["--grid", "1 to 32"]),
        (&["0,0,1,1", "--grid", "2x0"], &["--grid", "1 to 32"]),
        (&["0,0,1,1", "--grid", "2"], &["--grid", "CxR"]),
        (&["0,0,1,1", "--against"], &["missing value", "--against"]),
        (&[], &["at least one area"]),
    ];
    for &(args, messages) in cases {
        let result = fixture.run(args);
        assert_eq!(result.status.code(), Some(1), "{args:?}");
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(
            messages.iter().all(|m| error.contains(m)),
            "{args:?}: {error}"
        );
        assert!(result.stdout.is_empty());
    }
}
