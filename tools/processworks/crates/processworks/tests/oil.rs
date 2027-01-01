//! Oil fractions: against measured properties of pure hydrocarbons, a published worked conversion, and in use.

use processworks::dynamics::Simulation;
use processworks::flowsheet::Progress;
use processworks::oil::Oil;
use processworks::{Compound, Error, Flowsheet, compounds};
use serde_json::{Value, json};

fn cut(oil: Value) -> Vec<Compound> {
    try_cut(oil).unwrap()
}

fn try_cut(oil: Value) -> processworks::Result<Vec<Compound>> {
    serde_json::from_value::<Oil>(oil).unwrap().cut("oil")
}

/// A pure hydrocarbon described as an oil by its boiling point and density comes out much like itself. The database's
/// numbers are measured ones or fits to them, and had no part in the correlations here.
#[test]
fn pure_hydrocarbons_come_back() {
    // Allowed, in %: molar mass, critical temperature, critical pressure, heat capacity at 500 K, vapour pressure at
    // 0.85 Tc, liquid density at the boiling point.
    let paraffins = [3.5, 1.5, 7.0, 4.0, 2.0, 1.5];
    let waxes = [3.5, 1.5, 19.0, 8.0, 1.0, 3.5];
    let rings = [6.5, 2.0, 8.5, 9.0, 11.0, 1.6];
    for (name, most) in [
        ("n-hexane", paraffins),
        ("n-heptane", paraffins),
        ("n-octane", paraffins),
        ("n-decane", paraffins),
        ("n-dodecane", paraffins),
        ("n-hexadecane", paraffins),
        ("n-eicosane", waxes),
        ("n-octacosane", waxes),
        ("cyclohexane", rings),
        ("methylcyclohexane", rings),
        ("benzene", rings),
        ("toluene", rings),
        ("p-xylene", rings),
        ("cumene", rings),
        ("naphthalene", rings),
        ("1-methylnaphthalene", rings),
    ] {
        let real = compounds::find(name).unwrap();
        let tb = real.tb.unwrap();
        let density = |c: &Compound, t: f64| c.liquid_density.unwrap().at(t) * c.molar_mass;
        let gravity = density(&real, 288.706) / 999.016;
        let oil = &cut(json!({"boiling-point": tb, "specific-gravity": gravity}))[0];
        let vapor = |c: &Compound| c.vapor_pressure.unwrap().at(0.85 * real.tc);
        let heat = |c: &Compound| c.cp_gas.unwrap().at(500.0);
        let pairs = [
            (oil.molar_mass, real.molar_mass),
            (oil.tc, real.tc),
            (oil.pc, real.pc),
            (heat(oil), heat(&real)),
            (vapor(oil), vapor(&real)),
            (density(oil, tb), density(&real, tb)),
        ];
        for (k, ((a, b), most)) in pairs.into_iter().zip(most).enumerate() {
            let off = 100.0 * (a / b - 1.0);
            assert!(off.abs() < most, "{name}, property {k}: {off:.2} %");
        }
        assert!(
            (oil.omega - real.omega).abs() < 0.08,
            "{name}: {}",
            oil.omega
        );
        // The boiling point is exact, and so is the density asked for.
        assert!((oil.vapor_pressure.unwrap().at(tb) / 101_325.0 - 1.0).abs() < 1e-9);
        assert!((density(oil, 288.705_555_6) / (gravity * 999.016) - 1.0).abs() < 1e-9);
    }
}

/// The worked example of the Colorado School of Mines' refining course: its boiling points in °F by D86 become these.
#[test]
fn a_published_d86_conversion_comes_out() {
    let f = |t: f64| format!("{t} F");
    let d86 = json!([
        [0, f(91.0)],
        [10, f(128.0)],
        [30, f(174.0)],
        [50, f(218.0)],
        [70, f(267.0)],
        [90, f(330.0)],
        [100, f(415.0)]
    ]);
    let tbp = json!([
        [0, f(14.3)],
        [10, f(79.5)],
        [30, f(155.6)],
        [50, f(218.4)],
        [70, f(279.9)],
        [90, f(349.3)],
        [100, f(538.0)]
    ]);
    let ours = cut(json!({"d86": d86, "specific-gravity": 0.74, "cuts": 20}));
    let theirs = cut(json!({"tbp": tbp, "specific-gravity": 0.74, "cuts": 20}));
    for (a, b) in ours.iter().zip(&theirs) {
        assert!(
            (a.tb.unwrap() - b.tb.unwrap()).abs() < 0.06,
            "{:?} {:?}",
            a.tb,
            b.tb
        );
    }
}

#[test]
fn cuts_add_up_to_the_whole() {
    let crude = json!([[5, "70 C"], [30, "210 C"], [50, "305 C"], [70, "415 C"]]);
    let volume = |cuts: &[Compound]| -> (f64, f64) {
        let mass = |c: &Compound| c.oil.as_ref().unwrap().share * c.molar_mass;
        let m: f64 = cuts.iter().map(mass).sum();
        let v: f64 = cuts
            .iter()
            .map(|c| mass(c) / c.oil.as_ref().unwrap().specific_gravity)
            .sum();
        (m, m / v)
    };
    let api = 33.4;
    let all = cut(json!({"tbp": crude, "api": api, "cuts": 12}));
    assert!((volume(&all).1 - 141.5 / (131.5 + api)).abs() < 1e-12);
    for shape in [0.5, 1.0, 2.5] {
        let all = cut(
            json!({"molar-mass": "184 g/mol", "specific-gravity": 0.816, "cuts": 7, "shape": shape}),
        );
        let (mass, gravity) = volume(&all);
        assert!((mass - 0.184).abs() < 1e-9 && (gravity - 0.816).abs() < 1e-9);
        assert!(
            all.windows(2)
                .all(|w| w[0].tb < w[1].tb && w[0].tc < w[1].tc)
        );
        assert!(
            (all.iter()
                .map(|c| c.oil.as_ref().unwrap().share)
                .sum::<f64>()
                - 1.0)
                .abs()
                < 1e-12
        );
    }
}

#[test]
fn wrong_oils_are_refused() {
    let tbp = json!([[5, "70 C"], [50, "305 C"], [70, "415 C"]]);
    for (oil, says) in [
        (json!({"tbp": tbp}), "density"),
        (json!({"tbp": tbp, "api": 33, "watson": 12}), "density"),
        (
            json!({"tbp": tbp, "d86": tbp, "api": 33}),
            "only one of tbp, d86",
        ),
        (json!({"d86": tbp, "api": 33}), "90 %"),
        (
            json!({"tbp": [[5, "70 C"], [50, "60 C"], [70, "415 C"]], "api": 33}),
            "rising",
        ),
        (json!({"tbp": tbp, "api": -20}), "Watson factor"),
        (json!({"molar-mass": 184, "api": 33}), "184 g/mol"),
        (
            json!({"molar-mass": "184 g/mol", "specific-gravity": 1.29}),
            "oil",
        ),
        (
            json!({"boiling-point": "2000 C", "api": 10}),
            "correlations hold",
        ),
        (
            json!({"boiling-point": "100 C", "api": 60, "cuts": 3}),
            "one cut",
        ),
        (json!({"api": 33}), "say what it is"),
        (json!({"tbp": tbp, "api": 33, "cuts": 0}), "cuts"),
    ] {
        let error = try_cut(oil.clone()).expect_err(&oil.to_string());
        assert!(matches!(error, Error::Input(_) | Error::OutOfRange(_)));
        assert!(error.to_string().contains(says), "{oil}: {error}");
    }
}

fn sheet(model: &str) -> Value {
    json!({
        "compounds": ["methane", "crude", "propane"],
        "oils": {"crude": {"tbp": [[5, "90 C"], [30, "190 C"], [50, "260 C"], [80, "380 C"]], "api": 36, "cuts": 6}},
        "model": model,
        "feeds": {"well": {"t": "60 C", "p": "20 bar", "flow": "100 mol/s",
                           "composition": {"methane": 0.3, "propane": 0.1, "crude": "rest"}}},
        "units": {
            "separator": {"kind": "flash", "in": ["well"], "out": ["gas", "oil"], "temperature": "40 C", "pressure": "5 bar"},
            "heater": {"kind": "heater", "in": ["oil"], "out": ["hot"], "vapor-fraction": 0.5}
        }
    })
}

#[test]
fn cuts_are_compounds_in_every_cubic_model() {
    for model in ["pr", "pr78", "srk", "prsv2"] {
        let solved = Flowsheet::parse(&sheet(model).to_string())
            .unwrap()
            .solve(None, &|_: Progress| {})
            .unwrap()
            .to_json();
        let z = &solved["streams"]["well"]["z"];
        let crude: f64 = (1..=6)
            .map(|i| z[format!("crude-{i}")].as_f64().unwrap())
            .sum();
        assert!((crude - 0.6).abs() < 1e-12);
        assert_eq!(solved["oils"]["crude"].as_array().unwrap().len(), 6);
        assert!(solved["balance"]["mass"].as_f64().unwrap() < 1e-9);
        let gas = &solved["streams"]["gas"];
        assert!(
            gas["z"]["methane"].as_f64().unwrap() > 0.7
                && gas["z"]["crude-6"].as_f64().unwrap() < 1e-9
        );
        // The liquid is as dense as its cuts are.
        let density = solved["streams"]["oil"]["density"].as_f64().unwrap();
        assert!((700.0..840.0).contains(&density), "{density}");
    }
}

#[test]
fn oils_go_by_mass_too_and_must_be_used() {
    let mut file = sheet("pr");
    let by = json!({"methane": 0.1, "crude": 0.9});
    file["feeds"]["well"]
        .as_object_mut()
        .unwrap()
        .remove("composition");
    file["feeds"]["well"]["mass-composition"] = by;
    let solved = Flowsheet::parse(&file.to_string())
        .unwrap()
        .solve(None, &|_: Progress| {})
        .unwrap()
        .to_json();
    let well = &solved["streams"]["well"];
    let methane =
        well["flows"]["methane"].as_f64().unwrap() * compounds::find("methane").unwrap().molar_mass;
    assert!((methane / well["mass_flow"].as_f64().unwrap() - 0.1).abs() < 1e-12);

    file["compounds"] = json!(["methane", "propane"]);
    assert!(
        Flowsheet::parse(&file.to_string())
            .err()
            .unwrap()
            .to_string()
            .contains("not in the list")
    );
    file["compounds"] = json!(["methane", "propane", "crude", "crude-2"]);
    assert!(Flowsheet::parse(&file.to_string()).is_err());
}

#[test]
fn oils_go_through_a_column() {
    let file = json!({
        "compounds": ["light", "heavy"],
        "oils": {
            "light": {"boiling-point": "98.4 C", "specific-gravity": 0.688},
            "heavy": {"d86": [[0, "140 C"], [10, "150 C"], [30, "158 C"], [50, "165 C"], [70, "173 C"], [90, "184 C"], [100, "195 C"]],
                      "api": 50, "cuts": 4}
        },
        "model": "pr",
        "feeds": {"feed": {"p": "1.2 atm", "vapor-fraction": 0.4, "flow": "100 mol/s", "composition": {"light": 0.4, "heavy": 0.6}}},
        "units": {"splitter": {"kind": "column", "in": ["feed"], "out": ["top", "bottom"], "stages": 16, "feeds": [8], "pressure": "1.2 atm",
                               "specs": [{"reflux-ratio": 2}, {"distillate": "40 mol/s"}]}}
    });
    let sheet = Flowsheet::parse(&file.to_string()).unwrap();
    let solved = sheet.solve(None, &|_: Progress| {}).unwrap().to_json();
    assert!(solved["streams"]["top"]["z"]["light"].as_f64().unwrap() > 0.95);
}

#[test]
fn oils_go_through_time() {
    let mut file: Value =
        serde_json::from_str(include_str!("../../../examples/drum.json")).unwrap();
    file["compounds"] = json!(["propane", "n-butane", "gasoline"]);
    file["oils"] = json!({"gasoline": {"d86": [[0, "33 C"], [10, "53 C"], [30, "79 C"], [50, "103 C"], [70, "131 C"], [90, "166 C"], [100, "213 C"]],
                                       "api": 59, "cuts": 3}});
    let z = json!({"propane": 0.45, "n-butane": 0.35, "gasoline": 0.2});
    file["vessels"][0]["z"] = z.clone();
    file["boundaries"][0]["z"] = z;
    file["boundaries"][2]["z"] = json!({"gasoline": 1});
    let drum = Simulation::parse(&file.to_string()).unwrap();
    let out = drum.to_json(&drum.run().unwrap());
    assert_eq!(out["oils"]["gasoline"].as_array().unwrap().len(), 3);
}
