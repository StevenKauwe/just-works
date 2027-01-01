//! Vessels over time against closed forms and against `scipy` 1.18.1 integrating the same balances with `thermo` 0.6.1
//! for the equation of state (Python, independent implementations, tolerance 1e-10), given the same constants.

use processworks::dynamics::contents::{self, Known};
use processworks::dynamics::{History, Plant, simulate};
use processworks::models::cubic::{Cubic, Kind};
use processworks::{
    Compound, Curve, Equilibrium, Model, R, compounds, compounds::Form, flash, models,
};
use serde_json::{Value, json};

const CP: f64 = 33.0;

fn compound(name: &str, tc: f64, pc: f64, omega: f64, molar_mass: f64) -> Compound {
    Compound {
        name: name.into(),
        molar_mass,
        tc,
        pc,
        omega,
        cp_gas: Some(Curve::new(
            Form::Polynomial([CP, 0.0, 0.0, 0.0, 0.0]),
            50.0,
            1_500.0,
        )),
        ..Compound::default()
    }
}

fn propane() -> Compound {
    compound("propane", 369.83, 4.248e6, 0.152_3, 0.044_095_6)
}

fn nitrogen() -> Compound {
    compound("nitrogen", 126.2, 3.398e6, 0.037_7, 0.028_013_4)
}

fn peng_robinson(compounds: Vec<Compound>) -> Cubic {
    Cubic::new(Kind::Pr, compounds).unwrap()
}

/// Water, butane, methane: two liquids and a gas.
fn wet() -> Cubic {
    let mut m = peng_robinson(vec![
        compound("water", 647.1, 2.206_4e7, 0.344_3, 0.018),
        compound("butane", 425.12, 3.796e6, 0.200_2, 0.058),
        compound("methane", 190.564, 4.599e6, 0.011_55, 0.016),
    ]);
    m.set_interaction(0, 1, 0.5);
    m.set_interaction(0, 2, 0.45);
    m.set_interaction(1, 2, 0.013_3);
    m
}

/// Two names for the same stuff, so that one turning into the other changes nothing else.
fn twins() -> Cubic {
    let a = compound("a", 500.0, 4e6, 0.2, 0.05);
    let mut b = a.clone();
    b.name = "b".into();
    peng_robinson(vec![a, b])
}

fn plant(json: Value) -> Plant {
    serde_json::from_value(json).unwrap()
}

#[track_caller]
fn run(model: &dyn Model, json: Value) -> History {
    simulate(model, &plant(json)).unwrap()
}

fn row(h: &History, name: &str, t: f64) -> f64 {
    let i = h
        .time
        .iter()
        .position(|x| (x - t).abs() < 1e-9)
        .expect("a row at that time");
    h.column(name)
        .unwrap_or_else(|| panic!("no column {name}"))
        .values[i]
        .unwrap()
}

#[track_caller]
fn near(got: f64, want: f64, relative: f64) {
    assert!(
        (got - want).abs() <= relative * want.abs(),
        "got {got}, want {want}, off by {:e}",
        got / want - 1.0
    );
}

/// Nothing is lost or made up.
#[track_caller]
fn balanced(h: &History) {
    let size: f64 = h
        .moles
        .iter()
        .map(|m| m.start + m.came_in + m.went_out)
        .sum();
    for m in &h.moles {
        assert!(m.error.abs() <= 1e-11 * size, "{m:?}");
    }
    let e = &h.energy;
    let size =
        e.start.abs() + e.came_in.abs() + e.went_out.abs() + e.heat.abs() + e.reactions.abs();
    assert!(e.error.abs() <= 1e-10 * size, "{e:?}");
}

/// A small generator, so that the states are the same everywhere.
fn random(seed: &mut u64) -> f64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 11) as f64 / (1u64 << 53) as f64
}

fn mixture(n: usize, seed: &mut u64) -> Vec<f64> {
    let mut z: Vec<f64> = (0..n)
        .map(|_| {
            if n > 1 && random(seed) < 0.1 {
                0.0
            } else {
                random(seed).powi(2) + 1e-9
            }
        })
        .collect();
    let sum: f64 = z.iter().sum();
    z.iter_mut().for_each(|z| *z /= sum);
    z
}

/// Energy and volume lead back to the state they came from, from nowhere and from a neighbour with another
/// composition. Where the answer differs, it must have the same energy and volume and more entropy: then the state it
/// came from wasn't the stable one.
#[test]
fn energy_and_volume_lead_back_to_the_state() {
    // With volumes translated to a measured liquid density, which the fugacities know nothing of.
    let dense = Compound {
        liquid_density: Some(Curve::new(
            Form::Polynomial([12_500.0, 0.0, 0.0, 0.0, 0.0]),
            200.0,
            300.0,
        )),
        ..propane()
    };
    let mut gas = peng_robinson(vec![
        compound("methane", 190.564, 4.599e6, 0.011_55, 0.016),
        compound("ethane", 305.32, 4.872e6, 0.099_5, 0.03),
        dense,
        nitrogen(),
    ]);
    gas.match_densities().unwrap();
    let (wet, pure) = (wet(), peng_robinson(vec![propane()]));
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    let mut failed = Vec::new();
    let mut counts = [0; 4];
    let mut better = 0;
    for (model, times) in [(&gas, 4000), (&wet, 4000), (&pure, 4000)] {
        for i in 0..times {
            let n = model.compounds().len();
            let z = mixture(n, &mut seed);
            let t = 150.0 + 400.0 * random(&mut seed);
            let p = (1e4f64.ln() + 7.6 * random(&mut seed)).exp();
            // Half boiling, for the pure compound: its phases can't be asked for by temperature and pressure.
            let e = if n == 1 && t < 365.0 {
                flash::tv(model, t, random(&mut seed), &z)
            } else {
                flash::tp(model, t, p, &z)
            };
            // The flash itself has its limits; they are not what is tested here.
            let Ok(e) = e else { continue };
            let other = mixture(n, &mut seed);
            let aside: Vec<f64> = z
                .iter()
                .zip(&other)
                .map(|(a, b)| 0.98 * a + 0.02 * b)
                .collect();
            let near: Option<Equilibrium> = (i % 5 > 0)
                .then(|| flash::tp(model, t * 1.02, e.p * 1.1, &aside).ok())
                .flatten();
            let (u, v) = (contents::energy(&e), e.v());
            let found =
                match contents::solve(model, Known::EnergyVolume { u, v }, &z, near.as_ref()) {
                    Ok(found) => found,
                    Err(why) => {
                        failed.push(format!("{t} K {p} Pa {z:?}: {why}"));
                        continue;
                    }
                };
            counts[found.phases.len()] += 1;
            let kept = (contents::energy(&found) - u).abs() < 1e-8 * R * t
                && (found.v() / v - 1.0).abs() < 1e-10;
            let same = (found.t / e.t - 1.0).abs() < 1e-8 && (found.p / e.p - 1.0).abs() < 1e-6;
            let more = found.s() > e.s() + 1e-10;
            better += usize::from(more && !same);
            if !kept || !(same || more) {
                failed.push(format!("{t} K {p} Pa {z:?}: {} K {} Pa", found.t, found.p));
            }
        }
    }
    println!(
        "phases {counts:?}, better {better}, failed {}",
        failed.len()
    );
    assert!(failed.is_empty(), "{}\n{failed:#?}", failed.len());
    assert!(counts[2] > 2000 && counts[3] > 500 && better < 10);
}

#[test]
fn a_gas_vessel_blows_down_through_a_choked_valve() {
    let m = peng_robinson(vec![nitrogen()]);
    let h = run(
        &m,
        json!({
            "duration": 120, "every": 10, "tolerance": 1e-8,
            "vessels": [{"name": "tank", "volume": "0.5 m3", "t": "300 K", "p": "100 bar", "z": {"nitrogen": 1}}],
            "boundaries": [{"name": "air", "t": "300 K", "p": "1 bar", "z": {"nitrogen": 1}}],
            "valves": [{"name": "valve", "from": "tank", "to": "air", "kv": 2}],
        }),
    );
    balanced(&h);
    for (t, n, kelvin, p) in [
        (
            10.0,
            1_700.341_142_329_361_4,
            280.098_810_509_297_6,
            7_704_079.449_241_8,
        ),
        (
            30.0,
            1_220.217_397_683_734_6,
            246.856_283_660_884_17,
            4_778_238.727_008_621,
        ),
        (
            60.0,
            771.336_920_557_684_2,
            208.402_457_908_625_25,
            2_523_312.725_981_860_4,
        ),
        (
            120.0,
            341.193_980_183_245_23,
            155.793_446_580_269_3,
            838_105.139_454_059_5,
        ),
    ] {
        near(row(&h, "tank.moles", t), n, 1e-7);
        near(row(&h, "tank.t", t), kelvin, 1e-7);
        near(row(&h, "tank.p", t), p, 1e-7);
    }
}

#[test]
fn a_heated_drum_boils_off() {
    let m = peng_robinson(vec![propane()]);
    let h = run(
        &m,
        json!({
            "duration": 1800, "every": 600, "tolerance": 1e-8,
            "vessels": [{"name": "drum", "volume": 2, "t": 300, "level": 0.5, "z": {"propane": 1}}],
            "boundaries": [{"name": "flare", "t": 300, "p": 1e5, "z": {"propane": 1}}],
            "valves": [{"name": "vent", "from": "drum", "to": "flare", "draw": "vapor", "kv": 5}],
            "heaters": [{"name": "coil", "vessel": "drum", "duty": "20 kW"}],
        }),
    );
    balanced(&h);
    near(row(&h, "drum.p", 0.0), 997_667.743_654_371_5, 1e-9);
    near(row(&h, "drum.moles", 0.0), 12_017.294_291_423_485, 1e-9);
    for (t, n, kelvin, p, level) in [
        (
            600.0,
            9_241.343_213_179_816,
            263.022_053_761_933,
            343_035.989_560_719_87,
            0.345_008_445_344_612_2,
        ),
        (
            1_800.0,
            7_148.236_070_618_441,
            242.598_425_579_911_9,
            164_252.424_469_032_18,
            0.255_352_424_598_884_96,
        ),
    ] {
        near(row(&h, "drum.moles", t), n, 1e-7);
        near(row(&h, "drum.t", t), kelvin, 1e-7);
        near(row(&h, "drum.p", t), p, 1e-6);
        near(row(&h, "drum.level", t), level, 1e-7);
    }
}

/// Torricelli: the square root of the height falls in a straight line.
#[test]
fn an_open_tank_drains_and_fills() {
    let m = peng_robinson(vec![propane()]);
    let tank = |extra: Value| {
        let mut plant = json!({
            "duration": 400, "every": 100, "tolerance": 1e-9,
            "vessels": [{"name": "tank", "volume": 2, "height": 4, "t": 250, "p": "10 bar", "level": 0.8,
                         "z": {"propane": 1}, "hold": "both"}],
            "boundaries": [{"name": "pool", "t": 250, "p": "10 bar", "z": {"propane": 1}}],
        });
        plant
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        run(&m, plant)
    };
    let h = tank(
        json!({"valves": [{"name": "out", "from": "tank", "to": "pool", "draw": "liquid", "kv": 10}]}),
    );
    balanced(&h);
    let v = flash::tp(&m, 250.0, 1e6, &[1.0]).unwrap().v();
    let density = 0.044_095_6 / v;
    // kv is m³/h of 1000 kg/m³ at 1 bar; the tank's floor is 0.5 m².
    let speed =
        10.0 / 3_600.0 / 100f64.sqrt() * (density * 9.806_65 * density).sqrt() / density / 0.5;
    for t in [100.0, 400.0] {
        let height = ((4.0 * 0.8f64).sqrt() - 0.5 * speed * t).powi(2);
        near(row(&h, "tank.level", t), height / 4.0, 1e-6);
    }
    let h = tank(json!({"pumps": [{"name": "in", "from": "pool", "to": "tank", "flow": 5}]}));
    balanced(&h);
    near(row(&h, "tank.moles", 400.0), 1.6 / v + 2_000.0, 1e-12);
    // And too long is an error, not a tank fuller than full.
    let mut long = plant(json!({
        "duration": 1e5, "every": 1e4,
        "vessels": [{"name": "tank", "volume": 2, "t": 250, "p": "10 bar", "level": 0.8, "z": {"propane": 1},
                     "hold": "pressure"}],
        "boundaries": [{"name": "pool", "t": 250, "p": "10 bar", "z": {"propane": 1}}],
        "pumps": [{"name": "in", "from": "pool", "to": "tank", "flow": 5}],
    }));
    // When it does, not at the end of some long step: 0.4 m³ more, at 5 mol/s.
    let when = 0.4 / v / 5.0;
    for tolerance in [1e-3, 1e-6] {
        long.tolerance = tolerance;
        let full = simulate(&m, &long).unwrap_err().to_string();
        let (_, told) = full.split_once("tank: it overflows at ").expect(&full);
        near(told.trim_end_matches(" s").parse().unwrap(), when, 1e-5);
    }
    long.vessels[0].hold = Default::default();
    long.vessels[0].p = None;
    let full = simulate(&m, &long).unwrap_err().to_string();
    assert!(full.contains("tank"), "{full}");
}

/// First order, at constant temperature and volume: everything decays at the rate `F/N + k`.
#[test]
fn a_stirred_reactor_settles() {
    let m = twins();
    let k = 0.02;
    let (n, f) = (
        1.0 / flash::tp(&m, 300.0, 1e6, &[1.0, 0.0]).unwrap().v(),
        50.0,
    );
    let mut json = json!({
        "duration": 100, "every": 20, "tolerance": 1e-9,
        "vessels": [{"name": "reactor", "volume": 2, "t": 300, "p": "10 bar", "level": 0.5, "z": {"a": 0.25, "b": 0.75},
                     "hold": "both"}],
        "boundaries": [{"name": "feed", "t": 300, "p": "10 bar", "z": {"a": 1}},
                       {"name": "product", "t": 300, "p": "10 bar", "z": {"a": 1}}],
        "pumps": [{"name": "in", "from": "feed", "to": "reactor", "flow": f},
                  {"name": "out", "from": "reactor", "to": "product", "flow": f, "draw": "liquid"}],
        "reactions": [{"name": "turn", "vessel": "reactor", "phase": "liquid", "stoichiometry": {"a": -1, "b": 1},
                       "k": k, "e": 0, "heat": "-10 kJ/mol"}],
    });
    let h = run(&m, json.clone());
    balanced(&h);
    let (rate, steady) = (f / n + k, f / (f + k * n));
    for t in [20.0, 100.0] {
        let x = steady + (0.25 - steady) * (-rate * t).exp();
        near(row(&h, "reactor.x.a", t), x, 1e-8);
    }
    // Feed, contents and product are alike but for their names, so the heat removed is the heat of reaction.
    let made = h.moles[1].made;
    near(row(&h, "reactor.heat", 100.0), -1e4 * made, 1e-9);
    json["start"] = "steady".into();
    json["tolerance"] = 1e-8.into();
    let h = run(&m, json);
    near(row(&h, "reactor.x.a", 0.0), steady, 1e-6);
    near(row(&h, "reactor.x.a", 100.0), steady, 1e-6);
}

/// Gas so thin that it is ideal, so that everything has a closed form or one equation for `scipy`.
fn thin(extra: Value) -> Value {
    let mut json = json!({
        "duration": 400, "every": 100, "tolerance": 1e-9,
        "vessels": [{"name": "bulb", "volume": 1, "t": 400, "p": 1, "z": {"a": 1}}],
    });
    json.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    json
}

#[test]
fn reaction_heat_loss_and_compression_match_ideal_gases() {
    let (m, n) = (twins(), 1.0 / (R * 400.0));
    // Adiabatic, exothermic: the temperature feeds the rate.
    let h = run(
        &m,
        thin(
            json!({"duration": 1000, "reactions": [{"name": "burn", "vessel": "bulb", "phase": "vapor", "stoichiometry": {"a": -1, "b": 1},
                                   "k": 1e4, "e": "60 kJ/mol", "heat": "-5 kJ/mol"}]}),
        ),
    );
    balanced(&h);
    for (t, x) in [
        (200.0, 0.033_324_674_757_973_405),
        (600.0, 0.146_169_747_922_234_75),
        (1_000.0, 0.727_951_743_021_915_8),
    ] {
        near(row(&h, "bulb.y.b", t), x, 1e-6);
        near(row(&h, "bulb.t", t), 400.0 + x * 5_000.0 / (CP - R), 1e-6);
    }
    // Cooling at constant volume: an exponential.
    let ua = 0.01 * n * (CP - R);
    let h = run(
        &m,
        thin(json!({"exchangers": [{"name": "loss", "vessel": "bulb", "ua": ua, "t": 300}]})),
    );
    balanced(&h);
    near(
        row(&h, "bulb.t", 100.0),
        300.0 + 100.0 * (-1f64).exp(),
        1e-6,
    );
    // isentropic compression from 0.5 Pa, at half the efficiency.
    let h = run(
        &m,
        thin(json!({
            "duration": 1, "every": 1,
            "boundaries": [{"name": "source", "t": 300, "p": 0.5, "z": {"a": 1}}],
            "pumps": [{"name": "compressor", "from": "source", "to": "bulb", "flow": 1e-6, "efficiency": 0.5}],
        })),
    );
    balanced(&h);
    let work = 1e-6 * CP * 300.0 * (2f64.powf(R / CP) - 1.0) / 0.5;
    near(row(&h, "compressor.work", 0.0), work, 1e-5);
}

/// A constant duty raises the pressure of an ideal gas in a straight line: when a limit is passed is known exactly.
#[test]
fn a_relief_valve_opens_and_closes_at_its_pressures() {
    let (m, n) = (twins(), 1.0 / (R * 400.0));
    let duty = 0.1 * n * (CP - R);
    let h = run(
        &m,
        thin(json!({
            "duration": 2000, "every": 5,
            "heaters": [{"name": "fire", "vessel": "bulb", "duty": duty}],
            "boundaries": [{"name": "vacuum", "t": 300, "p": 1e-4, "z": {"a": 1}}],
            "valves": [{"name": "relief", "from": "bulb", "to": "vacuum", "kv": 2, "opening": 0}],
            "rules": [{"name": "open", "when": "bulb.p", "above": 1.1, "set": {"relief.opening": 1}},
                      {"name": "close", "when": "bulb.p", "below": 1.05, "set": {"relief.opening": 0}},
                      {"name": "end", "when": "bulb.t", "above": 500, "stop": true}],
        })),
    );
    balanced(&h);
    // Below the lower limit to begin with, so "close" acts at once; 10 % of the pressure is 40 K at 0.1 K/s.
    let acted: Vec<&str> = h.events.iter().map(|e| e.what.as_str()).collect();
    assert_eq!(acted[..5], ["close", "open", "close", "open", "close"]);
    assert_eq!(h.events[0].time, 0.0);
    near(h.events[1].time, 400.0, 1e-6);
    let highest = h
        .column("bulb.p")
        .unwrap()
        .values
        .iter()
        .flatten()
        .fold(0.0f64, |m, p| m.max(*p));
    assert!(highest <= 1.1 + 1e-7, "{highest}");
    assert_eq!(acted.last(), Some(&"end"));
    near(
        *h.column("bulb.t")
            .unwrap()
            .values
            .last()
            .unwrap()
            .as_ref()
            .unwrap(),
        500.0,
        1e-9,
    );
}

/// The level under a PI controller after a step in the feed: a damped oscillation.
#[test]
fn a_level_controller_follows_linear_theory() {
    let m = peng_robinson(vec![propane()]);
    let v = flash::tp(&m, 250.0, 1e6, &[1.0]).unwrap().v();
    let (gain, integral) = (-100.0, 200.0);
    let json = json!({
        "duration": 2000, "every": 10, "tolerance": 1e-9,
        "vessels": [{"name": "tank", "volume": 2, "t": 250, "p": "10 bar", "level": 0.5, "z": {"propane": 1}, "hold": "both"}],
        "boundaries": [{"name": "feed", "t": 250, "p": "10 bar", "z": {"propane": 1}},
                       {"name": "product", "t": 250, "p": "10 bar", "z": {"propane": 1}}],
        "pumps": [{"name": "in", "from": "feed", "to": "tank", "flow": 20},
                  {"name": "out", "from": "tank", "to": "product", "flow": 20, "draw": "liquid"}],
        "controllers": [{"name": "lc", "measure": "tank.level", "set": "out.flow", "setpoint": 0.5, "gain": gain,
                         "integral": integral, "max": 40}],
        "schedule": [{"at": 100, "set": {"in.flow": 25}}],
    });
    let h = run(&m, json.clone());
    balanced(&h);
    // L'' + a L' + a/Ti L = 0 with L'(0) = 5 v/V.
    let a = -gain * v / 2.0;
    let (decay, turn) = (a / 2.0, (a / integral - a * a / 4.0).sqrt());
    for t in [150.0, 400.0, 900.0] {
        let s = t - 100.0;
        let away = 5.0 * v / 2.0 / turn * (-decay * s).exp() * (turn * s).sin();
        near(row(&h, "tank.level", t) - 0.5, away, 1e-5);
    }
    // The same, over and over, to the last bit.
    assert_eq!(h, run(&m, json.clone()));
    // With too little room in the outlet the controller sits at its limit; when the feed falls back it comes off it
    // at once, because its integral did not run away.
    let mut tight = json;
    tight["controllers"][0]["max"] = 22.into();
    tight["schedule"][0]["set"]["in.flow"] = 23.into();
    tight["schedule"]
        .as_array_mut()
        .unwrap()
        .push(json!({"at": 1500, "set": {"in.flow": 15}}));
    let h = run(&m, tight);
    near(row(&h, "lc.output", 1_400.0), 22.0, 1e-12);
    let highest = row(&h, "tank.level", 1_500.0);
    assert!(row(&h, "tank.level", 1_990.0) < highest - 0.05);
}

#[test]
fn a_flow_controller_and_a_cascade_reach_their_setpoints() {
    let m = peng_robinson(vec![propane(), nitrogen()]);
    let h = run(
        &m,
        json!({
            "duration": "4 h", "every": "10 min",
            "vessels": [{"name": "drum", "volume": "4 m3", "height": "2 m", "t": 280, "p": "15 bar", "level": 0.4,
                         "z": {"propane": 0.5, "nitrogen": 0.5}}],
            "boundaries": [{"name": "feed", "t": 290, "p": "20 bar", "z": {"propane": 0.97, "nitrogen": 0.03}},
                           {"name": "gas", "t": 290, "p": "5 bar", "z": {"nitrogen": 1}},
                           {"name": "product", "t": 290, "p": "8 bar", "z": {"propane": 1}}],
            "valves": [{"name": "in", "from": "feed", "to": "drum", "kv": 4, "opening": 0.5},
                       {"name": "vent", "from": "drum", "to": "gas", "draw": "vapor", "kv": 3, "opening": 0.1,
                        "characteristic": "equal-percentage"},
                       {"name": "out", "from": "drum", "to": "product", "draw": "liquid", "kv": 6, "opening": 0.3}],
            "exchangers": [{"name": "jacket", "vessel": "drum", "ua": 200, "t": 290}],
            "controllers": [
                {"name": "fc_in", "measure": "in.flow", "set": "in.opening", "setpoint": 15, "gain": 0.005, "integral": 5, "filter": 1},
                {"name": "fc", "measure": "out.flow", "set": "out.opening", "setpoint": 10, "gain": 0.005, "integral": 5, "filter": 1},
                {"name": "lc", "measure": "drum.level", "set": "fc.setpoint", "setpoint": 0.5, "gain": -200, "integral": 600, "max": 60},
                {"name": "pc", "measure": "drum.p", "set": "vent.opening", "setpoint": "14 bar", "gain": -2e-6, "integral": 100,
                 "derivative": 5, "filter": 1}],
        }),
    );
    balanced(&h);
    let end = 14_400.0;
    near(row(&h, "in.flow", end), 15.0, 1e-5);
    near(row(&h, "drum.level", end), 0.5, 1e-3);
    near(row(&h, "drum.p", end), 14e5, 1e-3);
    near(
        row(&h, "out.flow", end) + row(&h, "vent.flow", end),
        15.0,
        1e-2,
    );
    println!("{:?}", h.work);
}

/// Two tanks joined at the bottom come to the same level and stay there, whichever starts higher.
#[test]
fn liquid_flows_back_only_when_it_may() {
    let m = peng_robinson(vec![propane()]);
    let tank = |name, level| json!({"name": name, "volume": 2, "height": 2, "t": 250, "p": "10 bar", "level": level, "z": {"propane": 1}, "hold": "both"});
    let mut json = json!({
        "duration": "1 h", "every": "1 h",
        "vessels": [tank("low", 0.2), tank("high", 0.6)],
        "valves": [{"name": "pipe", "from": "low", "to": "high", "draw": "liquid", "kv": 20, "backflow": "liquid"}],
    });
    let h = run(&m, json.clone());
    balanced(&h);
    near(row(&h, "low.level", 3_600.0), 0.4, 1e-4);
    near(row(&h, "high.level", 3_600.0), 0.4, 1e-4);
    json["valves"][0]
        .as_object_mut()
        .unwrap()
        .remove("backflow");
    // Without it the pipe ends above the liquid, and the low tank empties into the high one.
    near(row(&run(&m, json), "high.level", 3_600.0), 0.8, 1e-2);
}

/// The heat of a reaction comes from the enthalpies of formation, or is asked for.
#[test]
fn formation_enthalpies_give_the_heat_of_reaction() {
    let with = |a: Option<f64>, b: Option<f64>, heat: Value| {
        let m = twins();
        let mut compounds = m.compounds().to_vec();
        (compounds[0].h_formation, compounds[1].h_formation) = (a, b);
        let mut json = thin(
            json!({"reactions": [{"name": "burn", "vessel": "bulb", "phase": "vapor",
                                                  "stoichiometry": {"a": -2, "b": 2}, "orders": {"a": 1}, "k": 0.01, "e": 0}]}),
        );
        if !heat.is_null() {
            json["reactions"][0]["heat"] = heat;
        }
        simulate(&peng_robinson(compounds), &plant(json))
    };
    let formed = with(Some(-100e3), Some(-104e3), Value::Null).unwrap();
    let given = with(None, None, json!("-8 kJ/mol")).unwrap();
    balanced(&formed);
    assert_eq!(formed, given);
    assert!(row(&formed, "bulb.t", 400.0) > 500.0);
    let missing = with(Some(-100e3), None, Value::Null)
        .unwrap_err()
        .to_string();
    assert!(
        missing.contains("b has no data for its enthalpy of formation"),
        "{missing}"
    );
}

/// Two vessels, a controller, a ramp, three compounds in up to three phases and everything else at random: all of
/// them run to the end and lose nothing, and a tolerance a hundred times tighter gives the same answer.
#[test]
fn random_plants_run_and_balance() {
    let gas = peng_robinson(vec![
        compound("water", 190.564, 4.599e6, 0.011_55, 0.016),
        compound("butane", 305.32, 4.872e6, 0.099_5, 0.030),
        compound("methane", 369.83, 4.248e6, 0.152_3, 0.044),
    ]);
    let mut seed = 12345;
    for (model, cold) in [(&gas, 220.0), (&wet(), 280.0)] {
        for i in 0..20 {
            let mut r = |from: f64, to: f64| from + (to - from) * random(&mut seed);
            let mut z =
                || json!({"water": r(0.0, 1.0), "butane": r(0.0, 1.0), "methane": r(0.0, 1.0)});
            let (z1, z2, z3) = (z(), z(), z());
            let back = if r(0.0, 1.0) > 0.5 {
                json!("mixed")
            } else {
                Value::Null
            };
            let mut plant = plant(json!({
                "duration": "2 h", "every": "10 min",
                "vessels": [{"name": "one", "volume": r(1.0, 4.0), "height": 2, "t": r(cold, cold + 80.0), "p": r(5e5, 25e5), "z": z1},
                            {"name": "two", "volume": r(1.0, 4.0), "height": 2, "t": r(cold, cold + 80.0), "p": r(5e5, 15e5), "z": z2}],
                "boundaries": [{"name": "feed", "t": r(cold, cold + 80.0), "p": "30 bar", "z": z3},
                               {"name": "sink", "t": 300, "p": "2 bar", "z": {"methane": 1}}],
                "valves": [{"name": "in", "from": "feed", "to": "one", "kv": r(0.0, 1.0)},
                           {"name": "over", "from": "one", "to": "two", "draw": "liquid", "kv": r(0.0, 3.0), "backflow": back},
                           {"name": "vent one", "from": "one", "to": "sink", "draw": "vapor", "kv": r(0.0, 2.0)},
                           {"name": "vent two", "from": "two", "to": "sink", "draw": "vapor", "kv": r(0.0, 2.0)},
                           {"name": "out", "from": "two", "to": "sink", "draw": "liquid", "kv": r(0.0, 2.0)}],
                "exchangers": [{"name": "jacket", "vessel": "two", "ua": r(0.0, 1_000.0), "t": r(cold, cold + 100.0)}],
                "controllers": [{"name": "lc", "measure": "two.level", "set": "out.opening", "setpoint": 0.5, "gain": -5, "integral": 200}],
                "schedule": [{"at": "50 min", "set": {"feed.p": "20 bar"}},
                             {"at": "80 min", "set": {"jacket.t": cold}, "over": "5 min"}],
            }));
            let h = simulate(model, &plant).unwrap_or_else(|e| panic!("{i}: {e}"));
            balanced(&h);
            if i % 5 == 0 {
                plant.tolerance = 1e-8;
                let fine = simulate(model, &plant).unwrap();
                for name in ["one.t", "one.p", "one.moles", "two.t", "two.p", "two.moles"] {
                    near(row(&h, name, 7_200.0), row(&fine, name, 7_200.0), 1e-4);
                }
            }
        }
    }
}

#[test]
fn what_makes_no_sense_is_an_error() {
    let m = peng_robinson(vec![propane(), nitrogen()]);
    let good = json!({
        "duration": 100, "every": 10,
        "vessels": [{"name": "drum", "volume": 1, "t": 280, "p": "8 bar", "level": 0.5, "z": {"propane": 0.9, "nitrogen": 0.1}}],
        "boundaries": [{"name": "feed", "t": 290, "p": "20 bar", "z": {"propane": 1}},
                       {"name": "sink", "t": 290, "p": "1 bar", "z": {"propane": 1}}],
        "valves": [{"name": "in", "from": "feed", "to": "drum", "kv": 1},
                   {"name": "out", "from": "drum", "to": "sink", "kv": 1, "draw": "liquid"}],
        "exchangers": [{"name": "loss", "vessel": "drum", "ua": 100, "t": 290}],
        "controllers": [{"name": "lc", "measure": "drum.level", "set": "out.opening", "setpoint": 0.5, "gain": -5, "integral": 100}],
        "schedule": [{"at": 50, "set": {"feed.p": "15 bar"}, "over": 10}],
        "rules": [{"name": "high", "when": "drum.p", "above": "30 bar", "stop": true}],
    });
    balanced(&run(&m, good.clone()));
    let read = plant(good.clone());
    let again: Plant = serde_json::from_str(&serde_json::to_string(&read).unwrap()).unwrap();
    assert_eq!(read, again);
    let wrong = [
        ("/duration", json!(-1)),
        // A million rows, but too many numbers.
        ("/every", json!(1.01e-4)),
        ("/every", json!(0)),
        ("/tolerance", json!(0)),
        ("/vessels", json!([])),
        ("/vessels/0/volume", json!(0)),
        ("/vessels/0/level", json!(1.5)),
        ("/vessels/0/t", json!("-300 C")),
        ("/vessels/0/z", json!({"propane": -1, "nitrogen": 2})),
        ("/vessels/0/z", json!({"helium": 1})),
        ("/vessels/0/z", json!({"propane": 0})),
        ("/vessels/0/name", json!("a.b")),
        ("/boundaries/0/name", json!("drum")),
        ("/boundaries/0/p", json!(0)),
        ("/valves/0/kv", json!(-1)),
        ("/valves/0/to", json!("nowhere")),
        ("/valves/0/to", json!("sink")),
        ("/valves/0/to", json!("feed")),
        ("/valves/0/draw", json!("vapor")),
        ("/valves/0/opening", json!(2)),
        ("/exchangers/0/ua", json!(-1)),
        ("/exchangers/0/vessel", json!("feed")),
        ("/controllers/0/measure", json!("drum.colour")),
        ("/controllers/0/measure", json!("out.flow")),
        ("/controllers/0/set", json!("drum.t")),
        ("/controllers/0/set", json!("lc.setpoint")),
        ("/controllers/0/setpoint", json!("high")),
        ("/controllers/0/integral", json!(0)),
        ("/schedule/0/at", json!(-5)),
        ("/schedule/0/set", json!({"out.opening": 1})),
        ("/schedule/0/set", json!({"feed.p": "15 K"})),
        ("/rules/0/above", json!(null)),
        ("/rules/0/when", json!("lc")),
    ];
    for (at, value) in wrong {
        let mut json = good.clone();
        match json.pointer_mut(at) {
            Some(place) => *place = value.clone(),
            None => json[at.trim_start_matches('/')] = value.clone(),
        }
        let parsed: Result<Plant, _> = serde_json::from_value(json);
        assert!(
            parsed.is_err() || simulate(&m, &parsed.unwrap()).is_err(),
            "{at} = {value} should not work"
        );
    }
    // Rules that undo each other at the same limit, and extremes that make no sense but parse: an end, one way or
    // the other, with finite numbers.
    let mut seed = 7;
    for _ in 0..60 {
        let mut json = good.clone();
        for at in [
            "/vessels/0/volume",
            "/vessels/0/t",
            "/boundaries/0/p",
            "/boundaries/1/p",
            "/valves/0/kv",
            "/exchangers/0/ua",
            "/exchangers/0/t",
            "/controllers/0/gain",
            "/controllers/0/integral",
        ] {
            if random(&mut seed) < 0.3 {
                let x = json.pointer(at).unwrap().as_f64().unwrap_or(1e6);
                *json.pointer_mut(at).unwrap() =
                    json!(x * 10f64.powf(6.0 * random(&mut seed) - 3.0));
            }
        }
        if let Ok(h) = simulate(&m, &plant(json)) {
            assert!(
                h.columns
                    .iter()
                    .flat_map(|c| c.values.iter().flatten())
                    .all(|x| x.is_finite())
            );
            balanced(&h);
        }
    }
}

fn built(kind: &str, names: &[&str]) -> std::sync::Arc<dyn Model> {
    let compounds = names
        .iter()
        .map(|n| processworks::compounds::find(n).unwrap())
        .collect();
    processworks::models::build(kind, compounds, Default::default()).unwrap()
}

/// Steam boiling off, condensing and filled to the brim with cold water, against `scipy` integrating the same balances
/// with IAPWS-95 from CoolProp 8.2, which IF97 follows to a few parts in ten thousand.
#[test]
fn steam_boils_off_condenses_and_fills_a_vessel() {
    let m = built("steam", &["water"]);
    let sink = json!([{"name": "sink", "t": 300, "p": "1 atm", "z": {"water": 1}}]);
    let vessel = |level: f64| json!([{"name": "drum", "volume": 2, "t": 523.15, "level": level, "z": {"water": 1}}]);
    let blown = run(
        &*m,
        json!({"duration": 900, "every": 100, "vessels": vessel(0.5), "boundaries": sink,
               "valves": [{"name": "vent", "from": "drum", "to": "sink", "draw": "vapor", "kv": 20}]}),
    );
    let cooled = run(
        &*m,
        json!({"duration": 3600, "every": 400,
               "vessels": [{"name": "drum", "volume": 2, "t": 523.15, "p": 5e5, "z": {"water": 1}}],
               "exchangers": [{"name": "loss", "vessel": "drum", "ua": 100, "t": 300}]}),
    );
    let filled = run(
        &*m,
        json!({"duration": 1800, "every": 200, "vessels": vessel(0.1),
               "boundaries": [{"name": "feed", "t": 300, "p": 8e6, "z": {"water": 1}}],
               "valves": [{"name": "in", "from": "feed", "to": "drum", "kv": 1, "fl": 1}]}),
    );
    for (h, t, want) in [
        (&blown, 100.0, [453.869, 1.019_49e6, 0.381_389, 37_883.4]),
        (&blown, 500.0, [381.506, 1.356_39e5, 0.306_878, 32_500.4]),
        (&blown, 900.0, [373.124, 1.013_25e5, 0.300_144, 31_980.3]),
        (&cooled, 400.0, [395.374, 2.130_79e5, 9.677e-4, 234.002]),
        (&cooled, 1_600.0, [310.178, 6_291.92, 2.077_8e-3, 234.002]),
        (&filled, 400.0, [352.089, 45_413.8, 0.591_276, 63_844.3]),
        (&filled, 1_800.0, [331.479, 8e6, 1.0, 109_626.0]),
    ] {
        for (what, want) in ["t", "p", "level", "moles"].iter().zip(want) {
            near(row(h, &format!("drum.{what}"), t), want, 8e-4);
        }
    }
    for h in [&blown, &cooled, &filled] {
        balanced(h);
    }
}

/// Energy and volume lead back to where steam came from, on the line and beside it.
#[test]
fn energy_and_volume_lead_back_to_steam() {
    let m = built("steam", &["water"]);
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    for i in 0..3000 {
        let t = 274.0 + 370.0 * random(&mut seed);
        let e = if i % 3 > 0 {
            flash::tv(&*m, t, random(&mut seed), &[1.0]).unwrap()
        } else {
            flash::tp(&*m, t, 1e3 * 10f64.powf(4.5 * random(&mut seed)), &[1.0]).unwrap()
        };
        let near = (i % 2 > 0)
            .then_some(&e)
            .map(|e| flash::tp(&*m, 0.99 * e.t + 3.0, e.p * 1.05, &[1.0]).unwrap());
        let (u, v) = (contents::energy(&e), e.v());
        let found =
            contents::solve(&*m, Known::EnergyVolume { u, v }, &[1.0], near.as_ref()).unwrap();
        // Two of IF97's equations differ a little where they meet: a state in such a gap is at its edge.
        assert!(
            (found.t / t - 1.0).abs() < 2e-5 && (contents::energy(&found) - u).abs() < 5.0,
            "{t} K {} Pa {:?}: {} K {} Pa",
            e.p,
            e.vapor_fraction(),
            found.t,
            found.p
        );
    }
}

/// A liquid pressed so hard that hotter it wouldn't be in the model's range is still found.
#[test]
fn a_cold_pressed_liquid_is_found_from_nowhere() {
    let m = built("gerg", &["methane", "ethane", "nitrogen"]);
    let z = [0.8, 0.1, 0.1];
    let e = flash::tp(&*m, 120.0, 8e6, &z).unwrap();
    let (u, v) = (contents::energy(&e), e.v());
    let found = contents::solve(&*m, Known::EnergyVolume { u, v }, &z, None).unwrap();
    near(found.t, 120.0, 1e-8);
    near(found.p, 8e6, 1e-5);
}

/// Heated without end it has no steady state, and gets hotter than the model goes.
#[test]
fn what_never_settles_is_not_steady() {
    let m = peng_robinson(vec![propane()]);
    let heated = |duty: f64, ua: f64| {
        plant(json!({
            "duration": 3600, "every": 600, "start": "steady",
            "vessels": [{"name": "drum", "volume": 1, "t": 300, "p": "2 bar", "z": {"propane": 1}}],
            "heaters": [{"name": "fire", "vessel": "drum", "duty": duty}],
            "exchangers": [{"name": "loss", "vessel": "drum", "ua": ua, "t": 300}],
        }))
    };
    assert!(simulate(&m, &heated(1_000.0, 0.0)).is_err());
    let h = simulate(&m, &heated(1_000.0, 20.0)).unwrap();
    near(row(&h, "drum.t", 0.0), 350.0, 1e-5);
}

#[test]
fn two_controllers_can_not_move_one_valve() {
    let controller = |name: &str| json!({"name": name, "measure": "bulb.p", "set": "vent.opening", "setpoint": 1, "gain": -1});
    let wrong = simulate(
        &twins(),
        &plant(thin(json!({
            "boundaries": [{"name": "vacuum", "t": 300, "p": 1e-4, "z": {"a": 1}}],
            "valves": [{"name": "vent", "from": "bulb", "to": "vacuum", "kv": 1}],
            "controllers": [controller("one"), controller("two")],
        }))),
    );
    let why = wrong.unwrap_err().to_string();
    assert!(why.contains("another controller"), "{why}");
}

/// A thermostat may switch as often as it needs to over a long time.
#[test]
fn a_thermostat_may_switch_ten_thousand_times() {
    let duty = 0.1 / (R * 400.0) * (CP - R);
    let h = run(
        &twins(),
        thin(json!({
            "duration": 220_000, "every": 1000, "tolerance": 1e-6,
            "heaters": [{"name": "fire", "vessel": "bulb", "duty": duty}],
            "rules": [{"name": "off", "when": "bulb.t", "above": 401, "set": {"fire.duty": -duty}},
                      {"name": "on", "when": "bulb.t", "below": 399, "set": {"fire.duty": duty}}],
        })),
    );
    // 1 K up, then 2 K down and up in turn, at 0.1 K/s.
    assert_eq!(h.events.len(), 11_000);
}

/// Two vessels full of liquid, where a millionth more of it is 2000 Pa and next to nothing flows: slow, but no more
/// work than anything else.
#[test]
fn vessels_full_of_liquid_are_no_trouble() {
    let water = compound("water", 647.1, 2.206_4e7, 0.344_3, 0.018);
    let h = run(
        &peng_robinson(vec![water]),
        json!({
            "duration": 1800, "every": 300,
            "vessels": [{"name": "a", "volume": 2, "t": 347, "p": 2.6e5, "z": {"water": 1}},
                        {"name": "b", "volume": 0.1, "t": 316, "level": 0.84, "z": {"water": 1}}],
            "boundaries": [{"name": "feed", "t": 401, "p": 1.4e6, "z": {"water": 1}},
                           {"name": "sink", "t": 330, "p": 7.3e4, "z": {"water": 1}}],
            "valves": [{"name": "in", "from": "feed", "to": "a", "kv": 6.7},
                       {"name": "ab", "from": "a", "to": "b", "kv": 3.8, "draw": "vapor", "backflow": "liquid"},
                       {"name": "out", "from": "b", "to": "sink", "kv": 0.16, "draw": "vapor", "opening": 0.5}],
            "exchangers": [{"name": "jacket", "vessel": "a", "ua": 197, "t": 410}],
        }),
    );
    balanced(&h);
    assert!(h.work.steps + h.work.rejected < 500, "{:?}", h.work);
}

/// The liquid of an activity coefficient model only grows with temperature. Drained without any gas in it, a vessel
/// would have to heat itself up to stay full; one with some gas in it just boils a little.
#[test]
fn a_liquid_that_can_not_be_compressed_needs_some_gas_above_it() {
    let m = built("ideal", &["benzene", "toluene"]);
    let drain = |vessel: Value, to: &str| {
        plant(json!({
            "duration": 600, "every": 60, "vessels": [vessel],
            "boundaries": [{"name": "sink", "t": 320, "p": to, "z": {"toluene": 1}}],
            "valves": [{"name": "out", "from": "drum", "to": "sink", "kv": 6, "draw": "liquid", "backflow": "mixed"}],
        }))
    };
    let half = json!({"benzene": 1, "toluene": 1});
    let full = json!({"name": "drum", "volume": 1, "t": 320, "p": "5 bar", "z": half});
    let why = simulate(&*m, &drain(full, "10 kPa"))
        .unwrap_err()
        .to_string();
    assert!(why.contains("can't compress"), "{why}");
    let nearly = json!({"name": "drum", "volume": 1, "t": 320, "level": 0.999, "z": half});
    let h = simulate(&*m, &drain(nearly.clone(), "10 kPa")).unwrap();
    let t = row(&h, "drum.t", 600.0);
    assert!(
        (319.0..320.0).contains(&t) && row(&h, "drum.level", 600.0) < 0.9,
        "{t}"
    );
    assert!(simulate(&*m, &drain(nearly, "5 bar")).is_err());
}

#[test]
fn a_controller_at_its_limit_in_a_full_vessel_is_solved_and_not_passed_over() {
    // A thousandth of a mole moves the pressure by hundreds of pascals and 2 Pa the valve from one end to the other.
    // Derivatives from before the valve shut once made every step after look converged, with the vessel draining
    // through a closed valve.
    let m = models::build(
        "pc-saft",
        vec![compounds::find("water").unwrap()],
        Default::default(),
    );
    let plant = plant(json!({
        "duration": "20 s", "every": "5 s",
        "vessels": [{"name": "v", "volume": 0.1, "t": 300, "p": "5 bar", "z": {"water": 1}}],
        "boundaries": [{"name": "feed", "t": 300, "p": "10 bar", "z": {"water": 1}},
                       {"name": "sink", "t": 300, "p": "1 bar", "z": {"water": 1}}],
        "valves": [{"name": "in", "from": "feed", "to": "v", "kv": 1, "opening": 0.5},
                   {"name": "out", "from": "v", "to": "sink", "kv": 2, "opening": 0.3}],
        "controllers": [{"name": "pc", "measure": "v.p", "set": "out.opening", "setpoint": "6 bar", "gain": -0.46, "integral": 1.6}],
    }));
    let h = simulate(&*m.unwrap(), &plant).unwrap();
    balanced(&h);
    near(row(&h, "v.p", 20.0), 6e5, 1e-5);
}

#[test]
fn a_dense_gas_and_a_dense_liquid_flow_alike() {
    // Propane above its critical temperature, blown down past the pressure where its name changes.
    let m = models::build(
        "pr",
        vec![compounds::find("propane").unwrap()],
        Default::default(),
    );
    let plant = plant(json!({
        "duration": "60 s", "every": "0.1 s",
        "vessels": [{"name": "v", "volume": 1, "t": 400, "hold": "temperature", "p": "200 bar", "z": {"propane": 1}}],
        "boundaries": [{"name": "sink", "t": 300, "p": "1 bar", "z": {"propane": 1}}],
        "valves": [{"name": "out", "from": "v", "to": "sink", "kv": 3}],
    }));
    let h = simulate(&*m.unwrap(), &plant).unwrap();
    for name in ["out.flow", "v.level"] {
        let values = &h.column(name).unwrap().values;
        let most = values.iter().flatten().fold(0.0f64, |m, v| m.max(*v));
        for w in values.windows(2) {
            let jump = (w[1].unwrap() - w[0].unwrap()).abs();
            assert!(jump < 0.03 * most, "{name} jumps by {jump}");
        }
    }
}

/// A safety valve on an ideal gas: the pressures at which it acts, its choked flow in closed form, and a size given as
/// what it passes of air.
#[test]
fn a_safety_valve_pops_and_a_disc_bursts() {
    let m = twins();
    let duty = 0.1 * 1e3 / (R * 400.0) * (CP - R);
    let relieved = |settings: Value| {
        let mut relief =
            json!({"name": "psv", "from": "bulb", "to": "vacuum", "set": 1.1e3, "draw": "mixed"});
        let settings = settings.as_object().unwrap().clone();
        relief.as_object_mut().unwrap().extend(settings);
        let h = run(
            &m,
            thin(json!({
                "duration": 700, "every": 5,
                "vessels": [{"name": "bulb", "volume": 1, "t": 400, "p": 1e3, "z": {"a": 1}}],
                "heaters": [{"name": "fire", "vessel": "bulb", "duty": duty}],
                "boundaries": [{"name": "vacuum", "t": 300, "p": 0.1, "z": {"a": 1}}],
                "reliefs": [relief],
            })),
        );
        balanced(&h);
        h
    };
    let k = CP / (CP - R);
    let choked = |p: f64, t: f64| {
        p * (0.05 * k / (R * t)).sqrt() * (2.0 / (k + 1.0)).powf(0.5 * (k + 1.0) / (k - 1.0))
    };
    let pop = relieved(json!({"area": "1 cm2", "blowdown": 0.05, "gas_discharge": 0.9}));
    let acted: Vec<&str> = pop.events.iter().map(|e| e.what.as_str()).collect();
    assert_eq!(acted[..3], ["psv opens", "psv closes", "psv opens"]);
    near(pop.events[0].time, 400.0, 2e-4);
    let disc = relieved(json!({"area": "1 cm2", "lift": "disc", "gas_discharge": 0.9}));
    assert_eq!(disc.events.len(), 1);
    assert_eq!(disc.events[0].what, "psv bursts");
    let (p, t) = (row(&disc, "bulb.p", 405.0), row(&disc, "bulb.t", 405.0));
    near(
        row(&disc, "psv.mass_flow", 405.0),
        0.9e-4 * choked(p, t),
        1e-4,
    );
    // One with a spring finds the lift at which as much goes out as the heat drives out, between 1100 and 1210.
    let spring = relieved(json!({"area": "0.1 cm2", "lift": "proportional"}));
    let p = row(&spring, "bulb.p", 700.0);
    assert!(p > 1.1e3 && p < 1.21e3 && spring.events.is_empty(), "{p}");
}

/// What makes no sense about a relief device, a fire or a pump is an error that says so.
#[test]
fn devices_that_make_no_sense_are_errors() {
    let m = twins();
    let sink = json!([{"name": "sink", "t": 300, "p": 1e-4, "z": {"a": 1}}]);
    for (what, device, why) in [
        (
            "reliefs",
            json!({"from": "bulb", "to": "sink", "set": 2}),
            "`area` or a `capacity`",
        ),
        (
            "reliefs",
            json!({"from": "bulb", "to": "sink", "set": 2, "capacity": 1}),
            "atmosphere",
        ),
        (
            "reliefs",
            json!({"from": "sink", "to": "bulb", "set": 2, "area": 1}),
            "no vessel",
        ),
        (
            "reliefs",
            json!({"from": "bulb", "to": "sink", "set": 2, "area": 1, "blowdown": 1}),
            "blowdown",
        ),
        (
            "reliefs",
            json!({"from": "bulb", "to": "sink", "set": 2, "area": 1, "gas_discharge": 0}),
            "discharge",
        ),
        ("fires", json!({"vessel": "bulb"}), "`height`"),
        (
            "fires",
            json!({"vessel": "bulb", "area": 5, "factor": -1}),
            "factor",
        ),
        (
            "pumps",
            json!({"from": "bulb", "to": "sink"}),
            "`flow` or a `curve`",
        ),
        (
            "pumps",
            json!({"from": "bulb", "to": "sink", "curve": {"head": 0, "flow": 1}}),
            "head",
        ),
    ] {
        let mut device = device;
        device["name"] = json!("it");
        let mut extra = json!({"boundaries": sink});
        extra[what] = json!([device]);
        let error = simulate(&m, &plant(thin(extra))).unwrap_err().to_string();
        assert!(
            error.contains(why) && error.contains("it"),
            "{what}: {error}"
        );
    }
}

/// Boiling propane in a fire: the heat of API 521's formula goes in, and the valve keeps the pressure where it should.
#[test]
fn a_safety_valve_holds_a_vessel_in_a_fire() {
    let m = peng_robinson(vec![propane()]);
    let h = run(
        &m,
        json!({
            "duration": "40 min", "every": "1 min",
            "vessels": [{"name": "drum", "volume": 10, "height": 4, "t": 300, "level": 0.6, "z": {"propane": 1}}],
            "boundaries": [{"name": "flare", "t": 300, "p": "1.2 bar", "z": {"propane": 1}}],
            "reliefs": [{"name": "psv", "from": "drum", "to": "flare", "set": "15 bar", "capacity": "20 t/h"}],
            "fires": [{"name": "fire", "vessel": "drum"}],
        }),
    );
    balanced(&h);
    let wet = 2.5 + (4.0 * std::f64::consts::PI * 2.5f64).sqrt() * 4.0 * 0.6;
    near(row(&h, "fire.duty", 0.0), 43_200.0 * wet.powf(0.82), 1e-9);
    let opened = h.events.iter().position(|e| e.what == "psv opens").unwrap();
    assert!(h.events.len() > opened + 4);
    let highest = h.column("drum.p").unwrap().values.iter().flatten();
    let highest = highest.fold(0.0f64, |a, b| a.max(*b));
    assert!(highest < 15.01e5, "{highest}");
    assert!(row(&h, "drum.level", 2_400.0) < 0.55);
    // Air at 15 °C from 16.5 bar with a coefficient of 0.85 needs this area; propane passes in proportion.
    let area = 20e3 / 3600.0 / (0.85 * 0.684_731 * 16.5e5 * (0.028_965 / (R * 288.15)).sqrt());
    assert!((area - 1.7e-3).abs() < 0.1e-3, "{area}");
}

/// Water at its boiling point through a valve: what goes through in time is what the steady valve needs that size for.
#[test]
fn a_boiling_liquid_chokes_alike_over_time_and_steady() {
    let m = built("steam", &["water"]);
    let vessel = json!([{"name": "drum", "volume": 50, "t": 450, "level": 0.5, "z": {"water": 1}}]);
    let flow = |p: f64| {
        let h = run(
            &*m,
            json!({"duration": 1, "every": 1, "vessels": vessel,
                   "boundaries": [{"name": "sink", "t": 300, "p": p, "z": {"water": 1}}],
                   "valves": [{"name": "out", "from": "drum", "to": "sink", "draw": "liquid", "kv": 10}]}),
        );
        balanced(&h);
        row(&h, "out.flow", 0.0)
    };
    let most = flow(1e5);
    near(flow(3e5), most, 1e-9);
    assert!(flow(8.8e5) < 0.9 * most);
    // An incompressible liquid at the same drop would pass 2.4 times as much.
    let state = flash::tv(&*m, 450.0, 0.0, &[1.0]).unwrap();
    let rho = 0.018_015_268 / state.liquids().next().unwrap().v;
    let cold = 10.0 / 3600.0 / 10.0 * (rho * (state.p - 1e5)).sqrt() / 0.018_015_268;
    assert!((2.0..3.0).contains(&(cold / most)), "{}", cold / most);
    let valve = processworks::units::parse("valve", json!({"outlet-pressure": "3 bar"}), &*m);
    let inlet = processworks::Stream { flow: most, state };
    let out = valve.unwrap().solve(&*m, &[inlet], 1).unwrap();
    near(out.report["kv"].as_f64().unwrap(), 10.0, 1e-6);
    assert_eq!(out.report["choked"], true);
}

/// What a pump with a curve delivers against a pressure, and a compressor on an ideal gas, both in closed form.
#[test]
fn a_pump_and_a_compressor_follow_their_curves() {
    let m = built("steam", &["water"]);
    let pumped = |speed: f64| {
        let h = run(
            &*m,
            json!({"duration": 1, "every": 1,
                   "vessels": [{"name": "tank", "volume": 100, "t": 300, "p": "5 bar", "level": 0.5, "z": {"water": 1}, "hold": "both"}],
                   "boundaries": [{"name": "well", "t": 300, "p": "1 bar", "z": {"water": 1}}],
                   "pumps": [{"name": "pump", "from": "well", "to": "tank", "efficiency": 0.7,
                              "curve": {"head": 60, "flow": 50, "speed": speed}}]}),
        );
        balanced(&h);
        (row(&h, "pump.flow", 0.0), row(&h, "pump.work", 0.0))
    };
    let rho = 996.56;
    let head = 4e5 / (rho * 9.806_65);
    let q = 50.0 / 3600.0 * (1.0f64 - head / 60.0).sqrt();
    let (flow, work) = pumped(1.0);
    near(flow, q * rho / 0.018_015_268, 1e-4);
    near(work, q * 4e5 / 0.7, 1e-4);
    // At 0.8 of the speed it doesn't reach the pressure.
    assert_eq!(pumped(0.8).0, 0.0);

    let gas = twins();
    let h = run(
        &gas,
        thin(json!({
            "duration": 1, "every": 1,
            "boundaries": [{"name": "source", "t": 300, "p": 0.5, "z": {"a": 1}}],
            "pumps": [{"name": "compressor", "from": "source", "to": "bulb",
                       "curve": {"head": "6 km", "flow": 1e-3}}],
        })),
    );
    let head = CP * 300.0 * (2f64.powf(R / CP) - 1.0) / 0.05 / 9.806_65;
    let want = 1e-3 / 3600.0 * 0.5 / (R * 300.0) * (1.0 - head / 6e3).sqrt();
    near(row(&h, "compressor.flow", 0.0), want, 1e-4);
}

/// A light liquid near its critical point under its vapour, pumped at constant entropy from what the pump draws, not
/// from what the vessel holds in all. Against `thermo`'s Peng-Robinson with the same constants.
#[test]
fn a_pump_works_on_the_liquid_it_draws() {
    let m = peng_robinson(vec![propane()]);
    for level in [0.1, 0.5, 0.9] {
        let h = run(
            &m,
            json!({"duration": 1, "every": 1,
                   "vessels": [{"name": "drum", "volume": 100, "t": 360, "level": level, "z": {"propane": 1}}],
                   "boundaries": [{"name": "line", "t": 360, "p": "80 bar", "z": {"propane": 1}}],
                   "pumps": [{"name": "pump", "from": "drum", "to": "line", "draw": "liquid", "flow": 1, "efficiency": 1}]}),
        );
        near(row(&h, "pump.work", 0.0), 600.449_66, 1e-5);
    }
}

/// Two rules within one step: the first to act cuts the step short, and what the solver saw past it hasn't happened.
#[test]
fn a_rule_acts_once_until_its_value_is_back() {
    let m = twins();
    // One bulb warms to 440 K at 40 s and cools again, past 405 K at about 75 s; the other's limit is passed at around
    // that time.
    let n = 1.0 / (R * 400.0);
    let duty = n * (CP - R);
    for i in 0..40 {
        let second =
            |name: &str| json!({"name": name, "volume": 1, "t": 400, "p": 1, "z": {"a": 1}});
        let h = run(
            &m,
            json!({
                "duration": 100, "every": 50, "tolerance": 1e-3,
                "vessels": [second("one"), second("two")],
                "heaters": [{"name": "fire", "vessel": "one", "duty": 0}, {"name": "coil", "vessel": "two", "duty": duty}],
                "schedule": [{"at": 0, "over": 40, "set": {"fire.duty": 2.0 * duty}},
                             {"at": 40, "over": 20, "set": {"fire.duty": -2.0 * duty}}],
                "rules": [{"name": "hot", "when": "one.t", "above": 405, "set": {}},
                          {"name": "warm", "when": "two.t", "above": 460.25 + 0.5 * f64::from(i), "set": {}}],
            }),
        );
        let count = |name: &str| h.events.iter().filter(|e| e.what == name).count();
        assert_eq!((count("hot"), count("warm")), (1, 1), "{i}: {:?}", h.events);
    }
}

/// Settling to a steady state is not part of what happens: a valve that never opened doesn't close.
#[test]
fn a_steady_start_makes_nothing_happen() {
    let m = twins();
    let h = run(
        &m,
        thin(json!({
            "duration": 100, "every": 10, "start": "steady",
            "boundaries": [{"name": "from", "t": 300, "p": 2, "z": {"a": 1}}, {"name": "to", "t": 300, "p": 0.1, "z": {"a": 1}}],
            "valves": [{"name": "in", "from": "from", "to": "bulb", "kv": 20}, {"name": "out", "from": "bulb", "to": "to", "kv": 20}],
            "reliefs": [{"name": "safety", "from": "bulb", "to": "to", "set": 3, "area": 1e-4}],
            "rules": [{"name": "low", "when": "bulb.p", "below": 1.2, "set": {}}],
        })),
    );
    assert_eq!(h.events, []);
    near(row(&h, "bulb.p", 100.0), row(&h, "bulb.p", 0.0), 1e-6);
}

#[test]
fn the_last_row_is_written_once() {
    let m = twins();
    // 3 × 0.7 is a rounding less than 2.1.
    let rows = |every: f64| run(&m, thin(json!({"duration": 2.1, "every": every}))).time;
    assert_eq!(rows(0.7), [0.0, 0.7, 1.4, 2.1]);
    assert_eq!(rows(1e300), [0.0, 2.1]);
    let mut never = plant(thin(json!({"duration": 1, "every": 1})));
    never.every.0 = f64::INFINITY;
    assert!(simulate(&m, &never).is_err());
}

/// A valve that lets flow back measures it below zero, and a rule can go by that, as a check valve does.
#[test]
fn a_rule_can_stop_a_flow_backwards() {
    let m = twins();
    let h = run(
        &m,
        thin(json!({
            "duration": 100, "every": 10,
            "boundaries": [{"name": "line", "t": 400, "p": 2, "z": {"a": 1}}],
            "valves": [{"name": "check", "from": "line", "to": "bulb", "kv": 1e-3, "backflow": "mixed"}],
            "schedule": [{"at": 50, "set": {"line.p": 0.5}}],
            "rules": [{"name": "shut", "when": "check.flow", "below": -1e-12, "set": {"check.opening": 0}}],
        })),
    );
    let acted: Vec<(f64, &str)> = h.events.iter().map(|e| (e.time, e.what.as_str())).collect();
    assert_eq!(acted[1], (50.0, "shut"), "{acted:?}");
    assert_eq!(row(&h, "check.flow", 100.0), 0.0);
}

/// Heated in a closed vessel a liquid and its vapour become alike at the critical point, on whichever side of it the
/// volume lies.
#[test]
fn a_closed_vessel_is_heated_through_the_critical_point() {
    let m = peng_robinson(vec![propane()]);
    for level in [0.36, 0.38, 0.39, 0.4, 0.42, 0.45, 0.48] {
        let h = run(
            &m,
            json!({
                "duration": 600, "every": 100,
                "vessels": [{"name": "bomb", "volume": 1, "t": 340, "level": level, "z": {"propane": 1}}],
                "heaters": [{"name": "h", "vessel": "bomb", "duty": 1e5}],
            }),
        );
        balanced(&h);
        assert!(row(&h, "bomb.t", 600.0) > 375.0, "{level}");
    }
}

/// Where the pressures on both sides of a valve have become the same its flow changes most of all, and differently to
/// either side: no reason to stay there for ever.
#[test]
fn valves_with_nothing_left_to_do_cost_nothing() {
    let m = twins();
    for tolerance in [1e-3, 1e-4, 1e-6] {
        let h = run(
            &m,
            json!({
                "duration": 36_000, "every": 3_600, "tolerance": tolerance,
                "vessels": [{"name": "drum", "volume": 1, "t": 450, "p": "0.8 bar", "z": {"a": 1}}],
                "boundaries": [{"name": "line", "t": 550, "p": "1 bar", "z": {"a": 1}}],
                "valves": [{"name": "in", "from": "line", "to": "drum", "kv": 1},
                           {"name": "out", "from": "drum", "to": "line", "kv": 30}],
            }),
        );
        balanced(&h);
        near(row(&h, "drum.p", 36_000.0), 1e5, 1e-4);
        assert!(h.work.steps + h.work.rejected < 200, "{:?}", h.work);
    }
}
