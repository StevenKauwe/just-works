//! Water and steam against the verification tables of the IAPWS releases (R7-97, R12-08, R15-11) and `iapws` 1.5.5
//! (Python), and as a model for the flashes, over the whole range and along the edges of its regions.

use processworks::models::steam::{self, Point, State, Steam};
use processworks::models::{Phase, check_consistency};
use processworks::{Compound, Kind, Model, P_REF, T_REF, flash};

fn water() -> Steam {
    Steam::new(Compound {
        name: "water".into(),
        cas: "7732-18-5".into(),
        molar_mass: 0.018_015_268,
        tc: 647.096,
        pc: 22.064e6,
        omega: 0.3443,
        ..Compound::default()
    })
    .unwrap()
}

#[track_caller]
fn near(got: f64, want: f64, relative: f64) {
    assert!(
        (got - want).abs() <= relative * want.abs(),
        "got {got}, want {want}"
    );
}

/// Tables 5, 15, 33 and 42: temperature (K), pressure (MPa), volume (m³/kg), enthalpy (kJ/kg), entropy and heat
/// capacity (kJ/(kg K)), speed of sound (m/s), each to nine digits.
#[test]
fn single_phases_match_the_release() {
    for [t, p, v, h, s, cp, w] in [
        // Region 1.
        [
            300.0,
            3.0,
            0.100_215_168e-2,
            0.115_331_273e3,
            0.392_294_792,
            0.417_301_218e1,
            0.150_773_921e4,
        ],
        [
            300.0,
            80.0,
            0.971_180_894e-3,
            0.184_142_828e3,
            0.368_563_852,
            0.401_008_987e1,
            0.163_469_054e4,
        ],
        [
            500.0,
            3.0,
            0.120_241_800e-2,
            0.975_542_239e3,
            0.258_041_912e1,
            0.465_580_682e1,
            0.124_071_337e4,
        ],
        // Region 2.
        [
            300.0,
            0.0035,
            0.394_913_866e2,
            0.254_991_145e4,
            0.852_238_967e1,
            0.191_300_162e1,
            0.427_920_172e3,
        ],
        [
            700.0,
            0.0035,
            0.923_015_898e2,
            0.333_568_375e4,
            0.101_749_996e2,
            0.208_141_274e1,
            0.644_289_068e3,
        ],
        [
            700.0,
            30.0,
            0.542_946_619e-2,
            0.263_149_474e4,
            0.517_540_298e1,
            0.103_505_092e2,
            0.480_386_523e3,
        ],
        // Region 3, tabled by density.
        [
            650.0,
            0.255_837_018e2,
            1.0 / 500.0,
            0.186_343_019e4,
            0.405_427_273e1,
            0.138_935_717e2,
            0.502_005_554e3,
        ],
        [
            650.0,
            0.222_930_643e2,
            1.0 / 200.0,
            0.237_512_401e4,
            0.485_438_792e1,
            0.446_579_342e2,
            0.383_444_594e3,
        ],
        [
            750.0,
            0.783_095_639e2,
            1.0 / 500.0,
            0.225_868_845e4,
            0.446_971_906e1,
            0.634_165_359e1,
            0.760_696_041e3,
        ],
        // Region 5.
        [
            1500.0,
            0.5,
            0.138_455_090e1,
            0.521_976_855e4,
            0.965_408_875e1,
            0.261_609_445e1,
            0.917_068_690e3,
        ],
        [
            1500.0,
            30.0,
            0.230_761_299e-1,
            0.516_723_514e4,
            0.772_970_133e1,
            0.272_724_317e1,
            0.928_548_002e3,
        ],
        [
            2000.0,
            30.0,
            0.311_385_219e-1,
            0.657_122_604e4,
            0.853_640_523e1,
            0.288_569_882e1,
            0.106_736_948e4,
        ],
    ] {
        let a = steam::at_tp(t, p * 1e6).unwrap();
        // Close to the critical point the ninth digit of the pressure moves the seventh of the rest.
        let digits = if t == 650.0 { 1e-7 } else { 6e-9 };
        near(a.v, v, digits);
        near(a.h, h * 1e3, digits);
        near(a.s, s * 1e3, digits);
        near(a.cp, cp * 1e3, digits);
        near(a.speed_of_sound, w, digits);
    }
}

/// Tables 35 and 36.
#[test]
fn boiling_matches_the_release() {
    for (t, p) in [
        (300.0, 0.353_658_941e-2),
        (500.0, 0.263_889_776e1),
        (600.0, 0.123_443_146e2),
    ] {
        near(steam::saturation_pressure(t).unwrap(), p * 1e6, 5e-9);
    }
    for (p, t) in [(0.1, 372.755_919), (1.0, 453.035_632), (10.0, 584.149_488)] {
        near(steam::saturation_temperature(p * 1e6).unwrap(), t, 5e-9);
    }
    // Both ways round all along the line, up to the critical point.
    for i in 0..=5000 {
        let t = 273.15 + (647.096 - 273.15) * f64::from(i) / 5000.0;
        let p = steam::saturation_pressure(t).unwrap();
        near(steam::saturation_temperature(p).unwrap(), t, 1e-9);
        let (liquid, vapor) = steam::saturation(t).unwrap();
        if i < 5000 {
            assert!(liquid.v < vapor.v && liquid.h < vapor.h, "{t} K");
        } else {
            near(liquid.v, vapor.v, 1e-6);
        }
    }
}

/// R12-08, table 4, and R15-11, table 4 and, with IF97's own densities and heat capacities, tables 7 and 8.
#[test]
fn transport_matches_the_releases() {
    let at = |t: f64, rho: f64| Point {
        t,
        v: 1.0 / rho,
        // Hardly compressible: no critical enhancement.
        compressibility: 0.0,
        ..steam::at_tp(300.0, 1e5).unwrap()
    };
    for (t, rho, want) in [
        (298.15, 998.0, 889.735_100),
        (298.15, 1200.0, 1_437.649_467),
        (373.15, 1000.0, 307.883_622),
        (433.15, 1.0, 14.538_324),
        (433.15, 1000.0, 217.685_358),
        (873.15, 1.0, 32.619_287),
        (873.15, 100.0, 35.802_262),
        (873.15, 600.0, 77.430_195),
        (1173.15, 1.0, 44.217_245),
    ] {
        near(at(t, rho).viscosity().unwrap(), want * 1e-6, 5e-8);
    }
    near(
        at(298.15, 998.0).conductivity().unwrap(),
        0.607_712_868,
        2e-9,
    );
    near(
        at(298.15, 1200.0).conductivity().unwrap(),
        0.799_038_144,
        2e-9,
    );
    for (t, p, want) in [
        (620.0, 20.0, 0.481_485_195),
        (620.0, 50.0, 0.545_038_940),
        (650.0, 0.3, 0.052_231_102_4),
        (800.0, 50.0, 0.177_709_914),
    ] {
        let a = steam::at_tp(t, p * 1e6).unwrap();
        near(a.conductivity().unwrap(), want, 1e-8);
    }
    assert!(steam::at_tp(1200.0, 1e5).unwrap().viscosity().is_err());
}

/// The temperatures and pressures of a grid over everything, with points on both sides of every edge.
fn grid() -> Vec<(f64, f64)> {
    let around = |at: f64| [1.0 - 1e-6, 1.0 - 1e-10, 1.0, 1.0 + 1e-10, 1.0 + 1e-6].map(|f| at * f);
    let mut states = Vec::new();
    let mut temperatures: Vec<f64> = (0..=100).map(|i| 273.16 + 7.999 * f64::from(i)).collect();
    temperatures.extend((0..60).map(|i| 1080.0 + 20.0 * f64::from(i)));
    temperatures.extend((0..=40).map(|i| 640.0 + 0.5 * f64::from(i)));
    for edge in [623.15, 647.096, 863.15, 1073.15] {
        temperatures.extend(around(edge));
    }
    for t in temperatures {
        let top: f64 = if t > 1073.15 { 50e6 } else { 100e6 };
        let mut pressures: Vec<f64> = (0..=40)
            .map(|i| 700.0 * (top / 700.0).powf(f64::from(i) / 40.0))
            .collect();
        if let Ok(p) = steam::saturation_pressure(t) {
            pressures.extend(around(p));
        }
        let edge =
            1e6 * (348.051_856_289_69 - 1.167_185_987_997_5 * t + 1.019_297_003_932_6e-3 * t * t);
        if (623.15..=863.15).contains(&t) {
            pressures.extend(around(edge));
        }
        states.extend(pressures.into_iter().filter(|p| *p <= top).map(|p| (t, p)));
    }
    states
}

#[test]
fn enthalpy_and_entropy_lead_back_to_the_state_everywhere() {
    let model = water();
    let mass = 0.018_015_268;
    let states = grid();
    let mut failed = Vec::new();
    for &(t, p) in &states {
        let a = steam::at_tp(t, p).unwrap();
        // Where regions meet, the same enthalpy can belong to both sides of the gap between them; around the critical
        // point the heat capacity is so large that the temperature says little. So compare what was asked for.
        let gap = |got: f64, want: f64, gap: f64| (got - want).abs() > gap;
        for (by, state, got, want, step) in [
            (
                "ph",
                steam::at_ph(p, a.h),
                State::h as fn(&State) -> f64,
                a.h,
                150.0,
            ),
            ("ps", steam::at_ps(p, a.s), State::s, a.s, 0.2),
        ] {
            match state {
                Ok(b) => {
                    if gap(got(&b), want, step) || gap(b.t(), t, 0.1) {
                        failed.push(format!("{by} {t} K {p} Pa: {b:?}"));
                    }
                }
                Err(e) => failed.push(format!("{by} {t} K {p} Pa: {e}")),
            }
        }
        let e = flash::tp(&model, t, p, &[1.0]).unwrap();
        near(e.v(), a.v * mass, 1e-14);
        for (by, back) in [
            ("model ph", flash::ph(&model, p, e.h(), &[1.0])),
            ("model ps", flash::ps(&model, p, e.s(), &[1.0])),
        ] {
            match back {
                Ok(b) => {
                    if gap(b.h(), e.h(), 150.0 * mass) || gap(b.t, t, 0.1) {
                        failed.push(format!("{by} {t} K {p} Pa: {} K", b.t));
                    }
                }
                Err(e) => failed.push(format!("{by} {t} K {p} Pa: {e}")),
            }
        }
    }
    println!("failed {} of {}", failed.len(), 4 * states.len());
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn the_model_boils_where_the_release_says() {
    let model = water();
    for i in 0..200 {
        let t = 273.5 + 1.868 * f64::from(i);
        let p = steam::saturation_pressure(t).unwrap();
        let (liquid, vapor) = steam::saturation(t).unwrap();
        for share in [0.0, 0.3, 1.0] {
            let by_t = flash::tv(&model, t, share, &[1.0]).unwrap();
            let by_p = flash::pv(&model, p, share, &[1.0]).unwrap();
            near(by_t.p, p, 1e-11);
            near(by_p.t, t, 1e-11);
            near(by_t.vapor_fraction(), share, 1e-9);
            near(by_p.vapor_fraction(), share, 1e-9);
        }
        // Half boiled off, by enthalpy and by entropy, per mole and per kilogram.
        let middle = flash::tv(&model, t, 0.5, &[1.0]).unwrap();
        near(
            middle.h(),
            model_h(&model, 0.5 * (liquid.h + vapor.h)),
            1e-6,
        );
        let by_h = flash::ph(&model, p, middle.h(), &[1.0]).unwrap();
        near(by_h.t, t, 1e-9);
        near(by_h.vapor_fraction(), 0.5, 2e-5);
        let by_s = steam::at_ps(p, 0.5 * (liquid.s + vapor.s)).unwrap();
        near(by_s.quality().unwrap(), 0.5, 1e-7);
        near(by_s.t(), t, 1e-9);
    }
    assert!(flash::tv(&model, 650.0, 0.5, &[1.0]).is_err());
    assert!(flash::pv(&model, 23e6, 0.5, &[1.0]).is_err());
}

/// J/mol from the crate's reference for IF97's J/kg.
fn model_h(model: &Steam, h: f64) -> f64 {
    let a = steam::at_tp(400.0, 1e5).unwrap();
    let e = flash::tp(model, 400.0, 1e5, &[1.0]).unwrap();
    e.h() + (h - a.h) * 0.018_015_268
}

#[test]
fn the_model_is_consistent_and_starts_from_the_ideal_gas() {
    let model = water();
    // Every region.
    for (t, p) in [
        (350.0, 5e6),
        (600.0, 1e6),
        (640.0, 3e7),
        (700.0, 4e7),
        (1500.0, 2e7),
    ] {
        check_consistency(&model, t, p, &[1.0], Phase::Vapor, 3e-6);
    }
    let (h, s) = model.ideal_gas(T_REF, P_REF, &[1.0]).unwrap();
    assert!(h.abs() < 1e-9 && s.abs() < 1e-12);
    // A thin gas is an ideal one.
    let e = flash::tp(&model, 298.15, 1.0, &[1.0]).unwrap();
    assert!(e.phases[0].kind == Kind::Vapor && e.phases[0].ln_phi[0].abs() < 1e-6);
    assert!(e.h().abs() < 0.1);
}

#[test]
fn what_it_does_not_cover_is_an_error() {
    for (t, p) in [
        (273.0, 1e5),
        (2274.0, 1e5),
        (1100.0, 51e6),
        (300.0, 101e6),
        (300.0, 0.0),
        (300.0, -1.0),
        (f64::NAN, 1e5),
        (300.0, f64::NAN),
    ] {
        assert!(steam::at_tp(t, p).is_err(), "{t} K, {p} Pa");
        assert!(flash::tp(&water(), t, p, &[1.0]).is_err(), "{t} K, {p} Pa");
    }
    for (p, h) in [
        (1e5, -1e5),
        (1e5, 1e8),
        (1e5, f64::NAN),
        (f64::INFINITY, 1e6),
        (f64::NAN, 1e6),
        (-1.0, 1e6),
        (3e7, 0.0),
    ] {
        assert!(steam::at_ph(p, h).is_err(), "{p} Pa, {h} J/kg");
        assert!(steam::at_ps(p, h).is_err(), "{p} Pa, {h} J/(kg K)");
    }
    assert!(steam::saturation(648.0).is_err() && steam::saturation(273.0).is_err());
    let other = Compound {
        cas: "74-82-8".into(),
        ..Compound::default()
    };
    assert!(Steam::new(other).is_err());
}
