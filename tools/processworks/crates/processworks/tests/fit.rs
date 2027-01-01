//! Fits against `scipy.optimize.least_squares` 1.x on `thermo` 0.6's activity coefficients, and against parameters
//! that made the measurements. Vapour pressures from Perry's Handbook, 8th edition, table 2-8.

use processworks::fit::{Family, Fitted, Point, fit};
use processworks::models::activity::{Activity, Law, Nrtl, NrtlPair, Setup};
use processworks::models::cubic::{Cubic, Kind};
use processworks::{Compound, Curve, compounds::Form, flash};

fn compound(name: &str, tc: f64, pc: f64, omega: f64, psat: [f64; 5]) -> Compound {
    let constant = |v| Form::Polynomial([v, 0.0, 0.0, 0.0, 0.0]);
    Compound {
        name: name.into(),
        molar_mass: 0.03,
        tc,
        pc,
        omega,
        cp_gas: Some(Curve::new(constant(60.0), 50.0, 1500.0)),
        vapor_pressure: Some(Curve::new(Form::Exponential(psat), 273.16, tc)),
        liquid_density: Some(Curve::new(constant(2e4), 200.0, tc)),
        ..Compound::default()
    }
}

fn ethanol_water() -> [Compound; 2] {
    [
        compound(
            "ethanol",
            514.0,
            6.137e6,
            0.6436,
            [73.304, -7122.3, -7.1424, 2.8853e-06, 2.0],
        ),
        compound(
            "water",
            647.096,
            2.2064e7,
            0.3449,
            [73.649, -7258.2, -7.3037, 4.1653e-06, 2.0],
        ),
    ]
}

const UNIQUAC: Family = Family::Uniquac {
    r: [2.5755, 0.92],
    q: [2.588, 1.4],
};
const WILSON: Family = Family::Wilson {
    v: [5.8685e-5, 1.8069e-5],
};

#[track_caller]
fn close(fitted: &Fitted, values: &[f64], relative: f64) {
    assert_eq!(fitted.parameters.len(), values.len());
    for (p, want) in fitted.parameters.iter().zip(values) {
        assert!(
            (p.value - want).abs() <= relative * want.abs(),
            "{}: {} for {want}",
            p.name,
            p.value
        );
    }
}

#[test]
fn values_and_margins_match_scipy() {
    // Made-up boiling points at 1 atm, rough on purpose.
    let points = [
        (362.5, 0.03, 0.24),
        (359.1, 0.075, 0.385),
        (355.4, 0.18, 0.525),
        (353.4, 0.35, 0.59),
        (352.2, 0.55, 0.68),
        (351.4, 0.78, 0.80),
    ]
    .map(|(t, x, y)| Point::Boiling {
        t,
        p: 101_325.0,
        x,
        y: Some(y),
    });
    let fixed = Family::Nrtl { alpha: Some(0.3) };
    let free = Family::Nrtl { alpha: None };
    type Case<'a> = (Family, &'a [f64], &'a [f64], f64);
    let cases: [Case; 4] = [
        (
            fixed,
            &[-728.469_038_133_424_2, 6_871.518_190_865_329],
            &[702.895_948_789_218_1, 1_316.761_152_608_863_5],
            0.032_182_070_472_949_96,
        ),
        (
            UNIQUAC,
            &[-731.066_654_753_015_5, -1_146.558_396_638_072_3],
            &[976.246_389_020_178_1, 975.176_928_364_194],
            0.031_182_657_363_457_753,
        ),
        (
            WILSON,
            &[-2_855.308_130_250_909, -3_882.789_267_685_917_4],
            &[1_294.460_771_800_254_2, 555.511_962_048_068_8],
            0.029_129_617_295_206_155,
        ),
        (
            free,
            &[
                1_570.131_802_640_375_3,
                5_381.012_568_778_465,
                0.647_925_935_630_129_8,
            ],
            &[
                2_272.566_519_509_272_4,
                931.387_937_289_118,
                0.357_351_153_713_822_03,
            ],
            0.029_950_869_021_908_886,
        ),
    ];
    for (family, values, margins, rms) in cases {
        let f = fit(family, &ethanol_water(), &points).unwrap();
        println!("{family:?} {:?} {:?}", f.parameters, f.warnings);
        close(&f, values, 1e-5);
        assert!((f.rms / rms - 1.0).abs() < 1e-8);
        for (p, want) in f.parameters.iter().zip(margins) {
            // The quantile is good to 0.1% here.
            assert!((p.margin / want - 1.0).abs() < 2e-3, "{} {want}", p.margin);
        }
        assert_eq!(f.residuals.len(), 12);
        // Twelve rough numbers don't settle three parameters.
        let unsure = f.warnings.iter().any(|w| w.contains("don't settle alpha"));
        assert_eq!(unsure, family == free);
    }
}

#[test]
fn finds_the_parameters_that_made_the_data() {
    let compounds = ethanol_water();
    let mut nrtl = Nrtl::new(2);
    let (b12, b21) = (-242.5, 5195.0);
    let pair = NrtlPair {
        tau_ij: Law { a: 0.0, b: b12 },
        tau_ji: Law { a: 0.0, b: b21 },
        alpha: 0.2937,
    };
    nrtl.set(0, 1, pair);
    let truth = Activity::new(Setup {
        compounds: compounds.to_vec(),
        excess: Some(Box::new(nrtl)),
        ..Setup::default()
    })
    .unwrap();
    let bubble = |e: processworks::Equilibrium, with_y: bool| Point::Boiling {
        t: e.t,
        p: e.p,
        x: e.z[0],
        y: with_y.then(|| e.vapor().unwrap().x[0]),
    };
    let shares = [0.05, 0.1, 0.2, 0.4, 0.6, 0.8, 0.95];
    let isothermal =
        shares.map(|x| bubble(flash::tv(&truth, 330.0, 0.0, &[x, 1.0 - x]).unwrap(), false));
    let isobaric =
        shares.map(|x| bubble(flash::pv(&truth, 2e5, 0.0, &[x, 1.0 - x]).unwrap(), true));
    let gammas = shares.map(|x| {
        let e = flash::tp(&truth, 300.0, 1e6, &[x, 1.0 - x]).unwrap();
        let pure = |i: usize| (compounds[i].vapor_pressure.unwrap().at(300.0) / 1e6).ln();
        Point::Gamma {
            t: 300.0,
            x,
            ln_gamma: [
                e.phases[0].ln_phi[0] - pure(0),
                e.phases[0].ln_phi[1] - pure(1),
            ],
        }
    });
    let fixed = Family::Nrtl {
        alpha: Some(0.2937),
    };
    let free = Family::Nrtl { alpha: None };
    for points in [isothermal, isobaric, gammas] {
        let f = fit(fixed, &compounds, &points).unwrap();
        close(&f, &[b12, b21], 1e-6);
        assert!(f.warnings.is_empty() && f.rms < 1e-9, "{:?}", f.warnings);
        close(
            &fit(free, &compounds, &points).unwrap(),
            &[b12, b21, 0.2937],
            1e-5,
        );
    }

    let gases = [
        compound("carbon dioxide", 304.13, 7.377e6, 0.2239, [0.0; 5]),
        compound("propane", 369.83, 4.248e6, 0.1523, [0.0; 5]),
    ];
    let mut eos = Cubic::new(Kind::Pr, gases.to_vec()).unwrap();
    eos.set_interaction(0, 1, 0.124);
    let points = [0.05, 0.2, 0.4, 0.7, 0.9]
        .map(|x| bubble(flash::tv(&eos, 280.0, 0.0, &[x, 1.0 - x]).unwrap(), true));
    let f = fit(Family::PengRobinson, &gases, &points).unwrap();
    close(&f, &[0.124], 1e-7);
    assert!(f.warnings.is_empty());
}

#[test]
fn says_when_the_data_do_not_decide() {
    let compounds = ethanol_water();
    // Three pressures at one composition fix one number, not two.
    let at = |p| Point::Boiling {
        t: 330.0,
        p,
        x: 0.5,
        y: None,
    };
    let fixed = Family::Nrtl { alpha: Some(0.3) };
    let f = fit(fixed, &compounds, &[at(3.90e4), at(3.92e4), at(3.91e4)]).unwrap();
    println!("{:?} {:?}", f.parameters, f.warnings);
    assert!(f.warnings.iter().any(|w| w.contains("settle b12")));
    assert!(f.warnings.iter().any(|w| w.contains("settle b21")));
    assert!(f.warnings.iter().any(|w| w.contains("fits as well")));
}

#[test]
fn refuses_impossible_data() {
    let compounds = ethanol_water();
    let fixed = Family::Nrtl { alpha: Some(0.3) };
    let gamma = |x, ln_gamma| Point::Gamma {
        t: 330.0,
        x,
        ln_gamma,
    };
    let good = [gamma(0.3, [0.4, 0.1]), gamma(0.6, [0.1, 0.4])];
    assert!(fit(fixed, &compounds, &good).is_ok());
    assert!(fit(Family::PengRobinson, &compounds, &good).is_err());
    assert!(fit(fixed, &compounds, &[]).is_err());
    let nowhere = Family::Wilson {
        v: [f64::NAN, 1.8e-5],
    };
    let error = fit(nowhere, &compounds, &good).map(drop).unwrap_err();
    assert!(error.to_string().contains("more than 0"), "{error}");
    // Pure compounds say nothing.
    let pure = [gamma(0.0, [1.0, 0.0]), gamma(1.0, [0.0, 1.0])];
    assert!(fit(fixed, &compounds, &pure).is_err());
    for bad in [
        gamma(1.2, [0.1, 0.1]),
        gamma(0.5, [f64::NAN, 0.1]),
        Point::Boiling {
            t: 330.0,
            p: -1.0,
            x: 0.5,
            y: None,
        },
    ] {
        assert!(fit(fixed, &compounds, &[good[0], good[1], bad]).is_err());
    }
}
