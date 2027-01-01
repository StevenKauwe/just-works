//! The built-in compounds and pair parameters, against CoolProp 8.2.0, `thermo` 0.6.1 and measured azeotropes.

use processworks::{
    Compound, Error, R,
    compounds::{all, find, search},
    flash, interactions, models,
};

const WATER: &str = "7732-18-5";
const ETHANOL: &str = "64-17-5";

fn close(got: f64, want: f64, tolerance: f64, what: &str) {
    assert!(
        (got / want - 1.0).abs() < tolerance,
        "{what}: {got} against {want}"
    );
}

#[test]
fn finds_a_compound_by_whatever_it_is_called() {
    for (asked, name) in [
        ("benzene", "benzene"),
        (" BENZENE ", "benzene"),
        ("71-43-2", "benzene"),
        ("C6H6", "benzene"),
        ("Carbon-Dioxide", "carbon dioxide"),
        ("co2", "carbon dioxide"),
        ("r134a", "R-134a"),
        ("hexane", "n-hexane"),
        ("MEK", "methyl ethyl ketone"),
        ("propan-2-ol", "isopropanol"),
        ("NH3", "ammonia"),
        ("CO", "carbon monoxide"),
        ("NMP", "N-methyl-2-pyrrolidone"),
        ("DCM", "dichloromethane"),
        ("methylene chloride", "dichloromethane"),
        ("tert-butanol", "2-methyl-2-propanol"),
        ("t-butanol", "2-methyl-2-propanol"),
        ("tertbutanol", "2-methyl-2-propanol"),
        ("sulphur dioxide", "sulfur dioxide"),
        ("para-xylene", "p-xylene"),
        ("i-butane", "isobutane"),
        ("PCE", "tetrachloroethylene"),
        ("PGMEA", "1-methoxy-2-propyl acetate"),
        ("vinyl acetate", "vinyl acetate"),
        ("109-86-4", "2-methoxyethanol"),
    ] {
        assert_eq!(find(asked).unwrap().name, name, "{asked}");
    }
}

#[test]
fn every_compound_answers_to_its_name_and_cas_number_and_comes_first_in_a_search() {
    for c in all() {
        assert_eq!(&find(&c.name).unwrap(), c);
        assert_eq!(&find(&c.cas).unwrap(), c);
        assert_eq!(search(&c.name)[0].name, c.name);
    }
    assert_eq!(search("").len(), all().len());
}

#[test]
fn an_unknown_or_ambiguous_name_is_an_error_that_helps() {
    match find("bezene") {
        Err(Error::UnknownCompound { name, close }) => {
            assert_eq!(name, "bezene");
            assert_eq!(close[0], "benzene");
        }
        other => panic!("{other:?}"),
    }
    let message = find("C2H6O").unwrap_err().to_string();
    assert!(
        message.contains("ethanol") && message.contains("dimethyl ether"),
        "{message}"
    );
    let long = "benzene".repeat(200_000);
    for hostile in [
        "",
        " ",
        "-",
        "\0",
        "🧪",
        "βενζίνη",
        "\t\n|",
        "1",
        "e",
        &long,
    ] {
        let error = find(hostile).unwrap_err();
        assert!(
            matches!(error, Error::UnknownCompound { .. }),
            "{hostile:.20}"
        );
        search(hostile);
    }
}

#[test]
fn a_cas_number_that_is_not_there_suggests_nothing_unrelated() {
    let close = |asked: &str| match find(asked) {
        Err(Error::UnknownCompound { close, .. }) => close,
        other => panic!("{asked}: {other:?}"),
    };
    // Aspirin, caffeine and sucrose, with the right check digits.
    for unknown in ["50-78-2", "58-08-2", "57-50-1"] {
        assert!(close(unknown).is_empty(), "{unknown}: {:?}", close(unknown));
        assert!(search(unknown).is_empty());
    }
    // One wrong digit, which the last one shows.
    assert_eq!(close("71-43-3"), ["benzene"]);
    assert_eq!(close("67-65-1"), ["acetone"]);
}

/// Name, T, then CoolProp's vapour pressure, liquid density, heat of vaporisation, ideal-gas heat capacity, surface
/// tension, liquid viscosity and liquid conductivity.
const COOLPROP: [(&str, f64, [f64; 7]); 7] = [
    (
        "water",
        373.15,
        [
            101_418.0, 53_196.5, 40_649.7, 34.045_2, 0.058_921, 2.816e-4, 0.677_2,
        ],
    ),
    (
        "water",
        298.15,
        [
            3_169.93, 55_342.1, 43_987.5, 33.587_3, 0.072_055, 8.9e-4, 0.606_5,
        ],
    ),
    (
        "benzene",
        330.0,
        [
            46_683.3, 10_742.7, 32_077.2, 91.797_6, 0.024_041, 4.063e-4, 0.130_7,
        ],
    ),
    (
        "propane",
        300.0,
        [
            997_683.0,
            11_099.7,
            14_659.6,
            73.698_1,
            0.006_801_6,
            9.528e-5,
            0.093,
        ],
    ),
    (
        "R-134a",
        280.0,
        [
            372_708.0, 12_464.6, 19_720.4, 81.697_7, 0.010_474, 2.443e-4, 0.089,
        ],
    ),
    (
        "methanol",
        320.0,
        [
            48_494.2, 23_892.3, 36_316.7, 45.471_7, 0.020_318, 4.039e-4, 0.196,
        ],
    ),
    (
        "nitrogen",
        90.0,
        [
            360_458.0,
            26_595.2,
            5_056.07,
            29.103_4,
            0.006_112_9,
            1.025e-4,
            0.118_9,
        ],
    ),
];

#[test]
fn curves_agree_with_coolprop() {
    // Within the fit errors the generator reports: worst 0.5 % for the first five, 5 % for the transport properties.
    for (name, t, want) in COOLPROP {
        let c = find(name).unwrap();
        let curves = [
            &c.vapor_pressure,
            &c.liquid_density,
            &c.vaporization,
            &c.cp_gas,
            &c.surface_tension,
            &c.liquid_viscosity,
            &c.liquid_conductivity,
        ];
        for (i, (curve, want)) in curves.into_iter().zip(want).enumerate() {
            let tolerance = if i < 5 { 0.005 } else { 0.05 };
            close(
                curve.unwrap().at(t),
                want,
                tolerance,
                &format!("{name} {i}"),
            );
        }
    }
}

/// g/mol of the elements in the table.
fn mass_of(formula: &str) -> f64 {
    let mut total = 0.0;
    let mut rest = formula;
    while let Some(first) = rest.chars().next() {
        let more = rest[1..].starts_with(|c: char| c.is_ascii_lowercase());
        let (element, after) = rest.split_at(1 + usize::from(more));
        let digits = after
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(after.len());
        let (count, next) = after.split_at(digits);
        let mass = match element {
            "H" => 1.008,
            "B" => 10.81,
            "P" => 30.974,
            "Ti" => 47.867,
            "As" => 74.922,
            "D" => 2.014_1,
            "He" => 4.002_6,
            "C" => 12.011,
            "N" => 14.007,
            "O" => 15.999,
            "F" => 18.998,
            "Ne" => 20.180,
            "Si" => 28.085,
            "S" => 32.06,
            "Cl" => 35.45,
            "Ar" => 39.95,
            "Br" => 79.904,
            "Kr" => 83.798,
            "I" => 126.904,
            "Xe" => 131.293,
            _ => panic!("{first} in {formula}"),
        };
        total += mass * count.parse().unwrap_or(1.0);
        rest = next;
    }
    total
}

#[test]
fn every_record_makes_sense() {
    assert!(all().len() > 750);
    for c in all() {
        let name = &c.name;
        close(1_000.0 * c.molar_mass, mass_of(&c.formula), 5e-4, name);
        assert!(c.pc > 1e5 && c.vc > 0.0, "{name}");
        let p = c.vapor_pressure.unwrap();
        close(p.at(c.tc), c.pc, 0.05, &format!("{name}, p at Tc"));
        if let Some(tb) = c.tb {
            close(p.at(tb), 101_325.0, 1e-3, &format!("{name}, p at Tb"));
        }
        if p.t_min <= 0.7 * c.tc {
            let omega = -(p.at(0.7 * c.tc) / c.pc).log10() - 1.0;
            assert!((omega - c.omega).abs() < 1e-4, "{name}: {omega}");
        }
        // Sound wherever a flowsheet may go, not only where they were fitted.
        let mut last = 0.0;
        for i in 0..=60 {
            let t = c.tc * (0.4 + 0.01 * f64::from(i));
            assert!(p.at(t) > last, "{name}: the vapour pressure falls at {t}");
            last = p.at(t);
            for curve in [
                c.liquid_density,
                c.vaporization,
                c.liquid_viscosity,
                c.liquid_conductivity,
            ] {
                let y = curve.map_or(1.0, |y| y.at(t * 0.999));
                assert!(y > 0.0 && y.is_finite(), "{name} at {t}: {y}");
            }
            // Zero at the critical point, which its source may put a hair lower.
            let sigma = c.surface_tension.map_or(1.0, |y| y.at(t * 0.999));
            assert!(sigma >= 0.0, "{name} at {t}: {sigma}");
        }
        let cp = c.cp_gas.unwrap();
        for t in [50.0, 100.0, 298.15, 600.0, 1_500.0, 2_500.0] {
            assert!(cp.at(t) > 2.0 * R, "{name}: cp {} at {t}", cp.at(t));
        }
    }
}

/// Activity coefficients of a binary by the usual two-component forms of each model, at `x` of the first.
fn nrtl(a: &str, b: &str, t: f64, x: f64) -> [f64; 2] {
    let k = interactions::nrtl(a, b).unwrap();
    let (y, t12, t21) = (1.0 - x, k.b12 / (R * t), k.b21 / (R * t));
    let (g12, g21) = ((-k.alpha * t12).exp(), (-k.alpha * t21).exp());
    let gamma = |x: f64, y: f64, t12: f64, t21: f64, g12: f64, g21: f64| {
        let (d, e) = (x + y * g21, y + x * g12);
        (y * y * (t21 * (g21 / d).powi(2) + t12 * g12 / (e * e))).exp()
    };
    [
        gamma(x, y, t12, t21, g12, g21),
        gamma(y, x, t21, t12, g21, g12),
    ]
}

fn wilson(a: &str, b: &str, t: f64, x: f64) -> [f64; 2] {
    let k = interactions::wilson(a, b).unwrap();
    let y = 1.0 - x;
    let l12 = (k.a12 + k.b12 / (R * t)).exp();
    let l21 = (k.a21 + k.b21 / (R * t)).exp();
    let s = l12 / (x + l12 * y) - l21 / (y + l21 * x);
    [
        (y * s).exp() / (x + l12 * y),
        (-x * s).exp() / (y + l21 * x),
    ]
}

fn uniquac(a: &str, b: &str, t: f64, x: f64) -> [f64; 2] {
    let k = interactions::uniquac(a, b).unwrap();
    let rq = [a, b].map(|c| interactions::uniquac_rq(c).unwrap());
    let xs = [x, 1.0 - x];
    let tau = [
        [1.0, (k.b12 / (R * t)).exp()],
        [(k.b21 / (R * t)).exp(), 1.0],
    ];
    let r = xs[0] * rq[0].0 + xs[1] * rq[1].0;
    let q = xs[0] * rq[0].1 + xs[1] * rq[1].1;
    let theta = [0, 1].map(|i| xs[i] * rq[i].1 / q);
    let s = [0, 1].map(|j| theta[0] * tau[0][j] + theta[1] * tau[1][j]);
    [0, 1].map(|i| {
        let (phi, area) = (rq[i].0 / r, rq[i].0 * q / (rq[i].1 * r));
        let size = 1.0 - phi + phi.ln() - 5.0 * rq[i].1 * (1.0 - area + area.ln());
        let rest: f64 = (0..2).map(|j| theta[j] * tau[i][j] / s[j]).sum();
        (size + rq[i].1 * (1.0 - s[i].ln() - rest)).exp()
    })
}

type Gammas = fn(&str, &str, f64, f64) -> [f64; 2];

#[test]
fn pair_parameters_point_the_right_way() {
    // Ethanol and water at 1 atm with 29 to 32 % ethanol, six papers in the ThermoML archive (10.1016/j.jct.2013.08.020,
    // 10.1021/je2005209 and others), their vapour taken as an ideal gas: 1.67 to 1.88, and 1.12 to 1.22.
    for gammas in [nrtl, uniquac, wilson] as [Gammas; 3] {
        let got = gammas(ETHANOL, WATER, 354.6, 0.3);
        assert!((1.67..1.88).contains(&got[0]), "ethanol: {}", got[0]);
        assert!((1.12..1.22).contains(&got[1]), "water: {}", got[1]);
        let turned = gammas(WATER, ETHANOL, 354.6, 0.7);
        for i in 0..2 {
            close(turned[1 - i], got[i], 1e-12, "water and ethanol");
        }
    }
}

/// Where the vapour and the liquid are the same at one atmosphere: temperature and share of the first.
fn azeotrope(a: &Compound, b: &Compound, gammas: impl Fn(f64, f64) -> [f64; 2]) -> (f64, f64) {
    let p = [a, b].map(|c| c.vapor_pressure.unwrap());
    let boil = |x: f64| {
        let (mut lo, mut hi) = (250.0, 450.0);
        for _ in 0..60 {
            let t = 0.5 * (lo + hi);
            let g = gammas(t, x);
            if x * g[0] * p[0].at(t) + (1.0 - x) * g[1] * p[1].at(t) < 101_325.0 {
                lo = t;
            } else {
                hi = t;
            }
        }
        lo
    };
    let excess = |x: f64| {
        let t = boil(x);
        let g = gammas(t, x);
        (g[0] * p[0].at(t) / (g[1] * p[1].at(t))).ln()
    };
    let (mut lo, mut hi) = (0.01, 0.99);
    let sign = excess(lo).signum();
    assert_ne!(sign, excess(hi).signum(), "no azeotrope");
    for _ in 0..60 {
        let x = 0.5 * (lo + hi);
        if excess(x).signum() == sign {
            lo = x;
        } else {
            hi = x;
        }
    }
    (boil(lo), lo)
}

#[test]
fn azeotropes_are_where_they_are_measured() {
    // At 1 atm, Lange's Handbook, 10th ed. Nitric acid and water boil highest together, the others lowest.
    for (a, b, t, x, off) in [
        ("ethanol", "water", 351.3, 0.894, 0.03),
        ("methanol", "acetone", 328.85, 0.20, 0.04),
        ("ethanol", "ethyl acetate", 344.95, 0.46, 0.03),
        ("nitric acid", "water", 393.65, 0.378, 0.06),
    ] {
        let (a, b) = (find(a).unwrap(), find(b).unwrap());
        for gammas in [nrtl, wilson, uniquac] {
            let (got_t, got_x) = azeotrope(&a, &b, |t, x| gammas(&a.cas, &b.cas, t, x));
            assert!((got_t - t).abs() < 1.0, "{}: {got_t} K", a.name);
            assert!((got_x - x).abs() < off, "{}: {got_x}", a.name);
        }
    }
}

#[test]
fn pairs_and_unifac_tables_hold_together() {
    let methane_decane = interactions::pr("74-82-8", "124-18-5");
    assert!(methane_decane.is_some());
    assert_eq!(interactions::pr("124-18-5", "74-82-8"), methane_decane);
    assert_eq!(interactions::pr("no", "such"), None);

    // The published file: row m, column n.
    for (m, n, a) in [
        (1, 5, 936.821_4),
        (5, 1, 279.891_6),
        (5, 7, -27.227_726),
        (7, 5, -12.262_558),
    ] {
        close(interactions::unifac_a(m, n).unwrap(), a, 1e-6, "a_mn");
    }
    let mains: Vec<u16> = interactions::unifac_subgroups()
        .iter()
        .map(|g| g.main)
        .collect();
    for m in &mains {
        for n in &mains {
            assert!(interactions::unifac_a(*m, *n).is_some(), "{m} {n}");
        }
    }
    let ethanol = interactions::unifac_groups(ETHANOL).unwrap();
    assert_eq!(ethanol, [(1, 1), (2, 1), (14, 1)]);
    for c in all() {
        for (id, count) in interactions::unifac_groups(&c.cas).unwrap_or_default() {
            assert!(*count > 0 && interactions::unifac_subgroup(*id).is_some());
        }
    }
}

/// The boiling point at one atmosphere of a liquid, by a model with its built-in constants.
fn boils(model: &str, names: &[&str], z: &[f64]) -> f64 {
    let compounds = names.iter().map(|n| find(n).unwrap()).collect();
    let m = models::build(model, compounds, Default::default()).unwrap();
    flash::pv(&*m, 101_325.0, 0.0, z).unwrap().t
}

#[test]
fn acetone_and_chloroform_boil_highest_together() {
    // Measured: 337.6 K with 64 % chloroform, above both of them.
    let t = boils("pc-saft", &["chloroform", "acetone"], &[0.64, 0.36]);
    assert!((t - 337.6).abs() < 1.5, "{t}");
    assert!(t > boils("pc-saft", &["chloroform", "acetone"], &[0.95, 0.05]));
    assert!(t > boils("pc-saft", &["chloroform", "acetone"], &[0.05, 0.95]));
}

/// Its vapour is half dimers, which an ideal gas isn't: the fitted constants make up for it.
#[test]
fn acetic_acid_and_water_boil_as_measured() {
    // 10.1021/je049711t: 101.33 kPa.
    for (x, t) in [(0.192, 374.98), (0.4721, 377.71), (0.522, 378.42)] {
        for model in ["nrtl", "wilson"] {
            let got = boils(model, &["acetic acid", "water"], &[x, 1.0 - x]);
            assert!((got - t).abs() < 1.0, "{model} at {x}: {got}, not {t}");
        }
    }
}

/// Fitted here, to measurements in the archive or to a mixture model that was fitted itself.
#[test]
fn gases_dissolve_as_measured() {
    for (a, b, x, t, p, off) in [
        // 10.1016/j.jct.2019.03.027
        ("methane", "carbon dioxide", 0.3984, 233.35, 67.02e5, 0.05),
        // 10.1021/je700210n
        ("nitrogen", "ethane", 0.0702, 149.97, 15.788e5, 0.12),
        ("nitrogen", "ethane", 0.2449, 210.041, 78.831e5, 0.1),
        // 10.1016/j.fluid.2014.09.025
        ("methane", "hydrogen sulfide", 0.089, 186.25, 36.71e5, 0.3),
        ("methane", "hydrogen sulfide", 0.08, 273.54, 52.97e5, 0.1),
    ] {
        for model in ["pr", "srk"] {
            let pair = [a, b].map(|n| find(n).unwrap());
            let m = models::build(model, pair.to_vec(), Default::default()).unwrap();
            let got = flash::tv(&*m, t, 0.0, &[x, 1.0 - x]).unwrap().p;
            close(got, p, off, &format!("{model}: {a} in {b} at {t} K"));
        }
    }
}

/// CoolProp has mixture models that only average the two compounds, and one that measurements contradict.
#[test]
fn an_interaction_that_nobody_fitted_is_not_there() {
    for (a, b) in [
        ("hydrogen", "n-octane"),
        ("hydrogen", "argon"),
        ("hydrogen", "methane"),
    ] {
        let (a, b) = (find(a).unwrap(), find(b).unwrap());
        assert_eq!(interactions::pr(&a.cas, &b.cas), None, "{}", b.name);
        assert_eq!(interactions::srk(&a.cas, &b.cas), None, "{}", b.name);
    }
}

#[test]
fn a_liquid_boils_where_each_model_with_its_own_constants_says() {
    // Compounds only the newer tables have constants for.
    for name in ["vinyl acetate", "1,2-dichloroethane", "toluene"] {
        let tb = find(name).unwrap().tb.unwrap();
        for model in ["pr", "prsv2", "srk", "pc-saft", "cpa"] {
            let t = boils(model, &[name], &[1.0]);
            assert!((t - tb).abs() < 2.0, "{name} by {model}: {t}, not {tb}");
        }
    }
    // Carbon dioxide is solid until 0.71 of its critical temperature, so its fit has one constant.
    let gas = find("carbon dioxide").unwrap();
    let [first, second, third] = interactions::prsv2(&gas.cas).unwrap();
    assert!(first != 0.0 && second == 0.0 && third == 0.0);
    let m = models::build("prsv2", vec![gas.clone()], Default::default()).unwrap();
    let want = gas.vapor_pressure.unwrap();
    for t in [230.0, 260.0, 290.0] {
        let p = flash::saturation_pressure(&*m, t).unwrap();
        close(p, want.at(t), 0.005, &format!("carbon dioxide at {t}"));
    }
}

#[test]
fn an_estimate_is_marked() {
    let c = find("squalane").unwrap();
    assert!(!c.doubtful.is_empty(), "{:?}", c.doubtful);
    assert!(find("water").unwrap().doubtful.is_empty());
    for (name, what) in [
        ("triethylene glycol", "heat of vaporisation"),
        // By PCP-SAFT, which doesn't know that its vapour is half dimers.
        ("hexanoic acid", "heat of vaporisation"),
        // The handbooks have another critical temperature, and no open source is nearer.
        ("ethyl chloroformate", "critical point"),
        ("hexylene glycol", "critical point"),
        // Its curve falls away when hot.
        ("diethanolamine", "liquid viscosity"),
    ] {
        let doubtful = find(name).unwrap().doubtful;
        assert!(doubtful.contains(&what), "{name}: {doubtful:?}");
    }
}

/// PC-SAFT has two sets of constants. Which one a compound gets must not depend on what else is in the mixture.
#[test]
fn a_trace_does_not_move_a_boiling_point() {
    // Measured azeotropes at 1 atm: Lange's Handbook, 10th ed.
    for (a, b, x, measured) in [
        ("methanol", "acetone", 0.20, 328.85),
        ("ethanol", "ethyl acetate", 0.46, 344.95),
    ] {
        let alone = boils("pc-saft", &[a, b], &[x, 1.0 - x]);
        assert!((alone - measured).abs() < 1.5, "{a} + {b}: {alone} K");
        for trace in ["vinyl acetate", "benzene", "n-undecane"] {
            let with = boils("pc-saft", &[a, b, trace], &[x, 1.0 - x - 1e-7, 1e-7]);
            assert!((with - alone).abs() < 1e-3, "{trace}: {with}, not {alone}");
        }
    }
}

#[test]
fn a_value_that_the_handbooks_copied_from_one_another_is_not_believed() {
    let gas = |name: &str, t: f64| find(name).unwrap().gas_viscosity.unwrap().at(t);
    // Handbooks have 1.6e-5 and 2.6e-6 Pa s. Kinetic theory (Lucas, Stiel and Thodos, Yoon and Thodos) has 9.8e-6
    // for the first and, less sure, 6.0 to 9.4e-6 for the second. No measurement of either could be found.
    close(gas("1,4-dioxane", 373.15), 9.8e-6, 0.1, "1,4-dioxane");
    let cyanide = gas("hydrogen cyanide", 300.0);
    assert!((5.5e-6..9.5e-6).contains(&cyanide), "{cyanide}");
    for (name, what) in [
        ("1,4-dioxane", "gas viscosity"),
        ("hydrogen cyanide", "gas viscosity"),
        ("cis-decahydronaphthalene", "gas conductivity"),
    ] {
        let doubtful = find(name).unwrap().doubtful;
        assert!(doubtful.contains(&what), "{name}: {doubtful:?}");
    }
}

/// Two estimates that agree don't outvote IUPAC's reviews.
#[test]
fn critical_points_are_the_reviewed_ones_or_marked() {
    for (name, tc) in [
        ("1,4-butanediol", 727.0),
        ("butanal", 537.0),
        ("pentanal", 567.0),
        ("hexanal", 592.0),
        ("propanal", 505.0),
        ("3-pentanol", 559.6),
        ("ethylenediamine", 613.0),
        ("isobutyric acid", 605.0),
    ] {
        let c = find(name).unwrap();
        let marked = c.doubtful.contains(&"critical point");
        assert!(
            marked || (c.tc / tc - 1.0).abs() < 0.015,
            "{name}: {}",
            c.tc
        );
    }
}

/// The lower end of an equation's range is no melting point: CoolProp has 273 K for cyclopropane, which melts at 146 K.
#[test]
fn a_melting_point_is_one() {
    for (name, tm) in [("cyclopropane", 145.6), ("R-114", 180.6), ("ozone", 80.2)] {
        let ours = find(name).unwrap().tm;
        assert!(
            ours.is_none_or(|t| (t - tm).abs() < 5.0),
            "{name}: {ours:?}"
        );
    }
}

/// Some equations end at a billionth of what they should near the critical point.
#[test]
fn no_liquid_loses_its_viscosity_when_hot() {
    for c in all().iter().filter(|c| c.tc > 250.0) {
        if let Some(curve) = c.liquid_viscosity {
            let y = curve.at(0.8 * c.tc);
            assert!((1.5e-5..2e-3).contains(&y), "{}: {y} Pa s", c.name);
        }
    }
    let doubtful = find("ethylene glycol").unwrap().doubtful;
    assert!(doubtful.contains(&"liquid viscosity"), "{doubtful:?}");
}

#[test]
fn a_measured_curve_is_checked_too() {
    // The reviews have 32.6 mN/m at 293 K; the one paper in the archive has 28.
    let c = find("1,2-dichloroethane").unwrap();
    close(c.surface_tension.unwrap().at(293.15), 0.0326, 0.08, &c.name);
}

/// ChemSep has the same constants for these as a closed handbook prints, so another source's curve is here, or none.
#[test]
fn no_curve_is_a_closed_handbooks() {
    let table = include_str!("../src/data/compounds.txt");
    for (cas, column, what) in [
        ("74-89-5", 20, "liquid density of methylamine"),
        ("75-05-8", 20, "liquid density of acetonitrile"),
        ("108-86-1", 20, "liquid density of bromobenzene"),
        ("98-82-8", 21, "heat of vaporisation of cumene"),
        ("106-98-9", 22, "liquid viscosity of 1-butene"),
        ("111-70-6", 23, "gas viscosity of 1-heptanol"),
        ("112-95-8", 24, "liquid conductivity of n-eicosane"),
        ("95-48-7", 25, "gas conductivity of o-cresol"),
    ] {
        let mut rows = table.lines().map(|l| l.split('\t').collect::<Vec<_>>());
        let row = rows.find(|r| r.get(1) == Some(&cas)).unwrap();
        // Its first letter is its source.
        assert!(!row[column].starts_with('s'), "{what}: {}", row[column]);
    }
    let doubtful = find("1-heptanol").unwrap().doubtful;
    assert!(doubtful.contains(&"gas viscosity"), "{doubtful:?}");
}

#[test]
fn an_abbreviation_of_two_compounds_leads_to_neither() {
    for name in ["TCA", "DIPA", "DMA"] {
        assert!(
            matches!(find(name), Err(Error::UnknownCompound { .. })),
            "{name}"
        );
    }
}

#[test]
fn a_ring_ether_has_its_own_group() {
    for name in ["1,4-dioxane", "1,3-dioxane", "tetrahydrofuran"] {
        let groups = interactions::unifac_groups(&find(name).unwrap().cas).unwrap();
        assert!(groups.iter().any(|g| g.0 == 27), "{name}: {groups:?}");
    }
}

/// Whether a liquid of two compounds splits: where its Gibbs energy of mixing bends down.
fn splits(gammas: Gammas, a: &str, b: &str, t: f64) -> bool {
    let g = |x: f64| {
        let [one, two] = gammas(a, b, t, x);
        x * (x * one).ln() + (1.0 - x) * ((1.0 - x) * two).ln()
    };
    (2..198).any(|i| {
        let x = f64::from(i) / 200.0;
        g(x - 0.005) + g(x + 0.005) < 2.0 * g(x)
    })
}

#[test]
fn liquids_that_mix_do_not_split() {
    for (a, b) in [
        ("isopropanol", "water"),
        ("1-propanol", "water"),
        ("ethanol", "cyclohexane"),
        ("ethanol", "n-hexane"),
        ("isopropanol", "triethanolamine"),
        ("2-methyl-2-propanol", "triethanolamine"),
        // These split until they were fitted again as one liquid, as nothing bears out two.
        ("acetonitrile", "1-hexanol"),
        ("2-methyl-1-propanol", "n-hexane"),
        ("m-xylene", "sulfolane"),
        ("1-butanol", "2,2,4-trimethylpentane"),
    ] {
        let (a, b) = (find(a).unwrap(), find(b).unwrap());
        assert!(
            !splits(nrtl, &a.cas, &b.cas, 298.15),
            "{} + {}",
            a.name,
            b.name
        );
        // Not every one has constants for this model: it was left out where one liquid didn't fit.
        let given = interactions::uniquac(&a.cas, &b.cas).is_some();
        assert!(
            !(given && splits(uniquac, &a.cas, &b.cas, 298.15)),
            "{} + {}",
            a.name,
            b.name
        );
    }
    // One that does.
    let (a, b) = (find("1-butanol").unwrap(), find("water").unwrap());
    assert!(splits(nrtl, &a.cas, &b.cas, 366.0));
}

/// ln γ of a trace in the other compound: the largest known are some 20, of alkanes in water; a large negative one is a
/// fit that ran off.
#[test]
fn no_pair_has_an_absurd_activity_coefficient() {
    let mut pairs = 0;
    for a in all() {
        for b in all().iter().filter(|b| b.cas < a.cas) {
            for (name, given, gammas) in [
                (
                    "nrtl",
                    interactions::nrtl(&a.cas, &b.cas).is_some(),
                    nrtl as Gammas,
                ),
                (
                    "uniquac",
                    interactions::uniquac(&a.cas, &b.cas).is_some(),
                    uniquac,
                ),
                (
                    "wilson",
                    interactions::wilson(&a.cas, &b.cas).is_some(),
                    wilson,
                ),
            ] {
                if given {
                    pairs += 1;
                    let ends = [
                        gammas(&a.cas, &b.cas, 330.0, 0.0)[0],
                        gammas(&a.cas, &b.cas, 330.0, 1.0)[1],
                    ];
                    let sound = ends.iter().all(|g| (-9.0..20.0).contains(&g.ln()));
                    assert!(sound, "{name}: {} + {}: {ends:?}", a.name, b.name);
                }
            }
        }
    }
    assert!(pairs > 3_500, "{pairs}");
}

#[test]
fn no_interaction_is_absurd() {
    for a in all() {
        for b in all().iter().filter(|b| b.cas < a.cas) {
            let what = || format!("{} + {}", a.name, b.name);
            // Toluene and hydrogen had -0.51: 3.5 times the measured solubility.
            let k = interactions::pr(&a.cas, &b.cas).unwrap_or(0.0);
            assert!((-0.3..0.6).contains(&k), "{}: {k}", what());
            // Water and methyldiethanolamine had a bond of 12000 K.
            let pair = interactions::saft_pair(&a.cas, &b.cas).unwrap_or_default();
            let bond = pair.bond.map_or(1_000.0, |b| b.1);
            assert!((0.0..4_500.0).contains(&bond), "{}: {bond} K", what());
        }
    }
}
