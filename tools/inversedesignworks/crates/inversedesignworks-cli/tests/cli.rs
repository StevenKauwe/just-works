//! The command line on the example workbook and plan, and on TabICL's tiny test checkpoint, with a just-works
//! store of its own (in the scratch folder).
use serde_json::Value;
use std::process::Command;

const BOOK: &str = "../../examples/campaigns.csv";
const PLAN: &str = "../../examples/plan.json";
const TINY_REG: &str = "../../../priorworks/crates/priorworks/tests/data/tiny-reg.ckpt";

fn king(args: &[&str]) -> Result<Value, String> {
    let out = Command::new(env!("CARGO_BIN_EXE_inversedesignworks"))
        .args(args)
        .env("JUST_WORKS_HOME", scratch("store"))
        .output()
        .unwrap();
    if out.status.success() {
        Ok(serde_json::from_slice(&out.stdout).unwrap())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into())
    }
}

fn scratch(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("inversedesignworks-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name).to_string_lossy().into()
}

#[test]
fn plan_infers_every_column() {
    let plan = king(&["plan", BOOK]).unwrap();
    let cols = plan["columns"].as_array().unwrap();
    assert_eq!(cols.len(), 6);
    assert_eq!(cols[1]["name"], "email_k");
    assert_eq!(cols[1]["kind"], "Number");
    assert_eq!(cols[2]["domain"]["presence"], "optional");
    assert_eq!(
        cols[4]["domain"]["classes"],
        serde_json::json!(["north", "south", "west"])
    );
}

#[test]
fn sample_and_evolve_keep_the_budget() {
    let sample = king(&[
        "sample", BOOK, "--plan", PLAN, "--count", "50", "--seed", "3",
    ])
    .unwrap();
    let rows: Vec<Vec<String>> = serde_json::from_value(sample["rows"].clone()).unwrap();
    assert_eq!(rows.len(), 50);
    let spend = |r: &[String]| -> f64 { r[..3].iter().filter_map(|v| v.parse::<f64>().ok()).sum() };
    for r in &rows {
        assert!((20.0..=80.0).contains(&spend(r)), "{r:?}");
        assert!(r[2].is_empty() || r[2].parse::<f64>().unwrap() >= 5.);
    }
    let parents = scratch("parents.json");
    std::fs::write(&parents, serde_json::to_string(&rows).unwrap()).unwrap();
    let evolve = |seed| {
        king(&[
            "evolve",
            BOOK,
            "--plan",
            PLAN,
            "--parents",
            &parents,
            "--count",
            "30",
            "--seed",
            seed,
        ])
        .unwrap()
    };
    let (a, b) = (evolve("9"), evolve("9"));
    assert_eq!(a, b);
    assert_eq!(a["rejected_parents"], 0);
    let children: Vec<Vec<String>> = serde_json::from_value(a["rows"].clone()).unwrap();
    assert!(children.iter().all(|r| (20.0..=80.0).contains(&spend(r))));
}

#[test]
fn run_and_score_with_the_tiny_checkpoint() {
    if !std::path::Path::new(TINY_REG).exists() {
        eprintln!("skipped: {TINY_REG} is not here");
        return;
    }
    let out = scratch("result");
    let result = king(&[
        "run",
        BOOK,
        "--plan",
        PLAN,
        "--regressor",
        TINY_REG,
        "--out",
        &out,
        "--no-store",
    ])
    .unwrap();
    assert!(result["id"].is_null() && result["models"] == serde_json::json!({}));
    assert_eq!(result["history"].as_array().unwrap().len(), 6);
    assert_eq!(result["judged"], 6 * 32);
    let archive = result["archive"].as_array().unwrap();
    assert!(!archive.is_empty());
    // the written workbook holds the records and the survivors
    let survivors = king(&["plan", &format!("{out}/workbook.xlsx"), "--sheet", "1"]).unwrap();
    let names: Vec<&str> = survivors["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names[..4], ["email_k", "search_k", "events_k", "region"]);
    assert_eq!(names.last(), Some(&"chance of meeting the goals"));

    let rows = scratch("rows.json");
    std::fs::write(
        &rows,
        r#"[["10", "", "", "north"], ["30", "40", "10", "west"]]"#,
    )
    .unwrap();
    let scored = king(&[
        "score",
        BOOK,
        "--plan",
        PLAN,
        "--regressor",
        TINY_REG,
        "--rows",
        &rows,
    ])
    .unwrap();
    assert_eq!(scored.as_array().unwrap().len(), 2);
    assert!(scored[1]["predictions"]["new_customers"]["Numeric"]["median"].is_f64());
    std::fs::write(&rows, r#"[["10", "north"]]"#).unwrap();
    let err = king(&[
        "score",
        BOOK,
        "--plan",
        PLAN,
        "--regressor",
        TINY_REG,
        "--rows",
        &rows,
    ])
    .unwrap_err();
    assert!(err.contains("4 input values"), "{err}");
}

#[test]
fn errors_say_what_is_wrong() {
    assert!(
        king(&["plan", "nope.xlsx"])
            .unwrap_err()
            .contains("nope.xlsx")
    );
    // without weights the regressor cannot be loaded
    let err = king(&["run", BOOK, "--plan", PLAN]).unwrap_err();
    assert!(err.contains("Regressor weights missing"), "{err}");
}

/// A run saves the models it fits as priorworks models, so the priorworks command line predicts with them by
/// id alone: the model records the weights it was fitted with. (`just inversedesignworks check` builds
/// priorworks-cli first; it lands beside this tool's own binary.)
#[test]
fn priorworks_predicts_with_a_model_a_run_saved() {
    let priorworks = std::path::Path::new(env!("CARGO_BIN_EXE_inversedesignworks"))
        .with_file_name(format!("priorworks{}", std::env::consts::EXE_SUFFIX));
    assert!(
        priorworks.is_file(),
        "{} is missing: build priorworks-cli with this test's profile (just inversedesignworks check does)",
        priorworks.display()
    );
    let run = king(&[
        "run",
        BOOK,
        "--plan",
        PLAN,
        "--regressor",
        TINY_REG,
        "--name",
        "campaigns",
    ])
    .unwrap();
    let id = run["id"].as_str().unwrap();
    assert!(id.starts_with("inversedesignworks.run:"), "{id}");
    let model = run["models"]["new_customers"].as_str().unwrap();
    assert!(model.starts_with("priorworks.model:"), "{model}");
    // the run lists the weights and the model among what it was made from
    let shown = king(&["show", "@campaigns", "--json"]).unwrap();
    let inputs = shown["inputs"].as_array().unwrap();
    assert!(
        inputs.iter().any(|i| i["role"] == "model:new_customers"
            && i["id"] == model
            && i["present"] == true),
        "{shown}"
    );
    let weights = inputs.iter().find(|i| i["role"] == "regressor").unwrap()["id"]
        .as_str()
        .unwrap();
    assert!(weights.starts_with("priorworks.weights:"));
    // isolation: inversedesignworks lists its runs only, and leaves priorworks' kinds to priorworks
    let listed = king(&["list", "--json"]).unwrap();
    assert!(listed.as_array().unwrap().iter().all(|a| {
        a["id"]
            .as_str()
            .unwrap()
            .starts_with("inversedesignworks.run:")
    }));
    assert!(
        king(&["rm", model])
            .unwrap_err()
            .contains("manage it with `priorworks`")
    );
    // the same run again is found, not made
    let again = king(&["run", BOOK, "--plan", PLAN, "--regressor", TINY_REG]).unwrap();
    assert!(again.get("device").is_none());
    assert_eq!(
        (&again["id"], &again["reused"], &again["history"]),
        (&run["id"], &serde_json::Value::Bool(true), &run["history"])
    );

    let rows = scratch("new.csv");
    std::fs::write(
        &rows,
        "email_k,search_k,events_k,region\n10,,,north\n30,40,10,west\n",
    )
    .unwrap();
    let out = Command::new(&priorworks)
        .args(["predict", model, &rows, "--json"])
        .env("JUST_WORKS_HOME", scratch("store"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let predicted: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(predicted["kind"], "regressor");
    let rows = predicted["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(
        |r| r["q05"].as_f64().unwrap() <= r["median"].as_f64().unwrap()
            && r["median"].as_f64().unwrap() <= r["q95"].as_f64().unwrap()
    ));
    // and priorworks shows it with what it was fitted from: the weights, the workbook and the plan
    let shown = Command::new(&priorworks)
        .args(["show", model, "--json"])
        .env("JUST_WORKS_HOME", scratch("store"))
        .output()
        .unwrap();
    let shown: Value = serde_json::from_slice(&shown.stdout).unwrap();
    let roles: Vec<&str> = shown["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["weights", "book", "plan"]);
}

#[test]
fn device_flag_is_reported() {
    let out = Command::new(env!("CARGO_BIN_EXE_inversedesignworks"))
        .args([
            "run",
            BOOK,
            "--plan",
            PLAN,
            "--regressor",
            TINY_REG,
            "--device",
            "cpu",
        ])
        .env("JUST_WORKS_HOME", scratch("device-store"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let summary: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["device"]["kind"], "cpu");
    assert!(stderr.lines().any(|line| line.starts_with("device: CPU: ")));
    let invalid = Command::new(env!("CARGO_BIN_EXE_inversedesignworks"))
        .args(["--device", "tpu", "plan", BOOK])
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("tpu"));
}
