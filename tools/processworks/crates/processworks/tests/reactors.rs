//! Reactions and reactors against published equilibria, against scipy 1.18.1 with `thermo` 0.6.1 (Python: other solvers
//! on another implementation of the same equation of state, given the same constants), and against their balances.

mod gases;

use gases::{near, pr, reported, run, stream, unbalanced};
use processworks::reactions::atoms;
use processworks::units::parse;
use processworks::{Compound, Model};
use serde_json::{Value, json};

const REFORMING: [&str; 5] = [
    "methane",
    "water",
    "carbon monoxide",
    "carbon dioxide",
    "hydrogen",
];

fn reforming() -> Value {
    json!({"stoichiometry": {"methane": -1, "water": -1, "carbon monoxide": 1, "hydrogen": 3}})
}

fn shift() -> Value {
    json!({"stoichiometry": {"carbon monoxide": -1, "water": -1, "carbon dioxide": 1, "hydrogen": 1}})
}

fn synthesis() -> Value {
    json!({"stoichiometry": {"nitrogen": -1, "hydrogen": -3, "ammonia": 2}})
}

#[test]
fn formulas_are_read() {
    let count = |f: &str, e: &str| atoms(f).unwrap()[e];
    assert_eq!(
        (
            count("C2H6O", "H"),
            count("CH3OH", "H"),
            count("Ca(OH)2", "O")
        ),
        (6.0, 4.0, 2.0)
    );
    assert_eq!(
        (
            count("CuSO4", "Cu"),
            count("Al2(SO4)3", "O"),
            count("(NH4)2CO3", "H")
        ),
        (1.0, 12.0, 8.0)
    );
    for bad in ["", "h2o", "H2O)", "(H2O", "H2+", "2", "H1.2.3", "Ä"] {
        assert!(atoms(bad).is_err(), "{bad}");
    }
}

#[test]
fn ammonia_is_near_the_measured_equilibrium() {
    // Mole percent of ammonia measured by Larson and Dodge (J. Am. Chem. Soc. 45, 1923, 2918) and Larson (46, 1924,
    // 367) from nitrogen and three times the hydrogen; and what scipy makes of the same equation of state.
    let m = pr(&["nitrogen", "hydrogen", "ammonia"]);
    for (celsius, atm, measured, scipy) in [
        (400.0, 10.0, 3.85, 4.131_105_264),
        (400.0, 100.0, 24.91, 26.277_778_23),
        (450.0, 100.0, 16.36, 17.017_167_21),
        (450.0, 300.0, 35.5, 35.643_194_39),
    ] {
        let feed = [stream(
            &m,
            4.0,
            celsius + 273.15,
            atm * 101_325.0,
            &[0.25, 0.75, 0.0],
        )];
        for (kind, settings) in [
            (
                "equilibrium-reactor",
                json!({"reactions": [synthesis()], "operation": "isothermal"}),
            ),
            (
                "gibbs-reactor",
                json!({"operation": "isothermal", "phases": "vapor"}),
            ),
        ] {
            let out = run(&m, kind, settings, &feed, 1).unwrap();
            let percent = 100.0 * out.outlets[0].z()[2];
            near(percent, scipy, 1e-7);
            // 0.3 kJ/mol, which is what tables differ by for ammonia, is 6 % of the equilibrium constant.
            near(percent, measured, 0.075);
            assert_eq!(unbalanced(&m, &feed, &out), None);
        }
    }
}

#[test]
fn steam_reforming_matches_scipy_both_ways() {
    let m = pr(&REFORMING);
    let feed = [stream(&m, 4.0, 1000.0, 20e5, &[0.25, 0.75, 0.0, 0.0, 0.0])];
    let want = [
        0.457_824_911_9,
        2.128_296_534,
        0.212_646_710_6,
        0.329_528_377_6,
        1.956_053_642,
    ];
    let both = json!({"reactions": [reforming(), shift()], "operation": "isothermal"});
    let by_reactions = run(&m, "equilibrium-reactor", both, &feed, 1).unwrap();
    let by_atoms = run(
        &m,
        "gibbs-reactor",
        json!({"operation": "isothermal"}),
        &feed,
        1,
    )
    .unwrap();
    for out in [&by_reactions, &by_atoms] {
        for (got, want) in out.outlets[0].moles().zip(want) {
            near(got, want, 1e-7);
        }
        // Endothermic: the heat is what the reactions take, for the gases hardly deviate.
        assert!(out.released < 0.0 && out.heat > 0.0);
        assert_eq!(unbalanced(&m, &feed, out), None);
    }
    near(by_atoms.released, by_reactions.released, 1e-7);
    // 206.1 kJ/mol for reforming and -41.1 for the shift, by the usual tables.
    let extents = by_reactions.report["extents_mol_s"].as_array().unwrap();
    let (a, b) = (extents[0].as_f64().unwrap(), extents[1].as_f64().unwrap());
    near(by_reactions.released, -206.1e3 * a + 41.1e3 * b, 3e-3);
}

#[test]
fn a_given_constant_and_an_approach_are_obeyed() {
    let m = pr(&REFORMING);
    let feed = [stream(&m, 2.0, 700.0, 1e5, &[0.0, 0.5, 0.5, 0.0, 0.0])];
    // Moe's fit for the shift (1962), ln K = 4577.8/T - 4.33: from equal amounts x/(1 - x) = sqrt K.
    let quotient = |settings: Value| {
        let s = json!({"reactions": [settings], "operation": "isothermal"});
        let out = run(&m, "equilibrium-reactor", s, &feed, 1).unwrap();
        let z = out.outlets[0].z().to_vec();
        z[3] * z[4] / (z[1] * z[2])
    };
    let mut moe = shift();
    moe["ln-k"] = json!([-4.33, 4577.8, 0, 0, 0]);
    near(
        quotient(moe.clone()),
        (4577.8f64 / 700.0 - 4.33).exp(),
        1e-2,
    );
    // The compounds' own Gibbs energies agree with the fit to a few percent.
    near(quotient(shift()), quotient(moe.clone()), 0.06);
    moe["temperature-approach"] = json!(50);
    near(quotient(moe), (4577.8f64 / 750.0 - 4.33).exp(), 1e-2);
}

#[test]
fn an_adiabatic_converter_matches_scipy() {
    let m = pr(&["nitrogen", "hydrogen", "ammonia"]);
    let feed = [stream(&m, 4.0, 673.15, 100e5, &[0.25, 0.75, 0.0])];
    let settings = json!({"reactions": [synthesis()], "operation": "adiabatic"});
    let out = run(&m, "equilibrium-reactor", settings, &feed, 1).unwrap();
    near(out.outlets[0].t(), 807.148_777_4, 1e-7);
    near(
        out.report["extents_mol_s"][0].as_f64().unwrap(),
        0.148_852_577,
        1e-6,
    );
    assert_eq!((out.heat, unbalanced(&m, &feed, &out)), (0.0, None));
    // Cooling moves it on.
    let cooled = run(&m, "gibbs-reactor", json!({"duty": "-20 kW"}), &feed, 1).unwrap();
    assert!(cooled.released > out.released && cooled.heat == -20e3);
}

#[test]
fn a_product_that_condenses_pulls_the_reaction_on() {
    // Methanol from carbon dioxide at 440 K and 150 bar ends as a liquid; as a gas alone it would stop far earlier.
    let m = pr(&["carbon dioxide", "hydrogen", "methanol", "water"]);
    let feed = [stream(&m, 4.0, 440.0, 150e5, &[0.25, 0.75, 0.0, 0.0])];
    let settings = json!({"reactions": [{"stoichiometry": {"CO2": -1, "H2": -3, "methanol": 1, "water": 1}}], "operation": "isothermal"});
    let out = run(&m, "equilibrium-reactor", settings.clone(), &feed, 1).unwrap();
    near(
        out.report["extents_mol_s"][0].as_f64().unwrap(),
        0.993_917_001,
        1e-6,
    );
    assert_eq!(out.outlets[0].state.vapor_fraction(), 0.0);
    assert_eq!(unbalanced(&m, &feed, &out), None);
    let mut gas = settings;
    gas["phases"] = json!("vapor");
    let thin = [stream(&m, 4.0, 440.0, 40e5, &[0.25, 0.75, 0.0, 0.0])];
    let gas = run(&m, "equilibrium-reactor", gas, &thin, 1).unwrap();
    assert!(gas.report["extents_mol_s"][0].as_f64().unwrap() < 0.95);
}

fn cracking() -> Value {
    json!([{
        "stoichiometry": {"ammonia": -2, "nitrogen": 1, "hydrogen": 3},
        "basis": "concentration",
        "forward": {"constant": 3e8, "activation-energy": "150 kJ/mol", "orders": {"ammonia": 0.9}}
    }])
}

#[test]
fn kinetic_reactors_match_scipy() {
    let m = pr(&["nitrogen", "hydrogen", "ammonia"]);
    let feed = [stream(&m, 2.0, 900.0, 5e5, &[0.25, 0.0, 0.75])];
    let settings = json!({"volume": "50 L", "reactions": cracking(), "operation": "adiabatic"});
    let tube = run(&m, "pfr", settings.clone(), &feed, 1).unwrap();
    near(
        tube.report["extents_mol_s"][0].as_f64().unwrap(),
        0.115_484_863,
        1e-6,
    );
    near(tube.outlets[0].t(), 768.707_799_6, 1e-6);
    let tank = run(&m, "cstr", settings, &feed, 1).unwrap();
    near(
        tank.report["extents_mol_s"][0].as_f64().unwrap(),
        0.084_574_669_78,
        1e-7,
    );
    near(tank.outlets[0].t(), 804.071_808_1, 1e-7);
    for out in [&tube, &tank] {
        assert_eq!(unbalanced(&m, &feed, out), None);
    }
    // Its own volume over the flow out.
    let volume = tank.outlets[0].flow * tank.outlets[0].state.v();
    near(reported(&tank, "residence_time_s"), 0.05 / volume, 1e-12);
}

#[test]
fn langmuir_hinshelwood_matches_scipy_and_ends_at_equilibrium() {
    let m = pr(&["carbon monoxide", "water", "carbon dioxide", "hydrogen"]);
    let feed = [stream(&m, 3.6, 700.0, 10e5, &[1.0, 2.0, 0.1, 0.5])];
    let mut reaction = shift();
    reaction["basis"] = json!("partial-pressure");
    reaction["reversible"] = json!(true);
    reaction["forward"] =
        json!({"constant": 2e-9, "activation-energy": "20 kJ/mol", "orders": {"CO": 1, "H2O": 1}});
    reaction["inhibition"] = json!([{"constant": 3e-6, "orders": {"carbon monoxide": 1}}]);
    reaction["inhibition-exponent"] = json!(2);
    let extent = |volume: f64| {
        let s =
            json!({"volume": volume, "reactions": [reaction.clone()], "operation": "isothermal"});
        let out = run(&m, "pfr", s, &feed, 1).unwrap();
        out.report["extents_mol_s"][0].as_f64().unwrap()
    };
    near(extent(0.3), 0.624_456_310_1, 1e-6);
    near(extent(1e4), 0.872_806_484_7, 1e-6);
    let s = json!({"reactions": [shift()], "operation": "isothermal"});
    let end = run(&m, "equilibrium-reactor", s, &feed, 1).unwrap();
    near(
        end.report["extents_mol_s"][0].as_f64().unwrap(),
        0.872_806_484_7,
        1e-7,
    );
}

#[test]
fn a_packed_bed_loses_pressure_by_ergun() {
    // A hand calculation: nitrogen at 400 K, a reaction that hardly goes.
    let m = pr(&["nitrogen", "hydrogen", "ammonia"]);
    let feed = [stream(&m, 5.0, 400.0, 10e5, &[1.0, 0.0, 0.0])];
    let settings = json!({"length": 2, "diameter": 0.1, "tubes": 4, "operation": "isothermal", "reactions": cracking(),
                          "packing": {"particle-diameter": "3 mm", "void-fraction": 0.4}});
    let out = run(&m, "pfr", settings, &feed, 1).unwrap();
    let area = std::f64::consts::PI * 0.01;
    let state = &feed[0].state;
    let mu = processworks::transport::viscosity(&m, 400.0, &state.phases[0]).unwrap();
    let g = 5.0 * 0.028_013_4 / area;
    let rho = 0.028_013_4 / state.v();
    let per_metre = g / (rho * 0.003) * 0.6 / 0.064 * (150.0 * 0.6 * mu / 0.003 + 1.75 * g);
    // Density in proportion to pressure, so the square of the pressure falls in a straight line.
    let want = (10e5f64.powi(2) - 2.0 * per_metre * 2.0 * 10e5).sqrt();
    near(10e5 - out.outlets[0].p(), 10e5 - want, 2e-3);
}

#[test]
fn a_reaction_stops_when_something_runs_out() {
    // Order zero, and far more volume than it needs.
    let m = pr(&["nitrogen", "hydrogen", "ammonia"]);
    let feed = [stream(&m, 1.0, 700.0, 1e5, &[0.0, 0.0, 1.0])];
    let mut reactions = cracking();
    reactions[0]["forward"] = json!({"constant": 1.0, "orders": {}});
    for kind in ["pfr", "cstr"] {
        let settings =
            json!({"volume": 50, "reactions": reactions.clone(), "outlet-temperature": 800});
        let out = run(&m, kind, settings, &feed, 1).unwrap();
        near(
            out.report["conversion"]["ammonia"].as_f64().unwrap(),
            1.0,
            1e-5,
        );
        near(out.outlets[0].t(), 800.0, 1e-12);
        assert_eq!(unbalanced(&m, &feed, &out), None);
    }
}

#[test]
fn a_stirred_reactor_ignites_only_when_it_must() {
    // Methanol from a cold feed, adiabatic: two steady states over a range of volumes. Started full of feed, it stays
    // at the slow one until there is none, and then jumps.
    let m = pr(&["carbon monoxide", "hydrogen", "methanol"]);
    let feed = [stream(&m, 1.0, 450.0, 20e5, &[0.3, 0.7, 0.0])];
    let conversion = |volume: f64| {
        let settings = json!({"volume": volume, "operation": "adiabatic", "reactions": [{
            "stoichiometry": {"carbon monoxide": -1, "hydrogen": -2, "methanol": 1},
            "basis": "concentration",
            "forward": {"constant": 1e7, "activation-energy": "100 kJ/mol", "orders": {"carbon monoxide": 1}}
        }]});
        let out = run(&m, "cstr", settings, &feed, 1).unwrap();
        out.report["conversion"]
            .get("carbon monoxide")
            .map_or(0.0, |x| x.as_f64().unwrap())
    };
    let all: Vec<f64> = (0..60)
        .map(|i| conversion(0.001 * 1.25f64.powi(i)))
        .collect();
    assert!(all.windows(2).all(|w| w[1] > w[0]), "{all:?}");
    let jump = all
        .windows(2)
        .position(|w| w[1] - w[0] > 0.5)
        .expect("a jump");
    assert!(all[jump] < 0.2 && all[jump + 1] > 0.8, "{all:?}");
}

#[test]
fn conversions_apply_in_turn() {
    let m = pr(&REFORMING);
    let feed = [
        stream(&m, 1.0, 900.0, 20e5, &[1.0, 0.0, 0.0, 0.0, 0.0]),
        stream(&m, 3.0, 900.0, 21e5, &[0.0, 1.0, 0.0, 0.0, 0.0]),
    ];
    let mut first = reforming();
    first["compound"] = json!("methane");
    first["conversion"] = json!(0.8);
    let mut second = shift();
    second["compound"] = json!("carbon monoxide");
    second["conversion"] = json!(0.5);
    let settings = json!({"reactions": [first.clone(), second], "outlet-temperature": 1000, "pressure-drop": "1 bar"});
    let out = run(&m, "conversion-reactor", settings, &feed, 1).unwrap();
    for (got, want) in out.outlets[0].moles().zip([0.2, 1.8, 0.4, 0.4, 2.8]) {
        near(got, want, 1e-12);
    }
    near(out.outlets[0].p(), 19e5, 1e-12);
    assert_eq!(unbalanced(&m, &feed, &out), None);
    // Its own heat of reaction replaces that of the compounds.
    first["heat-of-reaction"] = json!("200 kJ/mol");
    let settings = json!({"reactions": [first.clone()], "operation": "adiabatic"});
    let own = run(&m, "conversion-reactor", settings, &feed, 1).unwrap();
    near(own.released, -160e3, 1e-12);
    // Without steam enough it can't be.
    let dry = [feed[0].clone()];
    let settings = json!({"reactions": [first], "operation": "adiabatic"});
    let error = run(&m, "conversion-reactor", settings, &dry, 1)
        .unwrap_err()
        .to_string();
    assert!(error.contains("not enough water"), "{error}");
}

#[test]
fn what_is_not_there_does_no_harm() {
    let m = pr(&[
        "methane",
        "water",
        "carbon monoxide",
        "carbon dioxide",
        "hydrogen",
        "nitrogen",
        "ammonia",
    ]);
    let kinetic = {
        let mut r = shift();
        r["basis"] = json!("concentration");
        r["forward"] = json!({"constant": 1e-3, "orders": {"carbon monoxide": 1, "water": 0.5}});
        json!([r])
    };
    let mut fixed = shift();
    fixed["compound"] = json!("carbon monoxide");
    fixed["conversion"] = json!(0.5);
    let kinds = [
        ("gibbs-reactor", json!({"operation": "adiabatic"})),
        (
            "equilibrium-reactor",
            json!({"operation": "adiabatic", "reactions": [shift(), synthesis()]}),
        ),
        (
            "conversion-reactor",
            json!({"operation": "adiabatic", "reactions": [fixed]}),
        ),
        (
            "cstr",
            json!({"operation": "adiabatic", "volume": 1, "reactions": kinetic.clone()}),
        ),
        (
            "pfr",
            json!({"operation": "adiabatic", "volume": 1, "reactions": kinetic}),
        ),
    ];
    // Nothing that reacts, only part of it, or no flow at all.
    let feeds = [
        (1.0, [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        (1.0, [0.0, 0.0, 0.5, 0.0, 0.0, 0.5, 0.0]),
        (1.0, [0.0, 0.3, 0.0, 0.0, 0.0, 0.0, 0.7]),
        (0.0, [0.1, 0.5, 0.1, 0.1, 0.1, 0.05, 0.05]),
    ];
    for (kind, settings) in &kinds {
        for (flow, z) in feeds {
            // A conversion without the other reactant is an error, as it should be.
            if *kind == "conversion-reactor" && z[1] == 0.0 && z[2] > 0.0 {
                continue;
            }
            let feed = [stream(&m, flow, 700.0, 1e6, &z)];
            let out = run(&m, kind, settings.clone(), &feed, 1)
                .unwrap_or_else(|e| panic!("{kind} {z:?}: {e}"));
            assert_eq!(unbalanced(&m, &feed, &out), None, "{kind} {z:?}");
            assert!(out.outlets[0].moles().all(|m| m >= 0.0));
        }
    }
    // Carbon monoxide and nitrogen without hydrogen: no methane, no water.
    let feed = [stream(&m, 1.0, 700.0, 1e6, &feeds[1].1)];
    let out = run(
        &m,
        "gibbs-reactor",
        json!({"operation": "isothermal"}),
        &feed,
        1,
    )
    .unwrap();
    assert_eq!(out.outlets[0].z()[0], 0.0);
}

/// A small generator, so that the states are the same everywhere.
fn random(seed: &mut u64) -> f64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 11) as f64 / (1u64 << 53) as f64
}

#[test]
fn every_reactor_balances_at_random_states() {
    let names = [
        "methane",
        "water",
        "carbon monoxide",
        "carbon dioxide",
        "hydrogen",
        "nitrogen",
        "ammonia",
        "methanol",
    ];
    let m = pr(&names);
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    let mut failed = Vec::new();
    let rate = |mut r: Value, k: f64, e: f64, orders: Value, reversible: bool| {
        r["basis"] = json!("partial-pressure");
        r["phase"] = json!("vapor");
        r["forward"] = json!({"constant": k, "activation-energy": e, "orders": orders});
        r["reversible"] = json!(reversible);
        r
    };
    let methanol = json!({"stoichiometry": {"carbon monoxide": -1, "hydrogen": -2, "methanol": 1}});
    let mut solved = [0; 5];
    for turn in 0..200 {
        let mut r = || random(&mut seed);
        let z: Vec<f64> = (0..8).map(|_| (r() * 1.5 - 0.5).max(0.0)).collect();
        if z.iter().sum::<f64>() == 0.0 {
            continue;
        }
        let t = 450.0 + 550.0 * r();
        let feed = [stream(
            &m,
            0.1 + 10.0 * r(),
            t,
            (11.0 + 5.0 * r()).exp(),
            &z,
        )];
        let (a, b) = (r(), r());
        let mut settings = match turn % 5 {
            0 => json!({}),
            1 => json!({"reactions": [reforming(), shift(), synthesis(), methanol.clone()]}),
            2 => {
                let mut first = shift();
                first["compound"] = json!("water");
                first["conversion"] = json!(if feed[0].z()[2] > feed[0].z()[1] {
                    a
                } else {
                    0.0
                });
                json!({"reactions": [first]})
            }
            _ => json!({"volume": 0.01 + 10.0 * a, "reactions": [
                rate(shift(), 1e-6, 40e3, json!({"CO": 1, "water": 1}), true),
                rate(synthesis(), 1e-8, 50e3, json!({"nitrogen": 1, "hydrogen": 0.5}), true),
                rate(methanol.clone(), 1e-3, 90e3, json!({"CO": 0.5, "hydrogen": 0.7}), false),
            ]}),
        };
        match turn / 5 % 3 {
            0 => settings["operation"] = json!("adiabatic"),
            1 => settings["outlet-temperature"] = json!(450.0 + 500.0 * b),
            _ => settings["duty"] = json!(feed[0].flow * 1e4 * (b - 0.5)),
        }
        let kind = [
            "gibbs-reactor",
            "equilibrium-reactor",
            "conversion-reactor",
            "cstr",
            "pfr",
        ][turn % 5];
        match run(&m, kind, settings.clone(), &feed, 1) {
            Ok(out) => match unbalanced(&m, &feed, &out) {
                None => solved[turn % 5] += 1,
                Some(gap) => failed.push(format!("{kind}: {gap}")),
            },
            Err(e) => failed.push(format!(
                "{kind} {t} K {} Pa {:?} {e}",
                feed[0].p(),
                feed[0].z()
            )),
        }
    }
    println!("solved {solved:?} of 40 each");
    assert!(failed.is_empty(), "{} {failed:#?}", failed.len());
}

#[test]
fn bad_reactions_are_errors_that_say_why() {
    let mut nameless = gases::compound("hydrogen");
    nameless.name = "mystery".into();
    nameless.formula = String::new();
    let mut heatless = gases::compound("methanol");
    heatless.h_formation = None;
    let known: Vec<Compound> = REFORMING.iter().map(|n| gases::compound(n)).collect();
    let all = [known, vec![nameless, heatless]].concat();
    let m = processworks::models::cubic::Cubic::new(processworks::models::cubic::Kind::Pr, all)
        .unwrap();
    let refuse = |kind: &str, settings: Value, says: &str| {
        let error = parse(kind, settings, &m as &dyn Model)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(error.contains(says), "wanted {says}, got {error:?}");
    };
    let one = |stoichiometry: Value| json!({"operation": "adiabatic", "reactions": [{"stoichiometry": stoichiometry}]});
    let kind = "equilibrium-reactor";
    refuse(
        kind,
        one(json!({"methane": -1, "hydrogen": 2})),
        "doesn't balance: 1 atoms of C go in and 0 come out",
    );
    refuse(
        kind,
        one(json!({"methane": -1, "unobtainium": 2})),
        "unobtainium",
    );
    refuse(kind, one(json!({"methane": 1, "hydrogen": 2})), "used up");
    refuse(
        kind,
        one(json!({"hydrogen": -1, "mystery": 1})),
        "mystery has no data for its formula",
    );
    let methanol = json!({"carbon monoxide": -1, "hydrogen": -2, "methanol": 1});
    refuse(
        kind,
        one(methanol.clone()),
        "methanol has no data for its enthalpy of formation",
    );
    refuse(
        kind,
        json!({"operation": "adiabatic", "reactions": []}),
        "empty",
    );
    refuse(
        kind,
        json!({"operation": "adiabatic", "reactions": [shift(), shift()]}),
        "sum of the others",
    );
    refuse(kind, json!({"reactions": [shift()]}), "operation");
    refuse(
        "gibbs-reactor",
        json!({"operation": "adiabatic"}),
        "mystery",
    );
    refuse(
        "gibbs-reactor",
        json!({"operation": "adiabatic", "inert": ["mystery"]}),
        "methanol",
    );
    let mut r = shift();
    r["basis"] = json!("concentration");
    r["forward"] = json!({"constant": -1, "orders": {}});
    refuse(
        "cstr",
        json!({"operation": "adiabatic", "volume": 1, "reactions": [r.clone()]}),
        "negative",
    );
    r["forward"]["constant"] = json!(1);
    refuse(
        "pfr",
        json!({"operation": "adiabatic", "volume": 1, "length": 1, "reactions": [r.clone()]}),
        "either volume",
    );
    r["reversible"] = json!(true);
    r["reverse"] = r["forward"].clone();
    refuse(
        "pfr",
        json!({"operation": "adiabatic", "volume": 1, "reactions": [r]}),
        "not both",
    );
}
