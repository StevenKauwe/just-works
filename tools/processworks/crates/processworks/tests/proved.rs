//! What ProcessWorks gives, held against the checks whose guarantees are proved (`docs/proofs.md`): every number here is
//! compared with one that is known, rounding and all, to within the error that it carries.

use processworks::compounds::{self, Form};
use processworks::models::Want;
use processworks::models::activity::{Excess, Law, Nrtl, NrtlPair};
use processworks::models::cubic::{Cubic, Kind};
use processworks::proved::activity::{About, Centre};
use processworks::proved::cubic::{Among, Other, Shape};
use processworks::proved::curves::Constants;
use processworks::proved::linear::{equations, inverts, lines, solves};
use processworks::proved::rates::{Order, Taking, rate, settled};
use processworks::proved::{Near, activity, cubic, curves, exact};
use processworks::reactions::{Kinetics, Reaction};
use processworks::{Flowsheet, Model, Phase, Props, R, flash, models, numeric};
use serde_json::json;

/// `x` is the number that `near` stands for, give or take `share` of it: what ordinary doubles lose on the way.
fn agree(what: &str, x: f64, near: Near, share: f64) {
    let scale = near.v.abs().max(f64::MIN_POSITIVE);
    assert!(near.known() && near.e <= 1e-10 * scale, "{what}: {near:?}");
    assert!(
        (x - near.v).abs() <= near.e + share * scale,
        "{what}: {x} is not {near:?}"
    );
}

/// Every curve of every compound, across the temperatures that it is for.
#[test]
fn property_curves_are_their_formulas() {
    let mut forms = std::collections::BTreeMap::new();
    for compound in compounds::all() {
        let all = [
            compound.cp_gas,
            compound.vapor_pressure,
            compound.liquid_density,
            compound.vaporization,
            compound.liquid_viscosity,
            compound.gas_viscosity,
            compound.liquid_conductivity,
            compound.gas_conductivity,
            compound.surface_tension,
        ];
        for curve in all.into_iter().flatten() {
            let k = |k: &[f64]| {
                let at = |i: usize| k.get(i).copied().unwrap_or(0.0);
                Constants {
                    a: at(0),
                    b: at(1),
                    c: at(2),
                    d: at(3),
                    e: at(4),
                }
            };
            for part in [0.0, 0.3, 0.77, 0.99] {
                let t = curve.t_min + part * (curve.t_max - curve.t_min);
                if matches!(curve.form, Form::Rackett([_, _, tc, _]) | Form::Density([.., tc]) | Form::Watson([.., tc]) if t >= tc)
                {
                    continue;
                }
                let (form, near) = match &curve.form {
                    Form::Polynomial(c) => ("polynomial", curves::polynomial(&k(c), t)),
                    Form::AlyLee(c) => ("aly lee", curves::aly_lee(&k(c), t)),
                    Form::Exponential(c) => ("exponential", curves::exponential(&k(c), t)),
                    Form::Antoine(c) => ("antoine", curves::antoine(&k(c), t)),
                    Form::Wagner(c) => ("wagner", curves::wagner(&k(c), c[4], c[5], t)),
                    Form::Rackett(c) => ("rackett", curves::rackett(&k(c), t)),
                    Form::Density(c) => ("density", curves::density(&k(c), c[5], t)),
                    Form::Watson(c) => ("watson", curves::watson(&k(c), c[5], t)),
                    Form::Power(c) => ("power", curves::power(&k(c), t)),
                    Form::OffsetExponential(c) => ("offset", curves::offset(&k(c), t)),
                };
                let name = format!("{} {form} at {t} K", compound.name);
                agree(&name, curve.at(t), near, 1e-12);
                *forms.entry(form).or_insert(0) += 1;
            }
        }
    }
    assert!(forms.values().sum::<usize>() > 10_000, "{forms:?}");
}

/// The cubic equations of state: that a volume they give has the pressure that was asked for, and their fugacities.
#[test]
fn cubic_equations_are_their_formulas() {
    let names = ["methane", "propane", "toluene"];
    let compounds: Vec<_> = names.map(|n| compounds::find(n).unwrap()).into();
    let root2 = std::f64::consts::SQRT_2;
    let pr = (0.457_235_528_921_382_2, 0.077_796_073_903_888_46);
    let srk = (0.427_480_233_540_341_5, 0.086_640_349_964_957_72);
    for (kind, (omega_a, omega_b), shape, kappa) in [
        (
            Kind::Pr,
            pr,
            [1.0 + root2, 1.0 - root2],
            [0.37464, 1.54226, -0.26992],
        ),
        (Kind::Srk, srk, [1.0, 0.0], [0.480, 1.574, -0.176]),
    ] {
        let mut model = Cubic::new(kind, compounds.clone()).unwrap();
        model.set_interaction(0, 2, 0.04);
        let shape = Shape {
            d1: shape[0],
            d2: shape[1],
        };
        for (t, p, phase) in [
            (300.0, 1e5, Phase::Vapor),
            (300.0, 2e6, Phase::Liquid),
            (450.0, 8e6, Phase::Vapor),
        ] {
            for x in [[0.2, 0.3, 0.5], [0.7, 0.25, 0.05]] {
                let kind = |i: usize| {
                    let c = &compounds[i];
                    cubic::Kind {
                        x: x[i],
                        a: omega_a * (R * c.tc).powi(2) / c.pc,
                        tc: c.tc,
                        kappa: kappa[0] + c.omega * (kappa[1] + c.omega * kappa[2]),
                        b: omega_b * R * c.tc / c.pc,
                    }
                };
                let other = |i: usize, j: usize| Other {
                    kind: kind(j),
                    left: if i.abs_diff(j) == 2 { 1.0 - 0.04 } else { 1.0 },
                };
                let all: Vec<Among> = (0..3)
                    .map(|i| Among {
                        own: kind(i),
                        others: (0..3).map(|j| other(i, j)).collect(),
                    })
                    .collect();
                let mut props = Props::default();
                model
                    .props(t, p, &x, phase, Want::Fugacity, &mut props)
                    .unwrap();
                let what = format!("{} at {t} K and {p} Pa", model.name());
                assert!(
                    cubic::fits(&all, shape, t, props.volume, p, 1e-9 * p),
                    "{what}: {:?}",
                    cubic::pressure(&all, shape, t, props.volume)
                );
                for (i, ln_phi) in all.iter().zip(&props.ln_phi) {
                    let near = cubic::ln_phi(&all, i, shape, t, props.volume, p);
                    assert!(
                        (near - exact(*ln_phi)).within(1e-10),
                        "{what}: {ln_phi} {near:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn activity_coefficients_are_their_formula() {
    let mut model = Nrtl::new(3);
    let law = |a: f64, b: f64| Law { a, b };
    for (i, j, tau_ij, tau_ji, alpha) in [
        (0, 1, law(0.0, -242.5), law(0.0, 5195.4), 0.2937),
        (0, 2, law(0.4, 1800.0), law(-0.1, 2400.0), 0.3),
        (1, 2, law(3.0, 900.0), law(1.2, 3100.0), 0.2),
    ] {
        let pair = NrtlPair {
            tau_ij,
            tau_ji,
            alpha,
        };
        model.set(i, j, pair);
    }
    let t = 340.0;
    let tau = |law: [f64; 2]| law[0] + law[1] / (R * t);
    let taus = [
        [0.0, tau([0.0, -242.5]), tau([0.4, 1800.0])],
        [tau([0.0, 5195.4]), 0.0, tau([3.0, 900.0])],
        [tau([-0.1, 2400.0]), tau([1.2, 3100.0]), 0.0],
    ];
    let alphas = [[0.0, 0.2937, 0.3], [0.2937, 0.0, 0.2], [0.3, 0.2, 0.0]];
    for x in [[0.2, 0.3, 0.5], [0.98, 0.01, 0.01], [0.05, 0.9, 0.05]] {
        let about = |j: usize| -> Vec<About> {
            (0..3)
                .map(|k| About {
                    x: x[k],
                    tau: taus[k][j],
                    alpha: alphas[k][j],
                })
                .collect()
        };
        let mut out = Props::default();
        model.ln_gamma(t, &x, Want::Fugacity, &mut out);
        for (i, ln_gamma) in out.ln_phi.iter().enumerate() {
            let centres: Vec<Centre> = (0..3)
                .map(|j| Centre {
                    x: x[j],
                    tau: taus[i][j],
                    alpha: alphas[i][j],
                    about: about(j),
                })
                .collect();
            let near = activity::ln_gamma(&about(i), &centres);
            assert!(
                (near - exact(*ln_gamma)).within(1e-13),
                "{ln_gamma} {near:?}"
            );
        }
    }
}

#[test]
fn rates_are_the_law_of_mass_action() {
    let names = ["ethane", "ethylene", "hydrogen"];
    let compounds = names.map(|n| compounds::find(n).unwrap()).into();
    let model = models::build("ideal", compounds, Default::default()).unwrap();
    let settings = json!({
        "stoichiometry": {"ethane": -1, "ethylene": 1, "hydrogen": 1}, "basis": "concentration",
        "forward": {"constant": 6.0e16, "activation-energy": 343_088.0, "temperature-exponent": 0.5,
                    "orders": {"ethane": 1, "hydrogen": 0.5}},
    });
    let law = Kinetics::new(&*model, &serde_json::from_value(settings).unwrap()).unwrap();
    for t in [700.0, 1000.0, 1300.0] {
        let state = flash::tp(&*model, t, 2e5, &[0.7, 0.2, 0.1]).unwrap();
        let orders = [(0, 1.0), (2, 0.5)].map(|(i, order)| Order {
            amount: state.phases[0].x[i] / state.phases[0].v,
            order,
        });
        let near = rate(6.0e16, 0.5, 343_088.0, t, &orders);
        agree("rate", law.rate(&*model, &state).unwrap(), near, 1e-12);
    }
}

/// What leaves an equilibrium reactor is at equilibrium.
#[test]
fn equilibrium_reactors_settle() {
    let sheet = json!({
        "compounds": ["carbon monoxide", "water", "carbon dioxide", "hydrogen"], "model": "pr",
        "feeds": {"feed": {"t": "600 K", "p": "20 bar", "flow": 10,
                           "composition": {"carbon monoxide": 0.3, "water": "rest"}}},
        "units": {"shift": {"kind": "equilibrium-reactor", "in": ["feed"], "out": ["gas"], "outlet-temperature": "650 K",
            "reactions": [{"stoichiometry": {"carbon monoxide": -1, "water": -1, "carbon dioxide": 1, "hydrogen": 1}}]}},
    });
    let sheet = Flowsheet::parse(&sheet.to_string()).unwrap();
    let solution = sheet.solve(None, &|_| ()).unwrap();
    let state = &solution.stream("gas").unwrap().state;
    let nu = [-1.0, -1.0, 1.0, 1.0];
    let names = ["carbon monoxide", "water", "carbon dioxide", "hydrogen"];
    let stoichiometry = names.map(str::to_owned).into_iter().zip(nu).collect();
    let reaction = Reaction::new(sheet.model(), &stoichiometry, None).unwrap();
    let ln_k = reaction.ln_k(sheet.model(), state.t).unwrap();
    let phase = &state.phases[0];
    let takings = |ln_k: f64| -> Vec<Taking> {
        (0..4)
            .map(|i| Taking {
                number: nu[i],
                ln_activity: phase.x[i].ln() + phase.ln_phi[i] + (state.p / 1e5).ln(),
                // The whole standard Gibbs energy of reaction, put on the last of them.
                potential: if i == 3 { -ln_k * R * state.t } else { 0.0 },
            })
            .collect()
    };
    assert!(settled(&takings(ln_k), state.t, 1e-8));
    assert!(!settled(&takings(ln_k + 1e-6), state.t, 1e-8));
}

/// How far from the true solution of a system the solver's is: proved, and seen where the true one is known.
#[test]
fn linear_systems_are_solved_as_near_as_proved() {
    let n = 8;
    // Whole numbers, so that the right-hand side is exact.
    let a: Vec<f64> = (0..n * n)
        .map(|k| {
            let (i, j) = (k / n, k % n);
            ((7 * i * i + 3 * j + 5 * i * j) % 11) as f64 + if i == j { 30.0 } else { 0.0 }
        })
        .collect();
    let truth: Vec<f64> = (0..n).map(|i| i as f64 * 3.0 - 7.0).collect();
    let b: Vec<f64> = (0..n)
        .map(|i| (0..n).map(|j| a[i * n + j] * truth[j]).sum())
        .collect();
    let solved = |b: &[f64]| {
        let mut x = b.to_vec();
        assert!(numeric::solve(&mut a.clone(), &mut x));
        x
    };
    let x = solved(&b);
    let mut inverse = vec![0.0; n * n];
    for j in 0..n {
        let unit: Vec<f64> = (0..n).map(|i| if i == j { 1.0 } else { 0.0 }).collect();
        for (i, c) in solved(&unit).into_iter().enumerate() {
            inverse[i * n + j] = c;
        }
    }
    let (limit, part, size) = (1e-11, 1e-13, 1.0);
    assert!(solves(&equations(&a, &x, &b), limit));
    assert!(inverts(&lines(&inverse, &a, n), part, size));
    for (x, truth) in x.iter().zip(&truth) {
        assert!((x - truth).abs() <= size * limit / (1.0 - part));
    }
    // A solution that is off by more than that doesn't pass.
    let mut wrong = x;
    wrong[3] += 1e-9;
    assert!(!solves(&equations(&a, &wrong, &b), limit));
}

/// Of each example: nothing is lost but for a trace of what flows, and phases have the same fugacities.
#[test]
fn examples_come_with_tight_certificates() {
    for name in [
        "starter",
        "distillation",
        "hydrodealkylation",
        "evaporator",
        "wellhead",
    ] {
        let path = format!("{}/../../examples/{name}.json", env!("CARGO_MANIFEST_DIR"));
        let sheet = Flowsheet::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        let solution = sheet.solve(None, &|_| ()).unwrap();
        let certificate = solution.certificate();
        let flow = sheet
            .streams()
            .map(|s| solution.stream(s).unwrap().flow)
            .fold(0.0, f64::max);
        let energy = sheet
            .streams()
            .map(|s| solution.stream(s).unwrap().enthalpy().abs())
            .fold(0.0, f64::max);
        assert!(certificate.plant.material.unwrap() <= 1e-9 * flow, "{name}");
        assert!(certificate.plant.energy.unwrap() <= 1e-8 * energy, "{name}");
        // Where a cut of oil has no formula, nobody can count atoms.
        match certificate.plant.atoms {
            Some(atoms) => assert!(atoms <= 1e-9 * flow, "{name}"),
            None => assert_eq!(name, "wellhead"),
        }
        assert_eq!(certificate.units.len(), sheet.units().count());
        for (stream, bounds) in &certificate.streams {
            assert!(bounds.fractions.unwrap() < 1e-13, "{name}: {stream}");
            let fluids = solution.stream(stream).unwrap().state.phases.iter();
            let fluids = fluids
                .filter(|p| p.kind != processworks::Kind::Solid)
                .count();
            assert_eq!(bounds.ln_fugacity.is_some(), fluids > 1, "{name}: {stream}");
            assert!(bounds.ln_fugacity.unwrap_or(0.0) < 1e-7, "{name}: {stream}");
        }
        let small = 1e-9 * certificate.units.len() as f64 * flow * R;
        for (unit, bounds) in &certificate.units {
            assert!(bounds.entropy.unwrap_or(0.0) <= small, "{name}: {unit}");
        }
    }
}
