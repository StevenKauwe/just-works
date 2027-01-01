//! Gas hydrates against measurements, all from papers that are open to read, by their PMC number.

use processworks::hydrates::{self, Brine, Structure};
use processworks::{Flowsheet, Model, compounds, models};
use serde_json::json;
use std::sync::Arc;

/// K and MPa.
type Point = (f64, f64);
/// And within how many K.
type Close = (Point, f64);
type Points<'a> = &'a [Point];

fn model(kind: &str, names: &[&str]) -> Arc<dyn Model> {
    let found = names.iter().map(|n| compounds::find(n).unwrap()).collect();
    models::build(kind, found, Default::default()).unwrap()
}

/// How far off the temperatures are at points of K and MPa, at most.
fn off(m: &dyn Model, z: &[f64], brine: Option<Brine>, points: Points) -> f64 {
    points.iter().fold(0.0, |worst, &(t, p)| {
        let found = hydrates::temperature(m, p * 1e6, z, brine)
            .unwrap()
            .unwrap();
        // The pressure at that temperature is the same line.
        let back = hydrates::pressure(m, found.t, z, brine).unwrap().unwrap();
        assert!((back.p / 1e6 / p - 1.0).abs() < 1e-5, "{} for {p}", back.p);
        assert!((5.0..25.0).contains(&found.hydration), "{found:?}");
        f64::max(worst, (found.t - t).abs())
    })
}

#[test]
fn pure_gases_form_hydrates_where_they_do() {
    // Methane: PMC9876827 and PMC7655815, which are open to read.
    let methane = [
        (277.25, 3.87),
        (279.26, 4.77),
        (281.15, 5.76),
        (282.62, 6.77),
        (283.87, 7.78),
        (285.01, 8.84),
        (285.85, 9.66),
        (287.12, 11.40),
    ];
    // Carbon dioxide: PMC9535651 and PMC12756754. Its constants are fitted to others, of PMC9142623.
    let dioxide = [
        (272.60, 1.1703),
        (273.60, 1.2861),
        (274.70, 1.4084),
        (275.90, 1.5963),
        (276.80, 1.7662),
        (277.90, 2.0493),
        (278.80, 2.3480),
        (279.60, 2.6281),
        (280.40, 2.9301),
        (281.40, 3.4222),
        (282.30, 3.8481),
        (277.32, 1.93),
        (278.76, 2.30),
        (280.74, 2.94),
        (281.59, 3.37),
        (282.87, 3.89),
    ];
    // Hydrogen sulfide: PMC8190900, table 1.
    let sulfide = [
        (276.35, 0.1303),
        (280.55, 0.2034),
        (286.55, 0.3730),
        (291.45, 0.6240),
        (295.15, 0.9349),
        (297.45, 1.2314),
        (299.45, 1.5134),
        (302.75, 2.2263),
    ];
    // And from the abstract of J. Chem. Thermodyn. S0021961413002711.
    let cold = [(244.05, 7.151), (266.55, 12.613)];
    // Nitrogen: table I-1 of the dissertation ir.library.osaka-u.ac.jp 25262.
    let nitrogen = [
        (285.63, 55.0),
        (287.87, 69.0),
        (289.47, 78.0),
        (290.80, 88.0),
    ];
    // Ethane, propane and isobutane: the ends of what PMC6607286 gathers.
    let cases: [(&str, Points, Structure, [f64; 3]); 8] = [
        ("methane", &methane, Structure::One, [0.36, 0.68, 0.47]),
        (
            "carbon dioxide",
            &dioxide,
            Structure::One,
            [0.58, 0.36, 0.80],
        ),
        (
            "hydrogen sulfide",
            &sulfide,
            Structure::One,
            [1.02, 0.83, 0.50],
        ),
        ("nitrogen", &nitrogen, Structure::One, [0.21, 2.74, 1.16]),
        ("nitrogen", &cold, Structure::One, [6.33, 4.73, 4.85]),
        (
            "ethane",
            &[(273.4, 0.545), (287.0, 3.054)],
            Structure::One,
            [0.58, 0.54, 0.57],
        ),
        (
            "propane",
            &[(273.2, 0.165), (278.0, 0.472)],
            Structure::Two,
            [0.14, 0.17, 0.12],
        ),
        (
            "isobutane",
            &[(273.2, 0.11), (275.1, 0.167)],
            Structure::Two,
            [0.44, 0.43, 0.45],
        ),
    ];
    for (gas, points, structure, within) in cases {
        for (kind, within) in ["srk", "pr", "cpa"].into_iter().zip(within) {
            if within.is_nan() {
                continue;
            }
            let m = model(kind, &["water", gas]);
            let worst = off(&*m, &[0.6, 0.4], None, points);
            println!("{gas} {kind}: {worst:.2}");
            assert!(worst < within, "{gas} {kind}: {worst}");
            let one = hydrates::temperature(&*m, points[0].1 * 1e6, &[0.6, 0.4], None)
                .unwrap()
                .unwrap();
            assert_eq!(one.structure, structure, "{gas}");
            // Nitrogen's structure is wrong, and it says so.
            let says = one.unchecked.join("; ");
            assert_eq!(
                says.contains("forms structure II"),
                gas == "nitrogen",
                "{says}"
            );
            assert_eq!(
                one.unchecked.len(),
                usize::from(gas == "nitrogen"),
                "{says}"
            );
        }
    }
}

/// Methane over solutions of so much of the mass (PMC9876827), and brines (PMC7655815 and PMC11313989).
#[test]
fn inhibitors_do_as_much_as_they_do() {
    let solution = |mass: f64, w: f64| {
        let (a, b) = (w / mass, (1.0 - w) / 18.015);
        [0.9 * b / (a + b), 0.1, 0.9 * a / (a + b)]
    };
    let cases: [(&str, f64, &[Close]); 3] = [
        (
            "ethylene glycol",
            62.07,
            &[
                ((279.21, 5.99), 0.51),
                ((276.10, 6.04), 0.37),
                ((272.10, 5.97), 0.37),
                ((266.50, 5.96), 0.22),
                ((259.21, 5.98), 0.91),
            ],
        ),
        (
            "diethylene glycol",
            106.12,
            &[
                ((280.14, 5.99), 0.49),
                ((278.00, 5.94), 0.29),
                ((275.16, 5.87), 0.14),
                ((271.20, 5.84), 1.17),
            ],
        ),
        (
            "methanol",
            32.04,
            &[
                ((277.01, 5.99), 0.09),
                ((271.63, 5.99), 0.84),
                ((265.00, 5.94), 2.53),
            ],
        ),
    ];
    for (name, mass, points) in cases {
        let m = model("cpa", &["water", "methane", name]);
        for (w, &(point, within)) in [0.1, 0.2, 0.3, 0.4, 0.5].into_iter().zip(points) {
            let worst = off(&*m, &solution(mass, w), None, &[point]);
            println!("{name} {w}: {worst:.2}");
            assert!(worst < within, "{name} {w}: {worst}");
        }
    }
    let m = model("srk", &["water", "methane"]);
    // The last ones by percent of the moles: 1 and 3 % of common salt, 3 % of potassium chloride.
    let by_mole = |x: f64, mass: f64| x * mass / (x * mass + (1.0 - x) * 18.015);
    for (salt, w, points) in [
        (
            "NaCl",
            0.05,
            [(279.69, 5.97), (281.91, 7.81), (285.22, 11.16)],
        ),
        (
            "NaCl",
            by_mole(0.01, 58.44),
            [(274.15, 3.21), (278.15, 4.92), (282.15, 7.52)],
        ),
        (
            "NaCl",
            by_mole(0.03, 58.44),
            [(274.15, 4.58), (278.15, 6.71), (282.15, 10.71)],
        ),
        (
            "KCl",
            by_mole(0.01, 74.55),
            [(274.15, 3.17), (278.15, 4.85), (282.15, 7.34)],
        ),
        (
            "KCl",
            by_mole(0.03, 74.55),
            [(274.15, 4.18), (278.15, 6.31), (282.15, 10.01)],
        ),
    ] {
        let brine = Brine::new(salt, w).unwrap();
        let worst = off(&*m, &[0.8, 0.2], Some(brine), &points);
        println!("{salt} {w:.3}: {worst:.2}");
        assert!(worst < 0.61, "{salt} {w}: {worst}");
    }
}

/// Mixed gases by percent of the moles. Sour gas: PMC12698707, as are the ones of methane, carbon dioxide and nitrogen. Natural
/// gas: Petroleum Science 23, 2248 (2026), read off its figures to 0.1 K; its hydrates form up to 2.7 K warmer than is
/// foretold, the unsafe side.
#[test]
fn mixed_gases_form_hydrates_near_where_they_do() {
    let sour = ["methane", "carbon dioxide", "hydrogen sulfide"];
    let lean = ["methane", "carbon dioxide", "nitrogen"];
    let natural = [
        "methane",
        "ethane",
        "propane",
        "carbon dioxide",
        "nitrogen",
        "isobutane",
        "n-butane",
        "isopentane",
    ];
    // The gases, their shares, what was measured, and how far off srk, pr and cpa may be: what they are, to 0.01 K.
    type Mixed<'a> = (&'a [&'a str], &'a [f64], Points<'a>, [[f64; 2]; 3]);
    let cases: [Mixed; 10] = [
        (
            &sour,
            &[0.8765, 0.0740, 0.0495],
            &[
                (277.2, 1.58),
                (280.2, 2.352),
                (282.2, 3.126),
                (284.2, 3.964),
                (286.2, 5.121),
            ],
            [[-0.86, 0.88], [-0.97, 0.54], [-1.25, 0.06]],
        ),
        (
            &sour,
            &[0.8245, 0.1077, 0.0678],
            &[(278.2, 1.385), (280.2, 1.815), (282.2, 2.265)],
            [[-1.11, -0.50], [-1.21, -0.67], [-1.51, -1.05]],
        ),
        (
            &sour,
            &[0.8291, 0.0716, 0.0993],
            &[(278.2, 1.192), (282.2, 1.932)],
            [[-0.32, 0.30], [-0.42, 0.14], [-0.71, -0.23]],
        ),
        (
            &sour,
            &[0.7771, 0.0731, 0.1498],
            &[(277.2, 0.646), (280.2, 1.02), (283.2, 1.428)],
            [[-2.24, -0.54], [-2.29, -0.66], [-2.51, -1.00]],
        ),
        (
            &sour,
            &[0.7548, 0.0681, 0.1771],
            &[(282.2, 0.95)],
            [[-2.17, -2.15], [-2.25, -2.23], [-2.53, -2.51]],
        ),
        (
            &lean,
            &[0.2000, 0.2000, 0.6000],
            &[(278.9, 7.8), (280.7, 9.67), (282.0, 11.41)],
            [[1.49, 1.69], [0.90, 1.25], [0.75, 1.11]],
        ),
        (
            &lean,
            &[1.0, 1.0, 1.0],
            &[
                (275.0, 3.05),
                (277.4, 3.99),
                (279.6, 5.1),
                (280.7, 5.88),
                (281.9, 6.76),
            ],
            [[0.87, 1.03], [0.48, 0.84], [0.15, 0.63]],
        ),
        (
            &lean[..2],
            &[1.0, 1.0],
            &[
                (274.5, 2.0),
                (276.07, 2.3),
                (278.5, 2.9),
                (280.4, 3.85),
                (282.4, 4.5),
            ],
            [[-0.08, 0.67], [-0.36, 0.55], [-0.79, 0.30]],
        ),
        (
            &natural[..5],
            &[0.8829, 0.0510, 0.0204, 0.0373, 0.0084],
            &[
                (281.55, 2.1),
                (284.25, 3.0),
                (287.3, 4.05),
                (288.75, 5.1),
                (290.25, 6.1),
            ],
            [[-1.57, -0.78], [-1.96, -0.98], [-1.74, -0.85]],
        ),
        (
            &natural,
            &[
                0.8690, 0.0510, 0.0204, 0.0373, 0.0084, 0.0054, 0.0057, 0.0028,
            ],
            &[
                (282.25, 1.95),
                (285.8, 2.96),
                (288.35, 4.02),
                (290.55, 5.03),
                (291.6, 6.02),
                (292.55, 6.91),
            ],
            [[-2.35, -1.21], [-2.74, -1.35], [-2.48, -1.26]],
        ),
    ];
    for (gases, shares, points, bounds) in cases {
        let mut names = vec!["water"];
        names.extend(gases);
        let sum: f64 = shares.iter().sum();
        let mut z = vec![0.6];
        z.extend(shares.iter().map(|y| 0.4 * y / sum));
        for (kind, [low, high]) in ["srk", "pr", "cpa"].into_iter().zip(bounds) {
            let m = model(kind, &names);
            for &(t, p) in points {
                let found = hydrates::temperature(&*m, p * 1e6, &z, None)
                    .unwrap()
                    .unwrap();
                let off = found.t - t;
                println!("{shares:?} {kind} {t}: {off:+.2} {:?}", found.unchecked);
                assert!((low..=high).contains(&off), "{shares:?} {kind} {t}: {off}");
                // Natural and sour gas come out on the unsafe side, and say so.
                let says = found.unchecked.join("; ");
                let (heavy, acid) = (
                    names.contains(&"propane"),
                    names.contains(&"hydrogen sulfide"),
                );
                assert_eq!(says.contains("natural gas formed"), heavy, "{says}");
                assert_eq!(says.contains("sour gas formed"), acid, "{says}");
                let marked = heavy || acid;
                assert_eq!(
                    found.unchecked.len(),
                    usize::from(marked),
                    "{:?}",
                    found.unchecked
                );
            }
        }
    }
}

/// What was not held against measurements comes with words that say so, and what is known to be wrong is an error.
#[test]
fn what_was_not_checked_says_so() {
    let marks = |kind: &str, gases: &[&str], shares: &[f64], p: f64, salt: Option<(&str, f64)>| {
        let mut names = vec!["water"];
        names.extend(gases);
        let gas: f64 = 1.0 - shares[0];
        let sum: f64 = shares[1..].iter().sum();
        let mut z = vec![shares[0]];
        z.extend(shares[1..].iter().map(|y| gas * y / sum));
        let brine = salt.map(|(name, w)| Brine::new(name, w).unwrap());
        hydrates::temperature(&*model(kind, &names), p * 1e5, &z, brine)
            .map(|f| f.unwrap().unchecked.join("; "))
    };
    for (kind, gases, shares, p, salt, says) in [
        ("srk", &["methane"][..], &[0.5, 1.0][..], 70.0, None, ""),
        (
            "srk",
            &["methane"],
            &[0.5, 1.0],
            400.0,
            None,
            "methane was checked from",
        ),
        ("pr78", &["methane"], &[0.5, 1.0], 70.0, None, "not pr78"),
        (
            "srk",
            &["methane", "hydrogen"],
            &[0.5, 0.5, 0.5],
            70.0,
            None,
            "what hydrogen does",
        ),
        (
            "srk",
            &["methane", "cyclopentane"],
            &[0.5, 0.9, 0.1],
            70.0,
            None,
            "hydrates of its own",
        ),
        (
            "srk",
            &["methane", "ethane"],
            &[0.5, 0.1, 0.9],
            20.0,
            None,
            "20 % or more of methane",
        ),
        (
            "srk",
            &["methane", "propane"],
            &[0.5, 0.9, 0.1],
            200.0,
            None,
            "mixed gases were checked from",
        ),
        (
            "srk",
            &["methane", "n-butane"],
            &[0.5, 0.97, 0.03],
            50.0,
            None,
            "n-butane was checked",
        ),
        (
            "srk",
            &["methane", "hydrogen sulfide"],
            &[0.5, 0.6, 0.4],
            20.0,
            None,
            "up to 18 %",
        ),
        (
            "srk",
            &["methane", "propane", "hydrogen sulfide"],
            &[0.5, 0.93, 0.05, 0.02],
            30.0,
            None,
            "beside propane",
        ),
        (
            "cpa",
            &["methane", "methanol"],
            &[0.5, 0.3, 0.2],
            70.0,
            None,
            "up to 30 %",
        ),
        (
            "srk",
            &["methane", "methanol"],
            &[0.5, 0.45, 0.05],
            70.0,
            None,
            "model cpa only",
        ),
        (
            "srk",
            &["methane"],
            &[0.5, 1.0],
            70.0,
            Some(("NaCl", 0.05)),
            "",
        ),
        (
            "srk",
            &["methane"],
            &[0.5, 1.0],
            70.0,
            Some(("NaCl", 0.15)),
            "up to 9 %",
        ),
        (
            "srk",
            &["methane"],
            &[0.5, 1.0],
            70.0,
            Some(("CaCl2", 0.05)),
            "what calcium chloride does",
        ),
        (
            "srk",
            &["ethane"],
            &[0.5, 1.0],
            15.0,
            Some(("NaCl", 0.05)),
            "over methane only",
        ),
        (
            "cpa",
            &["methane", "methanol"],
            &[0.5, 0.48, 0.02],
            70.0,
            Some(("NaCl", 0.05)),
            "one at a time",
        ),
    ] {
        let found = marks(kind, gases, shares, p, salt).unwrap();
        assert_eq!(
            found.is_empty(),
            says.is_empty(),
            "{gases:?} {salt:?}: {found}"
        );
        assert!(found.contains(says), "{says}: {found}");
    }
    let error = marks("srk", &["n-butane"], &[0.5, 1.0], 1.5, None).unwrap_err();
    assert!(error.to_string().contains("smaller gas"), "{error}");
}

/// A little propane makes natural gas form the other structure, at far less pressure.
#[test]
fn mixtures_change_structure() {
    let m = model("srk", &["water", "methane", "propane"]);
    let at = |y: f64| {
        hydrates::pressure(&*m, 280.0, &[0.8, 0.2 * (1.0 - y), 0.2 * y], None)
            .unwrap()
            .unwrap()
    };
    assert_eq!(at(1e-6).structure, Structure::One);
    assert_eq!(at(0.01).structure, Structure::Two);
    assert!(at(0.05).p < 0.45 * at(1e-6).p);
}

/// Below the freezing point the water is ice: methane then needs 0.971 MPa at 243 K and 2.471 MPa at 273 K (the ends of the
/// measurements gathered in PMC8991894), not the few bar that supercooled water would.
#[test]
fn ice_holds_the_water_in_the_cold() {
    let m = model("srk", &["water", "methane"]);
    for (t, p) in [(243.0, 0.971), (273.0, 2.471)] {
        let found = hydrates::pressure(&*m, t, &[0.5, 0.5], None)
            .unwrap()
            .unwrap();
        assert!(
            (found.p / 1e6 / p - 1.0).abs() < 0.12,
            "{} for {p}",
            found.p
        );
    }
}

/// Drier gas is safe at colder temperatures than wet gas.
#[test]
fn dry_gas_is_safer() {
    let m = model("srk", &["water", "methane"]);
    let at = |water: f64| {
        hydrates::temperature(&*m, 7e6, &[water, 1.0 - water], None)
            .unwrap()
            .unwrap()
            .t
    };
    assert!((at(0.01) - at(0.5)).abs() < 1e-3);
    assert!(at(1e-4) < at(0.01) - 5.0 && at(2e-5) < at(1e-4) - 5.0);
}

#[test]
fn a_flowsheet_checks_a_stream() {
    let sheet = |feed: serde_json::Value, unit: serde_json::Value| {
        let file = json!({"compounds": ["water", "methane", "nitrogen"], "model": "srk",
            "feeds": {"gas": {"t": "4 C", "p": "70 bar", "flow": 1, "composition": feed}},
            "units": {"check": unit}});
        Ok::<_, processworks::Error>(
            Flowsheet::parse(&file.to_string())?
                .solve(None, &|_| ())?
                .to_json(),
        )
    };
    let unit = |salt: serde_json::Value| json!({"kind": "hydrate-check", "in": ["gas"], "out": ["same"], "salt": salt});
    let wet = json!({"water": 0.1, "methane": 0.9});
    let out = sheet(wet.clone(), unit(json!({}))).unwrap();
    let check = &out["units"]["check"];
    assert_eq!(
        (&check["hydrates"], &check["structure"]),
        (&json!(true), &json!("I"))
    );
    assert!(
        (check["margin_k"].as_f64().unwrap() + 5.5).abs() < 0.8,
        "{check}"
    );
    let salty = sheet(wet.clone(), unit(json!({"NaCl": 0.2}))).unwrap();
    assert_eq!(salty["units"]["check"]["hydrates"], json!(false));
    for (feed, salt, says) in [
        (json!({"methane": 1}), json!({}), "made of water"),
        (json!({"water": 1}), json!({}), "known to make hydrates"),
        (wet.clone(), json!({"sugar": 0.1}), "no salt here"),
        (wet.clone(), json!({"NaCl": 1.5}), "between 0 and 1"),
        (wet, json!({"NaCl": 0.1, "KCl": 0.1}), "one salt at a time"),
    ] {
        let error = sheet(feed, unit(salt)).unwrap_err().to_string();
        assert!(error.contains(says), "{says}: {error}");
    }
}
