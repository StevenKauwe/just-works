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

/// Tilted four degrees, blurred, on a noisy grey background: the lines, in order, and nothing read into the noise.
#[test]
fn reads_a_tilted_photo() {
    let report = json("tilted.jpg");
    assert_eq!(report["text"], LINES.join("\n"), "{report}");
    let [left, right] = [0, 1].map(|i| {
        let corner = &report["lines"][0]["corners"][i];
        [0, 1].map(|n| corner[n].as_f64().unwrap())
    });
    // It was turned four degrees anticlockwise, so it goes up to the right.
    let tilt = f64::atan2(left[1] - right[1], right[0] - left[0]).to_degrees();
    assert!((tilt - 4.0).abs() < 1.0, "{tilt}");
}

#[test]
fn reads_a_page_turned_on_its_side() {
    let report = json("sideways.png");
    assert_eq!(report["text"], LINES.join("\n"), "{report}");
    assert_eq!(report["turned"], 90);
    // A quarter clockwise: where the text starts is now at the top, its first line at the right.
    let corner = &report["lines"][0]["corners"][0];
    assert!(corner[0].as_f64().unwrap() > 280.0, "{corner}");
    assert!(corner[1].as_f64().unwrap() < 50.0, "{corner}");
}

#[test]
fn reads_accents_and_says_how_sure_it_is() {
    let report = json("accents.png");
    let want = "Crème brûlée à la carte\nGröße über Höhe, 12 €\nEl niño comió jalapeños\nŁódź, święto, żółw";
    assert_eq!(report["text"], want);
    for line in report["lines"].as_array().unwrap() {
        let sure = line["confidence"].as_f64().unwrap();
        assert!((0.8..=1.0).contains(&sure), "{line}");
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
