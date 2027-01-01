//! Whole flowsheets of real units, from their files.

use processworks::{Expression, Flowsheet, Result, Solution};
use serde_json::{Value, json};
use std::path::Path;

fn solve(file: &Value) -> Result<Solution> {
    Flowsheet::parse(&file.to_string())?.solve(None, &|_| ())
}

#[track_caller]
fn near(solution: &Solution, what: &str, want: f64, relative: f64) {
    let got = solution.value(&Expression::parse(what).unwrap()).unwrap();
    assert!(
        (got - want).abs() <= relative * want.abs(),
        "{what} is {got}, want {want}"
    );
}

#[test]
fn every_example_solves() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut count = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        // Of vessels over time: tests/files.rs runs them.
        if text.contains("\"vessels\"") {
            continue;
        }
        let solved = Flowsheet::parse(&text).and_then(|sheet| sheet.solve(None, &|_| ()));
        if let Err(e) = solved {
            panic!("{}: {e}", path.display());
        }
        count += 1;
    }
    assert!(count >= 3);
}

/// Toluene and hydrogen to benzene and methane, with perfect separations, so that every flow follows from the
/// balances: of 1 mol/s toluene and 3 mol/s hydrogen, 60 % of the toluene reacts in each pass, all of it in the end,
/// and three quarters of the gas goes round again.
#[test]
fn a_reactor_with_two_recycles_matches_the_balances_by_hand() {
    let state = |flow: f64, compound: &str| json!({"t": 500.0, "p": "10 bar", "flow": flow, "composition": {compound: 1}});
    let mut file = json!({
        "compounds": ["hydrogen", "methane", "benzene", "toluene"], "model": "srk",
        "feeds": {"fresh": state(1.0, "toluene"), "makeup": state(3.0, "hydrogen")},
        "units": {
            "mixer": {"kind": "mixer", "in": ["fresh", "makeup", "gas-back", "toluene-back"], "out": ["mixed"]},
            "reactor": {"kind": "conversion-reactor", "in": ["mixed"], "out": ["made"], "outlet-temperature": "600 K",
                        "reactions": [{"stoichiometry": {"toluene": -1, "hydrogen": -1, "benzene": 1, "methane": 1},
                                       "compound": "toluene", "conversion": 0.6}]},
            "gas-split": {"kind": "component-separator", "in": ["made"], "out": ["gas", "oil"],
                          "recoveries": {"hydrogen": 1, "methane": 1}},
            "purge": {"kind": "splitter", "in": ["gas"], "out": ["purged", "gas-back"], "ratios": [0.25]},
            "oil-split": {"kind": "component-separator", "in": ["oil"], "out": ["benzene-out", "toluene-back"],
                          "recoveries": {"benzene": 1}},
        },
    });
    let solution = solve(&file).unwrap();
    for (what, want) in [
        ("streams.mixed.flows.toluene", 1.0 / 0.6),
        ("streams.toluene-back.flow", 0.4 / 0.6),
        ("streams.benzene-out.flow", 1.0),
        ("streams.purged.flows.hydrogen", 2.0),
        ("streams.purged.flows.methane", 1.0),
        ("streams.gas-back.flow", 9.0),
        ("units.reactor.conversion.toluene", 0.6),
    ] {
        near(&solution, what, want, 1e-7);
    }
    // Two recycles through one mixer: one guess cuts both.
    assert_eq!(solution.loops[0].guessed.len(), 1);

    // How much to purge for 4 mol/s of hydrogen going in to the reactor: 3 + 2 (1 − r)/r = 4.
    file["specs"] = json!([{"vary": "units.purge.ratios.0", "from": 0.05, "to": 1,
                            "until": "streams.mixed.flows.hydrogen", "equals": "4 mol/s"}]);
    let solution = solve(&file).unwrap();
    near(
        &solution,
        "streams.purged.flow / streams.gas.flow",
        2.0 / 3.0,
        1e-7,
    );
}

/// Each spec is met, both at once, and the drum they set is the one a drum given those numbers is.
#[test]
fn specs_on_real_units_lead_back_to_their_settings() {
    let file = |t: Value, reflux: Value| {
        json!({
            "compounds": ["benzene", "toluene"], "model": "pr",
            "feeds": {"feed": {"t": "60 C", "p": "2 bar", "flow": "100 mol/s",
                               "composition": {"benzene": 0.5, "toluene": "rest"}}},
            "units": {
                "mixer": {"kind": "mixer", "in": ["feed", "back"], "out": ["mixed"]},
                "drum": {"kind": "flash", "in": ["mixed"], "out": ["vapor", "liquid"], "temperature": t, "pressure": "1 atm"},
                "splitter": {"kind": "splitter", "in": ["liquid"], "out": ["return", "bottoms"], "ratios": [reflux]},
                "pump": {"kind": "pump", "in": ["return"], "out": ["back"], "outlet-pressure": "2 bar", "efficiency": 1},
            },
        })
    };
    let known = solve(&file(json!("96 C"), json!(0.7))).unwrap();
    let of = |what: &str| known.value(&Expression::parse(what).unwrap()).unwrap();
    let mut asked = file(json!("94 C"), json!(0.2));
    asked["specs"] = json!([
        {"vary": "units.drum.temperature", "from": "90 C", "to": "105 C",
         "until": "streams.vapor.flow", "equals": of("streams.vapor.flow")},
        {"vary": "units.splitter.ratios.0", "from": 0, "to": 0.95,
         "until": "streams.back.flow", "equals": of("streams.back.flow")},
    ]);
    let found = solve(&asked).unwrap();
    println!("{:?}", found.loops);
    for what in [
        "streams.vapor.t",
        "streams.liquid.flow",
        "units.drum.heat",
        "streams.vapor.z.benzene",
    ] {
        near(&found, what, of(what), 1e-6);
    }
}

/// Every value of the examples replaced by every one of these in turn: an answer whose balances close or an error,
/// never a panic and never a number that isn't one.
#[test]
fn hostile_values_are_errors_not_panics() {
    let hostile = [
        json!(null),
        json!(true),
        json!(""),
        json!("rest"),
        json!("5 bar"),
        json!([]),
        json!({}),
        json!([1, 2, 3]),
        json!(0),
        json!(-1),
        json!(1e-300),
        json!(1e300),
        json!(2),
        json!("nan"),
        json!("-300 C"),
    ];
    fn places(value: &Value, at: String, into: &mut Vec<String>) {
        match value {
            Value::Object(o) => o
                .iter()
                .for_each(|(k, v)| places(v, format!("{at}/{k}"), into)),
            Value::Array(a) => a
                .iter()
                .enumerate()
                .for_each(|(i, v)| places(v, format!("{at}/{i}"), into)),
            _ => {}
        }
        into.push(at);
    }
    let (mut solved, mut refused) = (0, 0);
    for text in [
        include_str!("../../../examples/starter.json"),
        include_str!("../../../examples/hydrodealkylation.json"),
    ] {
        let file: Value = serde_json::from_str(text).unwrap();
        let mut all = Vec::new();
        places(&file, String::new(), &mut all);
        for place in &all {
            for bad in &hostile {
                let mut broken = file.clone();
                *broken.pointer_mut(place).unwrap() = bad.clone();
                match solve(&broken) {
                    // JSON has no NaN: it would be written as null.
                    Ok(s) => {
                        let streams = s.to_json()["streams"].to_string();
                        assert!(
                            !streams.contains("\"t\":null") && !streams.contains("\"h\":null"),
                            "{place} {bad}"
                        );
                        solved += 1;
                    }
                    Err(e) => {
                        assert!(!e.to_string().contains("NaN"), "{place} {bad}: {e}");
                        refused += 1;
                    }
                }
            }
        }
    }
    println!("{solved} solved, {refused} refused");
    assert!(solved > 50 && refused > 1000);
}

/// An ammonia loop with next to no purge: what doesn't react piles up over hundreds of passes. Newton's steps overshoot to
/// less than none of it, and secants can end where a thousand times too much goes round.
#[test]
fn a_loop_with_next_to_no_purge_converges() {
    let purges = [0.02, 0.01, 1e-3, 1e-4, 1e-5, 1e-6];
    let settings = [-20, -15, -10, -5, 0, 5].map(|cold| purges.map(|purge| (cold, purge)));
    for (cold, purge) in settings.into_iter().flatten() {
        let solution = solve(&json!({
            "compounds": ["hydrogen", "nitrogen", "ammonia", "argon", "methane"],
            "model": "pr",
            "feeds": {"syngas": {"t": "40 C", "p": "200 bar", "flow": 1000,
                "composition": {"hydrogen": 0.7425, "nitrogen": 0.2475, "argon": 0.003, "methane": "rest"}}},
            "units": {
                "mixer": {"kind": "mixer", "in": ["syngas", "recycle"], "out": ["mixed"]},
                "heater": {"kind": "heater", "in": ["mixed"], "out": ["hot"], "outlet-temperature": "400 C"},
                "reactor": {"kind": "equilibrium-reactor", "in": ["hot"], "out": ["made"], "operation": "adiabatic",
                    "pressure-drop": "5 bar",
                    "reactions": [{"stoichiometry": {"nitrogen": -1, "hydrogen": -3, "ammonia": 2}}]},
                "cooler": {"kind": "heater", "in": ["made"], "out": ["cold"], "outlet-temperature": format!("{cold} C")},
                "drum": {"kind": "flash", "in": ["cold"], "out": ["gas", "product"], "duty": 0},
                "purge": {"kind": "splitter", "in": ["gas"], "out": ["purged", "back"], "ratios": [purge]},
                "compressor": {"kind": "compressor", "in": ["back"], "out": ["recycle"],
                    "outlet-pressure": "200 bar", "isentropic-efficiency": 0.8},
            },
        }))
        .unwrap_or_else(|e| panic!("{cold} C, purge {purge}: {e}"));
        // All the argon that comes in leaves again.
        near(
            &solution,
            "streams.purged.flows.argon + streams.product.flows.argon",
            3.0,
            1e-6,
        );
    }
}

/// An oil takes propane and butane out of a gas, gives them off in a second column and goes round again: two streams
/// to guess, one of them in front of a pump, which has no use for the gas that a first guess is.
#[test]
fn an_absorber_and_its_stripper_solve() {
    let solution = solve(&json!({
        "compounds": ["methane", "propane", "n-butane", "n-dodecane"], "model": "pr",
        "feeds": {
            "gas": {"t": "30 C", "p": "20 bar", "flow": 100,
                "composition": {"methane": 0.85, "propane": 0.1, "n-butane": "rest"}},
            "makeup": {"t": "30 C", "p": "20 bar", "flow": 0.3, "composition": {"n-dodecane": 1}},
        },
        "units": {
            "mixer": {"kind": "mixer", "in": ["makeup", "lean"], "out": ["oil"]},
            "absorber": {"kind": "column", "in": ["oil", "gas"], "out": ["dry", "rich"], "stages": 10,
                "feeds": [1, 10], "pressure": "20 bar", "condenser": "none", "reboiler": false},
            "valve": {"kind": "valve", "in": ["rich"], "out": ["flashed"], "outlet-pressure": "3 bar"},
            "exchanger": {"kind": "heat-exchanger", "in": ["hot-oil", "flashed"], "out": ["warm-oil", "warm"],
                "approach": "10 K"},
            "stripper": {"kind": "column", "in": ["warm"], "out": ["lpg", "stripped"], "stages": 10, "feeds": [4],
                "pressure": "2.5 bar", "condenser": "partial",
                "specs": [{"reflux-ratio": 0.5},
                    {"recovery": {"compound": "n-butane", "in": "distillate", "value": 0.98}}]},
            "pump": {"kind": "pump", "in": ["stripped"], "out": ["hot-oil"], "outlet-pressure": "21 bar",
                "efficiency": 0.7},
            "cooler": {"kind": "heater", "in": ["warm-oil"], "out": ["lean"], "outlet-temperature": "30 C"},
        },
        "specs": [{"vary": "feeds.makeup.flow", "from": 1e-4, "to": 1,
            "until": "streams.oil.flow", "equals": 60}],
    }))
    .unwrap();
    assert_eq!(solution.loops[0].guessed.len(), 2);
    // The makeup is what the two gases carry off.
    near(
        &solution,
        "(streams.dry.flows.n-dodecane + streams.lpg.flows.n-dodecane) / streams.makeup.flow",
        1.0,
        1e-6,
    );
}

/// Units with nothing in them pass nothing on; a pump and an exchanger with an approach did not.
#[test]
fn a_branch_without_flow_solves() {
    let solution = solve(&json!({
        "compounds": ["n-butane", "n-pentane"], "model": "pr",
        "feeds": {"feed": {"t": "20 C", "p": "10 bar", "flow": 10, "composition": {"n-butane": 0.5, "n-pentane": "rest"}},
            "hot": {"t": "90 C", "p": "20 bar", "flow": 5, "composition": {"n-pentane": 1}}},
        "units": {
            "drum": {"kind": "flash", "in": ["feed"], "out": ["none", "liquid"], "duty": 0},
            "pump": {"kind": "pump", "in": ["none"], "out": ["raised"], "outlet-pressure": "20 bar", "efficiency": 0.7},
            "exchanger": {"kind": "heat-exchanger", "in": ["hot", "raised"], "out": ["cooled", "warmed"],
                "approach": "95 K"},
        },
    }))
    .unwrap();
    assert_eq!(
        solution
            .value(&Expression::parse("units.pump.work").unwrap())
            .unwrap(),
        0.0
    );
    assert_eq!(
        solution
            .value(&Expression::parse("units.exchanger.duty_w").unwrap())
            .unwrap(),
        0.0
    );
    near(&solution, "streams.cooled.t", 363.15, 1e-9);
}

#[test]
fn a_stream_that_runs_dry_is_no_error() {
    // The vapour asked for is all there is: what is left of the liquid is rounding, on either side of nothing.
    let text = include_str!("../../../examples/starter.json");
    for feed in [50.0, 50.0 + 1e-13, 50.0 + 1e-10] {
        let mut file: serde_json::Value = serde_json::from_str(text).unwrap();
        file["feeds"]["feed"]["flow"] = json!(feed);
        let sheet = Flowsheet::parse(&file.to_string()).unwrap();
        let solution = sheet.solve(None, &|_| ()).unwrap();
        assert!((solution.stream("vapor").unwrap().flow / 50.0 - 1.0).abs() < 1e-6);
    }
}

/// Two recycles through a heater that adds a few kelvin on every pass, until what goes round boils. In the end 7.17 K on
/// ten times and more of the feed has boiled it: the liquid's heat capacity says nothing about how far it has to go.
#[test]
fn a_loop_that_starts_to_boil_converges() {
    let solution = solve(&json!({
        "compounds": ["methanol", "water"], "model": "uniquac",
        "feeds": {"feed": {"t": 317.689_419, "p": 135_509.49, "flow": 3.443_356_5,
                           "composition": {"methanol": "rest", "water": 0.364_788}}},
        "units": {
            "first": {"kind": "mixer", "in": ["feed", "back"], "out": ["more"]},
            "second": {"kind": "mixer", "in": ["more", "far-back"], "out": ["all"]},
            "heater": {"kind": "heater", "in": ["all"], "out": ["warm"], "temperature-step": 7.174_519_8},
            "near": {"kind": "splitter", "in": ["warm"], "out": ["back", "on"], "ratios": [0.6]},
            "far": {"kind": "splitter", "in": ["on"], "out": ["far-back", "product"], "ratios": [0.9]},
        },
    }))
    .unwrap();
    // 0.4 · 0.1 of what goes round leaves, and what leaves is what comes in.
    near(&solution, "streams.product.flow", 3.443_356_5, 1e-7);
    near(&solution, "streams.warm.flow", 3.443_356_5 / 0.04, 1e-7);
    near(
        &solution,
        "units.heater.heat",
        solution
            .value(
                &Expression::parse(
                    "streams.product.h * streams.product.flow - streams.feed.h * streams.feed.flow",
                )
                .unwrap(),
            )
            .unwrap(),
        1e-6,
    );
}

/// Nothing in this recycle sets a pressure: it agrees with itself at any below its feed's, wherever it starts from.
#[test]
fn feeds_set_the_pressure_of_a_recycle() {
    let feed = |p: f64| json!({"t": 300, "p": p, "flow": 1, "composition": {"propane": 0.5, "butane": 0.5}});
    let mut plant = json!({
        "compounds": ["propane", "butane"], "model": "pr",
        "feeds": {"feed": feed(1e6)},
        "units": {
            "mix": {"kind": "mixer", "in": ["feed", "back"], "out": ["all"]},
            "drum": {"kind": "flash", "in": ["all"], "out": ["vapor", "liquid"], "temperature": 310, "pressure-drop": 0},
            "split": {"kind": "splitter", "in": ["liquid"], "out": ["back", "product"], "ratios": [0.5]},
        },
    });
    let low = solve(&plant).unwrap();
    // From a plant like it at a lower pressure, as in a sweep.
    plant["feeds"]["feed"] = feed(2e6);
    let sheet = Flowsheet::parse(&plant.to_string()).unwrap();
    let from_low = sheet.solve(Some(&low), &|_| ()).unwrap();
    near(&from_low, "streams.all.p", 2e6, 1e-9);
    // And from a guess where all of it boils.
    plant["guesses"] = json!({"back": feed(1e5)});
    let guessed = solve(&plant).unwrap();
    near(&guessed, "streams.all.p", 2e6, 1e-9);
    near(&guessed, "streams.vapor.flow", 0.0, 0.0);
}

/// The same with no guess at all, where only a pump inside the recycle reaches the pressure of the inner one.
#[test]
fn an_inner_recycle_has_the_pressure_of_the_pump_that_feeds_it() {
    let solution = solve(&json!({
        "compounds": ["propane", "butane"], "model": "pr",
        "feeds": {
            "low": {"t": 290, "p": 3e5, "flow": 1, "composition": {"propane": 0.2, "butane": 0.8}},
            "high": {"t": 300, "p": 15e5, "flow": 1, "composition": {"propane": 0.5, "butane": 0.5}},
        },
        "units": {
            "first": {"kind": "mixer", "in": ["low", "let-down"], "out": ["cool"]},
            "cooler": {"kind": "heater", "in": ["cool"], "out": ["cold"], "outlet-temperature": 280},
            "pump": {"kind": "pump", "in": ["cold"], "out": ["pumped"], "outlet-pressure": 15e5, "efficiency": 0.7},
            "second": {"kind": "mixer", "in": ["pumped", "high", "inner"], "out": ["all"]},
            "drum": {"kind": "flash", "in": ["all"], "out": ["vapor", "liquid"], "temperature": 330, "pressure-drop": 0},
            "split": {"kind": "splitter", "in": ["liquid"], "out": ["inner", "product", "outer"], "ratios": [0.5, 0.3]},
            "valve": {"kind": "valve", "in": ["outer"], "out": ["let-down"], "outlet-pressure": 3e5},
        },
    }))
    .unwrap();
    near(&solution, "streams.all.p", 15e5, 1e-9);
    near(&solution, "streams.product.flow", 2.0, 1e-7);
}

/// A drum's vapour goes to nothing below the bubble point and stays there: a spec can come to it without passing it.
#[test]
fn a_spec_can_end_where_nothing_changes_any_more() {
    let solution = solve(&json!({
        "compounds": ["benzene", "toluene"], "model": "pr",
        "feeds": {"feed": {"t": 350, "p": 1e5, "flow": 1, "composition": {"benzene": 0.5, "toluene": 0.5}}},
        "units": {"heater": {"kind": "heater", "in": ["feed"], "out": ["warm"], "outlet-temperature": 390}},
        "specs": [{"vary": "units.heater.outlet-temperature", "from": 300, "to": 400,
                   "until": "streams.warm.vapor_fraction", "equals": 0}],
    }))
    .unwrap();
    near(&solution, "streams.warm.vapor_fraction", 0.0, 0.0);
}

/// A drum in a recycle whose liquid goes back through a valve to where the feed comes in. At the feed's pressure there is
/// liquid, which brings the pressure there down to that behind the valve; and at that there is none to do so.
fn liquid_let_down() -> Value {
    json!({
        "compounds": ["propane", "butane", "heptane"], "model": "pr",
        "feeds": {"feed": {"t": 350, "p": 8e5, "flow": 1,
                           "composition": {"propane": 0.4, "butane": 0.5, "heptane": 0.1}}},
        "units": {
            "mix": {"kind": "mixer", "in": ["feed", "back"], "out": ["all"]},
            "drum": {"kind": "flash", "in": ["all"], "out": ["vapor", "liquid"], "temperature": 355, "pressure-drop": 0},
            "split": {"kind": "splitter", "in": ["liquid"], "out": ["low", "product"], "ratios": [0.5]},
            "valve": {"kind": "valve", "in": ["low"], "out": ["back"], "outlet-pressure": 1.5e5},
        },
    })
}

#[test]
fn a_recycle_without_a_steady_pressure_says_what_to_set() {
    let mut plant = liquid_let_down();
    let error = solve(&plant).unwrap_err().to_string();
    for part in [
        "pressure",
        "drum, mix, split, valve",
        "\"back\"",
        "outlet-pressure",
    ] {
        assert!(error.contains(part), "{part}: {error}");
    }
    // Either cure works: a pressure for the mixer, or one for the liquid that is the feed's.
    let valve = plant["units"]["valve"].take();
    plant["units"]["valve"] = json!({"kind": "pump", "in": ["low"], "out": ["back"], "outlet-pressure": 8e5,
                                     "efficiency": 0.7});
    let pumped = solve(&plant).unwrap();
    near(&pumped, "streams.all.p", 8e5, 1e-9);
    assert!(pumped.stream("liquid").unwrap().flow > 0.0);
    plant["units"]["valve"] = valve;
    plant["units"]["mix"]["outlet-pressure"] = json!(1.5e5);
    let low = solve(&plant).unwrap();
    near(&low, "streams.all.p", 1.5e5, 1e-9);
    near(&low, "streams.liquid.flow", 0.0, 0.0);
}

/// Which unit comes first in the file says nothing about the plant.
#[test]
fn the_order_in_the_file_changes_no_digit() {
    let units = [
        r#""mix": {"kind": "mixer", "in": ["feed", "back", "far"], "out": ["all"]}"#,
        r#""warm": {"kind": "heater", "in": ["all"], "out": ["hot"], "temperature-step": 12}"#,
        r#""drum": {"kind": "flash", "in": ["hot"], "out": ["vapor", "liquid"], "duty": 0, "pressure-drop": 1e4}"#,
        r#""press": {"kind": "pump", "in": ["liquid"], "out": ["high"], "outlet-pressure": 1e6, "efficiency": 0.7}"#,
        r#""split": {"kind": "splitter", "in": ["high"], "out": ["back", "far", "heavy"], "ratios": [0.3, 0.3]}"#,
    ];
    let solve = |order: &[usize]| {
        let units: Vec<&str> = order.iter().map(|i| units[*i]).collect();
        let text = format!(
            r#"{{"compounds": ["propane", "butane", "pentane"], "model": "pr",
                "feeds": {{"feed": {{"t": 320, "p": 9e5, "flow": 1,
                           "composition": {{"propane": 0.3, "butane": 0.3, "pentane": 0.4}}}}}},
                "units": {{{}}}}}"#,
            units.join(",")
        );
        let sheet = Flowsheet::parse(&text).unwrap();
        let named: Vec<String> = sheet.units().map(str::to_owned).collect();
        (named, sheet.solve(None, &|_| ()).unwrap().to_json())
    };
    let (named, one) = solve(&[0, 1, 2, 3, 4]);
    assert_eq!(named, ["mix", "warm", "drum", "press", "split"]);
    for order in [[4, 3, 2, 1, 0], [2, 0, 4, 1, 3], [3, 4, 0, 2, 1]] {
        let (other_names, other) = solve(&order);
        assert_ne!(other_names, named);
        for part in ["streams", "units", "balance"] {
            assert_eq!(other[part], one[part]);
        }
        assert_eq!(other["loops"][0]["errors"], one["loops"][0]["errors"]);
    }
}

/// Mistakes in a file are told in its own words, not in the program's.
#[test]
fn no_message_names_a_type_of_the_program() {
    let whole = liquid_let_down();
    let odd = [
        json!(null),
        json!(true),
        json!(-1),
        json!(1.5),
        json!("x"),
        json!([1]),
        json!({"a": 1}),
    ];
    let mut places: Vec<String> = Vec::new();
    fn walk(value: &Value, at: &str, places: &mut Vec<String>) {
        places.push(at.to_owned());
        match value {
            Value::Object(all) => all
                .iter()
                .for_each(|(k, v)| walk(v, &format!("{at}/{k}"), places)),
            Value::Array(all) => {
                all.iter()
                    .enumerate()
                    .for_each(|(k, v)| walk(v, &format!("{at}/{k}"), places));
            }
            _ => {}
        }
    }
    walk(&whole, "", &mut places);
    let mut wrong = 0;
    for place in &places {
        for value in &odd {
            let mut file = whole.clone();
            *file.pointer_mut(place).unwrap() = value.clone();
            let Err(error) = Flowsheet::parse(&file.to_string()) else {
                continue;
            };
            wrong += 1;
            let error = error.to_string();
            let words: Vec<&str> = error.split(|c: char| !c.is_alphanumeric()).collect();
            for word in [
                "f64", "usize", "u32", "struct", "enum", "variant", "sequence", "map", "tuple",
                "Some",
            ] {
                assert!(!words.contains(&word), "{place} = {value}: {error}");
            }
        }
    }
    assert!(wrong > 150, "{wrong}");
}

/// Two specs that pull against each other in knotted recycles, where all at once doesn't get there: the settings are
/// known, as the targets are what a run with them gave.
#[test]
fn two_specs_in_knotted_recycles_are_met() {
    let mut plant = json!({
        "compounds": ["nitrogen", "oxygen", "carbon dioxide"], "model": "pr",
        "feeds": {"f1": {"t": 424.7, "p": 3.888e5, "flow": 184.4,
                         "composition": {"nitrogen": "rest", "oxygen": 0.2311, "carbon dioxide": 0.0372}}},
        "units": {
            "u2": {"kind": "mixer", "in": ["f1", "s21"], "out": ["s3"]},
            "u4": {"kind": "mixer", "in": ["s3", "s24"], "out": ["s5"]},
            "u6": {"kind": "mixer", "in": ["s5", "s27"], "out": ["s7"]},
            "u8": {"kind": "heater", "in": ["s7"], "out": ["s9"], "temperature-step": 8.679},
            "u10": {"kind": "flash", "in": ["s9"], "out": ["s11", "s12"], "pressure-drop": 0, "vapor-fraction": 0.821},
            "u13": {"kind": "splitter", "in": ["s12"], "out": ["s14", "s15"], "ratios": [0.8222]},
            "u16": {"kind": "heater", "in": ["s15"], "out": ["s17"], "outlet-temperature": 523.9},
            "u18": {"kind": "flash", "in": ["s11"], "out": ["s19", "s20"], "pressure-drop": 0, "temperature": 364.2},
            "u23": {"kind": "splitter", "in": ["s14"], "out": ["s21", "s22"], "ratios": [0.6051]},
            "u26": {"kind": "splitter", "in": ["s17"], "out": ["s24", "s25"], "ratios": [0.4829]},
            "u29": {"kind": "splitter", "in": ["s20"], "out": ["s27", "s28"], "ratios": [0.4353]},
        },
    });
    plant["units"]["u13"]["ratios"] = json!([0.487]);
    plant["units"]["u26"]["ratios"] = json!([0.6]);
    let known = solve(&plant).unwrap();
    let wanted = ["streams.s7.t", "streams.s17.flow"];
    let vary = ["units.u13.ratios.0", "units.u26.ratios.0"];
    let spec = |k: usize| json!({"vary": vary[k], "from": 0.02, "to": 0.98, "until": wanted[k], "equals": known.value(&Expression::parse(wanted[k]).unwrap()).unwrap()});
    plant["specs"] = json!([spec(0), spec(1)]);
    plant["units"]["u13"]["ratios"] = json!([0.8222]);
    plant["units"]["u26"]["ratios"] = json!([0.4829]);
    let solution = solve(&plant).unwrap();
    for path in wanted {
        let want = known.value(&Expression::parse(path).unwrap()).unwrap();
        near(&solution, path, want, 1e-6);
    }
}

/// Light ends taken up by an oil that goes round. The absorber comes first, when no oil has come round yet, and can't
/// work with the makeup alone.
#[test]
fn an_absorber_starts_without_its_oil() {
    let solution = solve(&json!({
        "compounds": ["methane", "propane", "n-butane", "n-dodecane"], "model": "pr",
        "feeds": {
            "gas": {"t": "30 C", "p": "20 bar", "flow": 100, "composition": {
                "methane": 0.85, "propane": 0.1, "n-butane": "rest"}},
            "makeup": {"t": "30 C", "p": "20 bar", "flow": 0.3, "composition": {"n-dodecane": 1}},
        },
        "units": {
            "mixer": {"kind": "mixer", "in": ["makeup", "lean"], "out": ["oil"]},
            "absorber": {"kind": "column", "in": ["oil", "gas"], "out": ["dry", "rich"], "stages": 10, "feeds": [1, 10],
                         "pressure": "20 bar", "condenser": "none", "reboiler": false},
            "valve": {"kind": "valve", "in": ["rich"], "out": ["flashed"], "outlet-pressure": "3 bar"},
            "exchanger": {"kind": "heat-exchanger", "in": ["hot-oil", "flashed"], "out": ["warm-oil", "warm"],
                          "approach": "10 K"},
            "stripper": {"kind": "column", "in": ["warm"], "out": ["lpg", "stripped"], "stages": 10, "feeds": [4],
                         "pressure": "2.5 bar", "condenser": "partial", "specs": [
                {"reflux-ratio": 0.5}, {"recovery": {"compound": "n-butane", "in": "distillate", "value": 0.98}}]},
            "pump": {"kind": "pump", "in": ["stripped"], "out": ["hot-oil"], "outlet-pressure": "21 bar",
                     "efficiency": 0.7},
            "cooler": {"kind": "heater", "in": ["warm-oil"], "out": ["lean"], "outlet-temperature": "30 C"},
        },
        "specs": [{"vary": "feeds.makeup.flow", "from": 1e-4, "to": 1, "until": "streams.oil.flow", "equals": 60}],
    }))
    .unwrap();
    near(&solution, "streams.oil.flow", 60.0, 1e-6);
    // The makeup is what leaves with the gas and the light ends.
    let lost =
        "streams.makeup.flow - streams.dry.flows.n-dodecane - streams.lpg.flows.n-dodecane + 1";
    near(&solution, lost, 1.0, 1e-6);
}

/// A recycle through a column that ends up with nothing to do, as the drum before it makes no liquid. All the feed at
/// once, for a first guess, would be more than the column can part.
#[test]
fn a_column_in_a_recycle_that_runs_dry_solves() {
    let solution = solve(&json!({
        "compounds": ["hydrogen", "methane", "benzene", "toluene"], "model": "pr",
        "feeds": {"feed": {"t": 449, "p": 1.05e6, "flow": 233, "composition": {
            "hydrogen": "rest", "methane": 0.18, "benzene": 0.32, "toluene": 0.1}}},
        "units": {
            "mixer": {"kind": "mixer", "in": ["feed", "back"], "out": ["mixed"]},
            "drum": {"kind": "flash", "in": ["mixed"], "out": ["vapor", "liquid"], "temperature": 521, "pressure-drop": 0},
            "column": {"kind": "column", "in": ["liquid"], "out": ["top", "bottom"], "stages": 10, "feeds": [9],
                       "pressure": 1.05e6, "condenser": "total",
                       "specs": [{"reflux-ratio": 1.8}, {"distillate-share": 0.54}]},
            "a-splitter": {"kind": "splitter", "in": ["top"], "out": ["back", "product"], "ratios": [0.3]},
        },
    }))
    .unwrap();
    near(&solution, "streams.vapor.flow", 233.0, 1e-9);
    near(&solution, "streams.top.flow", 0.0, 0.0);
}
