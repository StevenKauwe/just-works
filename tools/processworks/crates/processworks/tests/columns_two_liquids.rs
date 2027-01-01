//! Columns with two liquids on their stages, and columns with a decanter.

use processworks::units::{Outcome, Stream, parse};
use processworks::{Model, Result, compounds, flash, models};
use serde_json::{Map, Value, json};
use std::sync::Arc;

const ATM: f64 = 101_325.0;

fn model(kind: &str, names: &[&str]) -> Arc<dyn Model> {
    let found = names.iter().map(|n| compounds::find(n).unwrap()).collect();
    models::build(kind, found, Map::new()).unwrap()
}

fn solve(model: &dyn Model, settings: Value, inlets: &[Stream]) -> Result<Outcome> {
    let unit = parse("column", settings, model)?;
    unit.solve(model, inlets, unit.ports().outlets.0)
}

fn numbers(report: &Map<String, Value>, key: &str) -> Vec<f64> {
    let all = report[key].as_array().unwrap();
    all.iter().map(|v| v.as_f64().unwrap()).collect()
}

fn rows(report: &Map<String, Value>, key: &str) -> Vec<Vec<f64>> {
    serde_json::from_value(report[key].clone()).unwrap()
}

/// What comes in goes out, compound by compound and in heat.
fn balanced(inlets: &[Stream], out: &Outcome, tight: f64) {
    let through: f64 = inlets.iter().map(|s| s.flow).sum();
    for i in 0..inlets[0].z().len() {
        let into: f64 = inlets.iter().map(|s| s.flow * s.z()[i]).sum();
        let from: f64 = out.outlets.iter().map(|s| s.flow * s.z()[i]).sum();
        assert!(
            (into - from).abs() < tight * through,
            "compound {i}: {into} {from}"
        );
    }
}

/// Each stage from `from` (counting from 1) against a flash of all that leaves it: the same phases.
fn at_equilibrium(m: &dyn Model, out: &Outcome, from: usize) -> usize {
    let r = &out.report;
    let (t, p) = (numbers(r, "stage_t_k"), numbers(r, "stage_p_pa"));
    let (l, v) = (
        numbers(r, "stage_liquid_mol_s"),
        numbers(r, "stage_vapor_mol_s"),
    );
    let (x, y) = (rows(r, "stage_x"), rows(r, "stage_y"));
    let shares = r
        .get("stage_second_liquid_share")
        .map(|_| numbers(r, "stage_second_liquid_share"));
    let mut parted = 0;
    for j in from - 1..t.len() {
        let share = shares.as_ref().map_or(0.0, |s| s[j]);
        // The liquid alone, a little below its bubble point and a little above.
        let boils = flash::pv(m, p[j], 0.0, &x[j]).unwrap();
        assert!(
            (boils.t - t[j]).abs() < 1e-5,
            "stage {}: {} {}",
            j + 1,
            boils.t,
            t[j]
        );
        let vapor = boils.vapor().unwrap();
        for (a, b) in vapor.x.iter().zip(&y[j]) {
            assert!((a - b).abs() < 1e-6, "stage {}: {a} {b}", j + 1);
        }
        let liquids: Vec<f64> = boils
            .liquids()
            .map(|l| l.fraction)
            .filter(|f| *f > 1e-7)
            .collect();
        assert_eq!(
            liquids.len(),
            if share > 0.0 { 2 } else { 1 },
            "stage {}",
            j + 1
        );
        if share > 0.0 {
            parted += 1;
            assert!(
                liquids.iter().any(|f| (f - share).abs() < 1e-5),
                "stage {}: {liquids:?} {share}",
                j + 1
            );
        }
        assert!(l[j] > 0.0 && v[j] >= 0.0);
    }
    parted
}

fn feed(m: &dyn Model, flow: f64, t: f64, z: &[f64]) -> Stream {
    Stream {
        flow,
        state: flash::tp(m, t, ATM, z).unwrap(),
    }
}

#[test]
fn a_decanter_parts_butanol_and_water() {
    let m = model("unifac", &["1-butanol", "water"]);
    // The azeotrope lies between the two liquids: a stripper on either side makes one of the two pure.
    for (z, pure, takes) in [
        ([0.75, 0.25], "1-butanol", "water"),
        ([0.03, 0.97], "water", "1-butanol"),
    ] {
        let inlets = [feed(&*m, 100.0, 360.0, &z)];
        for subcooling in [0.0, 30.0] {
            for x in [0.99, 0.9999] {
                let settings = json!({
                    "stages": 12, "feeds": [2], "pressure": ATM, "decanter": {"takes": takes}, "subcooling": subcooling,
                    "specs": [{"purity": {"compound": pure, "in": "bottoms", "value": x}}]});
                let out = solve(&*m, settings, &inlets)
                    .unwrap_or_else(|e| panic!("{pure} {subcooling} {x}: {e}"));
                balanced(&inlets, &out, 1e-9);
                let k = usize::from(pure == "water");
                assert!((out.outlets[1].z()[k] - x).abs() < 1e-8);
                at_equilibrium(&*m, &out, 2);
                // What leaves is the liquid that a flash of the condensed vapour finds.
                let top = &out.outlets[0];
                let y = &rows(&out.report, "stage_y")[1];
                let parted = flash::tp(&*m, top.state.t, ATM * 1.5, y).unwrap();
                let other = 1 - k;
                let near = parted
                    .liquids()
                    .any(|l| (l.x[other] - top.z()[other]).abs() < 2e-3);
                assert!(near, "{parted:?} {:?}", top.z());
            }
        }
    }
}

#[test]
fn a_decanter_needs_two_liquids() {
    let m = model("unifac", &["ethanol", "water"]);
    let inlets = [feed(&*m, 100.0, 340.0, &[0.4, 0.6])];
    let settings = json!({"stages": 8, "feeds": [4], "pressure": ATM, "decanter": {"takes": "water"}, "specs": [{"bottoms": 60}]});
    let error = solve(&*m, settings, &inlets).unwrap_err().to_string();
    assert!(error.contains("stays one liquid"), "{error}");
    for (key, value) in [
        ("decanter", json!({"takes": "benzene"})),
        ("decanter", json!({"takes": "water", "share": 0})),
        ("condenser", json!("partial")),
        ("near", json!({"reflux-ratio": 2, "distillate": 20})),
    ] {
        let mut settings = json!({"stages": 8, "feeds": [4], "pressure": ATM, "decanter": {"takes": "water"}, "specs": [{"bottoms": 60}]});
        settings[key] = value;
        println!("{}", solve(&*m, settings, &inlets).unwrap_err());
    }
}

/// A liquid that parts on half the stages, with a decanter that brings the entrainer back: 99 % ethanol, far past the
/// azeotrope with water that two compounds alone stop at.
#[test]
fn an_entrainer_dries_ethanol() {
    let m = model("unifac", &["water", "ethanol", "cyclohexane"]);
    let inlets = [feed(
        &*m,
        115.0,
        330.0,
        &[11.0 / 115.0, 89.0 / 115.0, 15.0 / 115.0],
    )];
    let settings = json!({
        "stages": 30, "feeds": [8], "pressure": ATM, "subcooling": 19.0, "decanter": {"takes": "water"},
        "specs": [{"purity": {"compound": "ethanol", "in": "bottoms", "value": 0.99}}]});
    let out = solve(&*m, settings, &inlets).unwrap();
    balanced(&inlets, &out, 1e-9);
    assert!((out.outlets[1].z()[1] - 0.99).abs() < 1e-8);
    assert!(at_equilibrium(&*m, &out, 2) > 10);
    // The second liquid is the same kind all the way: that with more cyclohexane, or that with less.
    let x: Vec<Option<Vec<f64>>> =
        serde_json::from_value(out.report["stage_second_liquid_x"].clone()).unwrap();
    let whole = rows(&out.report, "stage_x");
    let more: Vec<bool> = x
        .iter()
        .zip(&whole)
        .filter_map(|(x, all)| Some(x.as_ref()?[2] > all[2]))
        .collect();
    assert!(more.iter().all(|m| *m == more[0]));
}

/// A decanter that gives back some of the liquid it takes: the column has more to do, not another product.
#[test]
fn a_decanter_may_keep_some() {
    let m = model("unifac", &["1-butanol", "water"]);
    let inlets = [feed(&*m, 100.0, 360.0, &[0.75, 0.25])];
    let run = |share: f64| {
        let settings = json!({
            "stages": 12, "feeds": [2], "pressure": ATM, "decanter": {"takes": "water", "share": share},
            "specs": [{"purity": {"compound": "1-butanol", "in": "bottoms", "value": 0.999}}]});
        let out = solve(&*m, settings, &inlets).unwrap();
        balanced(&inlets, &out, 1e-9);
        (
            out.outlets[0].z()[1],
            out.report["reboiler_duty_w"].as_f64().unwrap(),
        )
    };
    let ((x, q), (x_some, q_some)) = (run(1.0), run(0.7));
    assert!((x - x_some).abs() < 1e-6, "{x} {x_some}");
    assert!(q_some > 1.05 * q, "{q} {q_some}");
}

/// Butyl acetate from butanol and acetic acid: the reaction and the decanter in one column.
#[test]
fn a_decanter_takes_the_water_a_reaction_makes() {
    let m = model(
        "unifac",
        &["1-butanol", "acetic acid", "butyl acetate", "water"],
    );
    let inlets = [feed(&*m, 100.0, 350.0, &[0.5, 0.5, 0.0, 0.0])];
    let run = |bottoms: f64| {
        let settings = json!({
            "stages": 20, "feeds": [8], "pressure": ATM, "decanter": {"takes": "water"}, "specs": [{"bottoms": bottoms}],
            "reactive": {"stages": [4, 14], "equilibria": [
                {"stoichiometry": {"1-butanol": -1, "acetic acid": -1, "n-butyl acetate": 1, "water": 1}}]}});
        solve(&*m, settings, &inlets)
    };
    let out = run(50.0).unwrap();
    assert!(out.made[2] > 49.0, "{:?}", out.made);
    assert!(out.outlets[0].z()[3] > 0.98 && out.outlets[1].z()[2] > 0.98);
    for i in 0..4 {
        let gone: f64 = out.outlets.iter().map(|s| s.flow * s.z()[i]).sum();
        assert!((inlets[0].flow * inlets[0].z()[i] + out.made[i] - gone).abs() < 1e-7);
    }
    at_equilibrium(&*m, &out, 2);
    // Half of what comes in has to leave at the bottom, as ester.
    let error = run(40.0).unwrap_err().to_string();
    assert!(error.contains("nearest"), "{error}");
}

/// Water, butanol and butyl acetate on stages whose two liquids are nearly the same: at every reflux there is a column,
/// and what goes on in it changes little from one to the next.
#[test]
fn liquids_that_hardly_differ_are_found_at_every_reflux() {
    let names = ["water", "1-butanol", "n-butyl acetate"];
    let pair = |of: [usize; 2], b12: f64, b21: f64, alpha: f64| json!({"of": of.map(|i| names[i]), "b12": b12, "b21": b21, "alpha": alpha});
    let mut options = Map::new();
    options.insert(
        "pairs".into(),
        json!([
            pair([0, 1], 8_021.287_7, 1_657.717_7, 0.3),
            pair([0, 2], 7_628.651_4, 1_480.383_7, 0.4),
            pair([1, 2], 552.947_2, 2_432.829_2, 0.3)
        ]),
    );
    let found = names.iter().map(|n| compounds::find(n).unwrap()).collect();
    let m = models::build("nrtl", found, options).unwrap();
    let z = [0.786_526_3, 0.021_016_3, 0.192_457_4];
    let inlet = Stream {
        flow: 1.0,
        state: flash::pv(&*m, ATM, 0.203_981_3, &z).unwrap(),
    };
    let mut hottest = 0.0;
    for reflux in [
        0.5, 0.8, 1.0, 1.3, 1.6, 2.0, 2.2, 2.5, 2.944_289, 3.5, 5.0, 7.0, 10.0, 20.0,
    ] {
        let settings = json!({"stages": 8, "feeds": [6], "pressure": ATM, "condenser": "total",
                              "specs": [{"reflux-ratio": reflux}, {"distillate": 0.781_455_2}]});
        let out = solve(&*m, settings, std::slice::from_ref(&inlet)).unwrap();
        balanced(std::slice::from_ref(&inlet), &out, 1e-8);
        assert!(at_equilibrium(&*m, &out, 2) >= 4);
        let bottom = numbers(&out.report, "stage_t_k")[7];
        assert!(bottom > hottest && bottom < 367.7, "{reflux}: {bottom}");
        hottest = bottom;
    }
}
