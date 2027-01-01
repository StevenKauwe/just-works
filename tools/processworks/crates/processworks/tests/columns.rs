//! Columns against independent solutions, textbook limits and their own balances.

use processworks::models::cubic::{Cubic, Kind};
use processworks::models::{Phase, Want, check_consistency};
use processworks::units::{Outcome, Stream, parse};
use processworks::{Compound, Curve, Error, Model, Props, R, Result, compounds::Form, flash};
use serde_json::{Value, json};
use std::slice::from_ref;

type Constants = (&'static str, f64, f64, f64, f64, [f64; 5]);

/// Name, g/mol, critical temperature and pressure, acentric factor and ideal-gas heat capacity (Cp/R, the polynomials
/// of Poling, Prausnitz and O'Connell) as `chemicals` 1.5 gives them.
const DATA: [Constants; 12] = [
    (
        "methane",
        16.042_46,
        190.564,
        4_599_200.0,
        0.011_42,
        [4.568, -0.008_975, 3.631e-05, -3.407e-08, 1.091e-11],
    ),
    (
        "ethane",
        30.069_04,
        305.322,
        4_872_200.0,
        0.099_5,
        [4.178, -0.004_427, 5.66e-05, -6.651e-08, 2.487e-11],
    ),
    (
        "propane",
        44.095_62,
        369.89,
        4_251_200.0,
        0.152_1,
        [3.847, 0.005_131, 6.011e-05, -7.893e-08, 3.079e-11],
    ),
    (
        "butane",
        58.122_2,
        425.125,
        3_796_000.0,
        0.201,
        [5.547, 0.005_536, 8.057e-05, -1.057_1e-07, 4.134e-11],
    ),
    (
        "pentane",
        72.148_78,
        469.7,
        3_367_500.0,
        0.251,
        [7.554, -0.000_368, 0.000_118_46, -1.493_9e-07, 5.753e-11],
    ),
    (
        "hexane",
        86.175_36,
        507.82,
        3_044_100.0,
        0.3,
        [8.831, -0.000_166, 0.000_143_02, -1.831_4e-07, 7.124e-11],
    ),
    (
        "heptane",
        100.201_94,
        540.2,
        2_735_730.0,
        0.349,
        [9.634, 0.004_156, 0.000_154_94, -2.006_6e-07, 7.77e-11],
    ),
    (
        "octane",
        114.228_52,
        568.74,
        2_483_590.0,
        0.398,
        [10.824, 0.004_983, 0.000_177_51, -2.313_7e-07, 8.98e-11],
    ),
    (
        "nonane",
        128.255_1,
        594.55,
        2_281_000.0,
        0.443_3,
        [12.152, 0.004_575, 0.000_204_16, -2.677_7e-07, 1.046_5e-10],
    ),
    (
        "decane",
        142.281_68,
        617.7,
        2_103_000.0,
        0.488_4,
        [13.467, 0.004_139, 0.000_231_27, -3.047_7e-07, 1.197e-10],
    ),
    (
        "benzene",
        78.111_84,
        562.02,
        4_907_277.0,
        0.211,
        [3.551, -0.006_184, 0.000_143_65, -1.980_7e-07, 8.234e-11],
    ),
    (
        "toluene",
        92.138_42,
        591.75,
        4_126_300.0,
        0.265_7,
        [3.866, 0.003_558, 0.000_133_56, -1.865_9e-07, 7.69e-11],
    ),
];

fn compound(name: &str) -> Compound {
    let (name, mw, tc, pc, omega, cp) = DATA.into_iter().find(|d| d.0 == name).unwrap();
    Compound {
        name: name.into(),
        molar_mass: mw / 1_000.0,
        tc,
        pc,
        omega,
        cp_gas: Some(Curve::new(
            Form::Polynomial(cp.map(|c| c * R)),
            50.0,
            1_000.0,
        )),
        ..Compound::default()
    }
}

fn pr(names: &[&str]) -> Cubic {
    Cubic::new(Kind::Pr, names.iter().map(|n| compound(n)).collect()).unwrap()
}

/// Liquids by the NRTL equation (Renon and Prausnitz, *AIChE J.* 14, 1968, 135) under an ideal gas, boiling as Clausius
/// and Clapeyron have it. Made-up compounds: with no interactions it has constant relative volatilities, and with equal
/// heats of vaporisation and no heat capacity the flows are constant too.
struct Nrtl {
    compounds: Vec<Compound>,
    /// Boiling points at 101325 Pa, K, and heats of vaporisation, J/mol.
    boils: Vec<(f64, f64)>,
    /// `τᵢⱼ T`, row by row, K.
    b: Vec<f64>,
    splits: bool,
}

const ALPHA: f64 = 0.3;

impl Nrtl {
    /// `boils` with each compound's heat capacity as a gas.
    fn new(boils: &[(f64, f64, f64)], b: &[f64]) -> Self {
        let compounds = boils
            .iter()
            .enumerate()
            .map(|(i, &(tb, _, cp))| Compound {
                name: format!("c{}", i + 1),
                molar_mass: 0.05,
                tc: 1.5 * tb,
                pc: 4e6,
                omega: 0.3,
                cp_gas: Some(Curve::new(
                    Form::Polynomial([cp, 0.0, 0.0, 0.0, 0.0]),
                    50.0,
                    2_000.0,
                )),
                ..Compound::default()
            })
            .collect();
        Nrtl {
            compounds,
            boils: boils.iter().map(|b| (b.0, b.1)).collect(),
            b: b.to_vec(),
            splits: false,
        }
    }

    /// Volatilities relative to the last compound, which boils at 380 K; constant molar flows.
    fn constant(alpha: &[f64]) -> Self {
        let latent = 3e4;
        let boils: Vec<_> = alpha
            .iter()
            .map(|a| (1.0 / (1.0 / 380.0 + R / latent * a.ln()), latent, 0.0))
            .collect();
        Nrtl::new(&boils, &vec![0.0; alpha.len().pow(2)])
    }
}

impl Model for Nrtl {
    fn name(&self) -> &str {
        "test-nrtl"
    }

    fn compounds(&self) -> &[Compound] {
        &self.compounds
    }

    fn splits_liquids(&self) -> bool {
        self.splits
    }

    fn props(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        phase: Phase,
        _: Want,
        out: &mut Props,
    ) -> Result<()> {
        let n = x.len();
        out.root = Some(phase);
        out.ln_phi = vec![0.0; n];
        out.dt = vec![0.0; n];
        out.dp = vec![0.0; n];
        out.dn = vec![0.0; n * n];
        out.volume = R * t / p;
        if phase == Phase::Vapor {
            return Ok(());
        }
        out.volume = 0.0;
        let tau = |i: usize, j: usize| self.b[i * n + j] / t;
        let g = |i: usize, j: usize| (-ALPHA * tau(i, j)).exp();
        let sum = |f: &dyn Fn(usize) -> f64| -> f64 { (0..n).map(|k| x[k] * f(k)).sum() };
        // Sums over each column, and their slopes with ln T.
        let s: Vec<f64> = (0..n).map(|j| sum(&|k| g(k, j))).collect();
        let c: Vec<f64> = (0..n).map(|j| sum(&|k| tau(k, j) * g(k, j))).collect();
        let s_t: Vec<f64> = (0..n).map(|j| ALPHA * c[j]).collect();
        let c_t: Vec<f64> = (0..n)
            .map(|j| sum(&|k| tau(k, j) * g(k, j) * (ALPHA * tau(k, j) - 1.0)))
            .collect();
        let e = |i: usize, j: usize| g(i, j) / s[j] * (tau(i, j) - c[j] / s[j]);
        for i in 0..n {
            let (boils, latent) = self.boils[i];
            let gamma = c[i] / s[i] + sum(&|j| e(i, j));
            out.ln_phi[i] = gamma + latent / R * (1.0 / boils - 1.0 / t) + (101_325.0 / p).ln();
            let e_t = |j: usize| {
                e(i, j) * (ALPHA * tau(i, j) - s_t[j] / s[j])
                    - g(i, j) / s[j] * (tau(i, j) + c_t[j] / s[j] - c[j] * s_t[j] / (s[j] * s[j]))
            };
            out.dt[i] = (c_t[i] / s[i] - c[i] * s_t[i] / (s[i] * s[i]) + sum(&e_t)) / t
                + latent / (R * t * t);
            out.dp[i] = -1.0 / p;
            for k in 0..n {
                out.dn[i * n + k] =
                    e(i, k) + e(k, i) - sum(&|j| (g(i, j) * e(k, j) + g(k, j) * e(i, j)) / s[j]);
            }
        }
        Ok(())
    }
}

fn unit(kind: &str, model: &dyn Model, settings: Value, inlets: &[Stream]) -> Result<Outcome> {
    let unit = parse(kind, settings, model)?;
    unit.solve(model, inlets, unit.ports().outlets.0)
}

fn solve(model: &dyn Model, settings: Value, inlets: &[Stream]) -> Result<Outcome> {
    unit("column", model, settings, inlets)
}

fn number(out: &Outcome, name: &str) -> f64 {
    out.report[name].as_f64().unwrap()
}

fn numbers(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

#[track_caller]
fn close(what: &str, found: f64, expected: f64, tolerance: f64) {
    let off = (found - expected).abs() / expected.abs().max(1e-3);
    assert!(
        off < tolerance,
        "{what}: {found} instead of {expected}, off by {off:.1e}"
    );
}

#[track_caller]
fn every(what: &str, found: &[f64], expected: &[f64]) {
    assert_eq!(found.len(), expected.len());
    found
        .iter()
        .zip(expected)
        .for_each(|(f, e)| close(what, *f, *e, 1e-8));
}

/// Two columns solved a second time in Python, by `scipy` 1.18's `least_squares` on the same balances with fugacities
/// and enthalpies from `thermo` 0.6.1's `PRMIX` and slopes by differences: nothing shared but the constants above.
#[test]
fn agrees_with_independent_solutions() {
    let m = pr(&["benzene", "toluene"]);
    let feed = Stream {
        flow: 100.0,
        state: flash::pv(&m, 101_325.0, 0.0, &[0.5, 0.5]).unwrap(),
    };
    close(
        "the feed's bubble point",
        feed.t(),
        365.250_963_322_446_35,
        1e-9,
    );
    let settings = json!({"stages": 12, "feeds": [6], "pressure": 101325, "specs": [{"reflux-ratio": 2}, {"distillate": 50}]});
    let out = solve(&m, settings, &[feed]).unwrap();
    let t = [
        354.118_298_115_174,
        355.729_847_091_040_94,
        357.959_420_857_696_9,
        360.619_478_417_718_6,
        363.301_527_400_160_2,
        365.597_364_152_554_35,
        367.571_456_697_703,
        370.247_788_853_732_86,
        373.397_216_847_152_66,
        376.555_636_683_631_23,
        379.264_590_159_812,
        381.298_676_078_151_2,
    ];
    let v = [
        0.0,
        150.0,
        148.614_872_581_169_83,
        147.009_834_716_359_93,
        145.475_421_139_226_9,
        144.264_118_667_639_25,
        143.328_167_586_598_6,
        142.176_836_189_041_92,
        141.004_824_100_110_7,
        140.106_444_537_034_3,
        139.644_647_867_308_44,
        139.550_644_945_930_54,
    ];
    every("a temperature", &numbers(&out.report["stage_t_k"]), &t);
    every(
        "a vapour flow",
        &numbers(&out.report["stage_vapor_mol_s"]),
        &v,
    );
    close(
        "benzene above",
        out.outlets[0].z()[0],
        0.943_767_086_182_192_7,
        1e-8,
    );
    close(
        "condenser",
        number(&out, "condenser_duty_w"),
        -4_609_332.885_396_628,
        1e-8,
    );
    close(
        "reboiler",
        number(&out, "reboiler_duty_w"),
        4_666_659.767_506_574,
        1e-8,
    );

    // A partial condenser, two phases in the feed, a side draw, a pressure drop and stages that don't reach
    // equilibrium.
    let m = pr(&["propane", "butane", "pentane", "hexane", "heptane"]);
    let z = [0.15, 0.25, 0.25, 0.2, 0.15];
    let p = 8e5 + 5e4 * 6.0 / 11.0;
    let feed = Stream {
        flow: 100.0,
        state: flash::tp(&m, 375.0, p, &z).unwrap(),
    };
    close(
        "the feed's vapour",
        feed.state.vapor_fraction(),
        0.289_845_136_498_538,
        1e-9,
    );
    let settings = json!({"stages": 12, "feeds": [7], "pressure": "8 bar", "bottom-pressure": "8.5 bar", "condenser": "partial",
        "efficiency": 0.7, "draws": [{"stage": 4, "phase": "liquid", "flow": 10}], "specs": [{"reflux-ratio": 2}, {"distillate": 35}]});
    let out = solve(&m, settings, &[feed]).unwrap();
    let t = [
        335.044_797_995_940_7,
        344.821_894_669_463,
        352.221_371_884_967_25,
        358.563_856_340_945,
        364.889_076_097_201_04,
        370.848_344_760_210_75,
        377.930_560_174_603_04,
        384.423_800_566_413_3,
        390.287_535_565_917_95,
        396.002_092_407_813_8,
        402.173_680_423_675_4,
        413.720_930_903_729_94,
    ];
    let x = [
        [
            0.408_489_693_160_007_1,
            0.519_091_164_355_622_7,
            0.070_827_787_698_868_36,
            0.001_541_981_750_796_494,
            4.937_303_470_532_093_6e-05,
        ],
        [
            0.001_056_668_335_814_463_2,
            0.051_736_858_846_317_01,
            0.327_698_504_320_060_3,
            0.349_091_486_781_149_04,
            0.270_416_481_716_659_1,
        ],
    ];
    every("a temperature", &numbers(&out.report["stage_t_k"]), &t);
    for (outlet, x) in out.outlets.iter().zip(x) {
        every("a composition", outlet.z(), &x);
    }
    close(
        "condenser",
        number(&out, "condenser_duty_w"),
        -1_419_824.040_509_719,
        1e-8,
    );
    close(
        "reboiler",
        number(&out, "reboiler_duty_w"),
        1_762_541.086_921_095,
        1e-8,
    );
}

/// "Column A" of Skogestad (*Trans. IChemE* 75 A, 1997, 539): 40 stages and a total condenser, a volatility of 1.5,
/// saturated liquid onto stage 21 from the bottom, and the published reflux and boilup for 99 % at both ends.
#[test]
fn published_column() {
    let m = Nrtl::constant(&[1.5, 1.0]);
    let feed = Stream {
        flow: 1.0,
        state: flash::pv(&m, 101_325.0, 0.0, &[0.5, 0.5]).unwrap(),
    };
    let settings =
        |specs: Value| json!({"stages": 41, "feeds": [21], "pressure": 101325, "specs": specs});
    let out = solve(
        &m,
        settings(json!([{"reflux-ratio": 2.706_29 / 0.5}, {"distillate": 0.5}])),
        from_ref(&feed),
    )
    .unwrap();
    close("the top", out.outlets[0].z()[0], 0.99, 1e-6);
    close("the bottom", out.outlets[1].z()[0], 0.01, 1e-4);
    close(
        "the boilup",
        numbers(&out.report["stage_vapor_mol_s"])[40],
        3.206_29,
        1e-6,
    );
    let pure = |place: &str, x: f64| json!({"purity": {"compound": "c1", "in": place, "value": x}});
    let out = solve(
        &m,
        settings(json!([pure("distillate", 0.99), pure("bottoms", 0.01)])),
        &[feed],
    )
    .unwrap();
    close(
        "the reflux",
        number(&out, "reflux_ratio"),
        2.706_29 / 0.5,
        1e-5,
    );
}

/// The rigorous column meets Fenske at total reflux and Underwood with very many stages, where volatilities and flows
/// are constant, and so do the shortcut's numbers.
#[test]
fn limits_of_reflux() {
    let alpha = [4.0, 2.2, 1.6, 1.0, 0.5];
    let m = Nrtl::constant(&alpha);
    let z = [0.1, 0.3, 0.2, 0.3, 0.1];
    for quality in [1.0, 0.4] {
        let state = flash::pv(&m, 101_325.0, 1.0 - quality, &z).unwrap();
        let feed = Stream { flow: 100.0, state };
        // Nearly total reflux: every ratio of two compounds changes by their volatility on each of 12 stages.
        let settings = json!({"stages": 12, "feeds": [6], "pressure": 101325, "condenser": "partial",
            "specs": [{"reflux-ratio": 1e7}, {"distillate": 50}]});
        let out = solve(&m, settings, from_ref(&feed)).unwrap();
        let (d, b) = (out.outlets[0].z(), out.outlets[1].z());
        for i in [0, 1, 2, 4] {
            let parted = (d[i] / d[3] * b[3] / b[i]).ln();
            close("fewest stages", parted, 12.0 * f64::ln(alpha[i]), 1e-5);
        }
        // The least reflux, with a compound between the keys.
        let shortcut = json!({"light-key": "c2", "heavy-key": "c4", "light-recovery": 0.98, "heavy-recovery": 0.97,
            "pressure": 101325, "condenser": "partial", "reflux": {"times-minimum": 1.3}});
        let sketch = unit("shortcut-column", &m, shortcut, from_ref(&feed)).unwrap();
        let least = number(&sketch, "minimum_reflux_ratio");
        let recovery = |c: &str, place: &str, value: f64| json!({"recovery": {"compound": c, "in": place, "value": value}});
        let split = json!([
            recovery("c2", "distillate", 0.98),
            recovery("c4", "bottoms", 0.97)
        ]);
        let endless = json!({"stages": 300, "feeds": [150], "pressure": 101325, "condenser": "partial", "specs": split});
        let out = solve(&m, endless, from_ref(&feed)).unwrap();
        close("least reflux", number(&out, "reflux_ratio"), least, 1e-3);
        // As many stages as the correlation says do about as well as it says.
        let count = &sketch.report["column_stages"];
        let built = json!({"stages": count, "feeds": [sketch.report["column_feed_stage"]], "pressure": 101325,
            "condenser": "partial", "specs": split});
        let out = solve(&m, built, from_ref(&feed)).unwrap();
        close(
            "stages at that reflux",
            number(&out, "reflux_ratio"),
            number(&sketch, "reflux_ratio"),
            0.15,
        );
        for name in ["condenser_duty_w", "reboiler_duty_w"] {
            let (r, s) = (
                number(&out, "reflux_ratio") + 1.0,
                number(&sketch, "reflux_ratio") + 1.0,
            );
            let vapor = |r: f64, out: &Outcome| number(out, name) / (r * out.outlets[0].flow);
            close(name, vapor(s, &sketch), vapor(r, &out), 0.1);
        }
    }
}

/// Splits so rough that compounds outside the keys go both ways as well, and one between keys that doesn't.
#[test]
fn least_reflux_of_rough_splits() {
    let m = Nrtl::constant(&[5.0, 3.6, 2.4, 1.5, 1.0]);
    for (light, heavy, up, down, quality) in [
        ("c1", "c2", 0.7, 0.7, 0.5),
        ("c4", "c5", 0.7, 0.6, 0.9),
        ("c2", "c3", 0.65, 0.95, 0.2),
        ("c1", "c4", 0.8, 0.98, 1.0),
        ("c2", "c5", 0.75, 0.6, 0.3),
    ] {
        let state = flash::pv(&m, 101_325.0, 1.0 - quality, &[0.2, 0.15, 0.3, 0.1, 0.25]).unwrap();
        let feed = Stream { flow: 100.0, state };
        let settings = json!({"light-key": light, "heavy-key": heavy, "light-recovery": up, "heavy-recovery": down,
            "pressure": 101325, "condenser": "partial", "reflux": {"ratio": 50}});
        let sketch = unit("shortcut-column", &m, settings, from_ref(&feed)).unwrap();
        let settings = json!({"stages": 200, "feeds": [100], "pressure": 101325, "condenser": "partial", "specs": [
            {"recovery": {"compound": light, "in": "distillate", "value": up}},
            {"recovery": {"compound": heavy, "in": "bottoms", "value": down}}]});
        let endless = solve(&m, settings, &[feed]).unwrap();
        close(
            light,
            number(&endless, "reflux_ratio"),
            number(&sketch, "minimum_reflux_ratio"),
            1e-3,
        );
    }
}

/// Work a solved column out again from its report: every balance of every stage, and equilibrium wherever stages reach
/// it. `fed` is what enters each stage, as moles of each compound and W.
#[track_caller]
fn check_stages(
    m: &dyn Model,
    out: &Outcome,
    fed: &[(usize, &Stream)],
    draws: &[(usize, usize)],
    total: bool,
) {
    let rows = |name: &str| -> Vec<Vec<f64>> {
        out.report[name]
            .as_array()
            .unwrap()
            .iter()
            .map(numbers)
            .collect()
    };
    let (x, y) = (rows("stage_x"), rows("stage_y"));
    let of = |name: &str| numbers(&out.report[name]);
    let (t, p, duty) = (of("stage_t_k"), of("stage_p_pa"), of("stage_duty_w"));
    let (l, v) = (of("stage_liquid_mol_s"), of("stage_vapor_mol_s"));
    let mut props = Props::default();
    let mut heat = |j: usize, x: &[f64], phase: Phase| {
        m.props(t[j], p[j], x, phase, Want::Slopes, &mut props)
            .unwrap();
        (
            m.heat(t[j], p[j], x, &props).unwrap().0,
            props.ln_phi.clone(),
        )
    };
    let n = t.len();
    let states: Vec<_> = (0..n)
        .map(|j| (heat(j, &x[j], Phase::Liquid), heat(j, &y[j], Phase::Vapor)))
        .collect();
    let through: f64 = fed.iter().map(|f| f.1.flow).sum();
    for j in 0..n {
        let mut moles: Vec<f64> = vec![0.0; x[j].len()];
        let mut energy = duty[j];
        let mut add = |flow: f64, x: &[f64], h: f64| {
            moles.iter_mut().zip(x).for_each(|(m, x)| *m += flow * x);
            energy += flow * h;
        };
        add(-l[j], &x[j], states[j].0.0);
        add(-v[j], &y[j], states[j].1.0);
        if j > 0 {
            add(l[j - 1], &x[j - 1], states[j - 1].0.0);
        }
        if j + 1 < n {
            add(v[j + 1], &y[j + 1], states[j + 1].1.0);
        }
        for (stage, feed) in fed {
            if stage - 1 == j {
                add(feed.flow, feed.z(), feed.state.h());
            }
        }
        for (k, stage) in draws {
            if stage - 1 == j {
                add(
                    -out.outlets[*k].flow,
                    out.outlets[*k].z(),
                    out.outlets[*k].state.h(),
                );
            }
        }
        if j == 0 && total {
            add(
                -out.outlets[0].flow,
                out.outlets[0].z(),
                out.outlets[0].state.h(),
            );
        }
        for (i, m) in moles.iter().enumerate() {
            assert!(
                m.abs() < 1e-9 * through,
                "stage {}: {m} mol/s of compound {i} left over",
                j + 1
            );
        }
        assert!(
            energy.abs() < 1e-9 * through * 3e4,
            "stage {}: {energy} W left over",
            j + 1
        );
        for i in 0..x[j].len() {
            let (a, b) = (
                x[j][i] * states[j].0.1[i].exp(),
                y[j][i] * states[j].1.1[i].exp(),
            );
            assert!(
                (a - b).abs() < 1e-9,
                "stage {}: fugacities {a} and {b}",
                j + 1
            );
        }
    }
}

#[test]
fn every_stage_balances() {
    // Everything at once: two feeds, draws of both phases, heaters, a pressure drop.
    let names = ["ethane", "propane", "butane", "pentane", "hexane", "decane"];
    let m = pr(&names);
    let one = Stream {
        flow: 60.0,
        state: flash::tp(&m, 340.0, 1.5e6, &[0.05, 0.3, 0.3, 0.2, 0.1, 0.05]).unwrap(),
    };
    let two = Stream {
        flow: 40.0,
        state: flash::tp(&m, 400.0, 1.4e6, &[0.01, 0.1, 0.2, 0.3, 0.3, 0.09]).unwrap(),
    };
    let settings = json!({"stages": 25, "feeds": [9, 16], "pressure": "13 bar", "bottom-pressure": "13.5 bar",
        "condenser": "partial",
        "draws": [{"stage": 1, "phase": "liquid", "flow": 5}, {"stage": 12, "phase": "vapor", "flow": 6}, {"stage": 19, "phase": "liquid", "flow": 7}],
        "heaters": [{"stage": 6, "duty": "-150 kW"}, {"stage": 20, "duty": "0.2 MW"}],
        "specs": [{"reflux-ratio": 3}, {"recovery": {"compound": "propane", "in": "bottoms", "value": 0.001}}]});
    let inlets = [one, two];
    let out = solve(&m, settings, &inlets).unwrap();
    assert_eq!(out.outlets.len(), 5);
    check_stages(
        &m,
        &out,
        &[(9, &inlets[0]), (16, &inlets[1])],
        &[(2, 1), (3, 12), (4, 19)],
        false,
    );
    let left = out.outlets[1].flow * out.outlets[1].z()[1];
    close(
        "propane in the bottoms",
        left,
        0.001 * (60.0 * 0.3 + 40.0 * 0.1),
        1e-7,
    );
    assert!(imbalance(&out, &inlets) < 1e-11);

    // From methane to decane.
    let names: Vec<&str> = DATA[..10].iter().map(|d| d.0).collect();
    let m = pr(&names);
    let z = [0.02, 0.05, 0.1, 0.13, 0.15, 0.15, 0.12, 0.1, 0.1, 0.08];
    let feed = Stream {
        flow: 100.0,
        state: flash::pv(&m, 1e6, 0.3, &z).unwrap(),
    };
    let settings = json!({"stages": 30, "feeds": [15], "pressure": "10 bar", "condenser": "partial",
        "specs": [{"reflux-ratio": 2}, {"distillate-share": 0.45}]});
    let out = solve(&m, settings, from_ref(&feed)).unwrap();
    check_stages(&m, &out, &[(15, &feed)], &[], false);

    // An absorber: oil from the top, gas from below, nothing specified.
    let m = pr(&["methane", "propane", "butane", "decane"]);
    let oil = Stream {
        flow: 60.0,
        state: flash::tp(&m, 300.0, 2e6, &[0.0, 0.0, 0.01, 0.99]).unwrap(),
    };
    let gas = Stream {
        flow: 100.0,
        state: flash::tp(&m, 310.0, 2e6, &[0.85, 0.1, 0.05, 0.0]).unwrap(),
    };
    let settings = json!({"stages": 10, "feeds": [1, 10], "pressure": "20 bar", "condenser": "none", "reboiler": false});
    let inlets = [oil, gas];
    let out = solve(&m, settings, &inlets).unwrap();
    check_stages(&m, &out, &[(1, &inlets[0]), (10, &inlets[1])], &[], false);
    assert!(out.outlets[0].z()[2] < 0.01 && out.outlets[0].z()[0] > 0.9);
    assert_eq!(out.heat, 0.0);
}

/// A condenser that subcools takes that much more heat; the reflux it cools condenses vapour on the stage below.
#[test]
fn subcooled_reflux() {
    let m = pr(&["benzene", "toluene"]);
    let feed = Stream {
        flow: 100.0,
        state: flash::pv(&m, 101_325.0, 0.0, &[0.5, 0.5]).unwrap(),
    };
    let with = |colder: f64| {
        let settings = json!({"stages": 12, "feeds": [6], "pressure": 101325, "subcooling": colder,
            "specs": [{"reflux-ratio": 2}, {"distillate": 50}]});
        solve(&m, settings, from_ref(&feed)).unwrap()
    };
    let (warm, cold) = (with(0.0), with(20.0));
    let bubble = numbers(&cold.report["stage_t_k"])[0];
    close("the distillate", cold.outlets[0].t(), bubble - 20.0, 1e-12);
    assert!(imbalance(&cold, from_ref(&feed)) < 1e-11);
    let internal = |out: &Outcome| numbers(&out.report["stage_liquid_mol_s"])[1];
    // 100 mol/s of reflux, 20 K at 142 J/(mol K), condense about 2.8 kJ of 31 kJ per mole.
    let more = internal(&cold) - internal(&warm);
    assert!(
        (7.0..12.0).contains(&more),
        "{more} mol/s more reflux inside"
    );
}

/// Nearly ethanol and water by their boiling points, with interactions that give them an azeotrope.
fn azeotropic() -> Nrtl {
    Nrtl::new(
        &[(351.4, 38_600.0, 70.0), (373.15, 40_700.0, 34.0)],
        &[0.0, -55.0, 670.0, 0.0],
    )
}

#[test]
fn strongly_nonideal_liquids() {
    let m = azeotropic();
    for x in [[0.02, 0.98], [0.5, 0.5], [0.9, 0.1]] {
        check_consistency(&m, 355.0, 101_325.0, &x, Phase::Liquid, 1e-6);
    }
    let three = Nrtl::new(
        &[(340.0, 3e4, 70.0), (360.0, 3.5e4, 60.0), (380.0, 4e4, 50.0)],
        &[0.0, 100.0, 300.0, 400.0, 0.0, -80.0, 200.0, 500.0, 0.0],
    );
    check_consistency(&three, 350.0, 2e5, &[0.2, 0.5, 0.3], Phase::Liquid, 1e-6);

    // Where vapour and liquid are alike.
    let (mut low, mut high) = (0.5, 1.0 - 1e-9);
    for _ in 0..60 {
        let x: f64 = 0.5 * (low + high);
        let e = flash::pv(&m, 101_325.0, 0.0, &[x, 1.0 - x]).unwrap();
        if e.vapor().is_none_or(|v| v.x[0] > x) {
            low = x
        } else {
            high = x
        }
    }
    assert!((0.8..0.95).contains(&low), "azeotrope at {low}");
    let feed = Stream {
        flow: 100.0,
        state: flash::pv(&m, 101_325.0, 0.0, &[0.1, 0.9]).unwrap(),
    };
    let ask = |x: f64| {
        let pure =
            |place: &str, x: f64| json!({"purity": {"compound": "c1", "in": place, "value": x}});
        let settings = json!({"stages": 40, "feeds": [32], "pressure": 101325, "specs": [pure("distillate", x), pure("bottoms", 1e-4)]});
        solve(&m, settings, from_ref(&feed))
    };
    let out = ask(low - 0.03).unwrap();
    check_stages(&m, &out, &[(32, &feed)], &[], true);
    let error = ask(low + 0.02).unwrap_err();
    assert!(
        matches!(&error, Error::NoConvergence { what, .. } if what.contains("nearest that worked")),
        "{error}"
    );

    // Liquids that hardly mix.
    let mut m = Nrtl::new(
        &[(365.0, 38_600.0, 70.0), (373.15, 40_700.0, 34.0)],
        &[0.0, 900.0, 1_100.0, 0.0],
    );
    m.splits = true;
    let feed = Stream {
        flow: 100.0,
        state: flash::tp(&m, 300.0, 101_325.0, &[0.3, 0.7]).unwrap(),
    };
    let settings = json!({"stages": 10, "feeds": [5], "pressure": 101325, "specs": [{"reflux-ratio": 3}, {"distillate": 40}]});
    let out = solve(&m, settings, &[feed]).unwrap();
    // Two liquids of the same kind on every stage, at the temperature where both boil: it can't change down the column.
    let t = out.report["stage_t_k"].as_array().unwrap();
    let seconds = out.report["stage_second_liquid_x"].as_array().unwrap();
    for (t_here, x) in t.iter().zip(seconds) {
        if !x.is_null() {
            assert!((t_here.as_f64().unwrap() - t[1].as_f64().unwrap()).abs() < 1e-6);
            let gap = x[0].as_f64().unwrap() - seconds[1][0].as_f64().unwrap();
            assert!(gap.abs() < 1e-6);
        }
    }
    assert!(seconds.iter().filter(|x| !x.is_null()).count() > 5);
}

#[test]
fn refuses_what_cannot_be() {
    let m = pr(&["benzene", "toluene", "decane"]);
    let feed = Stream {
        flow: 100.0,
        state: flash::pv(&m, 101_325.0, 0.0, &[0.5, 0.5, 0.0]).unwrap(),
    };
    let pure =
        |c: &str, place: &str, x: f64| json!({"purity": {"compound": c, "in": place, "value": x}});
    let recovered = |c: &str, place: &str, x: f64| json!({"recovery": {"compound": c, "in": place, "value": x}});
    let good = json!({"stages": 12, "feeds": [6], "pressure": 101325, "specs": [{"reflux-ratio": 2}, {"distillate": 50}]});
    for (key, value, words) in [
        ("stages", json!(1), "2 to 1000"),
        ("stages", json!(-3), "column"),
        ("feeds", json!([13]), "stages 1 to 12"),
        ("feeds", json!([0]), "stages 1 to 12"),
        ("feeds", json!([]), "at least one feed"),
        ("feeds", json!([3, 4]), "1 inlets for 2 feed stages"),
        ("pressure", json!(-1), "pressure"),
        ("bottom-pressure", json!("0.5 bar"), "less than"),
        ("efficiency", json!(0), "efficiency"),
        ("efficiency", json!(1.2), "efficiency"),
        ("reflux", json!(2), "unknown field"),
        (
            "draws",
            json!([{"stage": 12, "phase": "liquid", "flow": 1}]),
            "bottoms",
        ),
        (
            "draws",
            json!([{"stage": 4, "phase": "liquid", "flow": 60}]),
            "from feeds of",
        ),
        (
            "heaters",
            json!([{"stage": 1, "duty": 1000}]),
            "condenser's",
        ),
        ("specs", json!([{"reflux-ratio": 2}]), "needs 2"),
        (
            "specs",
            json!([{"reflux-ratio": 2}, {"reflux-ratio": 3}]),
            "twice",
        ),
        (
            "specs",
            json!([{"distillate": 40}, {"bottoms": 60}]),
            "follows from the other",
        ),
        (
            "specs",
            json!([{"distillate": 100}, {"reflux-ratio": 2}]),
            "from feeds of",
        ),
        (
            "specs",
            json!([{"condenser-duty": 100}, {"reflux-ratio": 2}]),
            "negative",
        ),
        (
            "specs",
            json!([{"distillate": 60}, pure("benzene", "distillate", 0.95)]),
            "but the feeds hold",
        ),
        (
            "specs",
            json!([{"distillate": 30}, recovered("benzene", "distillate", 0.9)]),
            "more than the product",
        ),
        (
            "specs",
            json!([{"distillate": 30}, pure("benzene", "distillate", 1.0)]),
            "between 0 and 1",
        ),
        (
            "specs",
            json!([{"distillate": 30}, pure("decane", "bottoms", 0.1)]),
            "no decane in any feed",
        ),
        (
            "specs",
            json!([{"distillate": 30}, pure("water", "bottoms", 0.1)]),
            "water",
        ),
        (
            "specs",
            json!([{"distillate": 30}, pure("benzene", "distillate", 1e-3)]),
            "out of reach",
        ),
        (
            "specs",
            json!([{"distillate": 50}, pure("benzene", "distillate", 0.999_9)]),
            "out of reach",
        ),
        (
            "specs",
            json!([{"distillate": 50}, {"temperature": {"stage": 5, "value": 700}}]),
            "out of reach",
        ),
    ] {
        let mut settings = good.clone();
        settings[key] = value.clone();
        let error = solve(&m, settings, from_ref(&feed))
            .unwrap_err()
            .to_string();
        assert!(error.contains(words), "{key} {value}: {error}");
    }
    // Vapour that nothing can condense to feed the stages below.
    let hot = Stream {
        flow: 100.0,
        state: flash::pv(&m, 101_325.0, 1.0, &[0.5, 0.5, 0.0]).unwrap(),
    };
    let mut dry = good.clone();
    dry["specs"] = json!([{"distillate": 50}, {"reflux-ratio": 0.5}]);
    let error = solve(&m, dry, &[hot]).unwrap_err().to_string();
    assert!(error.contains("runs out"), "{error}");
    let none = Stream {
        flow: 0.0,
        ..feed.clone()
    };
    let mut idle = good.clone();
    idle["specs"] = json!([{"reflux-ratio": 2}, {"distillate-share": 0.5}]);
    let out = solve(&m, idle, from_ref(&none)).unwrap();
    assert!(out.outlets.iter().all(|o| o.flow == 0.0) && out.heat == 0.0);
    assert!(solve(&m, good, &[none]).is_err());

    let good = json!({"light-key": "benzene", "heavy-key": "toluene", "light-recovery": 0.98, "heavy-recovery": 0.98,
        "pressure": 101325, "reflux": {"times-minimum": 1.3}});
    for (key, value, words) in [
        ("light-key", json!("toluene"), "same compound"),
        ("light-key", json!("decane"), "no decane in the feed"),
        ("light-recovery", json!(1), "between 0 and 1"),
        ("light-recovery", json!(0.01), "add up to more than 1"),
        ("reflux", json!({"times-minimum": 0.9}), "more than 1"),
        ("reflux", json!({"ratio": 0.5}), "no number of stages"),
        ("condenser", json!("none"), "total or a partial"),
    ] {
        let mut settings = good.clone();
        settings[key] = value.clone();
        let error = unit("shortcut-column", &m, settings, from_ref(&feed))
            .unwrap_err()
            .to_string();
        assert!(error.contains(words), "{key} {value}: {error}");
    }
    let mut swapped = good;
    swapped["light-key"] = json!("toluene");
    swapped["heavy-key"] = json!("benzene");
    let error = unit("shortcut-column", &m, swapped, &[feed])
        .unwrap_err()
        .to_string();
    assert!(error.contains("swap the keys"), "{error}");
}

/// A shortcut design by hand: `ln α` from the ends' bubble and dew points, then Fenske, Underwood, Gilliland (as
/// Eduljee writes it) and Kirkbride for two compounds, whose least reflux has a closed form.
#[test]
fn shortcut_of_a_binary() {
    let m = pr(&["benzene", "toluene"]);
    let feed = Stream {
        flow: 100.0,
        state: flash::pv(&m, 101_325.0, 0.0, &[0.4, 0.6]).unwrap(),
    };
    let settings = json!({"light-key": "benzene", "heavy-key": "toluene", "light-recovery": 0.95, "heavy-recovery": 0.97,
        "pressure": 101325, "reflux": {"times-minimum": 1.25}});
    let out = unit("shortcut-column", &m, settings, from_ref(&feed)).unwrap();
    let (d, b) = (&out.outlets[0], &out.outlets[1]);
    close("distillate", d.flow, 38.0 + 1.8, 1e-12);
    close("benzene above", d.z()[0], 38.0 / 39.8, 1e-12);
    let alpha = |vapor: f64, z: &[f64]| {
        let e = flash::pv(&m, 101_325.0, vapor, z).unwrap();
        let (x, y) = (&e.liquids().next().unwrap().x, &e.vapor().unwrap().x);
        y[0] / y[1] * x[1] / x[0]
    };
    let a = (alpha(1.0, d.z()) * alpha(0.0, b.z())).sqrt();
    let fewest = ((38.0 / 2.0) * (58.2 / 1.8_f64)).ln() / a.ln();
    close(
        "fewest stages",
        number(&out, "minimum_stages"),
        fewest,
        1e-8,
    );
    let x = d.z()[0];
    let least = (x / 0.4 - a * (1.0 - x) / 0.6) / (a - 1.0);
    close(
        "least reflux",
        number(&out, "minimum_reflux_ratio"),
        least,
        1e-8,
    );
    let r = 1.25 * least;
    let share = 0.75 * (1.0 - ((r - least) / (r + 1.0)).powf(0.566_8));
    close(
        "stages at that reflux",
        number(&out, "stages"),
        (fewest + share) / (1.0 - share),
        0.05,
    );
    assert!(imbalance(&out, from_ref(&feed)) < 1e-11);
    // The rigorous column built like that does about that.
    let settings = json!({"stages": out.report["column_stages"], "feeds": [out.report["column_feed_stage"]], "pressure": 101325,
        "specs": [{"recovery": {"compound": "benzene", "in": "distillate", "value": 0.95}},
            {"recovery": {"compound": "toluene", "in": "bottoms", "value": 0.97}}]});
    let built = solve(&m, settings, from_ref(&feed)).unwrap();
    for name in ["reflux_ratio", "condenser_duty_w", "reboiler_duty_w"] {
        close(name, number(&out, name), number(&built, name), 0.15);
    }
}

/// How long two everyday columns take; printed, not judged.
#[test]
fn speed() {
    for (count, share) in [(2, 0.5), (10, 0.45)] {
        let names: Vec<&str> = if count == 2 {
            vec!["benzene", "toluene"]
        } else {
            DATA[..10].iter().map(|d| d.0).collect()
        };
        let m = pr(&names);
        let feed = Stream {
            flow: 100.0,
            state: flash::pv(&m, 5e5, 0.3, &vec![1.0; count]).unwrap(),
        };
        let settings = json!({"stages": 30, "feeds": [15], "pressure": "5 bar", "condenser": "partial",
            "specs": [{"reflux-ratio": 2}, {"distillate-share": share}]});
        let begin = std::time::Instant::now();
        let steps: u64 = (0..20)
            .map(|_| {
                solve(&m, settings.clone(), from_ref(&feed)).unwrap().report["newton_steps"]
                    .as_u64()
                    .unwrap()
            })
            .sum();
        println!(
            "30 stages, {count} compounds: {:?} and {} steps",
            begin.elapsed() / 20,
            steps / 20
        );
    }
}

/// The largest imbalance of the whole column: compound by compound against its feed, and of the energy against what
/// the feeds would take to boil.
fn imbalance(out: &Outcome, inlets: &[Stream]) -> f64 {
    let n = inlets[0].z().len();
    let sum =
        |streams: &[Stream], i: usize| -> f64 { streams.iter().map(|s| s.flow * s.z()[i]).sum() };
    let mut worst = 0.0f64;
    for i in 0..n {
        let (a, b) = (sum(inlets, i), sum(&out.outlets, i));
        worst = worst.max((a - b).abs() / a.max(1e-300));
    }
    let heat = |streams: &[Stream]| -> f64 { streams.iter().map(Stream::enthalpy).sum() };
    let flow: f64 = inlets.iter().map(|s| s.flow).sum();
    worst.max((heat(inlets) + out.heat + out.work - heat(&out.outlets)).abs() / (flow * 3e4))
}
