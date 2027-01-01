//! Unit operations against `thermo` 0.6.1 (Python, an independent implementation of the same equation of state, given
//! the same constants), CoolProp 8.2.0 and numbers checked by hand, and every one of them against its own balances.

mod gases;

use gases::{near, pr, reported, run, stream, unbalanced};
use processworks::models::cubic::{Cubic, Kind};
use processworks::units::{KINDS, parse};
use processworks::{Model, transport};
use serde_json::{Value, json};

const Z: [f64; 3] = [0.8, 0.15, 0.05];

fn gas() -> impl Model {
    pr(&["methane", "propane", "nitrogen"])
}

#[test]
fn compressors_and_expanders_match_thermo() {
    let m = gas();
    let inlet = [stream(&m, 2.0, 300.0, 10e5, &Z)];
    let up = json!({"outlet-pressure": "50 bar", "isentropic-efficiency": 0.75});
    let isentropic = run(&m, "compressor", up, &inlet, 1).unwrap();
    near(isentropic.work, 2.0 * 6_057.794_576, 1e-7);
    near(isentropic.outlets[0].t(), 440.468_725_7, 1e-8);
    // thermo's path followed by scipy's solve_ivp to 1e-9.
    let up = json!({"pressure-ratio": 5, "polytropic-efficiency": 0.8});
    let polytropic = run(&m, "compressor", up, &inlet, 1).unwrap();
    near(polytropic.work, 2.0 * 5_913.479_601, 1e-6);
    near(polytropic.outlets[0].t(), 437.787_366_4, 1e-7);
    near(
        reported(&polytropic, "isentropic_efficiency"),
        0.768_303_306_8,
        1e-6,
    );
    let down = json!({"outlet-pressure": "10 bar", "polytropic-efficiency": 0.8});
    let back = run(&m, "expander", down, &isentropic.outlets, 1).unwrap();
    near(back.work, 2.0 * -4_073.733_609, 1e-6);
    near(back.outlets[0].t(), 345.287_789_9, 1e-7);
    // Through the dew point.
    let cold = [stream(&m, 1.0, 250.0, 40e5, &Z)];
    let down = json!({"outlet-pressure": "5 bar", "isentropic-efficiency": 0.9});
    let wet = run(&m, "expander", down, &cold, 1).unwrap();
    near(wet.work, 0.9 * -2_910.157_346, 1e-7);
    assert!(wet.outlets[0].state.vapor_fraction() < 0.9);
}

/// A stream of next to nothing is what rounding leaves of one that has run dry.
#[test]
fn a_trace_does_not_set_the_pressure_of_a_mixture() {
    let m = gas();
    let mixed = |flow: f64| {
        let inlets = [
            stream(&m, 2.0, 300.0, 10e5, &Z),
            stream(&m, flow, 300.0, 2e5, &Z),
        ];
        run(&m, "mixer", json!({}), &inlets, 1).unwrap().outlets[0].p()
    };
    near(mixed(1e-16), 10e5, 1e-12);
    near(mixed(1e-6), 2e5, 1e-12);
}

#[test]
fn power_finds_the_pressure_it_came_from() {
    let m = gas();
    let inlet = [stream(&m, 2.0, 300.0, 10e5, &Z)];
    for (kind, to) in [
        ("compressor", 50e5),
        ("expander", 2e5),
        ("compressor", 10e5),
    ] {
        for efficiency in ["isentropic-efficiency", "polytropic-efficiency"] {
            let there = json!({"outlet-pressure": to, efficiency: 0.7});
            let there = run(&m, kind, there, &inlet, 1).unwrap();
            let back = json!({"power": there.work.abs(), efficiency: 0.7});
            let back = run(&m, kind, back, &inlet, 1).unwrap();
            near(back.outlets[0].p(), to, 2e-6);
        }
    }
    let much = json!({"power": "1 MW", "isentropic-efficiency": 0.7});
    let error = run(&m, "expander", much, &inlet, 1)
        .unwrap_err()
        .to_string();
    assert!(error.contains("no outlet pressure"), "{error}");
}

#[test]
fn methane_is_near_the_reference_equation() {
    // CoolProp's Setzmann and Wagner equation: isentropic compression from 300 K and 10 to 50 bar, and a valve from
    // 80 to 20 bar at 300 K. A cubic equation is good to about a percent here, and to a kelvin or two.
    let m = pr(&["methane"]);
    let up = json!({"outlet-pressure": "50 bar", "isentropic-efficiency": 1});
    let out = run(
        &m,
        "compressor",
        up,
        &[stream(&m, 1.0, 300.0, 10e5, &[1.0])],
        1,
    )
    .unwrap();
    near(out.work, 4_768.687_761_445_224, 0.01);
    near(out.outlets[0].t(), 428.799_386_462_056_76, 0.005);
    let down = json!({"outlet-pressure": "20 bar"});
    let out = run(
        &m,
        "valve",
        down,
        &[stream(&m, 1.0, 300.0, 80e5, &[1.0])],
        1,
    )
    .unwrap();
    near(out.outlets[0].t(), 274.155_554_272_441_1, 0.01);
}

#[test]
fn a_valve_matches_thermo() {
    let m = gas();
    let inlet = [stream(&m, 1.0, 300.0, 80e5, &Z)];
    let out = run(&m, "valve", json!({"pressure-drop": "60 bar"}), &inlet, 1).unwrap();
    near(out.outlets[0].t(), 260.912_781_9, 1e-8);
    assert!(run(&m, "valve", json!({"outlet-pressure": "90 bar"}), &inlet, 1).is_err());
}

#[test]
fn a_pump_does_volume_times_pressure() {
    let m = pr(&["butane"]);
    let inlet = [stream(&m, 10.0, 300.0, 5e5, &[1.0])];
    let v = inlet[0].state.v();
    let out = run(
        &m,
        "pump",
        json!({"pressure-rise": "20 bar", "efficiency": 0.7}),
        &inlet,
        1,
    )
    .unwrap();
    near(out.work, 10.0 * v * 20e5 / 0.7, 1e-12);
    near(out.outlets[0].p(), 25e5, 1e-12);
    // (5 bar less thermo's vapour pressure at 300 K) over the liquid's weight.
    let boiling = processworks::flash::saturation_pressure(&m, 300.0).unwrap();
    near(
        reported(&out, "npsh_available_m"),
        (5e5 - boiling) * v / (0.058_122_2 * 9.806_65),
        1e-9,
    );
    let back = run(
        &m,
        "pump",
        json!({"power": out.work, "efficiency": 0.7}),
        &inlet,
        1,
    )
    .unwrap();
    near(back.outlets[0].p(), 25e5, 1e-9);
    let gas = [stream(&m, 10.0, 400.0, 5e5, &[1.0])];
    assert!(run(&m, "pump", json!({"power": 1, "efficiency": 0.7}), &gas, 1).is_err());
}

#[test]
fn a_condenser_follows_the_curves_inside() {
    // A mixture condensing against a warming one, thermo's temperatures at 2001 places and the trapezoid rule.
    let m = pr(&["methane", "propane", "butane"]);
    let hot = stream(&m, 1.0, 350.0, 15e5, &[0.1, 0.6, 0.3]);
    let cold = stream(&m, 8.0, 275.0, 30e5, &[0.9, 0.1, 0.0]);
    // The hot side is found wherever it comes in.
    let inlets = [cold, hot];
    let by_temperature = json!({"hot-outlet-temperature": 290.0, "heat-transfer-coefficient": 500});
    let out = run(&m, "heat-exchanger", by_temperature, &inlets, 2).unwrap();
    let duty = 19_550.074_272_7;
    near(reported(&out, "duty_w"), duty, 1e-7);
    near(out.outlets[0].t(), 330.333_088_3, 1e-7);
    near(reported(&out, "minimum_approach_k"), 9.206_644_756, 2e-3);
    let ua = reported(&out, "ua_w_per_k");
    near(ua, 1_113.256_217, 3e-4);
    near(reported(&out, "area_m2"), ua / 500.0, 1e-12);
    // Every other way to ask leads to the same place.
    for settings in [
        json!({"duty": duty}),
        json!({"ua": ua}),
        json!({"approach": reported(&out, "minimum_approach_k")}),
        json!({"cold-outlet-temperature": 330.3330883}),
        json!({"hot-outlet-vapor-fraction": 0.0739295863}),
    ] {
        let again = run(&m, "heat-exchanger", settings, &inlets, 2).unwrap();
        near(reported(&again, "duty_w"), duty, 1e-3);
    }
}

#[test]
fn a_crossing_inside_is_an_error_though_the_ends_are_fine() {
    // Propane that boils at 10 bar against a gas that comes in hot and leaves warmer than the propane comes in: at
    // the ends all is well.
    let m = pr(&["methane", "propane"]);
    let hot = stream(&m, 4.0, 360.0, 10e5, &[1.0, 0.0]);
    let cold = stream(&m, 1.0, 270.0, 10e5, &[0.0, 1.0]);
    let inlets = [hot, cold];
    let duty = json!({"cold-outlet-vapor-fraction": 0.9});
    let error = run(&m, "heat-exchanger", duty, &inlets, 2)
        .unwrap_err()
        .to_string();
    assert!(error.contains("cross inside"), "{error}");
    let most = run(&m, "heat-exchanger", json!({"approach": "3 K"}), &inlets, 2).unwrap();
    near(reported(&most, "minimum_approach_k"), 3.0, 1e-3);
    // There the gas is 3 K above the boiling temperature thermo gives.
    let boils = 300.100_299_3;
    let at = |name: &str| -> Vec<f64> {
        let list = most.report[name].as_array().unwrap();
        list.iter().map(|v| v.as_f64().unwrap()).collect()
    };
    let (hot, cold) = (at("profile_hot_k"), at("profile_cold_k"));
    let pinch = (0..hot.len())
        .min_by(|a, b| (hot[*a] - cold[*a]).total_cmp(&(hot[*b] - cold[*b])))
        .unwrap();
    // To the 3 thousandths of the difference that the zones are straight to.
    near(cold[pinch], boils, 1e-4);
}

#[test]
fn ua_with_constant_heat_capacities_is_the_textbook_formula() {
    // Thin gases have nearly constant heat capacities: effectiveness = 1 - exp(-NTU) when they condense or boil, and
    // NTU/(1 + NTU) for equal streams in counter-current.
    let m = pr(&["nitrogen"]);
    let inlets = [
        stream(&m, 1.0, 320.0, 1e4, &[1.0]),
        stream(&m, 1.0, 300.0, 1e4, &[1.0]),
    ];
    let cp = (inlets[0].state.h() - inlets[1].state.h()) / 20.0;
    let ua = 1.5 * cp;
    let counter = run(&m, "heat-exchanger", json!({"ua": ua}), &inlets, 2).unwrap();
    near(reported(&counter, "duty_w"), 20.0 * cp * 1.5 / 2.5, 1e-4);
    let co = run(
        &m,
        "heat-exchanger",
        json!({"ua": ua, "flow": "co-current"}),
        &inlets,
        2,
    )
    .unwrap();
    near(
        reported(&co, "duty_w"),
        20.0 * cp * 0.5 * (1.0 - (-3.0f64).exp()),
        1e-4,
    );
}

#[test]
fn a_flash_drum_parts_the_phases() {
    let m = pr(&["water", "butane", "methane"]);
    let mut model = m;
    model.set_interaction(0, 1, 0.5);
    model.set_interaction(0, 2, 0.45);
    let feed = [stream(&model, 3.0, 300.0, 20e5, &[0.4, 0.3, 0.3])];
    let out = run(&model, "flash", json!({"temperature": 300}), &feed, 3).unwrap();
    assert!(
        out.outlets
            .iter()
            .all(|s| s.flow > 0.0 && s.state.phases.len() == 1)
    );
    assert!(out.outlets[2].z()[0] > 0.999, "water is the heavier");
    near(out.outlets.iter().map(|s| s.flow).sum(), 3.0, 1e-12);
    let two = run(&model, "flash", json!({"temperature": 300}), &feed, 2).unwrap();
    assert_eq!(two.outlets[1].state.phases.len(), 2);
    assert_eq!(unbalanced(&model, &feed, &two), None);
    // All vapour: the liquid outlets are there, with nothing in them.
    let dry = run(
        &model,
        "flash",
        json!({"temperature": 500, "pressure": "1 bar"}),
        &feed,
        3,
    )
    .unwrap();
    assert_eq!((dry.outlets[1].flow, dry.outlets[2].flow), (0.0, 0.0));
}

#[test]
fn a_boiling_pure_compound_keeps_its_quality() {
    let m = pr(&["propane"]);
    let half = run(
        &m,
        "heater",
        json!({"vapor-fraction": 0.5}),
        &[stream(&m, 1.0, 280.0, 10e5, &[1.0])],
        1,
    )
    .unwrap();
    for (kind, settings) in [
        ("heater", json!({"duty": 0})),
        ("heater", json!({"temperature-step": 0})),
        ("valve", json!({"pressure-drop": 0})),
        ("mixer", json!({})),
        (
            "compressor",
            json!({"pressure-ratio": 1, "polytropic-efficiency": 0.8}),
        ),
        ("splitter", json!({"ratios": [0.25]})),
        ("component-separator", json!({"recoveries": {"propane": 1}})),
    ] {
        let outlets = parse(kind, settings.clone(), &m).unwrap().ports().outlets.0;
        let out = run(&m, kind, settings, &half.outlets, outlets).unwrap();
        near(out.outlets[0].state.vapor_fraction(), 0.5, 1e-9);
        assert_eq!((out.heat, out.work), (0.0, 0.0), "{kind}");
    }
    let more = run(&m, "heater", json!({"duty": 2000}), &half.outlets, 1).unwrap();
    near(more.outlets[0].t(), half.outlets[0].t(), 1e-8);
}

#[test]
fn friction_matches_the_moody_chart() {
    // `fluids` 1.3.1 (Python): Churchill's own equation there, and Colebrook's within 1 %.
    near(
        transport::friction_factor(1e5, 1e-3),
        0.022_343_235_507_706_8,
        1e-12,
    );
    near(
        transport::friction_factor(1e5, 1e-3),
        0.022_174_535_944_515_097,
        0.01,
    );
    near(transport::friction_factor(1e3, 1e-3), 0.064, 1e-6);
}

#[test]
fn viscosities_are_near_the_reference_equations() {
    // CoolProp's reference correlations for a thin and a dense gas; the rule used is good to 10 %.
    for (name, t, p, want, off) in [
        ("methane", 300.0, 1e5, 1.1135892166557422e-5, 0.02),
        ("methane", 300.0, 1e7, 1.372168690284017e-5, 0.03),
        ("methane", 300.0, 2e7, 1.9054326609342305e-5, 0.06),
        ("nitrogen", 300.0, 2e7, 2.321871264517302e-5, 0.03),
        ("carbon dioxide", 320.0, 1e7, 3.1758015851885075e-5, 0.1),
        ("carbon dioxide", 320.0, 2e7, 7.247584822083137e-5, 0.1),
    ] {
        let m = pr(&[name]);
        let s = stream(&m, 1.0, t, p, &[1.0]);
        near(
            transport::viscosity(&m, t, &s.state.phases[0]).unwrap(),
            want,
            off,
        );
    }
}

#[test]
fn pipes_match_the_textbook() {
    let m = pr(&["butane"]);
    // Laminar and level: 128 mu L Q / (pi D^4).
    let slow = [stream(&m, 0.01, 300.0, 5e5, &[1.0])];
    let mu = transport::viscosity(&m, 300.0, &slow[0].state.phases[0]).unwrap();
    let q = 0.01 * slow[0].state.v();
    let out = run(
        &m,
        "pipe",
        json!({"length": 100, "diameter": "2 cm"}),
        &slow,
        1,
    )
    .unwrap();
    let want = 128.0 * mu * 100.0 * q / (std::f64::consts::PI * 0.02f64.powi(4));
    near(reported(&out, "pressure_drop_pa"), want, 1e-4);
    // Up and down again: the height costs pressure and work, and gives both back.
    let up = json!({"length": 100, "diameter": "2 cm", "elevation": "30 m"});
    let up = run(&m, "pipe", up, &slow, 1).unwrap();
    let rho = 0.058_122_2 / slow[0].state.v();
    near(
        inlet_less_outlet(&up, 5e5),
        want + rho * 9.806_65 * 30.0,
        2e-3,
    );
    near(up.work, -0.01 * 0.058_122_2 * 9.806_65 * 30.0, 1e-12);
    let down = json!({"length": 100, "diameter": "2 cm", "elevation": "-30 m"});
    let down = run(&m, "pipe", down, &up.outlets, 1).unwrap();
    near(down.outlets[0].p(), 5e5 - 2.0 * want, 1e-5);
    // A long bare pipe ends at the temperature around it.
    let bare = json!({"length": "2 km", "diameter": "2 cm", "heat-transfer-coefficient": 20, "ambient-temperature": "10 C"});
    let bare = run(&m, "pipe", bare, &slow, 1).unwrap();
    near(bare.outlets[0].t(), 283.15, 1e-4);
    // Gas at a high speed runs out of pressure rather than out of numbers.
    let g = pr(&["methane"]);
    let fast = [stream(&g, 20.0, 300.0, 3e5, &[1.0])];
    let error = run(
        &g,
        "pipe",
        json!({"length": "1 km", "diameter": "5 cm"}),
        &fast,
        1,
    )
    .unwrap_err();
    assert!(error.to_string().contains("before the end"), "{error}");
}

fn inlet_less_outlet(out: &processworks::Outcome, p: f64) -> f64 {
    p - out.outlets[0].p()
}

#[test]
fn an_isothermal_gas_line_matches_its_closed_form() {
    // For an ideal gas at one temperature, G^2 (f L/D + 2 ln(p1/p2)) = M (p1^2 - p2^2)/(R T).
    let m = pr(&["nitrogen"]);
    let (t, p1, d, l) = (300.0, 2e5, 0.1, 900.0);
    let inlet = [stream(&m, 12.0, t, p1, &[1.0])];
    let settings = json!({"length": l, "diameter": d, "heat-transfer-coefficient": 1e5, "ambient-temperature": t});
    let out = run(&m, "pipe", settings, &inlet, 1).unwrap();
    let area = std::f64::consts::PI * d * d / 4.0;
    let g = 12.0 * 0.028_013_4 / area;
    let mu = transport::viscosity(&m, t, &inlet[0].state.phases[0]).unwrap();
    let f = transport::friction_factor(g * d / mu, 4.6e-5 / d);
    let p2 = out.outlets[0].p();
    let left = g * g * (f * l / d + 2.0 * (p1 / p2).ln());
    let right = 0.028_013_4 * (p1 * p1 - p2 * p2) / (processworks::R * t);
    near(left, right, 2e-3);
    assert!(p2 < 0.8 * p1);
}

/// Fanno's flow: an ideal gas in an insulated pipe speeds up to that of sound at a length known in closed form.
#[test]
fn a_fast_gas_in_an_insulated_pipe_matches_its_closed_form() {
    let m = pr(&["nitrogen"]);
    let (t0, p, d, mass) = (300.0, 5e3, 1.0, 0.028_013_4);
    let k = {
        let cp = |t: f64| m.ideal_gas(t, p, &[1.0]).unwrap().0;
        let cp = (cp(295.0) - cp(275.0)) / 20.0;
        cp / (cp - processworks::R)
    };
    let area = std::f64::consts::PI * d * d / 4.0;
    let cold = |mach: f64| t0 / (1.0 + 0.5 * (k - 1.0) * mach * mach);
    let flux = |p: f64, mach: f64| p * mach * (k * mass / (processworks::R * cold(mach))).sqrt();
    // f L/D left until it chokes.
    let left = |mach: f64| {
        let m2 = mach * mach;
        (1.0 - m2) / (k * m2)
            + (k + 1.0) / (2.0 * k) * ((k + 1.0) * m2 / (2.0 + (k - 1.0) * m2)).ln()
    };
    let slow = 0.3;
    let g = flux(p, slow);
    // So rough that the friction factor hardly depends on the speed.
    let f = transport::friction_factor(g * d / 1.8e-5, 0.08);
    let inlet = [stream(&m, g * area / mass, t0, p, &[1.0])];
    let pipe = |length: f64| {
        let settings = json!({"length": length, "diameter": d, "roughness": 0.08 * d});
        run(&m, "pipe", settings, &inlet, 1)
    };
    for fast in [0.4, 0.6, 0.8, 0.9] {
        let out = pipe((left(slow) - left(fast)) * d / f).unwrap();
        println!("{fast}: {:.5}", out.outlets[0].p() * flux(1.0, fast) / g);
        near(out.outlets[0].p(), g / flux(1.0, fast), 3e-3);
        let coldest = out.report["profile_temperature_k"].as_array().unwrap();
        near(coldest.last().unwrap().as_f64().unwrap(), cold(fast), 3e-3);
        // What comes to rest is as warm as it was.
        near(out.outlets[0].t(), t0, 2e-3);
    }
    let error = pipe(1.02 * left(slow) * d / f).unwrap_err();
    assert!(error.to_string().contains("speed of sound"), "{error}");
}

#[test]
fn two_phases_flow_through_a_riser() {
    let compounds = ["methane", "butane"].map(gases::compound);
    let m = Cubic::new(Kind::Pr, compounds.to_vec()).unwrap();
    let inlet = [stream(&m, 100.0, 300.0, 30e5, &[0.5, 0.5])];
    let pipe = |rise: f64| json!({"length": 200, "diameter": "20 cm", "elevation": rise});
    let up = run(&m, "pipe", pipe(100.0), &inlet, 1).unwrap();
    assert_eq!(unbalanced(&m, &inlet, &up), None);
    let list = |name: &str| -> Vec<f64> {
        let list = up.report[name].as_array().unwrap();
        list.iter().map(|v| v.as_f64().unwrap()).collect()
    };
    let (holdup, p) = (list("profile_liquid_holdup"), list("profile_pressure_pa"));
    // Gas comes out of the liquid on the way, and the drop is between that of a column of gas and one of liquid.
    let share = |s: &processworks::Stream| s.state.vapor_fraction();
    assert!(share(&up.outlets[0]) > share(&inlet[0]));
    assert!(holdup.iter().all(|h| *h > 0.05 && *h < 0.95));
    assert!(p.windows(2).all(|w| w[1] < w[0]));
    let column = |phase: &processworks::PhaseAt| transport::density(&m, phase) * 9.806_65 * 100.0;
    let height = reported(&up, "pressure_drop_pa") - reported(&up, "friction_drop_pa");
    let state = &inlet[0].state;
    assert!(
        height > column(&state.phases[0]) && height < column(&state.phases[1]),
        "{height}"
    );
    // Down again it is another flow pattern, but still in balance.
    let down = run(&m, "pipe", pipe(-100.0), &up.outlets, 1).unwrap();
    assert_eq!(unbalanced(&m, &up.outlets, &down), None);
    // What the model needs and a compound lacks is named.
    let mut compounds = ["methane", "butane"].map(gases::compound);
    compounds[1].surface_tension = None;
    let m = Cubic::new(Kind::Pr, compounds.to_vec()).unwrap();
    let error = run(&m, "pipe", pipe(100.0), &inlet, 1)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("butane has no data for its surface tension"),
        "{error}"
    );
}

/// A small generator, so that the states are the same everywhere.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn within(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }

    fn pick(&mut self, n: usize) -> usize {
        (self.next() * n as f64) as usize
    }
}

#[test]
fn every_unit_balances_at_random_states() {
    let mut r = Random(0x9e37_79b9_7f4a_7c15);
    let names = ["methane", "propane", "butane", "nitrogen"];
    let m = pr(&names);
    // Reactors and columns need more than any feed, crystals and hydrates others: tests/reactors.rs, tests/columns.rs,
    // tests/solids.rs and tests/hydrates.rs have their own.
    let elsewhere = ["reactor", "cstr", "pfr", "column", "crystal", "hydrate"];
    let kinds: Vec<&str> = KINDS
        .iter()
        .copied()
        .filter(|k| !elsewhere.iter().any(|e| k.contains(e)))
        .collect();
    let mut solved = vec![0; kinds.len()];
    let (mut wrong, mut refused) = (Vec::new(), Vec::new());
    for turn in 0..kinds.len() * 60 {
        let kind = kinds[turn % kinds.len()];
        let feed = |r: &mut Random| {
            let mut z: Vec<f64> = (0..4).map(|_| r.next().powi(2)).collect();
            if r.pick(4) == 0 {
                z[r.pick(4)] = 0.0;
            }
            let flow = if r.pick(8) == 0 {
                0.0
            } else {
                r.within(0.1, 50.0)
            };
            stream(&m, flow, r.within(200.0, 420.0), r.within(5e5, 6e6), &z)
        };
        let mut inlets = vec![feed(&mut r)];
        let mut outlets = 1;
        let (a, b) = (r.next(), r.next());
        let p = inlets[0].p();
        let settings = match kind {
            "mixer" => {
                inlets.push(feed(&mut r));
                inlets.push(feed(&mut r));
                json!({})
            }
            "splitter" => {
                outlets = 3;
                json!({"ratios": [0.5 * a, 0.5 * b]})
            }
            "component-separator" => {
                outlets = 2;
                json!({"recoveries": {"methane": a, "C3H8": b}, "pressure-drop": 0.1 * p})
            }
            "heater" => json!({"temperature-step": 100.0 * a - 50.0, "pressure-drop": 0.5 * b * p}),
            "valve" => json!({"pressure-drop": 0.9 * a * p}),
            "pump" => {
                // Something liquid.
                inlets[0] = stream(&m, inlets[0].flow, 250.0, p, &[0.0, a, 1.0 - a, 0.0]);
                json!({"pressure-rise": 5e6 * a, "efficiency": 0.2 + 0.8 * b})
            }
            "compressor" => {
                json!({"pressure-ratio": 1.0 + 4.0 * a, "polytropic-efficiency": 0.5 + 0.5 * b})
            }
            "expander" => {
                json!({"pressure-ratio": 1.0 + 4.0 * a, "isentropic-efficiency": 0.5 + 0.5 * b})
            }
            "flash" => {
                inlets.push(feed(&mut r));
                outlets = 2 + r.pick(2);
                json!({"vapor-fraction": a, "pressure-drop": 0.5 * b * p.min(inlets[1].p())})
            }
            "heat-exchanger" => {
                inlets.push(feed(&mut r));
                outlets = 2;
                json!({"ua": 5e3 * a, "hot-pressure-drop": 1e5 * b, "flow": (["counter-current", "co-current"][r.pick(2)])})
            }
            "pipe" => {
                json!({"length": 300.0 * a + 1.0, "elevation": (300.0 * a * (b - 0.5)), "diameter": 0.15 + 0.2 * b,
                             "heat-transfer-coefficient": 10, "ambient-temperature": 300})
            }
            other => panic!("{other} has no random settings"),
        };
        match run(&m, kind, settings.clone(), &inlets, outlets) {
            Ok(out) => {
                assert_eq!(out.outlets.len(), outlets);
                if let Some(gap) = unbalanced(&m, &inlets, &out) {
                    wrong.push(format!("{kind} {settings}: {gap}"));
                }
                solved[turn % kinds.len()] += 1;
            }
            Err(e) => refused.push(format!(
                "{kind} {settings} {:?}: {e}",
                inlets
                    .iter()
                    .map(|s| (s.flow, s.t(), s.p(), s.z()))
                    .collect::<Vec<_>>()
            )),
        }
    }
    println!("{kinds:?} {solved:?} of 60 each");
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(refused.is_empty(), "{} {refused:#?}", refused.len());
}

#[test]
fn bad_settings_are_errors_that_say_what_to_write() {
    let m = pr(&["methane", "propane"]);
    let refuse = |kind: &str, settings: Value, says: &str| {
        let error = match parse(kind, settings, &m) {
            Ok(_) => panic!("{kind} took it"),
            Err(e) => e.to_string(),
        };
        assert!(
            error.contains(says) && (error.contains(kind) || says.is_empty()),
            "{error}"
        );
    };
    for kind in KINDS {
        refuse(kind, json!({"no-such-setting": 1}), "no-such-setting");
        refuse(kind, json!([1]), "");
    }
    refuse("teapot", json!({}), "heat-exchanger");
    refuse(
        "heater",
        json!({}),
        "outlet-temperature, temperature-step, vapor-fraction, duty",
    );
    refuse(
        "heater",
        json!({"duty": 1, "vapor-fraction": 0.1}),
        "both given",
    );
    refuse("heater", json!({"vapor-fraction": 1.1}), "from 0 to 1");
    refuse(
        "heater",
        json!({"outlet-temperature": "80 bar"}),
        "temperature",
    );
    refuse(
        "heater",
        json!({"duty": 0, "pressure-drop": -1}),
        "negative",
    );
    refuse(
        "compressor",
        json!({"pressure-ratio": 2}),
        "isentropic-efficiency",
    );
    refuse(
        "compressor",
        json!({"pressure-ratio": 0.5, "isentropic-efficiency": 0.7}),
        "1 or more",
    );
    refuse(
        "expander",
        json!({"pressure-ratio": 2, "isentropic-efficiency": 0}),
        "more than 0",
    );
    refuse(
        "component-separator",
        json!({"recoveries": {"ethane": 1}}),
        "methane, propane",
    );
    refuse(
        "pipe",
        json!({"length": 1, "diameter": 1, "elevation": 2}),
        "can't rise",
    );
    refuse(
        "pipe",
        json!({"length": 1, "diameter": 1, "ambient-temperature": 300}),
        "heat-transfer-coefficient",
    );
    // And what only shows with the streams.
    let inlet = [stream(&m, 1.0, 300.0, 1e5, &[0.5, 0.5])];
    for (kind, settings, outlets) in [
        ("valve", json!({"pressure-drop": "2 bar"}), 1),
        ("splitter", json!({"ratios": [0.5, 0.6]}), 2),
        ("splitter", json!({"flows": ["2 mol/s"]}), 2),
        ("splitter", json!({"ratios": [0.5]}), 3),
        ("heater", json!({"duty": "-1 MW"}), 1),
        ("mixer", json!({"outlet-pressure": "2 bar"}), 1),
        ("heater", json!({"temperature-step": -400}), 1),
    ] {
        assert!(run(&m, kind, settings, &inlet, outlets).is_err(), "{kind}");
    }
}

/// Sizes by `fluids` 1.3.1 (Python, an independent implementation of IEC 60534-2-1), given the densities, the boiling
/// pressure and the ratio of heat capacities of IAPWS-95 from CoolProp.
#[test]
fn valves_are_sized_as_in_the_standard() {
    let water = processworks::compounds::find("water").unwrap();
    let m = processworks::models::build("steam", vec![water], Default::default()).unwrap();
    for (t, kg, p2, want, chokes, limit) in [
        (320.0, 10.0, 6e5, 18.100_45, false, 1e-3),
        // The standard has 0.96 of the boiling pressure, here it is all of it.
        (320.0, 10.0, 1e5, 12.784_17, true, 1e-3),
        (600.0, 1.0, 7e5, 40.440_00, false, 3e-3),
        (600.0, 1.0, 2e5, 34.897_34, true, 3e-3),
    ] {
        let inlet = [stream(&*m, kg / 0.018_015_268, t, 10e5, &[1.0])];
        let out = run(&*m, "valve", json!({"outlet-pressure": p2}), &inlet, 1).unwrap();
        near(reported(&out, "kv"), want, limit);
        assert_eq!(out.report["choked"], chokes);
        // A valve of the size it needs finds the pressure behind it; a smaller one can't pass that much.
        let kv = 1.01 * reported(&out, "kv");
        let sized = run(&*m, "valve", json!({"kv": kv}), &inlet, 1).unwrap();
        near(reported(&sized, "kv"), kv, 1e-9);
        if !chokes {
            assert!(sized.outlets[0].p() > p2 && sized.outlets[0].p() < 1.02 * p2);
        }
        let error = run(&*m, "valve", json!({"kv": 0.5 * kv}), &inlet, 1).unwrap_err();
        assert!(error.to_string().contains("chokes"), "{error}");
    }
}

/// Found at random: on either side of a jump the vapour differs a little, and the drum let a sixth of the feed vanish.
#[test]
fn a_drum_at_a_jump_keeps_everything() {
    let m = pr(&["methane", "propane", "butane", "nitrogen"]);
    let first = [
        0.046_799_681_643_683_12,
        0.0,
        0.154_883_891_539_913_86,
        0.798_316_426_816_403,
    ];
    let second = [
        0.451_968_334_766_085_83,
        0.428_569_620_618_361_96,
        0.064_988_982_380_005_29,
        0.054_473_062_235_546_98,
    ];
    let inlets = [
        stream(
            &m,
            40.722_317_119_325_04,
            200.010_063_818_278_67,
            5_874_543.825_778_114,
            &first,
        ),
        stream(
            &m,
            3.639_496_783_923_829,
            207.379_921_241_748_35,
            4_920_358.004_507_769,
            &second,
        ),
    ];
    let settings = json!({"pressure-drop": 1_311_283.463_363_183_4, "vapor-fraction": 0.540_050_338_938_967_3});
    let out = run(&m, "flash", settings, &inlets, 3).unwrap();
    assert_eq!(unbalanced(&m, &inlets, &out), None);
    let vapor = out.outlets[0].flow / (inlets[0].flow + inlets[1].flow);
    near(vapor, 0.540_050_338_938_967_3, 1e-9);
}
