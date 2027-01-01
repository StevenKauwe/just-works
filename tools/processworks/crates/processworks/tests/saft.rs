//! PC-SAFT against `feos` 0.12.0 and CPA against `teqp` 0.23.2 (Python, both independent implementations) with the
//! same constants, and both against themselves over random states.

use processworks::models::{
    Model, Phase, Props, Want, check_consistency,
    cpa::Cpa,
    pcsaft::{self, PcSaft},
};
use processworks::{
    Compound, Curve, Equilibrium,
    compounds::{Form, find},
    flash,
};

/// `(CAS number, critical temperature and pressure, acentric factor)`: only CPA uses the first, and only as part of
/// its fit; the rest makes first guesses.
fn compound(name: &str) -> Compound {
    let (cas, tc, pc, omega) = match name {
        "methane" => ("74-82-8", 190.564, 4.599e6, 0.01155),
        "propane" => ("74-98-6", 369.83, 4.248e6, 0.1523),
        "hexane" => ("110-54-3", 507.6, 3.025e6, 0.3013),
        "cyclohexane" => ("110-82-7", 553.6, 4.075e6, 0.2118),
        "acetone" => ("67-64-1", 508.1, 4.7e6, 0.3065),
        "carbon dioxide" => ("124-38-9", 304.13, 7.377e6, 0.2239),
        "methanol" => ("67-56-1", 512.6, 8.097e6, 0.5625),
        "acetic acid" => ("64-19-7", 591.95, 5.786e6, 0.4665),
        "water" => ("7732-18-5", 647.096, 2.2064e7, 0.3443),
        _ => panic!("{name}"),
    };
    Compound {
        name: name.into(),
        cas: cas.into(),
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

/// With the constants of the first papers, which `feos` was given too.
fn saft(names: &[&str]) -> PcSaft {
    PcSaft::classic(names.iter().map(|n| compound(n)).collect()).unwrap()
}

fn cpa(names: &[&str]) -> Cpa {
    Cpa::new(names.iter().map(|n| compound(n)).collect()).unwrap()
}

#[track_caller]
fn near(got: f64, want: f64, relative: f64) {
    assert!(
        (got - want).abs() <= relative * want.abs(),
        "got {got}, want {want}"
    );
}

/// Molar volume, residual enthalpy and `ln φ` of a phase.
struct Known<'a>(Phase, f64, f64, &'a [f64]);

fn phases_match(m: &dyn Model, t: f64, p: f64, x: &[f64], known: &[Known], tol: f64) {
    for Known(phase, v, h, ln_phi) in known {
        let mut out = Props::default();
        m.props(t, p, x, *phase, Want::Slopes, &mut out).unwrap();
        assert_eq!(out.root, Some(*phase));
        near(out.volume, *v, tol);
        let slope: f64 = x.iter().zip(&out.dt).map(|(x, d)| x * d).sum();
        near(-processworks::R * t * t * slope, *h, tol);
        for (got, want) in out.ln_phi.iter().zip(*ln_phi) {
            assert!((got - want).abs() < tol, "ln phi {got}, want {want}");
        }
    }
}

#[test]
fn saft_phases_match_feos() {
    use Phase::{Liquid, Vapor};
    phases_match(
        &saft(&["methane", "propane", "hexane"]),
        320.0,
        3e6,
        &[0.5, 0.3, 0.2],
        &[
            Known(
                Vapor,
                0.000_571_944_657_051_720_8,
                -2_881.231_422_852_029_5,
                &[
                    0.134_235_838_071_995_57,
                    -0.437_759_672_410_734_77,
                    -1.185_900_927_353_218_4,
                ],
            ),
            Known(
                Liquid,
                0.000_128_509_787_063_519_03,
                -9_598.381_177_204_079,
                &[
                    1.176_536_202_090_228_6,
                    -0.697_355_507_010_683_2,
                    -3.065_253_563_358_968,
                ],
            ),
        ],
        1e-10,
    );
    // One that bonds, two that do, and a dipole beside water.
    phases_match(
        &saft(&["methanol", "cyclohexane"]),
        330.0,
        2e5,
        &[0.4, 0.6],
        &[
            Known(
                Vapor,
                0.012_497_219_323_767_713,
                -1_576.287_663_329_548,
                &[-0.191_087_856_966_942_55, -0.023_811_682_806_242_81],
            ),
            Known(
                Liquid,
                8.678_221_752_189_711e-05,
                -32_199.943_666_544_43,
                &[-0.359_950_703_146_791_9, -1.010_861_595_735_260_5],
            ),
        ],
        1e-10,
    );
    phases_match(
        &saft(&["water", "methanol"]),
        370.0,
        1.5e5,
        &[0.35, 0.65],
        &[
            Known(
                Vapor,
                0.019_233_176_459_106_6,
                -1_560.461_274_027_499,
                &[-0.021_232_317_854_859_56, -0.086_680_610_254_492_85],
            ),
            Known(
                Liquid,
                3.476_430_242_748_34e-05,
                -36_117.572_526_247_43,
                &[0.028_864_531_829_146_5, 0.647_953_595_392_589_7],
            ),
        ],
        1e-10,
    );
    phases_match(
        &saft(&["acetone", "water", "hexane"]),
        350.0,
        1e5,
        &[0.4, 0.35, 0.25],
        &[
            Known(
                Vapor,
                0.028_556_356_195_147_604,
                -198.555_394_567_545_68,
                &[
                    -0.017_603_265_153_339_65,
                    -0.013_730_660_664_585_972,
                    -0.026_914_592_657_192_083,
                ],
            ),
            Known(
                Liquid,
                7.465_283_836_708_17e-05,
                -30_125.070_239_397_097,
                &[
                    1.041_922_088_046_284_5,
                    0.771_450_122_290_811_9,
                    0.865_958_507_238_304_7,
                ],
            ),
        ],
        1e-10,
    );
}

/// With the newer constants, their interactions and the bonds set for a pair: names, T, liquid, then the pressure where
/// it boils, the liquid's density (mol/m³) and the first compound's share in the vapour, all from `feos`.
#[test]
fn saft_with_the_newer_constants_matches_feos() {
    type Boils<'a> = (&'a [&'a str], f64, &'a [f64], [f64; 3]);
    let known: [Boils; 4] = [
        (
            &["vinyl acetate"],
            330.0,
            &[1.0],
            [57_858.717, 10_269.913, 1.0],
        ),
        (
            &["vinyl acetate", "ethanol"],
            330.0,
            &[0.5, 0.5],
            [69_156.327, 12_656.24, 0.630_274],
        ),
        (
            &["acetaldehyde", "allyl alcohol"],
            320.0,
            &[0.3, 0.7],
            [58_506.07, 15_038.176, 0.861_828],
        ),
        (
            &["vinyl acetate", "n-hexane"],
            330.0,
            &[0.4, 0.6],
            [82_997.115, 8_112.09, 0.428_053],
        ),
    ];
    for (names, t, x, [p, density, y]) in known {
        let compounds = names.iter().map(|n| find(n).unwrap()).collect();
        let m = PcSaft::new(compounds).unwrap();
        let found = flash::tv(&m, t, 0.0, x).unwrap();
        // The file rounds the interactions to five decimals.
        near(found.p, p, 5e-5);
        near(found.vapor().unwrap().x[0], y, 5e-5);
        let mut out = Props::default();
        m.props(t, p, x, Phase::Liquid, Want::Slopes, &mut out)
            .unwrap();
        near(1.0 / out.volume, density, 5e-5);
    }
}

#[test]
fn saft_boiling_points_match_feos() {
    for (name, t, p, v) in [
        ("propane", 150.0, 279.3110196046391, 6.625138428897595e-05),
        ("propane", 300.0, 998660.8955479685, 9.00880510633038e-05),
        ("hexane", 400.0, 463846.2751836682, 0.00015703545630138963),
        ("methanol", 350.0, 156972.75783530876, 4.321740270003484e-05),
        ("water", 450.0, 938357.4396381356, 2.1732325044064247e-05),
        ("acetone", 350.0, 196510.8742589964, 8.095802753431404e-05),
    ] {
        let e = flash::tv(&saft(&[name]), t, 0.0, &[1.0]).unwrap();
        near(e.p, p, 1e-9);
        near(e.liquids().next().unwrap().v, v, 1e-9);
    }
}

#[test]
fn saft_flashes_match_feos() {
    let e = flash::tp(&saft(&["methane", "propane"]), 250.0, 2e6, &[0.5, 0.5]).unwrap();
    near(e.vapor_fraction(), 0.483_756_087_646_905_36, 1e-9);
    near(e.phases[0].x[0], 0.863_777_902_809_898, 1e-9);
    near(e.phases[1].x[0], 0.159_115_060_100_993_85, 1e-9);
    let e = flash::tp(&saft(&["water", "methanol"]), 350.0, 1e5, &[0.5, 0.5]).unwrap();
    near(e.vapor_fraction(), 0.745_065_460_832_427, 1e-9);
    near(e.phases[0].x[0], 0.378_545_538_726_118_24, 1e-9);
    near(e.phases[1].x[0], 0.854_959_843_631_455_5, 1e-9);
    // Two liquids.
    let e = flash::tp(&saft(&["methanol", "cyclohexane"]), 290.0, 1e5, &[0.5, 0.5]).unwrap();
    assert_eq!(e.liquids().count(), 2);
    let light = e.liquids().find(|l| l.x[0] < 0.5).unwrap();
    let heavy = e.liquids().find(|l| l.x[0] > 0.5).unwrap();
    near(light.fraction, 0.438_814_423_091_197_1, 1e-9);
    near(light.x[0], 0.075_182_944_366_259_39, 1e-9);
    near(heavy.x[0], 0.832_182_185_105_436_1, 1e-9);
}

#[test]
fn cpa_phases_match_teqp() {
    use Phase::{Liquid, Vapor};
    phases_match(
        &cpa(&["water"]),
        400.0,
        1e5,
        &[1.0],
        &[
            Known(
                Vapor,
                0.032_625_530_770_957_81,
                -371.803_627_647_133,
                &[-0.018_988_712_983_387_234],
            ),
            Known(
                Liquid,
                1.943_621_130_202_726_5e-05,
                -39_685.307_676_866_17,
                &[0.843_892_815_947_595_1],
            ),
        ],
        1e-11,
    );
    let mut m = cpa(&["water", "methanol"]);
    m.set_interaction(0, 1, 0.0);
    phases_match(
        &m,
        370.0,
        1.5e5,
        &[0.35, 0.65],
        &[
            Known(
                Vapor,
                0.019_172_629_302_241_534,
                -1_568.873_762_599_440_2,
                &[-0.047_559_920_086_755_546, -0.076_299_580_794_362_23],
            ),
            Known(
                Liquid,
                3.516_085_687_400_371e-05,
                -36_385.665_296_779_52,
                &[-0.140_189_968_525_238_13, 0.661_819_469_570_593_5],
            ),
        ],
        1e-7,
    );
    // Its acids don't bond with water; this one is from the textbook's equations in Python, by complex steps.
    phases_match(
        &cpa(&["water", "acetic acid"]),
        370.0,
        1e5,
        &[0.6, 0.4],
        &[
            Known(
                Vapor,
                0.025_457_486_254_580_41,
                -5_970.685_785_107_889,
                &[-0.011_220_546_481_011_201, -0.631_811_077_775_646_3],
            ),
            Known(
                Liquid,
                3.665_026_882_147_526e-05,
                -38_803.289_072_042_03,
                &[0.296_370_164_577_296_26, -0.905_545_049_743_242_5],
            ),
        ],
        1e-11,
    );
}

/// Against the reference equations of state in CoolProp 8 (vapour pressure, Pa, and liquid volume, m³/mol): CPA was
/// fitted to such data, to within a percent or two.
#[test]
fn cpa_boils_like_the_real_compounds() {
    for (name, t, p, v) in [
        ("water", 300.0, 3536.8, 1.80783e-05),
        ("water", 373.15, 101418.0, 1.87982e-05),
        ("water", 450.0, 932203.6, 2.02341e-05),
        ("methanol", 300.0, 18682.4, 4.08437e-05),
        ("methanol", 337.7, 101595.2, 4.28204e-05),
        ("methanol", 420.0, 1291435.0, 4.92255e-05),
    ] {
        let e = flash::tv(&cpa(&[name]), t, 0.0, &[1.0]).unwrap();
        near(e.p, p, 0.013);
        near(e.liquids().next().unwrap().v, v, 0.012);
    }
}

#[test]
fn derivatives_match_differences() {
    let models: [(Box<dyn Model>, &[f64]); 5] = [
        (
            Box::new(saft(&["methane", "propane", "hexane"])),
            &[0.5, 0.3, 0.2],
        ),
        (
            Box::new(saft(&["hexane", "acetone", "water", "methanol"])),
            &[0.4, 0.2, 0.1, 0.3],
        ),
        (Box::new(saft(&["methanol", "cyclohexane"])), &[0.7, 0.3]),
        (
            Box::new(cpa(&["water", "methanol", "hexane"])),
            &[0.3, 0.4, 0.3],
        ),
        (
            Box::new(cpa(&["water", "carbon dioxide", "acetic acid"])),
            &[0.5, 0.2, 0.3],
        ),
    ];
    for (m, x) in &models {
        for (t, p) in [(300.0, 3e6), (420.0, 5e5), (580.0, 2e7)] {
            for phase in [Phase::Vapor, Phase::Liquid] {
                check_consistency(m.as_ref(), t, p, x, phase, 1e-5);
            }
        }
    }
}

#[test]
fn a_compound_that_is_not_there_changes_nothing() {
    let (mut two, mut three) = (Props::default(), Props::default());
    for (small, large) in [
        (
            Box::new(saft(&["water", "methanol"])) as Box<dyn Model>,
            Box::new(saft(&["water", "methanol", "acetone"])) as Box<dyn Model>,
        ),
        (
            Box::new(cpa(&["water", "methanol"])),
            Box::new(cpa(&["water", "methanol", "acetic acid"])),
        ),
    ] {
        let want = Want::Hessian;
        small
            .props(350.0, 1e5, &[0.4, 0.6], Phase::Liquid, want, &mut two)
            .unwrap();
        large
            .props(
                350.0,
                1e5,
                &[0.4, 0.6, 0.0],
                Phase::Liquid,
                want,
                &mut three,
            )
            .unwrap();
        near(three.volume, two.volume, 1e-12);
        for i in 0..2 {
            near(three.ln_phi[i], two.ln_phi[i], 1e-10);
            near(three.dt[i], two.dt[i], 1e-10);
            near(three.dn[3 * i + 1], two.dn[2 * i + 1], 1e-10);
        }
        assert!(three.ln_phi[2].is_finite() && three.dt[2].is_finite());
    }
}

#[test]
fn what_cannot_be_is_an_error() {
    assert!(PcSaft::new(vec![]).is_err());
    assert!(
        PcSaft::new(vec![Compound {
            cas: "0-0-0".into(),
            ..compound("water")
        }])
        .is_err()
    );
    let unknown = Compound {
        cas: "0-0-0".into(),
        ..compound("acetone")
    };
    assert!(Cpa::new(vec![unknown]).is_err());
    let good = pcsaft::Parameters {
        segments: 1.0,
        diameter: 3.7,
        energy: 150.0,
        dipole: 0.0,
        bonding: None,
    };
    for bad in [
        pcsaft::Parameters {
            segments: 0.0,
            ..good
        },
        pcsaft::Parameters {
            diameter: f64::NAN,
            ..good
        },
        pcsaft::Parameters {
            energy: -1.0,
            ..good
        },
    ] {
        assert!(PcSaft::with(vec![compound("methane")], vec![bad]).is_err());
    }
    assert!(PcSaft::with(vec![compound("methane")], vec![good; 2]).is_err());
    let models: [Box<dyn Model>; 2] = [
        Box::new(saft(&["water", "acetone"])),
        Box::new(cpa(&["water", "hexane"])),
    ];
    let mut out = Props::default();
    for m in &models {
        for (t, p) in [
            (f64::NAN, 1e5),
            (300.0, f64::NAN),
            (300.0, 1e15),
            (1e-3, 1e5),
            (1e-300, 1e5),
            (300.0, 1e-300),
            (1e300, 1e5),
            (300.0, f64::INFINITY),
        ] {
            for phase in [Phase::Vapor, Phase::Liquid] {
                if m.props(t, p, &[0.5, 0.5], phase, Want::Hessian, &mut out)
                    .is_ok()
                {
                    let all = [&out.ln_phi, &out.dt, &out.dp, &out.dn];
                    assert!(
                        all.iter().all(|v| v.iter().all(|v| v.is_finite())),
                        "{} at {t} K, {p} Pa: {out:?}",
                        m.name()
                    );
                }
            }
        }
        // Next to nothing is an ideal gas.
        m.props(
            300.0,
            1e-30,
            &[0.5, 0.5],
            Phase::Vapor,
            Want::Hessian,
            &mut out,
        )
        .unwrap();
        assert_eq!(out.root, Some(Phase::Vapor));
        assert!(out.ln_phi.iter().all(|f| f.abs() < 1e-12));
    }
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
    let models: [Box<dyn Model>; 7] = [
        Box::new(saft(&["methane", "propane", "hexane"])),
        Box::new(saft(&["methanol", "cyclohexane"])),
        Box::new(saft(&["water", "methanol", "propane"])),
        Box::new(saft(&["acetone", "water", "hexane"])),
        Box::new(cpa(&["water", "methanol", "propane"])),
        Box::new(cpa(&["water", "carbon dioxide", "hexane"])),
        Box::new(cpa(&["acetic acid", "water"])),
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    let mut counts = [0; 4];
    let mut failed = Vec::new();
    for m in &models {
        for _ in 0..1500 {
            let n = m.compounds().len();
            let mut z: Vec<f64> = (0..n).map(|_| random(&mut seed).powi(2)).collect();
            let sum: f64 = z.iter().sum();
            z.iter_mut().for_each(|z| *z /= sum);
            let t = 220.0 + 380.0 * random(&mut seed);
            let p = (1e4f64.ln() + 7.6 * random(&mut seed)).exp();
            match flash::tp(m.as_ref(), t, p, &z) {
                Ok(e) => {
                    if let Some(wrong) = wrong(&e, &z) {
                        failed.push(format!("{} {t} K {p} Pa {z:?}: {wrong}", m.name()));
                    }
                    counts[e.phases.len()] += 1;
                }
                Err(e) => failed.push(format!("{} {t} K {p} Pa {z:?}: {e}", m.name())),
            }
        }
    }
    println!("phases {counts:?}, failed {}", failed.len());
    assert!(failed.is_empty(), "{}\n{failed:#?}", failed.len());
    assert!(counts[2] > 1000 && counts[3] > 100);
}
