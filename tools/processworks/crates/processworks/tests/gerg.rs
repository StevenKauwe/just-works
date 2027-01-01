//! GERG-2008 against NIST's AGA8 reference code 2.01 (the source of the constants) and `teqp` 0.23.2 (Python, from the
//! papers), and against itself over random states.

use processworks::models::{Phase, Props, Want, check_consistency, gerg::Gerg};
use processworks::{Compound, Equilibrium, Error, Model, flash};

/// CAS number, molar mass (g/mol) as in the standard, critical point (K, MPa) and acentric factor.
const ALL: [(&str, f64, f64, f64, f64); 21] = [
    ("74-82-8", 16.04246, 190.564, 4.599, 0.011),
    ("7727-37-9", 28.0134, 126.192, 3.396, 0.037),
    ("124-38-9", 44.0095, 304.1282, 7.377, 0.224),
    ("74-84-0", 30.06904, 305.322, 4.872, 0.099),
    ("74-98-6", 44.09562, 369.825, 4.251, 0.152),
    ("75-28-5", 58.1222, 407.817, 3.629, 0.184),
    ("106-97-8", 58.1222, 425.125, 3.796, 0.201),
    ("78-78-4", 72.14878, 460.35, 3.378, 0.227),
    ("109-66-0", 72.14878, 469.7, 3.37, 0.251),
    ("110-54-3", 86.17536, 507.82, 3.034, 0.299),
    ("142-82-5", 100.20194, 540.13, 2.736, 0.349),
    ("111-65-9", 114.22852, 569.32, 2.497, 0.393),
    ("111-84-2", 128.2551, 594.55, 2.281, 0.443),
    ("124-18-5", 142.28168, 617.7, 2.103, 0.488),
    ("1333-74-0", 2.01588, 33.19, 1.315, -0.219),
    ("7782-44-7", 31.9988, 154.595, 5.043, 0.022),
    ("630-08-0", 28.0101, 132.86, 3.494, 0.05),
    ("7732-18-5", 18.01528, 647.096, 22.064, 0.344),
    ("7783-06-4", 34.08088, 373.1, 9.0, 0.1),
    ("7440-59-7", 4.002602, 5.1953, 0.2276, -0.385),
    ("7440-37-1", 39.948, 150.687, 4.863, -0.002),
];

fn compound(i: usize) -> Compound {
    let (cas, mass, tc, pc, omega) = ALL[i];
    Compound {
        name: cas.into(),
        cas: cas.into(),
        molar_mass: mass / 1000.0,
        tc,
        pc: pc * 1e6,
        omega,
        ..Compound::default()
    }
}

fn gerg(which: &[usize]) -> Gerg {
    Gerg::new(which.iter().map(|i| compound(*i)).collect()).unwrap()
}

/// The gas of NIST's own test, with everything in it.
const EVERYTHING: [f64; 21] = [
    0.778_24, 0.02, 0.06, 0.08, 0.03, 0.0015, 0.003, 0.0005, 0.001_65, 0.002_15, 0.000_88,
    0.000_24, 0.000_15, 0.000_09, 0.004, 0.005, 0.002, 0.0001, 0.0025, 0.007, 0.001,
];
/// Methane, nitrogen, carbon dioxide, ethane, propane, butane.
const GAS: ([usize; 6], [f64; 6]) = ([0, 1, 2, 3, 4, 6], [0.85, 0.03, 0.02, 0.06, 0.03, 0.01]);

#[track_caller]
fn near(got: f64, want: f64, relative: f64) {
    assert!(
        (got - want).abs() <= relative * want.abs(),
        "got {got}, want {want}"
    );
}

/// Which compounds, how much of each, temperature, pressure, phase and what the reference gives.
type Case<'a, T> = (&'a [usize], &'a [f64], f64, f64, Phase, T);

#[test]
fn states_match_nist() {
    let all: Vec<usize> = (0..21).collect();
    // Density (mol/m³), h, s, cv, cp, speed of sound.
    let cases: [Case<[f64; 6]>; 3] = [
        (
            &all,
            &EVERYTHING,
            400.0,
            50e6,
            Phase::Vapor,
            [
                12_798.286_260_820_62,
                1_160.280_160_510_973,
                -38.575_903_924_090_89,
                39.029_482_181_563_72,
                58.455_220_510_003_66,
                714.424_884_059_602_4,
            ],
        ),
        (
            &[0, 1, 3, 4, 6],
            &[0.9, 0.02, 0.05, 0.02, 0.01],
            170.0,
            6e6,
            Phase::Liquid,
            [
                20_641.645_741_531_2,
                -12_048.810_412_302_7,
                -82.563_856_428_365_6,
                32.001_871_370_015_1,
                66.247_787_506_259,
                869.746_634_358_899,
            ],
        ),
        (
            &[0, 1, 2, 3, 4, 5, 6, 14, 16, 18],
            &[0.7, 0.05, 0.08, 0.06, 0.04, 0.01, 0.01, 0.02, 0.01, 0.02],
            250.0,
            1e6,
            Phase::Vapor,
            [
                504.215_493_040_599,
                -2_130.429_775_440_19,
                -16.626_002_806_646_1,
                29.119_886_068_924_7,
                39.296_334_783_860_7,
                341.397_972_838_211,
            ],
        ),
    ];
    for (which, x, t, p, phase, want) in cases {
        let m = gerg(which);
        let s = m.state(t, p, x, phase).unwrap();
        let got = [s.density, s.h, s.s, s.cv, s.cp, s.speed_of_sound];
        // NIST's reference state is this crate's, but its constants for it are printed to ten digits.
        let digits = [0.0, 1e-4, 1e-7, 0.0, 0.0, 0.0];
        for ((got, want), digits) in got.into_iter().zip(want).zip(digits) {
            assert!(
                (got - want).abs() <= 2e-12 * want.abs() + digits,
                "got {got}, want {want}"
            );
        }
        let mut props = Props::default();
        m.props(t, p, x, phase, Want::Slopes, &mut props).unwrap();
        let (h, s) = m.heat(t, p, x, &props).unwrap();
        near(1.0 / props.volume, want[0], 2e-12);
        near(h, got[1], 1e-11);
        near(s, got[2], 1e-11);
    }
}

#[test]
fn fugacities_match_teqp() {
    let cases: [Case<&[f64]>; 2] = [
        (
            &[0, 1, 2, 3, 4, 5, 6, 14, 16, 18],
            &[0.7, 0.05, 0.08, 0.06, 0.04, 0.01, 0.01, 0.02, 0.01, 0.02],
            250.0,
            1e6,
            Phase::Vapor,
            &[
                -0.030_139_437_545_160_953,
                0.005_905_187_358_395_136,
                -0.069_873_950_481_951_82,
                -0.109_008_996_690_462_2,
                -0.174_862_006_784_626_07,
                -0.227_262_637_157_873_5,
                -0.240_510_129_994_653_8,
                0.053_074_828_337_469_675,
                0.002_594_183_290_335_798_7,
                -0.088_150_779_420_565_25,
            ],
        ),
        (
            &[0, 1, 3, 4, 6],
            &[0.9, 0.02, 0.05, 0.02, 0.01],
            170.0,
            6e6,
            Phase::Liquid,
            &[
                -1.076_754_535_650_141_1,
                0.666_070_419_099_465_8,
                -4.307_193_865_245_238,
                -6.681_366_591_457_678,
                -8.900_905_944_246_688,
            ],
        ),
    ];
    for (which, x, t, p, phase, want) in cases {
        let mut props = Props::default();
        let m = gerg(which);
        m.props(t, p, x, phase, Want::Fugacity, &mut props).unwrap();
        for (got, want) in props.ln_phi.iter().zip(want) {
            assert!((got - want).abs() < 1e-11, "got {got}, want {want}");
        }
    }
}

#[test]
fn derivatives_match_differences() {
    let all: Vec<usize> = (0..21).collect();
    let (which, x) = GAS;
    let gas = gerg(&which);
    for (t, p) in [(170.0, 1.5e6), (300.0, 1e7), (220.0, 8e6)] {
        for phase in [Phase::Vapor, Phase::Liquid] {
            check_consistency(&gas, t, p, &x, phase, 2e-5);
        }
    }
    check_consistency(&gerg(&all), 350.0, 2e7, &EVERYTHING, Phase::Vapor, 2e-5);
    // Two compounds that aren't there, next to one that is.
    let mut props = Props::default();
    gas.props(
        300.0,
        1e6,
        &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        Phase::Vapor,
        Want::Hessian,
        &mut props,
    )
    .unwrap();
    assert!(props.dn.iter().chain(&props.ln_phi).all(|v| v.is_finite()));
}

/// Against a solution of the equal fugacities with `teqp` and `scipy`.
#[test]
fn dew_and_bubble_points_match_teqp() {
    let (which, z) = GAS;
    let m = gerg(&which);
    let bubble = flash::tv(&m, 160.0, 0.0, &z).unwrap();
    near(bubble.p, 1_688_835.749_623_659_3, 1e-9);
    near(bubble.phases[0].x[1], 0.166_307_976_990_746_6, 1e-9);
    near(1.0 / bubble.phases[1].v, 21_266.637_775_393_81, 1e-9);
    let dew = flash::tv(&m, 200.0, 1.0, &z).unwrap();
    near(dew.p, 148_985.719_336_438_34, 1e-9);
    near(dew.phases[1].x[5], 0.720_027_968_201_589_3, 1e-9);
    let half = flash::tp(&m, 190.0, 3_520_188.047_749_716_3, &z).unwrap();
    near(half.vapor_fraction(), 0.5, 1e-8);
    near(half.phases[1].x[4], 0.058_020_948_542_475_13, 1e-8);
    near(1.0 / half.phases[0].v, 3_420.282_799_646_948, 1e-8);
    near(flash::pv(&m, dew.p, 1.0, &z).unwrap().t, 200.0, 1e-9);
    let back = flash::ph(&m, half.p, half.h(), &z).unwrap();
    near(back.t, 190.0, 1e-7);
    near(flash::ps(&m, half.p, half.s(), &z).unwrap().t, 190.0, 1e-7);
}

#[test]
fn what_it_does_not_cover_is_an_error() {
    let mut odd = compound(0);
    odd.cas = "64-17-5".into();
    assert!(matches!(Gerg::new(vec![odd]), Err(Error::Missing { .. })));
    assert!(Gerg::new(Vec::new()).is_err());
    let m = gerg(&[0, 3]);
    let mut props = Props::default();
    for (t, p) in [
        (59.0, 1e5),
        (701.0, 1e5),
        (300.0, 7.1e7),
        (300.0, 0.0),
        (300.0, -1.0),
        (f64::NAN, 1e5),
        (300.0, f64::NAN),
    ] {
        let got = m.props(t, p, &[0.5, 0.5], Phase::Vapor, Want::Fugacity, &mut props);
        assert!(got.is_err(), "{t} K, {p} Pa");
    }
    // Wet and too cold to see the water condense; without the water it works.
    let m = gerg(&[0, 17]);
    assert!(flash::tp(&m, 200.0, 1e6, &[0.9999, 0.0001]).is_err());
    assert!(flash::tp(&m, 200.0, 1e6, &[1.0, 0.0]).is_ok());
    // Far below what the heavier ones were measured at, its heat capacity turns negative.
    let cold = gerg(&[0, 2, 6, 10]).state(147.0, 1.7e4, &[0.12, 0.12, 0.05, 0.71], Phase::Liquid);
    assert!(cold.is_err());
    // Hotter than it goes.
    assert!(flash::ph(&m, 1e5, 1e6, &[0.5, 0.5]).is_err());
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

#[test]
fn every_random_state_has_an_answer_that_balances() {
    let all: Vec<usize> = (0..21).collect();
    // The gases, how cold each is taken (GERG's water has no liquid below 235 K), and how many states.
    let gases: [(Gerg, &[f64], f64, usize); 3] = [
        (gerg(&GAS.0), &GAS.1, 110.0, 4000),
        (
            // Wet and sour.
            gerg(&[0, 2, 18, 3, 4, 6, 8, 17]),
            &[0.7, 0.08, 0.06, 0.06, 0.04, 0.02, 0.01, 0.03],
            235.0,
            1500,
        ),
        (gerg(&all), &EVERYTHING, 235.0, 300),
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    let mut counts = [0; 4];
    let (mut failed, mut tried) = (Vec::new(), 0);
    for (m, base, coldest, states) in &gases {
        for k in 0..*states {
            let mut z: Vec<f64> = base
                .iter()
                .map(|b| b * 3f64.powf(2.0 * random(&mut seed) - 1.0))
                .collect();
            let sum: f64 = z.iter().sum();
            z.iter_mut().for_each(|z| *z /= sum);
            let t = coldest + (600.0 - coldest) * random(&mut seed).powi(2);
            let p = (1e4f64.ln() + 8.5 * random(&mut seed)).exp();
            let e = flash::tp(m, t, p, &z);
            // Some of them back from their enthalpy and entropy.
            let back = e.clone().and_then(|e| {
                if k % 20 > 0 {
                    return Ok((e.t, e.t));
                }
                Ok((flash::ph(m, p, e.h(), &z)?.t, flash::ps(m, p, e.s(), &z)?.t))
            });
            tried += 1;
            match (e, back) {
                (Ok(e), Ok((by_h, by_s))) => {
                    if (by_h - t).abs().max((by_s - t).abs()) > 1e-4 {
                        failed.push(format!("{t} K {p} Pa {z:?}: back to {by_h} and {by_s}"));
                    }
                    if let Some(wrong) = wrong(&e, &z) {
                        failed.push(format!("{t} K {p} Pa {z:?}: {wrong}"));
                    }
                    counts[e.phases.len()] += 1;
                }
                (Err(e), _) | (_, Err(e)) => failed.push(format!("{t} K {p} Pa {z:?}: {e}")),
            }
        }
    }
    println!("phases {counts:?}, failed {} of {tried}", failed.len());
    assert!(failed.is_empty(), "{}\n{failed:#?}", failed.len());
    assert!(counts[2] > 1000 && counts[3] > 100);
}

/// Three quarters of the mean critical temperature is colder than the model goes.
#[test]
fn the_heat_of_a_wet_light_gas_leads_back() {
    let of = ["water", "hydrogen", "ethane", "oxygen"]
        .map(|n| processworks::compounds::find(n).unwrap());
    let m = Gerg::new(of.into()).unwrap();
    let z = [0.006_033, 0.801_107, 0.000_347, 0.192_513];
    let e = flash::tp(&m, 489.78, 1.7305e5, &z).unwrap();
    near(flash::ph(&m, e.p, e.h(), &z).unwrap().t, e.t, 1e-7);
    near(flash::ps(&m, e.p, e.s(), &z).unwrap().t, e.t, 1e-7);
}
