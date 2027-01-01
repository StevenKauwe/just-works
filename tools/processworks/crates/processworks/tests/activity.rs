//! Activity coefficient models against `thermo` 0.6 (Python, an independent implementation) and measured azeotropes
//! and solubilities, and against themselves over random states.
//!
//! NRTL, UNIQUAC and Wilson constants are ChemSep's (Kooijman and Taylor, Artistic License 2.0), in K; UNIFAC's are
//! those of Hansen et al., Ind. Eng. Chem. Res. 30, 2352 (1991); vapour pressures are from Perry's Chemical
//! Engineers' Handbook, 8th edition, table 2-8, as `chemicals` 1.5 has them.

use processworks::models::activity::{
    Activity, Excess, Group, Henry, Law, Missing, Nrtl, NrtlPair, Pitzer, Salt, Setup, Surface,
};
use processworks::models::cubic::{self, Cubic};
use processworks::models::{Phase, Props, Want, check_consistency};
use processworks::{
    Compound, Curve, Equilibrium, Error, Model, PhaseAt, R, compounds::Form, flash,
};

#[derive(Clone, Copy)]
struct Pure(&'static str, [f64; 4], [f64; 5], f64);

/// Name; Tc, pc, vc, acentric factor; vapour pressure; liquid density in mol/m³ (near 298 K, held constant).
const ETHANOL: Pure = Pure(
    "ethanol",
    [514.0, 6.137e6, 1.68e-4, 0.6436],
    [73.304, -7_122.3, -7.1424, 2.8853e-06, 2.0],
    17_040.0,
);
const WATER: Pure = Pure(
    "water",
    [647.096, 2.2064e7, 5.59e-5, 0.3449],
    [73.649, -7_258.2, -7.3037, 4.1653e-06, 2.0],
    55_340.0,
);
const BUTANOL: Pure = Pure(
    "butanol",
    [563.1, 4.414e6, 2.73e-4, 0.5883],
    [106.295, -9_866.4, -11.655, 1.0832e-17, 6.0],
    10_870.0,
);
const ACETONE: Pure = Pure(
    "acetone",
    [508.2, 4.701e6, 2.09e-4, 0.3065],
    [69.006, -5_599.6, -7.0985, 6.2237e-06, 2.0],
    13_510.0,
);
const CHLOROFORM: Pure = Pure(
    "chloroform",
    [536.4, 5.472e6, 2.39e-4, 0.2219],
    [146.43, -7_792.3, -20.614, 0.024_578, 1.0],
    12_430.0,
);

fn compound(Pure(name, [tc, pc, vc, omega], psat, density): Pure) -> Compound {
    let constant = |v| Form::Polynomial([v, 0.0, 0.0, 0.0, 0.0]);
    Compound {
        name: name.into(),
        molar_mass: 0.05,
        tc,
        pc,
        vc,
        omega,
        cp_gas: Some(Curve::new(constant(60.0), 50.0, 1_500.0)),
        vapor_pressure: Some(Curve::new(Form::Exponential(psat), 273.16, tc)),
        liquid_density: Some(Curve::new(constant(density), 200.0, tc)),
        ..Compound::default()
    }
}

fn gas(name: &str, tc: f64, pc: f64, vc: f64, omega: f64) -> Compound {
    Compound {
        vapor_pressure: None,
        liquid_density: None,
        ..compound(Pure("", [tc, pc, vc, omega], ETHANOL.2, 1.0))
    }
    .named(name)
}

trait Named {
    fn named(self, name: &str) -> Self;
}
impl Named for Compound {
    fn named(mut self, name: &str) -> Self {
        self.name = name.into();
        self
    }
}

/// `a + b/T`, `b` in K.
fn law(a: f64, b: f64) -> Law {
    Law { a, b: b * R }
}

fn nrtl(n: usize, pairs: &[(usize, usize, Law, Law, f64)]) -> Nrtl {
    let mut model = Nrtl::new(n);
    for &(i, j, tau_ij, tau_ji, alpha) in pairs {
        let pair = NrtlPair {
            tau_ij,
            tau_ji,
            alpha,
        };
        model.set(i, j, pair);
    }
    model
}

fn model(of: &[Pure], excess: impl Excess + 'static) -> Activity {
    Activity::new(Setup {
        compounds: of.iter().copied().map(compound).collect(),
        excess: Some(Box::new(excess)),
        ..Setup::default()
    })
    .unwrap()
}

/// Ethanol, water, acetone. Two constant terms are made up, to test them.
fn three_nrtl() -> Nrtl {
    nrtl(
        3,
        &[
            (0, 1, law(0.1, -29.167), law(-0.2, 624.868), 0.2937),
            (0, 2, law(0.0, 188.883), law(0.0, 22.831), 0.3006),
            (1, 2, law(0.0, 666.754), law(0.0, 409.693), 0.5663),
        ],
    )
}

fn three_uniquac() -> Surface {
    let mut m = Surface::uniquac(vec![2.5755, 0.92, 2.5735], vec![2.588, 1.4, 2.336]).unwrap();
    m.set(0, 1, law(0.1, -87.46), law(-0.2, -55.288));
    m.set(0, 2, law(0.0, -59.313), law(0.0, -47.581));
    m.set(1, 2, law(0.0, 55.547), law(0.0, -351.649));
    m
}

fn three_wilson() -> Surface {
    let mut m = Surface::wilson(3);
    m.set(0, 1, law(-1.176_93, -192.381), law(1.176_93, -480.801));
    m.set(0, 2, law(0.230_845, -126.588), law(-0.230_845, -101.463));
    m.set(1, 2, law(1.407_772, -707.27), law(-1.407_772, -221.235));
    m
}

/// Ethanol, water, 2-butanone.
fn three_unifac() -> Surface {
    let group = |main, r, q| Group { main, r, q };
    let groups = [
        group(1, 0.9011, 0.848),
        group(1, 0.6744, 0.54),
        group(5, 1.0, 1.2),
        group(7, 0.92, 1.4),
        group(9, 1.6724, 1.488),
    ];
    let molecules = [
        vec![(0, 1.0), (1, 1.0), (2, 1.0)],
        vec![(3, 1.0)],
        vec![(0, 1.0), (1, 1.0), (4, 1.0)],
    ];
    Surface::unifac(&groups, &molecules, |m, n| {
        let a = match (m, n) {
            (1, 5) => 986.5,
            (1, 7) => 1_318.0,
            (1, 9) => 476.4,
            (5, 1) => 156.4,
            (5, 7) => 353.5,
            (5, 9) => 84.0,
            (7, 1) => 300.0,
            (7, 5) => -229.1,
            (7, 9) => -195.4,
            (9, 1) => 26.76,
            (9, 5) => 164.5,
            (9, 7) => 472.5,
            _ => return None,
        };
        Some(law(0.0, -a))
    })
    .unwrap()
}

fn butanol_water() -> Nrtl {
    let (to, back) = (law(0.0, 253.641_818), law(0.0, 1_325.326_82));
    nrtl(2, &[(0, 1, to, back, 0.4447)])
}

fn ethanol_water() -> Nrtl {
    let (to, back) = (law(0.0, -29.166_654), law(0.0, 624.867_622));
    nrtl(2, &[(0, 1, to, back, 0.2937)])
}

/// Nitrogen and carbon dioxide over water and ethanol. The constants in water are those recommended in Sander's
/// compilation (Atmos. Chem. Phys. 23, 10901, 2023, CC BY 4.0); those in ethanol are made up.
fn dissolved(vapor: bool) -> Activity {
    let compounds = vec![
        gas("nitrogen", 126.2, 3.398e6, 8.92e-5, 0.0377),
        gas("carbon dioxide", 304.13, 7.377e6, 9.41e-5, 0.2239),
        compound(ETHANOL),
        compound(WATER),
    ];
    let mut excess = Nrtl::new(4);
    let pair = NrtlPair {
        tau_ij: law(0.0, -29.167),
        tau_ji: law(0.0, 624.868),
        alpha: 0.2937,
    };
    excess.set(2, 3, pair);
    Activity::new(Setup {
        vapor: vapor.then(|| {
            Box::new(Cubic::new(cubic::Kind::Pr, compounds.clone()).unwrap()) as Box<dyn Model>
        }),
        compounds,
        excess: Some(Box::new(excess)),
        henry: vec![
            Henry::from_solubility(0, 3, 6.4e-6, 1_300.0, 55_340.0),
            Henry::from_solubility(1, 3, 3.3e-4, 2_400.0, 55_340.0),
            Henry::from_solubility(0, 2, 6e-5, 0.0, 17_040.0),
            Henry::from_solubility(1, 2, 1.1e-3, 1_500.0, 17_040.0),
        ],
        missing: Missing::Refuse,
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

#[test]
fn coefficients_match_thermo() {
    // ln γ, ∂ ln γ/∂T and the excess enthalpy at 330 K.
    type Case = (Box<dyn Excess>, [f64; 3], [f64; 3], f64);
    let cases: [Case; 4] = [
        (
            Box::new(three_nrtl()),
            [
                0.288_994_575_097_501_4,
                0.428_943_440_474_006_1,
                0.599_190_828_227_842_9,
            ],
            [
                -0.000_732_115_250_841_884_2,
                -0.000_920_866_751_277_555_8,
                -0.000_343_574_531_538_434_66,
            ],
            677.981_678_499_659_3,
        ),
        (
            Box::new(three_uniquac()),
            [
                0.233_609_391_300_189_84,
                0.392_347_782_616_156_7,
                0.633_285_181_104_104_7,
            ],
            [
                -0.000_766_481_800_594_607_1,
                -0.000_446_808_868_400_408_6,
                -0.001_050_917_054_198_236_1,
            ],
            600.792_066_677_302_5,
        ),
        (
            Box::new(three_wilson()),
            [
                0.319_904_891_997_830_84,
                0.437_720_163_441_908_7,
                0.616_239_405_254_629_5,
            ],
            [
                -0.001_484_362_649_352_305_4,
                -0.000_957_437_196_881_170_3,
                -0.001_922_924_888_696_686_2,
            ],
            1_184.876_500_919_170_2,
        ),
        (
            Box::new(three_unifac()),
            [
                0.198_867_959_687_274_44,
                0.456_000_100_457_341_2,
                0.739_699_416_552_953_5,
            ],
            [
                0.000_136_626_281_275_013_58,
                6.216_930_938_061_58e-05,
                -8.467_761_279_327_133e-06,
            ],
            -63.724_300_248_737_79,
        ),
    ];
    let x = [0.3, 0.5, 0.2];
    for (excess, ln_gamma, slope, enthalpy) in cases {
        let mut out = Props::default();
        excess.ln_gamma(330.0, &x, Want::Hessian, &mut out);
        for i in 0..3 {
            near(out.ln_phi[i], ln_gamma[i], 1e-10);
            near(out.dt[i], slope[i], 1e-10);
        }
        let sum: f64 = x.iter().zip(&out.dt).map(|(x, d)| x * d).sum();
        near(-R * 330.0 * 330.0 * sum, enthalpy, 1e-10);
        // Nothing is left in a pure compound.
        excess.ln_gamma(330.0, &[0.0, 1.0, 0.0], Want::Slopes, &mut out);
        assert!(out.ln_phi[1].abs() < 1e-14 && out.dt[1].abs() < 1e-16);
    }
}

#[test]
fn derivatives_match_differences() {
    let ewa = [ETHANOL, WATER, ACETONE];
    let mut models = vec![
        model(&ewa, three_nrtl()),
        model(&ewa, three_uniquac()),
        model(&ewa, three_wilson()),
        model(&ewa, three_unifac()),
        Activity::new(Setup {
            compounds: ewa.map(compound).to_vec(),
            ..Setup::default()
        })
        .unwrap(),
    ];
    models.extend([dissolved(false), dissolved(true)]);
    for m in &models {
        let x: &[f64] = if m.compounds().len() == 3 {
            &[0.3, 0.5, 0.2]
        } else {
            &[0.02, 0.1, 0.3, 0.58]
        };
        for (t, p) in [(300.0, 1e4), (330.0, 5e4), (420.0, 3e5)] {
            for phase in [Phase::Vapor, Phase::Liquid] {
                check_consistency(m, t, p, x, phase, 2e-6);
            }
        }
    }
}

/// Where vapour and liquid have the same composition at `p`: K and the mole fraction of the first.
fn azeotrope(m: &Activity, p: f64, from: f64, to: f64) -> (f64, f64) {
    let gap = |x: f64| {
        let e = flash::pv(m, p, 0.0, &[x, 1.0 - x])?;
        Ok(e.phases[0].x[0] - e.phases[1].x[0])
    };
    let x = processworks::numeric::root("an azeotrope", from, to, 1e-12, gap).unwrap();
    (flash::pv(m, p, 0.0, &[x, 1.0 - x]).unwrap().t, x)
}

#[test]
fn azeotropes_are_where_they_should_be() {
    // Measured: 351.3 K and 0.89 ethanol. The first pair of numbers is from the same equations in Python.
    let (t, x) = azeotrope(
        &model(&[ETHANOL, WATER], ethanol_water()),
        101_325.0,
        0.8,
        0.97,
    );
    near(t, 351.236_903_23, 1e-9);
    near(x, 0.879_889_52, 1e-7);
    // Measured: 337.6 K and 0.34 acetone, which boils higher than either compound.
    let (to, back) = (law(0.0, -327.691_981), law(0.0, 151.891_23));
    let m = model(&[ACETONE, CHLOROFORM], nrtl(2, &[(0, 1, to, back, 0.3054)]));
    let (t, x) = azeotrope(&m, 101_325.0, 0.2, 0.5);
    near(t, 337.623_494_84, 1e-9);
    near(x, 0.340_711_75, 1e-7);
    for pure in [[1.0, 0.0], [0.0, 1.0]] {
        assert!(flash::pv(&m, 101_325.0, 0.0, &pure).unwrap().t < t);
    }
}

#[test]
fn liquids_split_in_two_and_boil_in_three_phases() {
    let m = model(&[BUTANOL, WATER], butanol_water());
    let z = [0.15, 0.85];
    for (t, poor, rich) in [
        (
            298.15,
            0.005_527_720_849_518_428_5,
            0.399_148_933_216_271_54,
        ),
        (360.0, 0.016_319_933_234_672_082, 0.412_993_260_650_105_5),
    ] {
        let e = flash::tp(&m, t, 101_325.0, &z).unwrap();
        let mut x: Vec<f64> = e.liquids().map(|l| l.x[0]).collect();
        x.sort_by(f64::total_cmp);
        assert_eq!((e.phases.len(), x.len()), (2, 2));
        near(x[0], poor, 1e-8);
        near(x[1], rich, 1e-8);
    }
    // Measured: 365.8 K, with 0.25 butanol in the vapour.
    let e = flash::pv(&m, 101_325.0, 0.3, &z).unwrap();
    assert_eq!(e.phases.len(), 3);
    near(e.t, 366.101_511_423_659, 1e-9);
    near(e.vapor().unwrap().x[0], 0.236_958_111_582_296_74, 1e-7);
    near(e.vapor_fraction(), 0.3, 1e-7);
    // The bubble point of the split liquid is the same, and the way there by enthalpy too.
    near(flash::pv(&m, 101_325.0, 0.0, &z).unwrap().t, e.t, 1e-9);
    let back = flash::ph(&m, 101_325.0, e.h(), &z).unwrap();
    near(back.t, e.t, 1e-9);
    assert_eq!(back.phases.len(), 3);
    // With ethanol there is a range of temperatures with three phases, not one.
    let mut excess = butanol_ethanol_water();
    let m = model(&[BUTANOL, ETHANOL, WATER], excess.clone());
    let z = [0.15, 0.01, 0.84];
    let mut three = 0;
    for step in 0..40 {
        let e = flash::tp(&m, 364.0 + 0.05 * f64::from(step), 101_325.0, &z).unwrap();
        assert_eq!(wrong(&e, &z), None);
        three += usize::from(e.phases.len() == 3);
    }
    assert!(three > 2, "{three}");
    excess.set(
        0,
        1,
        NrtlPair {
            tau_ij: Law::default(),
            tau_ji: Law::default(),
            alpha: 0.3,
        },
    );
    assert!(excess.missing().is_empty());
}

/// Butanol, ethanol, water; butanol and ethanol taken as ideal.
fn butanol_ethanol_water() -> Nrtl {
    let ideal = law(0.0, 0.0);
    nrtl(
        3,
        &[
            (0, 1, ideal, ideal, 0.3),
            (0, 2, law(0.0, 253.641_818), law(0.0, 1_325.326_82), 0.4447),
            (1, 2, law(0.0, -29.166_654), law(0.0, 624.867_622), 0.2937),
        ],
    )
}

#[test]
fn a_flash_matches_the_same_equations_in_python() {
    let m = model(&[ETHANOL, WATER], ethanol_water());
    let e = flash::tp(&m, 354.0, 101_325.0, &[0.45, 0.55]).unwrap();
    near(e.phases[0].x[0], 0.604_699_77, 1e-7);
    near(e.phases[1].x[0], 0.345_700_13, 1e-7);
}

#[test]
fn heat_of_vaporisation_is_sensible() {
    let heat = |of: Pure, real: bool, p: f64| {
        let compounds = vec![compound(of)];
        let eos = Cubic::new(cubic::Kind::Pr, compounds.clone()).unwrap();
        let m = Activity::new(Setup {
            compounds,
            vapor: real.then(|| Box::new(eos) as Box<dyn Model>),
            ..Setup::default()
        })
        .unwrap();
        let of = |q| flash::pv(&m, p, q, &[1.0]).unwrap().h();
        of(1.0) - of(0.0)
    };
    // Measured at 1 atm: 40.65 kJ/mol for water, 38.56 for ethanol; for water at 10 bar 36.29.
    near(heat(WATER, false, 101_325.0), 40_650.0, 0.03);
    near(heat(WATER, true, 101_325.0), 40_650.0, 0.01);
    near(heat(ETHANOL, true, 101_325.0), 38_560.0, 0.03);
    near(heat(WATER, true, 1e6), 36_290.0, 0.03);
    assert!(heat(WATER, false, 1e6) > 1.06 * 36_290.0);
}

#[test]
fn gases_dissolve_by_henrys_law() {
    // Carbon dioxide over water at 298.15 K and 1 atm: 3.3e-4 mol/(m³ Pa), less the water vapour's share.
    let m = dissolved(false);
    let e = flash::tp(&m, 298.15, 101_325.0, &[0.0, 0.5, 0.0, 0.5]).unwrap();
    let (y, x) = (e.vapor().unwrap().x[1], e.phases[1].x[1]);
    near(x, y * 101_325.0 * 3.3e-4 / 55_340.0, 1e-9);
    near(y, 0.969, 2e-3);
    // Warmer water holds less, by the slope that was given.
    let hot = flash::tp(&m, 323.15, 101_325.0, &[0.0, 0.5, 0.0, 0.5]).unwrap();
    let ratio = hot.phases[1].x[1] / x * y / hot.phases[0].x[1];
    near(ratio.ln(), 2_400.0 * (1.0 / 323.15 - 1.0 / 298.15), 1e-9);
    // A gas alone has no liquid here, however cold.
    let e = flash::tp(&m, 200.0, 1e7, &[1.0, 0.0, 0.0, 0.0]).unwrap();
    assert_eq!(e.vapor_fraction(), 1.0);
}

/// A salt with its constants at 25 °C (Pitzer and Mayorga, J. Phys. Chem. 77, 2300, 1973).
fn salt(ions: [f64; 2], charges: [f64; 2], [beta0, beta1, c_phi]: [f64; 3], slope: f64) -> Pitzer {
    Pitzer::new(Salt {
        ions,
        charges,
        beta0: Law::from_slope(beta0, slope).into(),
        beta1: Law::from_slope(beta1, slope).into(),
        c_phi: Law::from_slope(c_phi, -0.1 * slope).into(),
        most: 6.0,
        t_min: 273.15,
        t_max: 460.0,
        ..Salt::default()
    })
    .unwrap()
}

/// At 25 °C, with the constants that table 6.4 of the DTU compendium "Thermodynamics for Electrolyte Solutions"
/// (orbit.dtu.dk 131770579) prints, common salt has the coefficients of its table 5.3. Potassium chloride has the osmotic ones
/// that follow from its standing beside magnesium chloride in UCRL-JRNL-231697, tables 1 and 4.
#[test]
fn salts_match_measured_coefficients() {
    // Molality, mean activity coefficient (zero: not given) and osmotic coefficient.
    type Case<'a> = (&'a str, Pitzer, &'a [(f64, f64, f64)]);
    let cases: [Case; 2] = [
        (
            "NaCl",
            salt([1.0, 1.0], [1.0, 1.0], [0.0765, 0.2664, 0.001_27], 0.0),
            &[
                (0.1, 0.778, 0.9324),
                (0.5, 0.681, 0.9209),
                (1.0, 0.657, 0.9355),
                (3.0, 0.714, 1.0453),
                (6.0, 0.986, 1.2706),
            ],
        ),
        (
            "KCl",
            salt([1.0, 1.0], [1.0, 1.0], [0.048_35, 0.2122, -0.000_84], 0.0),
            &[
                (0.931_20, 0.0, 3.0 * 0.5767 * 0.9674 / (2.0 * 0.931_20)),
                (1.408_65, 0.0, 3.0 * 0.8128 * 1.0447 / (2.0 * 1.408_65)),
                (1.959_90, 0.0, 3.0 * 1.0560 * 1.1316 / (2.0 * 1.959_90)),
                (3.210_95, 0.0, 3.0 * 1.5312 * 1.3218 / (2.0 * 3.210_95)),
            ],
        ),
    ];
    for (name, model, points) in cases {
        for &(m, gamma, osmotic) in points {
            let (g, phi) = model.coefficients_at(298.15, m).unwrap();
            println!("{name} {m}: {g:.4} for {gamma}, {phi:.4} for {osmotic:.4}");
            if gamma > 0.0 {
                near(g, gamma, 0.005);
            }
            near(phi, osmotic, 0.005);
        }
        assert!(model.coefficients_at(298.15, 7.0).is_err());
    }
}

#[test]
fn brine_boils_hotter_and_its_vapour_is_pure() {
    let mut nacl = compound(Pure("salt", [3_400.0, 3.5e7, 2.6e-4, 0.2], WATER.2, 6e4));
    nacl.vapor_pressure = None;
    let excess = salt([1.0, 1.0], [1.0, 1.0], [0.0765, 0.2664, 0.001_27], 7e-4);
    let m = Activity::new(Setup {
        compounds: vec![compound(WATER), nacl],
        excess: Some(Box::new(excess)),
        ..Setup::default()
    })
    .unwrap();
    for (t, x) in [(300.0, 0.02), (350.0, 0.09), (350.0, 0.5)] {
        check_consistency(&m, t, 1e5, &[1.0 - x, x], Phase::Liquid, 1e-6);
    }
    let boils = |x: f64| flash::pv(&m, 101_325.0, 0.0, &[1.0 - x, x]).unwrap().t;
    let pure = boils(0.0);
    // Dilute: R T²/ΔH = 0.51 K for a molal of particles, two for every salt.
    near((boils(1.8e-5) - pure) / 1e-3, 2.0 * 0.51, 0.05);
    assert!(boils(0.08) > pure + 3.0);
    // Half boiled away, what is left is twice as strong.
    let e = flash::pv(&m, 101_325.0, 0.5, &[0.98, 0.02]).unwrap();
    assert!(e.phases[0].x[1] < 1e-100);
    near(e.phases[1].x[1], 0.04, 1e-9);
    for step in 1..16 {
        let share = 0.05 * f64::from(step);
        let e = flash::pv(&m, 101_325.0, share, &[0.98, 0.02]).unwrap();
        let same = flash::tp(&m, e.t, 101_325.0, &[0.98, 0.02]).unwrap();
        near(same.vapor_fraction(), share, 1e-6);
    }
    let back = flash::ph(&m, 101_325.0, e.h(), &[0.98, 0.02]).unwrap();
    near(back.t, e.t, 1e-8);
    // Boiled down past what is known of it, or dry.
    assert!(flash::pv(&m, 101_325.0, 0.9, &[0.98, 0.02]).is_err());
    assert!(flash::tp(&m, 450.0, 101_325.0, &[0.98, 0.02]).is_err());
    let pair = Salt {
        ions: [1.0, 1.0],
        charges: [2.0, 1.0],
        most: 1.0,
        t_min: 273.15,
        t_max: 373.15,
        ..Salt::default()
    };
    assert!(Pitzer::new(pair).is_err());
}

#[test]
fn missing_parameters_are_named() {
    let of = [BUTANOL, ETHANOL, WATER];
    let setup = |missing| {
        let mut excess = Nrtl::new(3);
        let pair = NrtlPair {
            tau_ij: law(0.0, 253.6),
            tau_ji: law(0.0, 1_325.3),
            alpha: 0.4447,
        };
        excess.set(0, 2, pair);
        Setup {
            compounds: of.map(compound).to_vec(),
            excess: Some(Box::new(excess)),
            missing,
            ..Setup::default()
        }
    };
    let Err(Error::Input(message)) = Activity::new(setup(Missing::Refuse)) else {
        panic!("it should have refused");
    };
    assert_eq!(
        message,
        "no nrtl parameters for butanol and ethanol; ethanol and water"
    );
    let m = Activity::new(setup(Missing::Ideal)).unwrap();
    assert_eq!(m.missing(), [[0, 1], [1, 2]]);

    let groups = [Group {
        main: 7,
        r: 0.92,
        q: 1.4,
    }];
    let excess = Surface::unifac(&groups, &[vec![(0, 1.0)], vec![]], |_, _| None).unwrap();
    assert_eq!(excess.missing(), [[0, 1], [1, 1]]);
    let without_groups = Setup {
        compounds: vec![compound(WATER), compound(ACETONE)],
        excess: Some(Box::new(excess)),
        missing: Missing::Ideal,
        ..Setup::default()
    };
    assert!(matches!(
        Activity::new(without_groups),
        Err(Error::Missing { compound, .. }) if compound == "acetone"
    ));
    assert!(Surface::unifac(&groups, &[vec![(1, 1.0)]], |_, _| None).is_err());
    assert!(Surface::uniquac(vec![1.0], vec![0.0]).is_err());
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
    let ewa = [ETHANOL, WATER, ACETONE];
    let bew = [BUTANOL, ETHANOL, WATER];
    let models = [
        ("nrtl", model(&ewa, three_nrtl())),
        ("uniquac", model(&ewa, three_uniquac())),
        ("wilson", model(&ewa, three_wilson())),
        ("unifac", model(&ewa, three_unifac())),
        ("butanol", model(&bew, butanol_ethanol_water())),
        ("gases", dissolved(false)),
        ("gases, real vapour", dissolved(true)),
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    let mut failed = Vec::new();
    for (name, m) in &models {
        let n = m.compounds().len();
        let (mut counts, before) = ([0; 4], failed.len());
        let start = std::time::Instant::now();
        for _ in 0..3000 {
            let mut z: Vec<f64> = (0..n).map(|_| random(&mut seed).powi(2)).collect();
            let sum: f64 = z.iter().sum();
            z.iter_mut().for_each(|z| *z /= sum);
            let t = 280.0 + 170.0 * random(&mut seed);
            let mut p = f64::NAN;
            let state = if name.starts_with("gases") {
                p = (1e3f64.ln() + 8.5 * random(&mut seed)).exp();
                flash::tp(m, t, p, &z)
            } else {
                // Around where it boils, mostly.
                let r = random(&mut seed);
                let stretch = match *name {
                    "butanol" => 1.001 - 0.03 * r,
                    _ => (0.1 - 1.2 * r).exp(),
                };
                flash::tv(m, t, 0.0, &z).and_then(|e| {
                    p = e.p * stretch;
                    flash::tp(m, t, p, &z)
                })
            };
            match state {
                Ok(e) => {
                    if let Some(wrong) = wrong(&e, &z) {
                        failed.push(format!("{name} {t} K {p} Pa {z:?}: {wrong}"));
                    }
                    // Without a vapour, what an ideal one over the liquid would add up to.
                    let over = |l: &PhaseAt| -> f64 {
                        l.x.iter().zip(&l.ln_phi).map(|(x, f)| x * f.exp()).sum()
                    };
                    if e.vapor().is_none()
                        && !name.contains("real")
                        && e.liquids().any(|l| over(l) > 1.0 + 1e-7)
                    {
                        failed.push(format!("{name} {t} K {p} Pa {z:?}: a vapour is missing"));
                    }
                    counts[e.phases.len()] += 1;
                }
                // Too much gas in the liquid.
                Err(Error::OutOfRange(_)) if name.starts_with("gases") => counts[0] += 1,
                Err(e) => failed.push(format!("{name} {t} K {p} Pa {z:?}: {e}")),
            }
        }
        println!(
            "{name}: phases {counts:?}, failed {}, {:.1} us each",
            failed.len() - before,
            start.elapsed().as_secs_f64() * 1e6 / 3_000.0
        );
        assert!(counts[2] > 500);
        assert!(*name != "butanol" || counts[3] > 50);
    }
    assert!(failed.is_empty(), "{}\n{failed:#?}", failed.len());
}

#[test]
fn hostile_states_are_errors() {
    for m in [
        model(&[ETHANOL, WATER], ethanol_water()),
        model(&[ETHANOL, WATER, ACETONE], three_unifac()),
        dissolved(true),
    ] {
        let n = m.compounds().len();
        let z = vec![1.0; n];
        for (t, p) in [(1e-3, 1e5), (1.0, 1e5), (300.0, 1e-300), (1e5, 1e12)] {
            if let Ok(e) = flash::tp(&m, t, p, &z) {
                assert!(e.h().is_finite() && e.s().is_finite(), "{t:e} {p:e} {e:?}");
            }
        }
        assert!(flash::tp(&m, f64::NAN, 1e5, &z).is_err());
        assert!(flash::tp(&m, 300.0, 1e5, &z[1..]).is_err());
    }
}
