//! What a file can ask for: every model by its name, the units that need a file to be put together, the examples.

use processworks::dynamics::Simulation;
use processworks::models::KINDS;
use processworks::{Flowsheet, Result, Solution};
use serde_json::{Value, json};

fn solve(sheet: &Value) -> Result<Solution> {
    Flowsheet::parse(&sheet.to_string())?.solve(None, &|_| ())
}

/// One mixture in one state.
fn state(model: Value, composition: Value, conditions: Value) -> Result<Value> {
    let names: Vec<&String> = composition.as_object().unwrap().keys().collect();
    let mut feed = json!({"flow": 1, "composition": composition});
    for (key, value) in conditions.as_object().unwrap() {
        feed[key] = value.clone();
    }
    let sheet = json!({"compounds": names, "model": model, "feeds": {"it": feed}});
    Ok(solve(&sheet)?.to_json()["streams"]["it"].clone())
}

fn bubble(model: Value, composition: Value) -> f64 {
    let at = json!({"p": "1 atm", "vapor-fraction": 0});
    state(model, composition, at).unwrap()["t"]
        .as_f64()
        .unwrap()
}

/// Measured: benzene boils at 353.23 K and toluene at 383.75 K, half and half of them at 365.3 K; water boils at
/// 373.12 K; ethanol with 0.106 of water boils unchanged at 351.3 K, lower than either.
#[test]
fn every_model_goes_by_its_name() {
    for &kind in KINDS {
        let near = |composition: Value, t: f64, off: f64| {
            let got = bubble(json!(kind), composition.clone());
            assert!(
                (got - t).abs() < off,
                "{kind}, {composition}: {got} K, not {t} K"
            );
        };
        match kind {
            "steam" => near(json!({"water": 1}), 373.124, 0.01),
            "gerg" => near(json!({"methane": 1}), 111.667, 0.02),
            // 6 mol of common salt in a kilogram of water: its osmotic coefficient there is 1.27.
            "pitzer" => near(json!({"water": 0.902_44, "NaCl": 0.097_56}), 380.5, 0.4),
            _ => {
                near(json!({"benzene": 1}), 353.23, 0.7);
                near(json!({"benzene": 0.5, "toluene": 0.5}), 365.3, 1.0);
            }
        }
        // The equations of state here have no term for hydrogen bonds, and "ideal" knows of no azeotrope.
        if ["nrtl", "uniquac", "wilson", "unifac", "cpa", "pc-saft"].contains(&kind) {
            near(json!({"ethanol": 0.894, "water": 0.106}), 351.3, 1.0);
        }
    }
}

#[test]
fn a_file_can_bring_its_own_constants() {
    let half = json!({"benzene": 0.5, "toluene": 0.5});
    let pair = |rest: Value| {
        let mut pair = json!({"of": ["benzene", "toluene"]});
        for (key, value) in rest.as_object().unwrap() {
            pair[key] = value.clone();
        }
        json!([pair])
    };
    // Repelling each other they boil sooner.
    for kind in ["pr", "pr78", "srk", "pc-saft", "cpa"] {
        let own = json!({"kind": kind, "pairs": pair(json!({"k": 0.05}))});
        assert!(
            bubble(own, half.clone()) < bubble(json!(kind), half.clone()) - 1.0,
            "{kind}"
        );
    }
    for (kind, constants) in [
        ("nrtl", json!({"b12": 2000, "b21": 2000, "alpha": 0.3})),
        ("wilson", json!({"b12": -2000, "b21": -2000})),
        ("uniquac", json!({"b12": -1000, "b21": -1000})),
    ] {
        let own = json!({"kind": kind, "pairs": pair(constants)});
        assert!(
            bubble(own, half.clone()) < bubble(json!("ideal"), half.clone()) - 1.0,
            "{kind}"
        );
    }
    // With no constants for a pair it is an error, unless ideal is said to do.
    let odd = json!({"acetone": 0.5, "ethane": 0.5});
    let at = json!({"t": 300, "p": "1 atm"});
    let error = state(json!("nrtl"), odd.clone(), at.clone())
        .unwrap_err()
        .to_string();
    assert!(error.contains("acetone and ethane"), "{error}");
    state(json!({"kind": "nrtl", "missing": "ideal"}), odd, at).unwrap();
}

#[test]
fn a_wrong_model_is_named() {
    let two = json!({"benzene": 0.5, "toluene": 0.5});
    for (model, words) in [
        (json!("prr"), "no model is called \"prr\""),
        (json!({"kind": "pr", "pair": []}), "unknown field `pair`"),
        (
            json!({"kind": "srk", "kappa": {"benzene": [0, 0, 0]}}),
            "belongs to prsv2",
        ),
        (
            json!({"kind": "unifac", "pairs": [{"of": ["benzene", "toluene"], "b12": 1, "b21": 1}]}),
            "takes no pairs",
        ),
        (
            json!({"kind": "nrtl", "pairs": [{"of": ["benzene", "toluene"], "b12": 1, "b21": 1}]}),
            "alpha",
        ),
        (
            json!({"kind": "pr", "pairs": [{"of": ["benzene", "tolune"], "k": 0}]}),
            "\"tolune\" is not one",
        ),
        (json!("steam"), "water alone"),
        (json!("gerg"), "benzene"),
        (json!(3), "model: expected a name"),
    ] {
        let error = state(model, two.clone(), json!({"t": 300, "p": "1 atm"}))
            .unwrap_err()
            .to_string();
        assert!(error.contains(words), "{error}");
    }
}

/// The examples do what their text says; tests/flowsheet.rs solves them all.
#[test]
fn the_examples_do_what_they_say() {
    let text = include_str!("../../../examples/distillation.json");
    let solved = Flowsheet::parse(text)
        .unwrap()
        .solve(None, &|_| ())
        .unwrap();
    let z = |stream: &str, i: usize| solved.stream(stream).unwrap().state.z[i];
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} {b}");
    near(z("benzene-product", 0), 0.995);
    near(
        solved.stream("benzene-product").unwrap().flow * 0.995,
        0.99 * 40.0,
    );
    near(z("xylene-product", 2), 0.985);
    let reflux = solved.unit("first").unwrap().report["reflux_ratio"]
        .as_f64()
        .unwrap();
    assert!((1.0..4.0).contains(&reflux), "{reflux}");

    let drum = Simulation::parse(include_str!("../../../examples/drum.json")).unwrap();
    let said = drum.to_json(&drum.run().unwrap());
    assert_eq!(said["name"], drum.name.as_str());
}

/// The short way to size a column agrees with the stage by stage one it is a sketch of.
#[test]
fn a_shortcut_starts_a_rigorous_column() {
    let feed = json!({"t": 365, "p": "1 atm", "flow": 100, "composition": {"benzene": 0.5, "toluene": 0.5}});
    let sheet = |unit: Value| json!({"compounds": ["benzene", "toluene"], "model": "pr", "feeds": {"feed": feed}, "units": {"tower": unit}});
    let short = solve(&sheet(json!({
        "kind": "shortcut-column", "in": ["feed"], "out": ["top", "bottom"], "pressure": "1 atm",
        "light-key": "benzene", "heavy-key": "toluene", "light-recovery": 0.98, "heavy-recovery": 0.98,
        "reflux": {"times-minimum": 1.3},
    }))).unwrap();
    let report = &short.unit("tower").unwrap().report;
    let get = |key: &str| {
        report
            .get(key)
            .and_then(Value::as_f64)
            .unwrap_or_else(|| panic!("no {key} in {report:?}"))
    };
    let stages = get("column_stages") as u64;
    let long = solve(&sheet(json!({
        "kind": "column", "in": ["feed"], "out": ["top", "bottom"], "pressure": "1 atm",
        "stages": stages, "feeds": [get("column_feed_stage") as u64],
        "specs": [{"reflux-ratio": get("reflux_ratio")}, {"distillate": 50}],
    })))
    .unwrap();
    let top = long.stream("top").unwrap().state.z[0];
    assert!((top - 0.98).abs() < 0.01, "{top} with {stages} stages");
}

#[test]
fn a_wrong_simulation_is_named() {
    let base =
        json!({"compounds": ["water"], "model": "steam", "duration": 1, "every": 1, "vessels": []});
    for (key, value, words) in [
        ("compounds", json!(["watr"]), "watr"),
        ("model", json!("stem"), "\"stem\""),
        ("vesels", json!([]), "unknown field `vesels`"),
        ("name", json!(3), "should be text"),
    ] {
        let mut file = base.clone();
        file[key] = value;
        let error = Simulation::parse(&file.to_string())
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains(words), "{error}");
    }
    let twice = r#"{"compounds": ["water"], "model": "steam", "model": "pr"}"#;
    assert!(Simulation::parse(twice).is_err());
}
