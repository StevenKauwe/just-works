//! Solids and brines: freezing, solubility and crystallizers against measurements.

use processworks::solids::{self, Solid, Target};
use processworks::{Equilibrium, Error, Flowsheet, Kind, Model, compounds, models, salts};
use serde_json::{Map, Value, json};
use std::sync::Arc;

const ATM: f64 = 101_325.0;

fn model(kind: &str, names: &[&str]) -> (Arc<dyn Model>, Vec<Solid>) {
    let find = |n: &&str| {
        salts::find(n).map_or_else(|| compounds::find(n).unwrap(), |s| s.compound.clone())
    };
    let model = models::build(kind, names.iter().map(find).collect(), Map::new()).unwrap();
    let (solids, _) = solids::known(&*model).unwrap();
    (model, solids)
}

/// Mole fractions of water and a salt from its molality or mass fraction.
fn molal(m: f64) -> [f64; 2] {
    let x = m / (m + 1.0 / 0.018_015_28);
    [1.0 - x, x]
}

fn by_mass(salt: &str, w: f64) -> [f64; 2] {
    molal(w / (1.0 - w) / salts::find(salt).unwrap().compound.molar_mass)
}

#[test]
fn every_salt_reads() {
    assert_eq!(salts::all().len(), 7);
    for s in salts::all() {
        for t in [s.salt.t_min, 298.15, s.salt.t_max] {
            let volume = s.compound.molar_mass / s.compound.liquid_density.unwrap().at(t);
            assert!(volume > 0.0 && volume.is_finite(), "{}", s.compound.name);
        }
    }
}

/// Osmotic coefficients at 25 °C. Common salt: table 5.3 of the DTU compendium "Thermodynamics for Electrolyte Solutions"
/// (orbit.dtu.dk 131770579). Potassium chloride and the magnesium salts: the isopiestic measurements of UCRL-JRNL-231697
/// (tables 1 and 4, U.S. government work), where solutions of equal water activity stand side by side. The others: Pitzer's
/// equation with two constants, fitted to measurements in J. Chem. Eng. Data 61, 2536 (2016) (eprints.whiterose.ac.uk/102328) to
/// 0.024 (both chlorides), 0.007 and 0.006.
#[allow(clippy::approx_constant)] // 3.14 mol/kg is a molality.
#[test]
fn water_activities_are_right_at_25_degrees() {
    let fitted = |m: f64, [one, two]: [f64; 2]| {
        let root = (3.0 * m).sqrt();
        1.0 - 2.0 * 0.3915 * root / (1.0 + 1.2 * root)
            + 4.0 / 3.0 * m * (one + two * (-2.0 * root).exp())
    };
    let calcium = [1.0, 2.0, 3.0, 4.0, 5.0].map(|m| (m, fitted(m, [0.3118, 1.7044])));
    let sodium = [0.5, 1.0, 2.0, 3.0].map(|m| (m, fitted(m, [0.0366, 0.9084])));
    let potassium = [0.2, 0.5, 0.7].map(|m| (m, fitted(m, [0.0481, 0.8619])));
    let strong = [2.0, 3.0, 4.5].map(|m| (m, fitted(m, [0.3765, 1.5968])));
    // The molality of potassium chloride beside one of magnesium chloride and its coefficient.
    let beside = [
        (0.931_20, 0.5767, 0.9674),
        (1.408_65, 0.8128, 1.0447),
        (1.959_90, 1.0560, 1.1316),
        (3.210_95, 1.5312, 1.3218),
    ];
    let chloride = beside.map(|(m, other, phi)| (m, 3.0 * other * phi / (2.0 * m)));
    let magnesium = beside.map(|(_, m, phi)| (m, phi));
    for (name, points, within) in [
        (
            "NaCl",
            &[
                (0.1, 0.9324),
                (0.5, 0.9209),
                (1.0, 0.9355),
                (3.0, 1.0453),
                (6.0, 1.2706),
            ][..],
            0.004,
        ),
        ("KCl", &chloride, 0.004),
        ("CaCl2", &calcium, 0.02),
        ("MgCl2", &magnesium, 0.012),
        ("MgCl2", &strong, 0.036),
        ("Na2SO4", &sodium, 0.035),
        ("K2SO4", &potassium, 0.02),
        (
            "MgSO4",
            &[
                (0.7222, 0.5219),
                (1.4590, 0.5736),
                (1.9469, 0.6542),
                (3.1400, 0.9669),
            ],
            0.02,
        ),
    ] {
        let salt = salts::find(name).unwrap().salt;
        let pitzer = models::activity::Pitzer::new(salt).unwrap();
        for &(m, osmotic) in points {
            let ours = pitzer.coefficients_at(298.15, m).unwrap().1;
            println!("{name} {m}: {:.4}", ours / osmotic - 1.0);
            assert!(
                (ours / osmotic - 1.0).abs() < within,
                "{name} {m}: {ours} for {osmotic}"
            );
        }
    }
}

/// Freezing points of solutions by percent of the mass: fits to measurements that the open library CoolProp 7 has for
/// brines (its "incompressible" MNA, MCA and MMG); those of potassium chloride and magnesium sulfate are the points where ice and salt freeze
/// together, from table 1 of arXiv 2403.01028, so there only ice is looked for.
#[test]
fn brines_freeze_where_they_do() {
    for (salt, points, within) in [
        (
            "NaCl",
            &[(5.0, -3.05), (10.0, -6.55), (15.0, -10.90), (20.0, -16.46)][..],
            0.16,
        ),
        ("KCl", &[(19.5, -10.74)], 0.11),
        (
            "CaCl2",
            &[(5.0, -2.36), (10.0, -5.84), (15.0, -11.05), (20.0, -18.26)],
            0.75,
        ),
        ("MgCl2", &[(5.0, -2.99), (10.0, -8.28), (15.0, -16.8)], 0.67),
        ("MgSO4", &[(17.3, -3.86)], 0.14),
    ] {
        let (m, mut solids) = model("pitzer", &["water", salt]);
        if ["KCl", "MgSO4"].contains(&salt) {
            solids.retain(|s| s.name == "water");
        }
        for &(w, freezes) in points {
            let (t, which) =
                solids::freezing_point(&*m, ATM, &by_mass(salt, w / 100.0), &solids).unwrap();
            println!(
                "{salt} {w}: {:.2} for {freezes} {}",
                t - 273.15,
                solids[which].name
            );
            assert!(
                (t - 273.15 - freezes).abs() < within,
                "{salt} {w} %: {:.2} for {freezes}",
                t - 273.15
            );
        }
    }
}

/// Antifreeze by percent of the mass, in the model `cpa`: ethylene glycol by PMC7840923 (to 15 %) and CoolProp 7's brine MEG, methanol
/// by its brine MMA, diethylene glycol by figure 1 of MEGlobal's guide to it, read to 0.2 K. Beyond, it says that it was not
/// checked.
#[test]
fn antifreeze_works_as_far_as_checked() {
    for (name, points, beyond) in [
        (
            "ethylene glycol",
            &[
                (5.0, -1.58, 0.04),
                (10.0, -3.33, 0.14),
                (15.0, -5.29, 0.29),
                (20.0, -7.95, 0.04),
                (30.0, -14.58, 0.76),
            ][..],
            35.0,
        ),
        (
            "diethylene glycol",
            &[(10.0, -2.0, 0.10), (20.0, -4.6, 0.29), (30.0, -8.8, 0.37)],
            35.0,
        ),
        ("methanol", &[(10.0, -6.54, 0.49)], 20.0),
    ] {
        let (m, solids) = model("cpa", &["water", name]);
        let heavy = m.compounds()[1].molar_mass;
        let at = |w: f64| {
            let (a, b) = (w / heavy, (100.0 - w) / 0.018_015_28);
            [b / (a + b), a / (a + b)]
        };
        for &(w, freezes, within) in points {
            let (t, which) = solids::freezing_point(&*m, ATM, &at(w), &solids).unwrap();
            let off = t - 273.15 - freezes;
            assert!(off.abs() < within, "{name} {w}: {off}");
            assert!(solids::unchecked(&*m, &at(w), &solids[which]).is_empty());
        }
        let says = solids::unchecked(&*m, &at(beyond), &solids[0]).join("; ");
        assert!(says.contains("was checked up to"), "{says}");
        let (other, solids) = model("unifac", &["water", name]);
        assert!(!solids::unchecked(&*other, &at(10.0), &solids[0]).is_empty());
    }
    let (m, solids) = model("pr", &["benzene", "naphthalene"]);
    let says = solids::unchecked(&*m, &[0.8, 0.2], &solids[1]);
    assert_eq!(says, ["solid naphthalene beside benzene was not checked"]);
}

/// Grams that dissolve in 100 g of water: https://en.wikipedia.org/wiki/Solubility_table.
#[test]
fn salts_dissolve_as_much_as_they_do() {
    for (salt, points, within) in [
        (
            "NaCl",
            &[
                (20.0, 35.89),
                (40.0, 36.37),
                (60.0, 37.04),
                (80.0, 37.93),
                (100.0, 38.99),
            ][..],
            0.01,
        ),
        (
            "KCl",
            &[
                (10.0, 31.2),
                (20.0, 34.2),
                (40.0, 40.1),
                (60.0, 45.8),
                (80.0, 51.3),
                (100.0, 56.3),
            ],
            0.025,
        ),
        (
            "MgCl2",
            &[
                (20.0, 54.6),
                (40.0, 57.5),
                (60.0, 61.0),
                (80.0, 66.1),
                (100.0, 73.3),
            ],
            0.015,
        ),
        (
            "Na2SO4",
            &[
                (10.0, 9.1),
                (20.0, 19.5),
                (40.0, 48.8),
                (60.0, 45.3),
                (80.0, 43.7),
                (100.0, 42.5),
            ],
            0.035,
        ),
        (
            "K2SO4",
            &[(20.0, 11.1), (40.0, 14.8), (60.0, 18.2), (100.0, 24.1)],
            0.115,
        ),
        (
            "MgSO4",
            &[
                (20.0, 35.1),
                (40.0, 44.7),
                (60.0, 54.8),
                (80.0, 54.8),
                (100.0, 50.2),
            ],
            0.05,
        ),
    ] {
        let (m, solids) = model("pitzer", &["water", salt]);
        let grams = m.compounds()[1].molar_mass * 1e3;
        for &(t, dissolves) in points {
            let x = [("MgCl2", 0.13), ("Na2SO4", 0.085), ("MgSO4", 0.11)]
                .iter()
                .find(|s| s.0 == salt)
                .map_or(0.2, |s| s.1);
            let much = [1.0 - x, x];
            let e = solids::tp(&*m, t + 273.15, 2e5, &much, &solids).unwrap();
            let x = &e.liquids().next().unwrap().x;
            let ours = 100.0 * x[1] * grams / (x[0] * 18.015_28);
            println!(
                "{salt} {t}: {ours:.2} for {dissolves}, {:.3}",
                ours / dissolves - 1.0
            );
            assert!(
                (ours / dissolves - 1.0).abs() < within,
                "{salt} {t} °C: {ours:.1} for {dissolves}"
            );
        }
    }
}

/// Boiling points at 1 atm by percent of the mass: measurements in table 3.3 of the DTU compendium above, and for
/// calcium chloride figure 3 of Dow's handbook of it, read to 0.3 K.
#[test]
fn brines_boil_where_they_do() {
    for (salt, points, within) in [
        (
            "NaCl",
            &[(4.898, 100.821), (10.245, 101.9), (15.362, 103.249)][..],
            0.1,
        ),
        (
            "Na2SO4",
            &[(5.038, 100.396), (10.162, 100.802), (15.174, 101.228)],
            0.1,
        ),
        (
            "MgCl2",
            &[(5.032, 100.734), (9.89, 101.805), (15.116, 103.594)],
            0.15,
        ),
        ("CaCl2", &[(10.0, 101.5), (20.0, 104.7), (30.0, 110.0)], 0.6),
    ] {
        let (m, _) = model("pitzer", &["water", salt]);
        for &(w, boils) in points {
            let z = by_mass(salt, w / 100.0);
            let e = processworks::flash::pv(&*m, ATM, 0.0, &z).unwrap();
            println!("{salt} {w}: {:.3} for {boils}", e.t - 273.15);
            assert!(
                (e.t - 273.15 - boils).abs() < within,
                "{salt} {w}: {}",
                e.t - 273.15
            );
        }
    }
}

/// A saturated solution of common salt boils at 108.7 °C (Smith College, "The system H2O-NaCl"); and one hydrate gives way to the
/// next at 32.4 °C for sodium sulfate (https://en.wikipedia.org/wiki/Sodium_sulfate), about 47 °C for magnesium sulfate, where
/// J. Phys. Chem. B 111, 41 (2007) cites 46 °C and sees the last of the first go by 48 °C.
#[test]
fn boiling_and_transition_points() {
    let (m, solids) = model("pitzer", &["sodium chloride", "water"]);
    let e = solids::reach(
        &*m,
        ATM,
        &[0.1, 0.9],
        &solids,
        Target::VaporFraction(0.6),
        300.0,
    )
    .unwrap();
    assert!((e.t - 381.85).abs() < 0.2, "{}", e.t);
    assert!((e.vapor_fraction() - 0.6).abs() < 1e-12);
    for (salt, rich, poor, change) in [
        (
            "Na2SO4",
            "sodium sulfate decahydrate",
            "sodium sulfate",
            32.4,
        ),
        (
            "MgSO4",
            "magnesium sulfate heptahydrate",
            "magnesium sulfate hexahydrate",
            47.0,
        ),
    ] {
        let (m, solids) = model("pitzer", &["water", salt]);
        let x = if salt == "Na2SO4" { 0.085 } else { 0.11 };
        let there = |t: f64| {
            let e = solids::tp(&*m, t + 273.15, ATM, &[1.0 - x, x], &solids).unwrap();
            let x = &e.solids().next().unwrap().x;
            let same = |s: &&Solid| {
                let n: f64 = s.of.iter().sum();
                (s.of[0] / n - x[0]).abs() < 1e-9
            };
            solids.iter().find(same).unwrap().name.clone()
        };
        assert_eq!(there(change - 3.5), rich);
        assert_eq!(there(change + 3.5), poor);
    }
}

/// The densities of solutions at 20 °C by percent of the mass: The Engineering ToolBox's tables 1955, 1956, 1957 and 1958.
#[test]
fn brines_weigh_what_they_do() {
    for (salt, w, density) in [
        ("NaCl", 10.0, 1070.7),
        ("NaCl", 20.0, 1147.8),
        ("KCl", 20.0, 1132.8),
        ("CaCl2", 20.0, 1177.5),
        ("CaCl2", 30.0, 1281.6),
        ("MgCl2", 20.0, 1174.2),
        ("Na2SO4", 20.0, 1190.7),
        ("K2SO4", 10.0, 1080.6),
        ("MgSO4", 20.0, 1219.8),
    ] {
        let (m, _) = model("pitzer", &["water", salt]);
        let z = by_mass(salt, w / 100.0);
        let e = processworks::flash::tp(&*m, 293.15, ATM, &z).unwrap();
        let mass: f64 = m
            .compounds()
            .iter()
            .zip(&z)
            .map(|(c, z)| c.molar_mass * z)
            .sum();
        assert!(
            (mass / e.v() / density - 1.0).abs() < 0.01,
            "{salt}: {}",
            mass / e.v()
        );
    }
}

/// Heat taken up when a mole of solid dissolves in a lot of water at 25 °C (kJ), from the enthalpies of formation of the solids,
/// the ions and water in U.S. Geological Survey Bulletin 2131.
#[test]
fn heats_of_solution_are_measured_ones() {
    for (salt, name, heat, within) in [
        ("NaCl", "sodium chloride", 3.9, 0.3),
        ("KCl", "potassium chloride", 17.3, 1.3),
        ("Na2SO4", "sodium sulfate decahydrate", 79.4, 6.0),
        ("K2SO4", "potassium sulfate", 24.2, 2.2),
        ("MgSO4", "magnesium sulfate heptahydrate", 11.8, 2.0),
    ] {
        let (m, solids) = model("pitzer", &["water", salt]);
        let solid = solids.iter().find(|s| s.name == name).unwrap();
        let n: f64 = solid.of.iter().sum();
        // Half of the solid's own make-up, half a thin solution.
        let strong = [0, 1].map(|i| 0.5 * solid.of[i] / n + [0.485, 0.015][i]);
        let e = solids::tp(&*m, 298.15, ATM, &strong, std::slice::from_ref(solid)).unwrap();
        let crystal = e.solids().next().unwrap().h * n;
        let water = processworks::flash::tp(&*m, 298.15, ATM, &[1.0, 0.0])
            .unwrap()
            .h();
        let x = 1e-6;
        let weak = processworks::flash::tp(&*m, 298.15, ATM, &[1.0 - x, x])
            .unwrap()
            .h();
        let ours = ((weak - (1.0 - x) * water) / x - crystal + solid.of[0] * water) / 1e3;
        println!("{name}: {ours:.2} for {heat}");
        assert!((ours - heat).abs() < within, "{name}: {ours:.2} for {heat}");
    }
}

/// The heat capacity of brines at 25 °C, kJ/(kg K), by percent of the mass: CoolProp's as above.
#[test]
fn brines_hold_the_heat_they_do() {
    for (salt, w, holds) in [
        ("NaCl", 10.0, 3.729),
        ("NaCl", 20.0, 3.415),
        ("CaCl2", 10.0, 3.619),
        ("CaCl2", 20.0, 3.123),
        ("MgCl2", 10.0, 3.617),
        ("MgCl2", 20.0, 3.124),
    ] {
        let (m, _) = model("pitzer", &["water", salt]);
        let z = by_mass(salt, w / 100.0);
        let h = |t: f64| processworks::flash::tp(&*m, t, ATM, &z).unwrap().h();
        let mass: f64 = m
            .compounds()
            .iter()
            .zip(&z)
            .map(|(c, z)| c.molar_mass * z)
            .sum();
        let cp = (h(303.15) - h(293.15)) / 10.0 / mass / 1e3;
        println!("{salt} {w}: {cp:.3} for {holds}");
        assert!(
            (cp / holds - 1.0).abs() < 0.04,
            "{salt} {w}: {cp} for {holds}"
        );
    }
}

#[test]
fn ice_and_dry_ice_sublime_where_they_do() {
    // Ice at -20 °C has 103.24 Pa, at -10 °C 259.87 Pa: IAPWS R14, as the open package chemicals 1.5 works it out.
    let (m, solids) = model("ideal", &["water"]);
    for (p, t) in [(103.239, 253.15), (259.874, 263.15)] {
        let (frost, _) = solids::freezing_point(&*m, p, &[1.0], &solids).unwrap();
        assert!((frost - t).abs() < 0.15, "{frost} for {t}");
    }
    // Carbon dioxide at 1 atm: 194.686 K (https://en.wikipedia.org/wiki/Carbon_dioxide).
    for kind in ["pr", "srk"] {
        let (m, solids) = model(kind, &["carbon dioxide"]);
        let (frost, _) = solids::freezing_point(&*m, ATM, &[1.0], &solids).unwrap();
        assert!((frost - 194.686).abs() < 0.6, "{kind}: {frost}");
    }
    // Water freezes 0.751 K lower at 100 bar: IAPWS's melting line, as CoolProp 7 has it.
    let (m, solids) = model("ideal", &["water"]);
    let at = |p| solids::freezing_point(&*m, p, &[1.0], &solids).unwrap().0;
    assert!(
        (at(ATM) - at(1e7) - 0.751).abs() < 0.08,
        "{}",
        at(ATM) - at(1e7)
    );
}

/// The solubility alone is that of the mixture with crystals in it.
#[test]
fn solubilities_agree_with_crystals() {
    for (kind, names, t) in [
        ("unifac", ["benzene", "naphthalene"], 298.15),
        ("pitzer", ["water", "NaCl"], 298.15),
        ("pitzer", ["water", "Na2SO4"], 293.15),
    ] {
        let (m, solids) = model(kind, &names);
        let solid = solids.iter().find(|s| s.main() == 1).unwrap();
        let x = solids::solubility(&*m, t, ATM, &[1.0, 0.0], solid).unwrap();
        let z = [1.0 - x - 0.01, x + 0.01];
        let e = solids::tp(&*m, t, ATM, &z, &solids).unwrap();
        assert!((e.liquids().next().unwrap().x[1] - x).abs() < 1e-9, "{x}");
    }
    let (m, solids) = model("ideal", &["benzene", "naphthalene"]);
    let error = solids::solubility(&*m, 360.0, 1e6, &[1.0, 0.0], &solids[1]).unwrap_err();
    assert!(error.to_string().contains("mixes in any amount"), "{error}");
}

/// m- and p-xylene freeze together at -53 °C with 13 % of p-xylene (US patent 2,530,978; -63 °F and 13 % in 2,855,444).
#[test]
fn organic_solids_dissolve_as_they_do() {
    for kind in ["ideal", "pr"] {
        let (m, solids) = model(kind, &["m-xylene", "p-xylene"]);
        let freezes = |x: f64| solids::freezing_point(&*m, ATM, &[1.0 - x, x], &solids).unwrap();
        let (mut lean, mut rich) = (0.02, 0.5);
        for _ in 0..40 {
            let x = 0.5 * (lean + rich);
            if solids[freezes(x).1].name == "m-xylene" {
                lean = x;
            } else {
                rich = x;
            }
        }
        assert!((lean - 0.13).abs() < 0.015, "{kind}: {lean}");
        assert!(
            (freezes(lean).0 - 220.15).abs() < 0.8,
            "{kind}: {}",
            freezes(lean).0
        );
    }
}

/// The Gibbs energy from enthalpy and entropy is the one from the fugacities, and a solid takes up heat as it warms.
#[test]
fn solids_are_consistent() {
    for (kind, names, t) in [
        ("pr", ["cyclohexane", "naphthalene"], 270.0),
        ("ideal", ["water", "acetic acid"], 270.0),
    ] {
        let (m, solids) = model(kind, &names);
        for (i, solid) in solids.iter().enumerate() {
            let mut z = [5e-5; 2];
            z[i] = 1.0 - z[1 - i];
            let at = |t: f64| {
                let e = solids::tp(&*m, t, ATM, &z, std::slice::from_ref(solid)).unwrap();
                e.solids().next().unwrap().clone()
            };
            let (a, b) = (at(t - 1.0), at(t));
            let mut pure = [0.0; 2];
            pure[i] = 1.0;
            let (h, s) = m.ideal_gas(t, ATM, &pure).unwrap();
            let gibbs = h - t * s + m.gas_constant() * t * b.ln_phi[i];
            assert!(
                (b.h - t * b.s - gibbs).abs() < 1e-6 * gibbs.abs().max(1e3),
                "{}",
                solid.name
            );
            assert!(b.h > a.h, "{}: a solid holds heat", solid.name);
        }
    }
}

fn solved(file: &Value) -> processworks::Result<Value> {
    Ok(Flowsheet::parse(&file.to_string())?
        .solve(None, &|_| ())?
        .to_json())
}

fn evaporator() -> Value {
    json!({
        "compounds": ["water", "sodium chloride"],
        "model": "pitzer",
        "feeds": {"brine": {"t": "25 C", "p": "1 atm", "flow": "10 kg/s", "mass-composition": {"water": "rest", "sodium chloride": 0.2}}},
        "units": {
            "mixer": {"kind": "mixer", "in": ["brine", "recycle"], "out": ["all"]},
            "pan": {"kind": "crystallizer", "in": ["all"], "out": ["steam", "liquor", "salt"], "vapor-fraction": 0.6, "pressure": "0.2 bar"},
            "pump": {"kind": "pump", "in": ["liquor"], "out": ["pumped"], "outlet-pressure": "1 atm", "efficiency": 0.7},
            "purge": {"kind": "splitter", "in": ["pumped"], "out": ["recycle", "bleed"], "ratios": [0.9, 0.1]}
        }
    })
}

#[test]
fn an_evaporator_with_a_recycle_balances() {
    let out = solved(&evaporator()).unwrap();
    assert!(
        out["balance"]["mass"].as_f64().unwrap() < 1e-9
            && out["balance"]["energy"].as_f64().unwrap() < 1e-8
    );
    let flow = |s: &str, what: &str| out["streams"][s][what].as_f64().unwrap();
    let salt = flow("salt", "mass_flow");
    assert!(salt > 1.7 && salt < 2.0, "{salt}");
    assert_eq!(out["streams"]["salt"]["phases"][0]["kind"], "solid");
    assert!((flow("salt", "density") - 2_157.0).abs() < 15.0);
    let pan = &out["units"]["pan"];
    assert!((pan["crystals_kg_s"]["sodium chloride"].as_f64().unwrap() - salt).abs() < 1e-9);
    // About 2.3 to 2.6 MJ for every kilogram boiled off, and the feed to warm.
    let per_kg = pan["heat"].as_f64().unwrap() / flow("steam", "mass_flow");
    assert!((2.3e6..2.8e6).contains(&per_kg), "{per_kg}");
}

#[test]
fn crystals_melt_again_in_a_crystallizer_only() {
    let mut file = json!({
        "compounds": ["p-xylene", "m-xylene"], "model": "pr",
        "feeds": {"mix": {"t": "20 C", "p": "2 bar", "flow": "10 mol/s", "composition": {"p-xylene": 0.8, "m-xylene": 0.2}}},
        "units": {
            "cold": {"kind": "crystallizer", "in": ["mix"], "out": ["liquor", "crystals"], "temperature": "-30 C"},
            "melter": {"kind": "crystallizer", "in": ["crystals"], "out": ["product", "none"], "temperature": "20 C"}
        }
    });
    let out = solved(&file).unwrap();
    assert!((out["streams"]["product"]["z"]["p-xylene"].as_f64().unwrap() - 1.0).abs() < 1e-12);
    assert_eq!(out["streams"]["none"]["flow"], 0.0);
    // 17.1 kJ/mol to melt it, and some to warm it by 50 K.
    let heat = out["units"]["melter"]["heat"].as_f64().unwrap()
        / out["streams"]["product"]["flow"].as_f64().unwrap();
    assert!((24_000.0..28_000.0).contains(&heat), "{heat}");
    // The same by duty.
    file["units"]["cold"] = json!({"kind": "crystallizer", "in": ["mix"], "out": ["liquor", "crystals"], "duty": out["units"]["cold"]["heat"]});
    let t = solved(&file).unwrap()["streams"]["liquor"]["t"]
        .as_f64()
        .unwrap();
    assert!((t - 243.15).abs() < 1e-6, "{t}");
    // Half of a pure compound frozen by half its heat of fusion.
    file["units"]["melter"] = json!({"kind": "heater", "in": ["crystals"], "out": ["product"], "outlet-temperature": "20 C"});
    let error = solved(&file).unwrap_err().to_string();
    assert!(error.contains("crystals come in"), "{error}");
}

#[test]
fn a_pure_compound_freezes_by_halves() {
    let (m, solids) = model("pr", &["benzene"]);
    let warm = processworks::flash::tp(&*m, 280.0, ATM, &[1.0])
        .unwrap()
        .h();
    let e = solids::reach(
        &*m,
        ATM,
        &[1.0],
        &solids,
        Target::Enthalpy(warm - 5_000.0),
        280.0,
    )
    .unwrap();
    let there: Vec<Kind> = e.phases.iter().map(|p| p.kind).collect();
    assert_eq!(there, [Kind::Liquid, Kind::Solid]);
    assert!((e.t - 278.68).abs() < 0.01 && (e.h() - warm + 5_000.0).abs() < 1e-6);
    assert!((e.solids().next().unwrap().fraction - 0.489).abs() < 0.03);
}

#[test]
fn wrong_crystallizers_say_why() {
    let sheet = |compounds: Value, model: &str, unit: Value| {
        let mut unit = unit;
        unit["kind"] = json!("crystallizer");
        unit["in"] = json!(["feed"]);
        let first = compounds[0].clone();
        json!({"compounds": compounds, "model": model, "units": {"unit": unit},
               "feeds": {"feed": {"t": "60 C", "p": "3 bar", "flow": 1, "composition": {first.as_str().unwrap(): 0.93, compounds[1].as_str().unwrap(): 0.07}}}})
    };
    let brine = || json!(["water", "NaCl"]);
    for (file, says) in [
        (
            sheet(
                brine(),
                "pitzer",
                json!({"out": ["a", "b"], "temperature": "150 C"}),
            ),
            "third outlet",
        ),
        (
            sheet(
                brine(),
                "pitzer",
                json!({"out": ["a", "b"], "temperature": "-40 C"}),
            ),
            "known from",
        ),
        (
            sheet(
                brine(),
                "pitzer",
                json!({"out": ["a", "b"], "vapor-fraction": 0}),
            ),
            "between 0 and 1",
        ),
        (
            sheet(
                json!(["water", "CaCl2"]),
                "pitzer",
                json!({"out": ["a", "b"], "temperature": "20 C"}),
            ),
            "whether CaCl2 freezes",
        ),
        (
            sheet(
                brine(),
                "pr",
                json!({"out": ["a", "b"], "temperature": "20 C"}),
            ),
            "only the model \"pitzer\"",
        ),
        (
            sheet(
                json!(["water", "ethanol"]),
                "pitzer",
                json!({"out": ["a", "b"], "temperature": "20 C"}),
            ),
            "one salt",
        ),
        (
            sheet(
                json!(["benzene", "p-xylene"]),
                "pr",
                json!({"out": ["a", "b"], "temperature": "-90 C"}),
            ),
            "all of it freezes",
        ),
        (
            sheet(
                json!(["benzene", "acetylene"]),
                "pr",
                json!({"out": ["a", "b"], "temperature": "180 K"}),
            ),
            "acetylene",
        ),
        (
            sheet(
                json!(["benzene", "acetylene"]),
                "pr",
                json!({"out": ["a", "b"], "temperature": "0 C", "solids": ["acetylene"]}),
            ),
            "melting",
        ),
        (
            sheet(
                json!(["benzene", "toluene"]),
                "pr",
                json!({"out": ["a", "b"], "temperature": "0 C", "melting": {"toluene": {"point": "178 K", "heat": -1}}}),
            ),
            "can't melt",
        ),
    ] {
        let error = solved(&file).expect_err(says).to_string();
        assert!(error.contains(says), "{says}: {error}");
    }
}

/// Whatever is asked comes out balanced, at equilibrium and with nothing negative, or as an error.
#[test]
fn random_mixtures_freeze_soundly() {
    let mut seed = 1u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as f64 / (1u64 << 31) as f64
    };
    let sheets = [
        ("pitzer", vec!["water", "NaCl"], 250.0..420.0),
        ("pitzer", vec!["water", "MgSO4"], 266.0..372.0),
        ("pitzer", vec!["water", "Na2SO4"], 266.0..420.0),
        (
            "pr",
            vec!["benzene", "cyclohexane", "naphthalene"],
            220.0..360.0,
        ),
        (
            "srk",
            vec!["methane", "carbon dioxide", "nitrogen"],
            100.0..230.0,
        ),
        ("unifac", vec!["water", "acetic acid"], 240.0..400.0),
    ];
    let (mut fine, mut froze) = (0, 0);
    for (kind, names, range) in sheets {
        let (m, solids) = model(kind, &names);
        for _ in 0..120 {
            let raw: Vec<f64> = names.iter().map(|_| next().powi(3) + 1e-9).collect();
            let sum: f64 = raw.iter().sum();
            let z: Vec<f64> = raw.iter().map(|x| x / sum).collect();
            let t = range.start + (range.end - range.start) * next();
            let p = 10f64.powf(4.0 + 2.5 * next());
            let e: Equilibrium = match solids::tp(&*m, t, p, &z, &solids) {
                Ok(e) => e,
                Err(Error::OutOfRange(_)) => continue,
                Err(e) => panic!("{kind} {t} {p} {z:?}: {e}"),
            };
            fine += 1;
            for (i, z) in z.iter().enumerate() {
                let there: f64 = e.phases.iter().map(|a| a.fraction * a.x[i]).sum();
                assert!((there - z).abs() < 1e-9, "{kind} {t} {p}: {there} {z}");
            }
            assert!(
                e.phases
                    .iter()
                    .all(|a| a.fraction >= 0.0 && a.h.is_finite() && a.v > 0.0)
            );
            if e.solids().next().is_some() {
                froze += 1;
                // Back from its enthalpy.
                let Ok(back) =
                    solids::reach(&*m, p, &z, &solids, Target::Enthalpy(e.h()), t * 1.01)
                else {
                    continue;
                };
                assert!(
                    (back.t / t - 1.0).abs() < 1e-6,
                    "{kind} {t} {p} {z:?}: {}",
                    back.t
                );
            }
        }
    }
    println!("{fine} {froze}");
    assert!(fine > 400 && froze > 100, "{fine} {froze}");
}

#[test]
fn the_examples_work() {
    let read = |text: &str| {
        Flowsheet::parse(text)
            .unwrap()
            .solve(None, &|_| ())
            .unwrap()
            .to_json()
    };
    let pan = read(include_str!("../../../examples/evaporator.json"));
    assert!(pan["streams"]["salt"]["mass_flow"].as_f64().unwrap() > 1.5);
    let well = read(include_str!("../../../examples/wellhead.json"));
    let check = &well["units"]["check"];
    assert_eq!(
        (&check["hydrates"], &check["structure"]),
        (&json!(true), &json!("II")),
        "{check}"
    );
}

#[test]
fn amounts_that_are_none_are_refused() {
    let (m, solids) = model("pr", &["water"]);
    for z in [vec![f64::NAN], vec![0.0], vec![-1.0], vec![]] {
        assert!(solids::tp(&*m, 300.0, ATM, &z, &solids).is_err(), "{z:?}");
        assert!(solids::freezing_point(&*m, ATM, &z, &solids).is_err());
    }
    assert!(solids::tp(&*m, f64::NAN, ATM, &[1.0], &solids).is_err());
    // Salt alone is no gas.
    let (m, _) = model("pitzer", &["water", "NaCl"]);
    assert!(processworks::flash::tp(&*m, 298.15, ATM, &[0.0, 1.0]).is_err());
}

/// All but the gas freezes: the last of the liquid must go, though it goes ever more slowly.
#[test]
fn two_solids_under_a_gas_settle() {
    let pressure = 636_270.7;
    for (kind, names, z, t) in [
        (
            "pr",
            ["carbon dioxide", "acetic acid", "naphthalene"],
            [0.294_148_53, 0.312_526_06, 0.393_325_41],
            270.0,
        ),
        // A little under where they melt together.
        (
            "cpa",
            ["methane", "ethylene glycol", "acetic acid"],
            [0.259_441_5, 0.261_617_06, 0.478_941_44],
            241.0,
        ),
    ] {
        let (m, solids) = model(kind, &names);
        let e = solids::tp(&*m, t, pressure, &z, &solids).unwrap();
        let kinds: Vec<Kind> = e.phases.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [Kind::Vapor, Kind::Solid, Kind::Solid]);
        for (i, z) in z.iter().enumerate() {
            let sum: f64 = e.phases.iter().map(|p| p.fraction * p.x[i]).sum();
            assert!((sum - z).abs() < 1e-7);
        }
    }
}
