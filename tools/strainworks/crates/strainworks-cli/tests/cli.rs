//! The command line: what it prints, what it exits with, and what it keeps.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A folder of its own for one test, with a store in it.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("strainworks-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Place(dir)
    }

    fn run(&self, args: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_strainworks"))
            .args(args.split(' '))
            .current_dir(&self.0)
            .env("JUST_WORKS_HOME", self.0.join("store"))
            .output()
            .unwrap()
    }

    /// What it prints, after checking what it exits with.
    fn says(&self, args: &str, code: i32) -> String {
        let out = self.run(args);
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(code), "{args}: {error}");
        String::from_utf8(out.stdout).unwrap() + &error
    }

    fn json(&self, args: &str, code: i32) -> Value {
        let out = self.run(&format!("{args} --json"));
        let error = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(code), "{args}: {error}");
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

const BEND: &str = "bend gauge.stl --hold x=min --push x=max --toward=-x --device cpu --cells 3000";

#[test]
fn a_model_is_bent_kept_and_found_again() {
    let here = Place::new("bend");
    here.says("gauge --out gauge.stl", 0);
    let first = here.json(&format!("{BEND} --newtons 5 --out bent"), 0);
    assert_eq!(first["verdict"], "springs-back");
    assert_eq!(first["device"]["kind"], "cpu");
    assert_eq!(first["reused"], false);
    let bent = std::fs::read(here.0.join("bent/bent.stl")).unwrap();
    assert!(strainworks::Part::read(&bent).is_ok());

    let again = here.json(&format!("{BEND} --newtons 5"), 0);
    assert_eq!(
        (&again["reused"], &again["id"]),
        (&Value::Bool(true), &first["id"])
    );
    // As far as that push took it takes that push.
    let far = first["moved"].as_f64().unwrap();
    let back = here.json(&format!("{BEND} --mm {far}"), 0);
    assert!((back["force"].as_f64().unwrap() - 5.0).abs() < 0.05);

    let much = here.says(&format!("{BEND} --newtons 5000"), 3);
    assert!(much.contains("too much"), "{much}");
}

#[test]
fn it_says_what_is_wrong() {
    let here = Place::new("wrong");
    here.says("gauge --out gauge.stl", 0);
    std::fs::write(here.0.join("notes.stl"), "hello").unwrap();
    for (args, why) in [
        (
            "bend notes.stl --hold x=min --push x=max --toward=-x --mm 1",
            "not an STL or a 3MF",
        ),
        (
            "bend gauge.stl --hold x>500 --push x=max --toward=-x --mm 1",
            "held",
        ),
        (
            "bend gauge.stl --hold x=min --push x=max --toward=-x --mm 1 --material wood",
            "wood",
        ),
        ("shrink gauge.stl --along 100", "scaled by"),
        (
            "snap --length 10 --thickness 0 --width 5 --catch 1",
            "thickness",
        ),
        (
            "measure outside=100:99.7 outside=50:50.5 inside=80:nothing",
            "nothing",
        ),
    ] {
        let out = here.run(args);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && error.contains(why),
            "{args}: {error}"
        );
    }
}

#[test]
fn a_clip_and_its_advice() {
    let here = Place::new("clip");
    let clip = "snap --length 15 --width 6 --catch 1 --material petg";
    let text = here.says(&format!("{clip} --thickness 4"), 3);
    let advice = text.split("no thicker than ").nth(1).unwrap();
    let thick = advice.split(' ').next().unwrap();
    let good = here.json(&format!("{clip} --thickness {thick}"), 0);
    assert_eq!(good["verdict"], "springs-back");
    assert_eq!(good["pull_out"], Value::Null);
}

#[test]
fn shrinkage_is_measured_and_made_up_for() {
    let here = Place::new("shrink");
    here.says("gauge --out gauge.stl", 0);
    // Out by 0.4% with walls 0.05 mm too thick a side.
    let sizes = "measure outside=100:99.7 inside=80:79.58 height=40:39.88";
    let found = here.json(sizes, 0);
    let near = |key: &str, want: f64| (found[key].as_f64().unwrap() - want).abs() < 1e-6;
    assert!(near("along", 0.004) && near("across", 0.003) && near("spread", 0.05));

    here.says(
        "shrink gauge.stl --along 0.4 --across 0.3 --out larger.stl",
        0,
    );
    let part = strainworks::Part::read(&std::fs::read(here.0.join("larger.stl")).unwrap()).unwrap();
    let [x, _, z] = part.size();
    assert!((x * 0.996 - 100.0).abs() < 1e-3 && (z * 0.997 - 40.0).abs() < 1e-3);
}

#[test]
fn a_material_of_ones_own() {
    let here = Place::new("material");
    here.says("gauge --out gauge.stl", 0);
    let mut all = here.json("materials", 0);
    let mut own = all[0].take();
    for way in ["along", "across"] {
        let soft = own["young"][way].as_f64().unwrap() / 2.0;
        own["young"][way] = soft.into();
    }
    std::fs::write(here.0.join("own.json"), own.to_string()).unwrap();
    let stiffness = |material: &str| {
        let bend = format!("{BEND} --newtons 1 --once --material {material}");
        here.json(&bend, 0)["stiffness"].as_f64().unwrap()
    };
    assert!((stiffness("pla") / stiffness("own.json") - 2.0).abs() < 1e-3);
}

#[test]
fn it_finds_the_best_way_up() {
    let here = Place::new("ways");
    here.says("gauge --out gauge.stl", 0);
    let args = "ways gauge.stl --hold z<6 --push z=max --toward=+y --newtons 5 --infill 100 --device cpu --cells 6000 \
                --material petg";
    let ways = here.json(args, 0);
    assert_eq!(ways[2]["up"], "z", "{ways}");
    let said = here.says(args, 0);
    assert!(said.contains("as strong as with z up"), "{said}");
}

#[test]
fn test_bars_make_a_material() {
    let here = Place::new("bars");
    here.says("bars --out bars.stl", 0);
    assert!(strainworks::Part::read(&std::fs::read(here.0.join("bars.stl")).unwrap()).is_ok());
    let out = here.run("calibrate --material pla --lying 0.5:4.0:2.6 --standing 0.5:5.0");
    assert!(out.status.success());
    std::fs::write(here.0.join("mine.json"), &out.stdout).unwrap();
    let mine: Value = serde_json::from_slice(&out.stdout).unwrap();
    let young = mine["young"]["along"].as_f64().unwrap();
    assert!((3200.0..3330.0).contains(&young), "{young}");
    let clip = "snap --length 15 --thickness 1.5 --width 5 --catch 0.5 --material";
    let (own, usual) = (
        here.run(&format!("{clip} mine.json --json")),
        here.run(&format!("{clip} pla --json")),
    );
    let aside = |out: &Output| {
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        report["aside"].as_f64().unwrap()
    };
    assert!(aside(&own) > 1.15 * aside(&usual));
    let wrong = here.says("calibrate --lying 500:4", 1);
    assert!(wrong.contains("kilograms"), "{wrong}");
}

#[test]
fn a_print_curls_off_the_bed() {
    let here = Place::new("warp");
    here.says("bars --out bars.stl", 0);
    let warp = "warp bars.stl --cells 8000 --infill 100 --device cpu --out";
    let usual = here.json(&format!("{warp} usual --json"), 0);
    assert!(here.0.join("usual/curled.stl").exists());
    let rises = |r: &Value| r["rises"].as_f64().unwrap();
    assert!((0.35..0.5).contains(&rises(&usual)), "{usual}");
    let own = here.run("calibrate --rises 0.84");
    std::fs::write(here.0.join("mine.json"), &own.stdout).unwrap();
    let mine = here.json(&format!("{warp} mine --material mine.json --json"), 0);
    assert!((rises(&mine) / rises(&usual) - 2.0).abs() < 0.03, "{mine}");
    let said = here.says(&format!("{warp} told"), 0);
    assert!(said.contains("off the bed, it rises 0.4"), "{said}");
    let unknown = here.says(&format!("{warp} none --material tpu"), 1);
    assert!(unknown.contains("not known"), "{unknown}");
}
