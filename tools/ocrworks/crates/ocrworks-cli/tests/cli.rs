//! The command line on real images with the real networks (fetched pinned into the store's cache, once).
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Output};

const LINES: [&str; 4] = [
    "Open daily 9 am to 5 pm",
    "Fresh bread and coffee",
    "Call 555-0142 for orders",
    "12 Harbor Street, Suite 4",
];

fn sample(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ocrworks/tests/data")
        .join(name)
}

fn read(name: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ocrworks"))
        .arg("read")
        .arg(sample(name))
        .args(args)
        .output()
        .unwrap()
}

fn json(name: &str) -> Value {
    let out = read(name, &["--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn reads_a_straight_scan_exactly() {
    let report = json("straight.png");
    assert_eq!(report["text"], LINES.join("\n"));
    assert_eq!(report["device"]["kind"], "cpu");
    assert_eq!(report["width"], 760);
    // The sample draws line i's text from (40, 30 + 72 i), 40 px high: each box starts there and covers its words.
    for (i, line) in report["lines"].as_array().unwrap().iter().enumerate() {
        let at = |v: &Value, key: &str| v["bbox"][key].as_i64().unwrap();
        assert!((at(line, "x") - 40).abs() < 15, "{line}");
        assert!((at(line, "y") - (30 + 72 * i as i64)).abs() < 20, "{line}");
        assert!((30..60).contains(&at(line, "height")), "{line}");
        let words = line["words"].as_array().unwrap();
        let texts: Vec<&str> = words.iter().map(|w| w["text"].as_str().unwrap()).collect();
        assert_eq!(texts.join(" "), LINES[i]);
        assert!(
            words.windows(2).all(|w| at(&w[0], "x") < at(&w[1], "x")),
            "{line}"
        );
    }
}

/// Tilted four degrees, blurred, on a noisy grey background: every line is found, in order. The networks also see
/// a few letters in the noise, which `read` keeps (a line can really be one letter), so other lines are allowed.
#[test]
fn reads_every_line_of_a_tilted_photo() {
    let report = json("tilted.jpg");
    let mut found = report["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["text"].as_str().unwrap());
    for want in LINES {
        assert!(found.any(|got| got == want), "{want:?} in {report}");
    }
}

#[test]
fn refuses_the_gpu_and_what_is_not_an_image() {
    let out = read("straight.png", &["--device", "gpu"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no GPU path"));
    let out = read("../../Cargo.toml", &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a PNG, JPEG or WebP image"));
}
