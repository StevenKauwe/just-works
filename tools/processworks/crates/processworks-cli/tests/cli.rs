//! The command line as a script uses it.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Run it in a folder and with a store of its own.
fn run(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_processworks"))
        .args(args)
        .current_dir(home)
        .env("JUST_WORKS_HOME", home.join("store"))
        .output()
        .unwrap()
}

fn json(home: &Path, args: &[&str]) -> Value {
    let out = run(home, args);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {error}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn home(name: &str) -> PathBuf {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    home
}

#[test]
fn from_a_new_file_to_an_optimum() {
    let home = &home("whole");
    assert!(run(home, &["new", "plant.json"]).status.success());
    assert!(
        !run(home, &["new", "plant.json"]).status.success(),
        "wrote over a file"
    );
    assert_eq!(json(home, &["check", "plant.json", "--json"])["ok"], true);

    let first = json(home, &["run", "plant.json", "--json", "--name", "base"]);
    let flow = first["streams"]["vapor"]["flow"].as_f64().unwrap();
    assert!((flow - 50.0).abs() < 1e-6);
    assert_eq!(first["device"]["kind"], "cpu");
    assert_eq!(first["reused"], false);
    let again = json(home, &["run", "plant.json", "--json"]);
    assert_eq!(again["reused"], true);
    assert_eq!(again["id"], first["id"]);
    assert_eq!(again["streams"], first["streams"]);
    // A saved run is not a flowsheet, and says so.
    let out = run(home, &["run", "@base"]);
    assert!(!out.status.success());

    let out = run(home, &["run", "plant.json"]);
    let table = String::from_utf8(out.stdout).unwrap();
    assert!(
        table.contains("vapor") && table.contains("spec: units.drum.temperature"),
        "{table}"
    );

    let vary = "units.splitter.ratios.0=0..0.8:3";
    let show = "units.heater.heat / 1000";
    let swept = json(
        home,
        &[
            "sweep",
            "plant.json",
            "--vary",
            vary,
            "--show",
            show,
            "--json",
        ],
    );
    assert_eq!(swept["rows"].as_array().unwrap().len(), 3);
    let out = run(
        home,
        &[
            "sweep",
            "plant.json",
            "--vary",
            vary,
            "--show",
            show,
            "--one-at-a-time",
        ],
    );
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("what moves")
    );

    let vary = "units.splitter.ratios.0=0..0.8";
    let goal = [
        "--minimize",
        "streams.recycle.flow",
        "--subject-to",
        "streams.recycle.flow >= 20 + 5",
    ];
    let mut args = vec!["optimize", "plant.json", "--vary", vary, "--json"];
    args.extend(goal);
    let best = json(home, &args);
    assert!(
        (best["value"].as_f64().unwrap() - 25.0).abs() < 1e-3,
        "{}",
        best["value"]
    );
    assert_eq!(json(home, &["list", "--json"]).as_array().unwrap().len(), 4);
}

#[test]
fn a_state_and_a_compound_from_the_command_line() {
    let home = &home("state");
    let state = json(
        home,
        &[
            "flash",
            "benzene=0.5,toluene=rest",
            "--p",
            "1 atm",
            "--vapor-fraction",
            "0",
            "--json",
        ],
    );
    let t = state["t"].as_f64().unwrap();
    assert!((363.0..368.0).contains(&t), "boils at {t} K");
    let out = run(home, &["flash", "toluene", "--t", "-20 C", "--p", "1 bar"]);
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .starts_with("-20.000 °C, 1.0000 bar")
    );
    // Data that its sources disagree on is marked wherever it is used.
    let found = json(home, &["compounds", "monoethanolamine", "--json"]);
    assert_eq!(found[0]["doubtful"][0], "vapour pressure");
    let out = run(
        home,
        &["flash", "monoethanolamine", "--t", "400", "--p", "1 bar"],
    );
    let table = String::from_utf8(out.stdout).unwrap();
    assert!(
        table.contains("the vapour pressure of monoethanolamine"),
        "{table}"
    );
    let found = json(home, &["compounds", "benzene", "--json"]);
    assert_eq!(found[0]["cas"], "71-43-2");
}

#[test]
fn a_mistake_ends_in_an_error_that_names_it() {
    let home = &home("mistakes");
    std::fs::write(
        home.join("bad.json"),
        r#"{"compounds": ["benzene"], "model": "pr", "feeds": {}, "unit": {}}"#,
    )
    .unwrap();
    for (args, words) in [
        (&["run", "bad.json"][..], "bad.json: unknown field `unit`"),
        (&["run", "none.json"], "none.json"),
        (&["flash", "benzene", "--t", "300"], "exactly two"),
        (
            &[
                "flash",
                "benzene=0.5,toluene=0.4",
                "--t",
                "300",
                "--p",
                "1 bar",
            ],
            "add up to 0.9",
        ),
        (&["--device", "gpu", "run", "bad.json"], "bad.json"),
        (&["optimize", "bad.json", "--vary", "a=1..2"], "--minimize"),
    ] {
        let out = run(home, args);
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(
            !out.status.success() && error.contains(words),
            "{args:?}: {error}"
        );
    }
    run(home, &["new", "good.json"]);
    let out = run(home, &["run", "good.json", "--device", "gpu"]);
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("there is no GPU path")
    );
}

#[test]
fn a_drum_over_time() {
    let home = &home("time");
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/drum.json");
    let result = json(home, &["simulate", file, "--json"]);
    let columns = result["columns"].as_array().unwrap();
    let column = |name: &str| columns.iter().find(|c| c["name"] == name).unwrap();
    // The controllers bring it back to where it should be.
    for (name, value) in [("drum.p", 8e5), ("drum.level", 0.5)] {
        let last = column(name)["values"].as_array().unwrap().last().unwrap();
        assert!(
            (last.as_f64().unwrap() / value - 1.0).abs() < 2e-3,
            "{name}: {last}"
        );
    }
    let out = run(home, &["simulate", file, "--show", "drum.p"]);
    let table = String::from_utf8(out.stdout).unwrap();
    assert!(
        table.contains("drum.p bar") && table.contains("feed.t set to"),
        "{table}"
    );
    let out = run(home, &["simulate", file, "--show", "drum.q"]);
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("nothing is called \"drum.q\"")
    );
}

#[test]
fn a_sweep_with_rows_that_fail_says_so_in_its_exit_code() {
    let home = &home("partly");
    assert!(run(home, &["new", "plant.json"]).status.success());
    let sweep = |values: &str| {
        let vary = format!("feeds.feed.flow={values}");
        let show = "streams.vapor.flow";
        run(
            home,
            &[
                "sweep",
                "plant.json",
                "--vary",
                &vary,
                "--show",
                show,
                "--json",
            ],
        )
    };
    assert_eq!(sweep("60,100").status.code(), Some(0));
    // There is no way to boil more off than is fed. The second time it comes from the store.
    for _ in 0..2 {
        let out = sweep("10,100");
        assert_eq!(out.status.code(), Some(3));
        let swept: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(swept["failed"], 1);
        assert!(swept["rows"][0]["error"].is_string() && swept["rows"][1]["values"].is_array());
        assert!(String::from_utf8_lossy(&out.stderr).contains("1 of 2"));
    }
    assert_eq!(sweep("10,20").status.code(), Some(1));
}

#[test]
fn freezing_and_hydrates_from_the_command_line() {
    let home = &home("solids");
    let brine = json(
        home,
        &[
            "freeze",
            "water=rest,NaCl=0.1",
            "--by-mass",
            "--model",
            "pitzer",
            "--json",
        ],
    );
    assert!(
        (brine["t"].as_f64().unwrap() - 266.59).abs() < 0.1,
        "{brine}"
    );
    assert_eq!(brine["solid"], "water");
    let wet = "water=0.1,methane=rest";
    let gas = json(home, &["hydrate", wet, "--p", "70 bar", "--json"]);
    assert!((gas["t"].as_f64().unwrap() - 282.8).abs() < 0.6, "{gas}");
    let salty = json(
        home,
        &[
            "hydrate",
            wet,
            "--t",
            "4 C",
            "--salt",
            "NaCl=0.05",
            "--json",
        ],
    );
    assert!(salty["p"].as_f64().unwrap() > 4.3e6, "{salty}");
    let words = String::from_utf8(run(home, &["hydrate", wet, "--p", "70 bar"]).stdout).unwrap();
    assert!(words.contains("structure I,"), "{words}");
    assert!(!words.contains("Not checked"), "{words}");
    let strong = "water=0.5,methane=0.3,methanol=0.2";
    let marked = json(
        home,
        &[
            "hydrate", strong, "--p", "70 bar", "--model", "cpa", "--json",
        ],
    );
    assert!(
        marked["unchecked"][0].as_str().unwrap().contains("30 %"),
        "{marked}"
    );
    let cold = ["freeze", "water=0.8,methanol=0.2", "--model", "cpa"];
    let words = String::from_utf8(run(home, &cold).stdout).unwrap();
    assert!(
        words.contains("Not checked against measurements"),
        "{words}"
    );
    for wrong in [
        &["freeze", "water=0.5,NaCl=0.1"][..],
        &["freeze", "water,NaCl=0.1"],
        &["hydrate", "methane", "--p", "70 bar"],
        &["hydrate", wet],
        &["hydrate", wet, "--p", "70 bar", "--salt", "NaCl"],
    ] {
        let out = run(home, wrong);
        assert!(!out.status.success() && !out.stderr.is_empty(), "{wrong:?}");
    }
}

/// Every value here is made up: ChemSep's are not to be passed on.
#[test]
fn a_persons_own_chemsep_fills_in_the_pairs() {
    let home = &home("chemsep");
    std::fs::create_dir(home.join("ipd")).unwrap();
    std::fs::write(
        home.join("ipd/NRTL.IPD"),
        b"NRTL\r\n[IPD]\r\nUnits=cal/mol\r\n67-64-1 7732-18-5 500 900 .3 Ac\xe9tone/Water\r\n",
    )
    .unwrap();
    let plant = r#"{"compounds": ["acetone", "water"], "model": "nrtl", "feeds": {"f":
        {"p": "1 atm", "vapor-fraction": 0, "flow": 1, "composition": {"acetone": 0.5, "water": "rest"}}}}"#;
    std::fs::write(home.join("plant.json"), plant).unwrap();
    assert!(!run(home, &["run", "plant.json"]).status.success());
    let fill = ["chemsep", "ipd", "plant.json", "--out", "mine.json"];
    let out = run(home, &fill);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8(out.stdout).unwrap();
    assert!(said.contains("acetone + water"), "{said}");
    json(home, &["run", "mine.json", "--json"]);
    assert!(!run(home, &fill).status.success(), "wrote over a file");
    std::fs::write(home.join("plant.json"), plant.replace("nrtl", "srk")).unwrap();
    let out = run(
        home,
        &["chemsep", "ipd", "plant.json", "--out", "other.json"],
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("srk.ipd"));
}
