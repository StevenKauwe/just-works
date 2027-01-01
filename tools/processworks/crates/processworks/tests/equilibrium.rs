//! Phase equilibrium with cubic equations against `thermo` 0.6.1 (Python, an independent implementation), given the
//! same constants, and against itself over random states.

use processworks::models::cubic::{Cubic, Kind};
use processworks::models::{Phase, Props, Want, check_consistency};
use processworks::{Compound, Curve, Equilibrium, Model, compounds::Form, flash};

fn compound(tc: f64, pc: f64, omega: f64) -> Compound {
    Compound {
        name: format!("tc {tc}"),
        molar_mass: 0.03,
        tc,
        pc,
        omega,
        cp_gas: Some(Curve::new(
            Form::Polynomial([33.0, 0.0, 0.0, 0.0, 0.0]),
            50.0,
            1500.0,
        )),
        ..Compound::default()
    }
}

/// Methane, ethane, propane, nitrogen.
fn gas(kind: Kind) -> Cubic {
    let of = [
        (190.564, 4.599e6, 0.011_55),
        (305.32, 4.872e6, 0.0995),
        (369.83, 4.248e6, 0.1523),
        (126.2, 3.398e6, 0.0377),
    ];
    Cubic::new(kind, of.map(|(t, p, w)| compound(t, p, w)).to_vec()).unwrap()
}

/// Water, butane, methane: two liquids and a gas.
fn wet() -> Cubic {
    let of = [
        (647.1, 2.2064e7, 0.3443),
        (425.12, 3.796e6, 0.2002),
        (190.564, 4.599e6, 0.011_55),
    ];
    let mut m = Cubic::new(Kind::Pr, of.map(|(t, p, w)| compound(t, p, w)).to_vec()).unwrap();
    m.set_interaction(0, 1, 0.5);
    m.set_interaction(0, 2, 0.45);
    m.set_interaction(1, 2, 0.0133);
    m
}

const Z: [f64; 4] = [0.6, 0.2, 0.15, 0.05];

#[track_caller]
fn near(got: f64, want: f64, relative: f64) {
    assert!(
        (got - want).abs() <= relative * want.abs(),
        "got {got}, want {want}"
    );
}

#[test]
fn derivatives_match_differences() {
    for kind in [Kind::Pr, Kind::Pr78, Kind::Srk, Kind::Prsv2] {
        let mut m = gas(kind);
        m.set_interaction(0, 2, 0.05);
        m.set_polar(1, [0.02, 0.1, 0.5]);
        for (t, p) in [(220.0, 2e6), (180.0, 5e5), (330.0, 1.5e7)] {
            for phase in [Phase::Vapor, Phase::Liquid] {
                check_consistency(&m, t, p, &Z, phase, 1e-5);
            }
        }
    }
}

#[test]
fn two_phases_match_thermo() {
    let e = flash::tp(&gas(Kind::Pr), 220.0, 2e6, &Z).unwrap();
    near(e.vapor_fraction(), 0.675_271_135_411_034_3, 1e-7);
    near(e.h(), -7_682.925_074_173_19, 1e-7);
    near(e.s(), -45.726_609_639_588_53, 1e-7);
    near(e.phases[1].x[2], 0.412_764_457_432_412_6, 1e-7);
    near(e.phases[1].v, 5.969_335_218_217_81e-05, 1e-7);
    near(e.phases[1].ln_phi[3], 2.588_371_978_584_966, 1e-7);
    let e = flash::tp(&gas(Kind::Srk), 220.0, 2e6, &Z).unwrap();
    near(e.vapor_fraction(), 0.677_722_523_752_618_2, 1e-7);
    near(e.h(), -7_722.122_907_949_632_5, 1e-7);
}

#[test]
fn three_phases_match_thermo() {
    let e = flash::tp(&wet(), 300.0, 2e6, &[0.4, 0.3, 0.3]).unwrap();
    assert_eq!(e.phases.len(), 3);
    near(e.vapor_fraction(), 0.328_776_431_647_427_04, 1e-6);
    near(e.h(), -23_729.029_727_489_444, 1e-6);
    let water = e
        .liquids()
        .max_by(|a, b| a.x[0].total_cmp(&b.x[0]))
        .unwrap();
    near(water.fraction, 0.399_346_395_743_165_05, 1e-6);
    near(water.x[2], 1.220_995_090_613_373_4e-07, 1e-5);
}

#[test]
fn boundaries_match_thermo() {
    let m = gas(Kind::Pr);
    near(
        flash::pv(&m, 2e6, 0.0, &Z).unwrap().t,
        167.160_602_333_875_54,
        1e-7,
    );
    near(
        flash::pv(&m, 2e6, 1.0, &Z).unwrap().t,
        259.429_833_324_218_63,
        1e-7,
    );
    near(
        flash::tv(&m, 220.0, 0.0, &Z).unwrap().p,
        6_182_420.998_948_949,
        1e-7,
    );
    near(
        flash::tv(&m, 220.0, 1.0, &Z).unwrap().p,
        366_740.276_578_728_6,
        1e-7,
    );
    near(
        flash::tv(&m, 220.0, 0.5, &Z).unwrap().p,
        3_550_401.311_991_813_6,
        1e-7,
    );
}

#[test]
fn enthalpy_and_entropy_lead_back_to_the_state() {
    let m = gas(Kind::Pr);
    let e = flash::ph(&m, 2e6, -3000.0, &Z).unwrap();
    near(e.t, 254.826_417_906_995_1, 1e-7);
    near(e.vapor_fraction(), 0.951_190_905_710_321_7, 1e-6);
    for (m, z) in [(&m, &Z[..]), (&wet(), &[0.4, 0.3, 0.3])] {
        for t in [200.0, 280.0, 340.0, 500.0] {
            let e = flash::tp(m, t, 2e6, z).unwrap();
            near(flash::ph(m, 2e6, e.h(), z).unwrap().t, t, 1e-6);
            near(flash::ps(m, 2e6, e.s(), z).unwrap().t, t, 1e-6);
        }
    }
}

#[test]
fn a_pure_compound_boils_at_one_temperature() {
    let m = Cubic::new(Kind::Pr, vec![compound(369.83, 4.248e6, 0.1523)]).unwrap();
    let p = flash::saturation_pressure(&m, 300.0).unwrap();
    let (l, v) = (
        flash::pv(&m, p, 0.0, &[1.0]).unwrap(),
        flash::pv(&m, p, 1.0, &[1.0]).unwrap(),
    );
    near(l.t, 300.0, 1e-8);
    let middle = 0.7 * l.h() + 0.3 * v.h();
    let e = flash::ph(&m, p, middle, &[1.0]).unwrap();
    near(e.t, 300.0, 1e-7);
    near(e.vapor_fraction(), 0.3, 1e-5);
    // Above the critical point there is nothing to boil.
    assert!(flash::saturation_pressure(&m, 380.0).is_err());
}

/// A small generator, so that the states are the same everywhere.
fn random(seed: &mut u64) -> f64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 11) as f64 / (1u64 << 53) as f64
}

/// What is wrong with an equilibrium: amounts that don't add up or fugacities that differ.
fn wrong(e: &Equilibrium, z: &[f64]) -> Option<String> {
    for (i, &z) in z.iter().enumerate() {
        let total: f64 = e.phases.iter().map(|p| p.fraction * p.x[i]).sum();
        if (total - z).abs() > 1e-8 {
            return Some(format!("compound {i}: {total} of {z}"));
        }
        let first = &e.phases[0];
        for p in &e.phases[1..] {
            let gap = (p.x[i] / first.x[i]).ln() + p.ln_phi[i] - first.ln_phi[i];
            if gap.abs() > 1e-6 && p.x[i].min(first.x[i]) > 1e-13 {
                return Some(format!("fugacity {i} off by {gap}"));
            }
        }
    }
    None
}

/// A phase that would lower the Gibbs energy of `e`, looked for from compositions that have nothing to do with how the
/// flash looks: a few nearly pure and the rest at random.
fn missing(m: &dyn Model, e: &Equilibrium, seed: &mut u64) -> Option<String> {
    let n = e.z.len();
    let first = &e.phases[0];
    let potential: Vec<f64> = (0..n).map(|i| first.x[i].ln() + first.ln_phi[i]).collect();
    let mut props = Props::default();
    for trial in 0..2 * n + 6 {
        let phase = [Phase::Liquid, Phase::Vapor][trial % 2];
        let mut w: Vec<f64> = (0..n)
            .map(|i| match trial / 2 {
                pure if pure == i => 1.0,
                pure if pure < n => 1e-4,
                _ => 10f64.powf(-6.0 * random(seed) * random(seed)),
            })
            .collect();
        for _ in 0..300 {
            let sum: f64 = w.iter().sum();
            let x: Vec<f64> = w.iter().map(|w| w / sum).collect();
            m.props(e.t, e.p, &x, phase, Want::Fugacity, &mut props)
                .unwrap();
            let distance: f64 = (0..n)
                .map(|i| x[i] * (x[i].ln() + props.ln_phi[i] - potential[i]))
                .sum();
            if distance < -1e-6 {
                return Some(format!("{x:?} would form ({distance:.1e})"));
            }
            let next: Vec<f64> = (0..n)
                .map(|i| (potential[i] - props.ln_phi[i]).exp())
                .collect();
            let change: f64 = (0..n).map(|i| (next[i] / w[i]).ln().abs()).sum();
            w = next;
            if change < 1e-8 {
                break;
            }
        }
    }
    None
}

#[test]
fn no_phase_is_missed() {
    let m = wet();
    let mut seed = 23;
    // Two of the phases look like the whole answer here.
    let mut states = vec![
        (162.10, 3.7501e5, vec![0.5105, 0.3132, 0.1763]),
        (174.1212, 5.265_45e5, vec![0.6063, 0.2464, 0.1473]),
        (237.3541, 1.622_19e6, vec![0.5223, 0.3837, 0.0940]),
    ];
    for (t, p, z) in &states {
        assert_eq!(flash::tp(&m, *t, *p, z).unwrap().phases.len(), 3);
    }
    states.extend((0..10_000).map(|_| {
        let z = (0..3).map(|_| random(&mut seed).powi(2) + 1e-9).collect();
        let t = 150.0 + 400.0 * random(&mut seed);
        (t, (1e4f64.ln() + 7.6 * random(&mut seed)).exp(), z)
    }));
    for (t, p, z) in &states {
        let e = flash::tp(&m, *t, *p, z).unwrap();
        if let Some(new) = missing(&m, &e, &mut seed) {
            panic!("{t} K {p} Pa {z:?}: {} phases, but {new}", e.phases.len());
        }
    }
}

#[test]
fn every_random_state_has_an_answer_that_balances() {
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    let (light, wet) = (gas(Kind::Pr), wet());
    let mut counts = [0; 4];
    let (mut failed, mut tried) = (Vec::new(), 0);
    for _ in 0..20000 {
        for m in [&light, &wet] {
            let n = m.compounds().len();
            let mut z: Vec<f64> = (0..n).map(|_| random(&mut seed).powi(2)).collect();
            let sum: f64 = z.iter().sum();
            z.iter_mut().for_each(|z| *z /= sum);
            let t = 110.0 + 450.0 * random(&mut seed);
            let p = (1e4f64.ln() + 7.6 * random(&mut seed)).exp();
            tried += 1;
            match flash::tp(m, t, p, &z) {
                Ok(e) => {
                    if let Some(wrong) = wrong(&e, &z) {
                        failed.push(format!("{t} K {p} Pa {z:?}: {wrong}"));
                    }
                    counts[e.phases.len()] += 1;
                }
                Err(e) => failed.push(format!("{t} K {p} Pa {z:?}: {e}")),
            }
        }
    }
    println!("phases {counts:?}, failed {} of {tried}", failed.len());
    assert!(failed.is_empty(), "{}\n{failed:#?}", failed.len());
    assert!(counts[2] > 1000 && counts[3] > 100);
}

fn named(kind: &str, names: &[&str]) -> std::sync::Arc<dyn Model> {
    let of = names
        .iter()
        .map(|n| processworks::compounds::find(n).unwrap())
        .collect();
    processworks::models::build(kind, of, serde_json::Map::new()).unwrap()
}

/// At a low pressure the liquid's root is as small as the pressure and drowns in the cubic's formula.
#[test]
fn saturation_holds_at_very_low_pressures() {
    for (kind, name, t, p) in [
        ("pr", "toluene", 160.0, 2.744_313_9e-3),
        ("srk", "toluene", 160.0, 1.579_285_46e-3),
        ("pr", "n-hexadecane", 260.0, 4.178_195_0e-3),
    ] {
        let model = named(kind, &[name]);
        near(flash::saturation_pressure(&*model, t).unwrap(), p, 1e-6);
        // The slope of ln p against 1/T is as good as straight over a kelvin.
        let ln = |t: f64| flash::saturation_pressure(&*model, t).unwrap().ln();
        near(0.5 * (ln(t - 0.5) + ln(t + 0.5)), ln(t), 1e-3);
    }
}

/// The first phase that wants to form is a vapour that leads nowhere; the answer is a second liquid.
#[test]
fn a_second_liquid_is_found_past_a_vapour_that_is_none() {
    let model = named("cpa", &["ethylene glycol", "methanol", "toluene"]);
    let z = [0.509_883_842, 0.274_467_385, 0.215_648_773];
    for t in [266.783_179_843_668_34, 266.78, 267.3] {
        let e = flash::tp(&*model, t, 329_214.058, &z).unwrap();
        assert_eq!(e.phases.len(), 2, "at {t} K");
    }
}

/// Water and ammonia attract each other so much that plain substitution circles.
#[test]
fn ammonia_and_water_make_a_liquid_of_their_own() {
    let model = named(
        "pr",
        &[
            "carbon monoxide",
            "ethane",
            "ammonia",
            "helium",
            "ethylene",
            "water",
        ],
    );
    let z = [
        0.126_579_6,
        0.308_447_5,
        0.141_238_5,
        0.350_987_8,
        0.025_055_5,
        0.047_691_1,
    ];
    let e = flash::tp(&*model, 124.220_885_8, 2.462_061_18e6, &z).unwrap();
    for i in 0..z.len() {
        let activity = |k: usize| e.phases[k].x[i].ln() + e.phases[k].ln_phi[i];
        for k in 1..e.phases.len() {
            if e.phases[k].x[i] > 1e-12 && e.phases[0].x[i] > 1e-12 {
                assert!((activity(k) - activity(0)).abs() < 1e-6);
            }
        }
    }
}

/// Closing in on a bubble point there is less and less vapour, down to where the energy no longer shows it.
#[test]
fn a_bubble_point_over_two_liquids() {
    let model = named("srk", &["propane", "hexane", "water"]);
    let z = [0.108_954_825_9, 0.376_110_227_0, 0.514_934_947_1];
    let e = flash::pv(&*model, 30_410.507, 0.0, &z).unwrap();
    near(e.t, 238.188, 1e-4);
    assert!(
        flash::tp(&*model, e.t + 0.01, e.p, &z)
            .unwrap()
            .vapor()
            .is_some()
    );
    assert!(
        flash::tp(&*model, e.t - 0.01, e.p, &z)
            .unwrap()
            .vapor()
            .is_none()
    );
}

/// Two dense phases, neither of which passes for a vapour by itself: the share asked for is still the share given.
#[test]
fn the_vapour_fraction_is_the_one_asked_for() {
    let model = named("gerg", &["methane", "carbon dioxide", "heptane"]);
    let z = [0.500_408_81, 0.464_350_91, 0.035_240_28];
    let e = flash::tv(&*model, 273.776_48, 0.5, &z).unwrap();
    near(e.vapor_fraction(), 0.5, 1e-9);
    near(e.p, 1.235_380_6e7, 1e-5);
    // Here only the name of the light phase changes. That is no bubble point.
    assert!(flash::tv(&*model, 273.776_48, 0.0, &z).is_err());
}

/// An enthalpy out of reach is an error that says so, and soon.
#[test]
fn an_enthalpy_out_of_reach_says_so() {
    let model = named("pc-saft", &["water", "methanol", "hexane"]);
    let error = flash::ph(&*model, 1e5, -3e5, &[0.3, 0.3, 0.4]).unwrap_err();
    assert!(error.to_string().contains("no enthalpy of"), "{error}");
}

/// Vapour over two liquids, the share of vapour rising steadily between bubble and dew point.
#[test]
fn some_vapour_over_two_liquids() {
    let model = named("unifac", &["water", "cyclohexane", "ethanol"]);
    let z = [0.142_701_787_4, 0.552_563_142_3, 0.304_735_070_3];
    let e = flash::pv(&*model, 70_203.905_523_67, 0.02, &z).unwrap();
    near(e.vapor_fraction(), 0.02, 1e-8);
    assert_eq!(e.phases.len(), 3);
}

/// Two liquids that hide a third composition of halves. The pure compounds as starts all led elsewhere.
#[test]
fn a_liquid_of_halves_is_found() {
    let of = ["methanol", "n-hexane"].map(|n| processworks::compounds::find(n).unwrap());
    // Made-up constants, alike for both.
    let options = serde_json::json!({
        "pairs": [{"of": ["methanol", "n-hexane"], "b12": 7000, "b21": 7000, "alpha": 0.45}]
    });
    let options = options.as_object().unwrap().clone();
    let model = processworks::models::build("nrtl", of.into(), options).unwrap();
    let z = [0.926_879_641, 0.073_120_359];
    let e = flash::tp(&*model, 266.281_539_717, 16_772.5, &z).unwrap();
    assert_eq!(e.phases.len(), 2, "{e:?}");
    let mut seed = 5;
    assert_eq!(missing(&*model, &e, &mut seed), None);
}

/// At these pressures the share of vapour falls, or falls and rises, with temperature, and Wilson's K-values are no guide.
#[test]
fn a_share_of_vapour_is_found_at_high_pressures() {
    for (kind, names, z, t, p) in [
        (
            "pr",
            vec!["nitrogen", "n-decane"],
            vec![0.620_877_58, 0.379_122_42],
            409.99,
            12_924_514.3,
        ),
        (
            "gerg",
            vec!["n-butane", "helium", "methane"],
            vec![0.005_55, 0.574_39, 0.420_06],
            178.5,
            1.182_2e7,
        ),
    ] {
        let model = named(kind, &names);
        let share = flash::tp(&*model, t, p, &z).unwrap().vapor_fraction();
        assert!(share > 0.1 && share < 0.99, "{share}");
        let e = flash::pv(&*model, p, share, &z).unwrap();
        near(e.vapor_fraction(), share, 1e-8);
        assert_eq!(wrong(&e, &z), None);
    }
}

/// Around 137 K, on the way to the answer, the model has a gap.
#[test]
fn a_gap_in_the_model_is_stepped_over() {
    let model = named(
        "cpa",
        &["methanol", "n-hexane", "nitrogen", "n-decane", "water"],
    );
    let z = [
        0.057_567_156,
        0.043_106_756,
        0.874_798_962,
        0.003_329_761,
        0.021_197_365,
    ];
    let e = flash::tp(&*model, 392.07, 67_026.5, &z).unwrap();
    near(flash::ph(&*model, e.p, e.h(), &z).unwrap().t, e.t, 1e-7);
}

/// Where nitrogen's attraction has faded in Soave's form, at 1030 K, a mixture's enthalpy goes on without a jump, so
/// that there is a state for every enthalpy.
#[test]
fn a_hot_gas_has_a_state_at_every_enthalpy() {
    for kind in ["srk", "pr"] {
        let model = named(kind, &["nitrogen", "propane", "hexane"]);
        let z = [0.354, 0.501, 0.145];
        for step in 0..90 {
            let t = 950.0 + 5.0 * f64::from(step);
            let h = |t: f64| flash::tp(&*model, t, 1.5e6, &z).unwrap().h();
            let middle = 0.5 * (h(t) + h(t + 5.0));
            let found = flash::ph(&*model, 1.5e6, middle, &z).unwrap();
            near(found.t, t + 2.5, 1e-5);
        }
    }
}
