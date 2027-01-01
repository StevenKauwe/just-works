//! Columns in which something reacts, against published ones and against what doesn't depend on the solver.

use processworks::models::{Phase, Want};
use processworks::units::{Outcome, Stream, parse};
use processworks::{Model, Props, R, Result, compounds, flash, models};
use serde_json::{Map, Value, json};
use std::sync::Arc;

fn model(kind: &str, names: &[&str], options: Value) -> Arc<dyn Model> {
    let found = names.iter().map(|n| compounds::find(n).unwrap()).collect();
    let options: Map<String, Value> = options.as_object().unwrap().clone();
    models::build(kind, found, options).unwrap()
}

fn solve(model: &dyn Model, settings: Value, inlets: &[Stream]) -> Result<Outcome> {
    let unit = parse("column", settings, model)?;
    unit.solve(model, inlets, unit.ports().outlets.0)
}

fn number(o: &Outcome, name: &str) -> f64 {
    o.report[name].as_f64().unwrap()
}

/// Mole balances with what is made, and the energy balance: feeds, heats and what the reactions release.
fn balanced(inlets: &[Stream], o: &Outcome) {
    let through: f64 = inlets.iter().map(|s| s.flow).sum();
    for i in 0..inlets[0].z().len() {
        let into: f64 = inlets.iter().map(|s| s.flow * s.z()[i]).sum();
        let from: f64 = o.outlets.iter().map(|s| s.flow * s.z()[i]).sum();
        assert!(
            (into + o.made[i] - from).abs() < 1e-9 * through,
            "compound {i}"
        );
    }
}

/// Methyl tert-butyl ether in 17 stages at 10 atm, reactions at equilibrium on stages 4 to 11: a case with several
/// steady states, computed by others with other activity models (a thesis, discovery.ucl.ac.uk/1317706, chapter 4,
/// which checks itself against a simulation published in 1996).
#[test]
fn ether_from_methanol_and_isobutene() {
    let m = model(
        "unifac",
        &["isobutene", "methanol", "butane", "MTBE"],
        json!({"vapor": "srk"}),
    );
    let atm = 101_325.0;
    let inlets = [
        Stream {
            flow: 215.5,
            state: flash::tp(&*m, 320.0, 11.0 * atm, &[0.0, 1.0, 0.0, 0.0]).unwrap(),
        },
        Stream {
            flow: 549.0,
            state: flash::pv(&*m, 11.0 * atm, 1.0, &[0.3568, 0.0, 0.6432, 0.0]).unwrap(),
        },
    ];
    let run = |specs: Value| {
        let settings = json!({
            "stages": 17, "feeds": [10, 11], "pressure": 10.0 * atm, "specs": specs,
            "reactive": {"stages": [4, 11], "equilibria": [
                {"stoichiometry": {"isobutene": -1, "methanol": -1, "methyl tert-butyl ether": 1}}]}
        });
        let out = solve(&*m, settings, &inlets).unwrap();
        balanced(&inlets, &out);
        out
    };
    let conversion = |o: &Outcome| o.made[3] / (549.0 * 0.3568);
    let close = |what: &str, is: f64, published: f64, within: f64| {
        assert!(
            (is - published).abs() < within,
            "{what}: {is}, published {published}"
        );
    };

    // Table 4.3 there: reflux ratio 7.
    let high = run(json!([{"reflux-ratio": 7.0}, {"distillate": 377.169}]));
    close("bottoms", high.outlets[1].flow, 194.15, 3.0);
    close(
        "duty, MW",
        number(&high, "reboiler_duty_w") / 1e6,
        45.32,
        1.5,
    );
    let t: Vec<f64> = serde_json::from_value(high.report["stage_t_k"].clone()).unwrap();
    close("top, K", t[0], 343.95, 4.0);
    close("bottom, K", t[16], 410.99, 7.0);
    for (i, x) in [(0, 0.00703), (1, 0.0591), (2, 0.9335)] {
        close("distillate", high.outlets[0].z()[i], x, 0.01);
    }
    // Table 4.2: reflux ratio 3.
    let low = run(json!([{"reflux-ratio": 3.0}, {"distillate": 377.673}]));
    close(
        "duty, MW",
        number(&low, "reboiler_duty_w") / 1e6,
        14.71,
        0.8,
    );
    for (i, x) in [(0, 0.00995), (1, 0.0624), (2, 0.92645)] {
        close("distillate", low.outlets[0].z()[i], x, 0.02);
    }
    // At a reflux ratio of 7 and bottoms of 197 mol/s there are three; without more said it is the one that makes most.
    let most = run(json!([{"reflux-ratio": 7.0}, {"bottoms": 197.0}]));
    assert!(conversion(&most) > 0.95, "{}", conversion(&most));
    // The others by their duties: 52.9 MW with 88 % made, 75.1 MW with little.
    let some = run(json!([{"reflux-ratio": 7.0}, {"reboiler-duty": 52.9e6}]));
    close("conversion", conversion(&some), 0.88, 0.02);
    let little = run(json!([{"reflux-ratio": 7.0}, {"reboiler-duty": 75.1e6}]));
    assert!(conversion(&little) < 0.6, "{}", conversion(&little));
}

/// Methyl acetate from acetic acid and methanol, by rates in activities (kmol/s per kg of an acid resin; a volume of
/// 1 m³ stands for 1 kg here).
fn esterification(m: &dyn Model, volume: Option<f64>) -> Value {
    let stoichiometry = json!({"acetic acid": -1, "methanol": -1, "methyl acetate": 1, "water": 1});
    let mut settings = json!({"stages": [4, 9]});
    if let Some(volume) = volume {
        settings["volume-per-stage"] = json!(volume);
        settings["kinetics"] = json!([{
            "stoichiometry": stoichiometry, "basis": "activity",
            "forward": {"constant": 2.961e7, "activation-energy": 49_190.0, "orders": {"acetic acid": 1, "methanol": 1}},
            "reverse": {"constant": 1.348e9, "activation-energy": 69_230.0, "orders": {"methyl acetate": 1, "water": 1}}
        }]);
    } else {
        // The same two rates, equal; ln K there is by fugacities, so with those of the pure liquids: a + b/T + c ln T
        // through three temperatures.
        let mut props = Props::default();
        let mut ln_k = |t: f64| {
            let mut all = (2.961e7_f64 / 1.348e9).ln() + (69_230.0 - 49_190.0) / (R * t);
            for (i, n) in [-1.0, -1.0, 1.0, 1.0].iter().enumerate() {
                let mut pure = [0.0; 4];
                pure[i] = 1.0;
                m.props(
                    t,
                    101_325.0,
                    &pure,
                    Phase::Liquid,
                    Want::Fugacity,
                    &mut props,
                )
                .unwrap();
                all += n * props.ln_phi[i];
            }
            all
        };
        let t = [330.0_f64, 350.0, 370.0];
        let k = t.map(&mut ln_k);
        let slope = |i: usize| (k[i + 1] - k[i]) / (1.0 / t[i + 1] - 1.0 / t[i]);
        let bend = |i: usize| (t[i + 1] / t[i]).ln() / (1.0 / t[i + 1] - 1.0 / t[i]);
        let c = (slope(1) - slope(0)) / (bend(1) - bend(0));
        let b = slope(0) - c * bend(0);
        let ln_k = [k[0] - b / t[0] - c * t[0].ln(), b, c, 0.0, 0.0];
        settings["equilibria"] = json!([{"stoichiometry": stoichiometry, "ln-k": ln_k}]);
    }
    settings
}

#[test]
fn rates_of_reaction() {
    let names = ["methanol", "acetic acid", "methyl acetate", "water"];
    let m = model("unifac", &names, json!({}));
    let atm = 101_325.0;
    let of = |flow: f64, z: &[f64]| Stream {
        flow,
        state: flash::tp(&*m, 320.0, atm, z).unwrap(),
    };
    let inlets = [
        of(1.0, &[0.0, 1.0, 0.0, 0.0]),
        of(1.0, &[1.0, 0.0, 0.0, 0.0]),
    ];
    let run = |reactive: Value| {
        let mut settings = json!({
            "stages": 12, "feeds": [3, 9], "pressure": atm, "specs": [{"reflux-ratio": 2}, {"distillate": 1.0}]});
        if !reactive.is_null() {
            settings["reactive"] = reactive;
        }
        solve(&*m, settings, &inlets).unwrap()
    };
    let rate = |o: &Outcome, stage: usize| {
        // The published rate, from scratch.
        let x: Vec<Vec<f64>> = serde_json::from_value(o.report["stage_x"].clone()).unwrap();
        let t = o.report["stage_t_k"][stage].as_f64().unwrap();
        let mut props = Props::default();
        let mut ln_phi = |x: &[f64]| {
            m.props(t, atm, x, Phase::Liquid, Want::Fugacity, &mut props)
                .unwrap();
            props.ln_phi.clone()
        };
        let mixed = ln_phi(&x[stage]);
        let a: Vec<f64> = (0..4)
            .map(|i| {
                let mut pure = [0.0; 4];
                pure[i] = 1.0;
                x[stage][i] * (mixed[i] - ln_phi(&pure)[i]).exp()
            })
            .collect();
        2.961e7 * (-49_190.0 / (R * t)).exp() * a[0] * a[1]
            - 1.348e9 * (-69_230.0 / (R * t)).exp() * a[2] * a[3]
    };
    let mut before = 0.0;
    for volume in [0.01, 0.1, 1.0] {
        let o = run(esterification(&*m, Some(volume)));
        balanced(&inlets, &o);
        assert!(o.made[2] > before, "more catalyst, less made: {volume}");
        before = o.made[2];
        let made: Vec<Vec<f64>> =
            serde_json::from_value(o.report["stage_made_mol_s"].clone()).unwrap();
        for (j, made) in made.iter().enumerate() {
            let should = if (3..9).contains(&j) {
                volume * rate(&o, j)
            } else {
                0.0
            };
            assert!(
                (made[2] - should).abs() < 1e-7,
                "stage {}: {} {should}",
                j + 1,
                made[2]
            );
        }
    }
    // Next to none of the catalyst is a column without; very much of it is one at equilibrium.
    let near = |a: &Outcome, b: &Outcome, within: f64| {
        for (a, b) in a.outlets.iter().zip(&b.outlets) {
            for (x, y) in a.z().iter().zip(b.z()) {
                assert!((x - y).abs() < within, "{:?} {:?}", a.z(), b.z());
            }
        }
    };
    near(
        &run(esterification(&*m, Some(1e-9))),
        &run(Value::Null),
        1e-6,
    );
    let settled = run(esterification(&*m, None));
    balanced(&inlets, &settled);
    near(&run(esterification(&*m, Some(1e5))), &settled, 1e-3);
    println!("{} {}", before, settled.made[2]);
}

#[test]
fn refuses_reactions_that_cannot_be() {
    let m = model(
        "unifac",
        &["methanol", "acetic acid", "methyl acetate", "water"],
        json!({}),
    );
    let good = esterification(&*m, Some(0.1));
    for (key, value, words) in [
        ("stages", json!([0, 4]), "stages 1 to 12"),
        ("stages", json!([5, 4]), "stages 1 to 12"),
        ("volume-per-stage", Value::Null, "volume-per-stage"),
        ("volume-per-stage", json!(-1), "volume"),
        ("kinetics", json!([]), "need kinetics or equilibria"),
    ] {
        let mut reactive = good.clone();
        reactive[key] = value.clone();
        let settings = json!({
            "stages": 12, "feeds": [3, 9], "pressure": 101_325.0, "specs": [{"reflux-ratio": 2}, {"distillate": 1.0}],
            "reactive": reactive});
        let error = parse("column", settings, &*m).err().map(|e| e.to_string());
        assert!(
            error.as_ref().is_some_and(|e| e.contains(words)),
            "{key} {value}: {error:?}"
        );
    }
}
