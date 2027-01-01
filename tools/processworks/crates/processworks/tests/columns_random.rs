//! Random columns of every kind. Each is solved for a reflux and a distillate, and then asked, in other words, for what
//! it does: that is certainly possible, so a column that can't be found is the solver's fault.
//!
//! `COLUMNS` sets how many to try and `COLUMNS_FROM` which is the first; `COLUMN` picks one.

use processworks::units::{Outcome, Stream, parse};
use processworks::{Model, Result, compounds, flash, models};
use rayon::prelude::*;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Instant;

/// A small generator, so that the columns are the same everywhere.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }

    fn log(&mut self, low: f64, high: f64) -> f64 {
        self.between(low.ln(), high.ln()).exp()
    }

    fn whole(&mut self, low: usize, high: usize) -> usize {
        low + (self.next() * (high - low + 1) as f64) as usize
    }

    fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.whole(0, of.len() - 1)]
    }
}

struct Case {
    kind: &'static str,
    model: Arc<dyn Model>,
    names: Vec<&'static str>,
    settings: Value,
    inlets: Vec<Stream>,
}

fn model(kind: &str, names: &[&str]) -> Arc<dyn Model> {
    let found = names.iter().map(|n| compounds::find(n).unwrap()).collect();
    models::build(kind, found, Map::new()).unwrap()
}

const ALKANES: [&str; 10] = [
    "methane",
    "ethane",
    "propane",
    "isobutane",
    "butane",
    "pentane",
    "hexane",
    "heptane",
    "octane",
    "decane",
];

fn some(r: &mut Random, of: &[&'static str], share: f64) -> Vec<&'static str> {
    loop {
        let names: Vec<_> = of.iter().copied().filter(|_| r.next() < share).collect();
        if names.len() > 1 {
            return names;
        }
    }
}

fn mixture(r: &mut Random, n: usize, least: f64) -> Vec<f64> {
    let z: Vec<f64> = (0..n).map(|_| r.between(least, 1.0)).collect();
    let sum: f64 = z.iter().sum();
    z.iter().map(|z| z / sum).collect()
}

/// A feed with a share `q` of vapour.
fn feed(r: &mut Random, m: &dyn Model, p: f64, q: f64) -> Option<Stream> {
    let z = mixture(r, m.compounds().len(), 0.02);
    let state = flash::pv(m, p, q, &z).ok()?;
    let flow = r.between(20.0, 100.0);
    Some(Stream { flow, state })
}

/// With a condenser and a reboiler, for a reflux well above what the vapour in the feeds asks for.
fn whole(
    r: &mut Random,
    m: &dyn Model,
    p: f64,
    stages: (usize, usize),
    much: (f64, f64),
) -> Option<(Value, Vec<Stream>)> {
    let n = r.whole(stages.0, stages.1);
    let (mut inlets, mut feeds, mut vapor) = (Vec::new(), Vec::new(), 0.0);
    for _ in 0..r.whole(1, 2) {
        let q = if r.next() < 0.3 { 0.0 } else { r.next() };
        let s = feed(r, m, p, q)?;
        vapor += q * s.flow;
        inlets.push(s);
        feeds.push(r.whole(2, n - 1));
    }
    let flow: f64 = inlets.iter().map(|s| s.flow).sum();
    let d = flow * r.between(0.1, 0.8);
    let reflux = ((vapor + 0.2 * flow) / d - 1.0).max(0.0) + r.log(much.0, much.1);
    let total = r.next() < 0.6;
    let mut settings = json!({"stages": n, "feeds": feeds, "pressure": p, "bottom-pressure": p + r.between(0.0, 3e4),
        "condenser": if total {"total"} else {"partial"}, "split-feeds": r.next() < 0.5,
        "efficiency": if r.next() < 0.5 {1.0} else {r.between(0.4, 1.0)},
        "specs": [{"reflux-ratio": reflux}, {"distillate": d}]});
    if r.next() < 0.35 {
        let mut draws = Vec::new();
        if !total && r.next() < 0.5 {
            draws.push(json!({"stage": 1, "phase": "liquid", "flow": r.between(0.02, 0.3) * d}));
        }
        let phase = if r.next() < 0.5 { "liquid" } else { "vapor" };
        draws.push(json!({"stage": r.whole(2, n - 1), "phase": phase, "flow": r.between(0.02, 0.1) * flow}));
        settings["draws"] = json!(draws);
    }
    Some((settings, inlets))
}

fn case(seed: u64) -> Option<Case> {
    let r = &mut Random((seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let make = |kind, model: Arc<dyn Model>, names, (settings, inlets)| Case {
        kind,
        model,
        names,
        settings,
        inlets,
    };
    Some(match seed % 8 {
        0 => {
            let names = some(r, &ALKANES[1..], 0.4);
            let m = model("pr", &names);
            let p = r.between(1e5, 1.2e6);
            let built = whole(r, &*m, p, (4, 60), (0.2, 20.0))?;
            make("everyday", m, names, built)
        }
        1 => {
            // Vapour in at the bottom, a condenser at the top.
            let names = some(r, &ALKANES[2..], 0.4);
            let m = model("pr", &names);
            let (p, n) = (r.between(1e5, 1e6), r.whole(3, 40));
            let q = r.between(0.7, 1.0);
            let s = feed(r, &*m, p, q)?;
            let total = r.next() < 0.5;
            let settings = json!({"stages": n, "feeds": [n], "pressure": p, "reboiler": false,
                "condenser": if total {"total"} else {"partial"}, "specs": [{"distillate": s.flow * q * r.between(0.05, 0.95)}]});
            make("condenser only", m, names, (settings, vec![s]))
        }
        2 => {
            let names = some(r, &ALKANES[2..], 0.4);
            let m = model("pr", &names);
            let (p, n) = (r.between(1e5, 1e6), r.whole(3, 40));
            let q = r.between(0.0, 0.3);
            let s = feed(r, &*m, p, q)?;
            let settings = json!({"stages": n, "feeds": [1], "pressure": p, "condenser": "none",
                "specs": [{"bottoms": s.flow * (1.0 - q) * r.between(0.05, 0.95)}]});
            make("reboiler only", m, names, (settings, vec![s]))
        }
        3 => {
            // Oil down against gas, sometimes hardly any of it; or gas up through a liquid it strips.
            let names = vec![
                "methane", "ethane", "propane", "butane", "hexane", "dodecane",
            ];
            let m = model("pr", &names);
            let (p, n) = (r.log(2e5, 5e6), r.whole(2, 40));
            let stream = |z: [f64; 6], t: f64, flow: f64| {
                let sum: f64 = z.iter().sum();
                Some(Stream {
                    flow,
                    state: flash::tp(&*m, t, p, &z.map(|z| z / sum)).ok()?,
                })
            };
            let gas = [
                0.8,
                r.between(0.0, 0.1),
                r.between(0.0, 0.1),
                r.between(0.0, 0.05),
                r.between(0.0, 0.02),
                0.0,
            ];
            let oil = [
                0.0,
                0.0,
                r.between(0.0, 0.05),
                r.between(0.0, 0.05),
                r.between(0.0, 0.05),
                1.0,
            ];
            let inlets = vec![
                stream(oil, r.between(270.0, 330.0), 100.0 * r.log(3e-3, 3.0))?,
                stream(gas, r.between(270.0, 370.0), 100.0)?,
            ];
            let settings = json!({"stages": n, "feeds": [1, n], "pressure": p, "condenser": "none", "reboiler": false});
            make("absorber", m, names, (settings, inlets))
        }
        4 => {
            let names = r
                .one(&[
                    ["benzene", "toluene"],
                    ["propylene", "propane"],
                    ["isobutane", "butane"],
                    ["ethylbenzene", "styrene"],
                    ["toluene", "p-xylene"],
                ])
                .to_vec();
            let m = model("pr", &names);
            let p = if names[0].contains("benz") || names[0] == "toluene" {
                r.log(1e4, 2e5)
            } else {
                r.between(5e5, 1.6e6)
            };
            let built = whole(r, &*m, p, (30, 120), (3.0, 30.0))?;
            make("many stages", m, names, built)
        }
        5 => {
            let names = r
                .one(&[
                    vec!["ethanol", "water"],
                    vec!["methanol", "water"],
                    vec!["acetone", "methanol"],
                    vec!["methanol", "ethanol", "water"],
                    vec!["acetone", "methanol", "water"],
                    vec!["ethanol", "benzene"],
                    vec!["acetone", "chloroform"],
                    vec!["2-propanol", "water"],
                    vec!["ethyl acetate", "ethanol"],
                ])
                .clone();
            let kind = *r.one(&["nrtl", "wilson"]);
            let found = names.iter().map(|n| compounds::find(n).unwrap()).collect();
            let m = models::build(kind, found, Map::new()).ok()?;
            let p = r.between(5e4, 4e5);
            let built = whole(r, &*m, p, (5, 60), (0.3, 20.0))?;
            make("azeotropes", m, names, built)
        }
        6 => {
            let mut names = some(r, &["hydrogen", "methane", "ethane"], 0.6);
            names.extend(some(r, &ALKANES[4..], 0.4));
            let m = model("pr", &names);
            let p = r.between(2e5, 2e6);
            let mut built = whole(r, &*m, p, (4, 40), (0.2, 10.0))?;
            // Nothing condenses hydrogen here.
            built.0["condenser"] = json!("partial");
            make("wide boiling", m, names, built)
        }
        _ => {
            let (names, high): (&[&str], f64) = *r.one(&[
                (&["methane", "ethane", "propane"][..], 4e6),
                (&["ethylene", "ethane", "propane"][..], 3.8e6),
                (&["propane", "isobutane", "butane"][..], 3.3e6),
                (&["ethane", "propane", "butane", "pentane"][..], 3.8e6),
            ]);
            let m = model("pr", names);
            let p = high * r.between(0.75, 1.0);
            let built = whole(r, &*m, p, (6, 40), (0.5, 10.0))?;
            make("near critical", m, names.to_vec(), built)
        }
    })
}

fn solve(c: &Case, settings: Value) -> Result<Outcome> {
    let unit = parse("column", settings, &*c.model)?;
    unit.solve(&*c.model, &c.inlets, unit.ports().outlets.0)
}

/// The largest imbalance of the whole column: compound by compound, and of the energy against what the feeds would take
/// to boil.
fn imbalance(out: &Outcome, inlets: &[Stream]) -> f64 {
    let sum =
        |streams: &[Stream], i: usize| -> f64 { streams.iter().map(|s| s.flow * s.z()[i]).sum() };
    let mut worst = 0.0f64;
    for i in 0..inlets[0].z().len() {
        let (a, b) = (sum(inlets, i), sum(&out.outlets, i));
        worst = worst.max((a - b).abs() / a.max(1e-300));
    }
    let heat = |streams: &[Stream]| -> f64 { streams.iter().map(Stream::enthalpy).sum() };
    let flow: f64 = inlets.iter().map(|s| s.flow).sum();
    worst.max((heat(inlets) + out.heat + out.work - heat(&out.outlets)).abs() / (flow * 3e4))
}

/// What a solved column does, as a specification of `kind`, and that on a scale of its own.
fn does(c: &Case, o: &Outcome, kind: usize, i: usize, stage: usize) -> Option<(f64, Value)> {
    let logit = |x: f64| (x / (1.0 - x)).ln();
    let get = |name: &str| o.report.get(name).and_then(Value::as_f64);
    let name = &c.model.compounds()[i].name;
    let fed: f64 = c.inlets.iter().map(|s| s.flow * s.z()[i]).sum();
    let share = |k: usize| o.outlets.get(k).map(|s| s.z()[i]);
    let gone = |k: usize| o.outlets.get(k).map(|s| s.z()[i] * s.flow / fed);
    let place = |k: usize| {
        [
            "distillate".into(),
            "bottoms".into(),
            json!({"draw": k.max(2) - 1}),
        ][k.min(2)]
        .clone()
    };
    Some(match kind {
        0 => (
            get("reflux_ratio")?.ln(),
            json!({"reflux-ratio": get("reflux_ratio")?}),
        ),
        1 => (
            get("boilup_ratio")?.ln(),
            json!({"boilup-ratio": get("boilup_ratio")?}),
        ),
        2 => (
            (-get("condenser_duty_w")?).ln(),
            json!({"condenser-duty": get("condenser_duty_w")?}),
        ),
        3 => (
            get("reboiler_duty_w")?.ln(),
            json!({"reboiler-duty": get("reboiler_duty_w")?}),
        ),
        4 | 5 | 10 => {
            let k = [0, 1, 2][if kind == 10 { 2 } else { kind - 4 }];
            (
                logit(share(k)?),
                json!({"purity": {"compound": name, "in": place(k), "value": share(k)?}}),
            )
        }
        6 | 7 => {
            let k = kind - 6;
            (
                logit(gone(k)?),
                json!({"recovery": {"compound": name, "in": place(k), "value": gone(k)?}}),
            )
        }
        8 => {
            let t = o.report["stage_t_k"][stage - 1].as_f64()?;
            (
                t.ln() * 10.0,
                json!({"temperature": {"stage": stage, "value": t}}),
            )
        }
        9 => (
            o.outlets[0].flow.ln(),
            json!({"distillate": o.outlets[0].flow}),
        ),
        _ => (
            o.outlets[1].flow.ln(),
            json!({"bottoms": o.outlets[1].flow}),
        ),
    })
}

/// What was tried, what failed, and the time it took.
#[derive(Default, Clone, Copy)]
struct Count {
    tried: [usize; 2],
    failed: [usize; 2],
    /// Another column than the one it came from does what was asked, too; and `near` didn't lead back to it.
    other: usize,
    lost: usize,
    worst: f64,
    seconds: f64,
}

/// Whether two columns are the same one, by all that leaves them.
fn same(a: &Outcome, b: &Outcome) -> bool {
    let flow: f64 = a.outlets.iter().map(|s| s.flow).sum();
    a.outlets.iter().zip(&b.outlets).all(|(a, b)| {
        let mut parts = a.z().iter().zip(b.z());
        parts.all(|(x, y)| (a.flow * x - b.flow * y).abs() < 1e-4 * flow)
    })
}

fn run(seed: u64) -> Option<(&'static str, Count)> {
    let c = case(seed)?;
    let r = &mut Random((seed + 7).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut count = Count {
        tried: [1, 0],
        ..Count::default()
    };
    let begin = Instant::now();
    let base = solve(&c, c.settings.clone());
    count.seconds += begin.elapsed().as_secs_f64();
    let base = match base {
        Ok(o) => o,
        Err(e) => {
            count.failed[0] = 1;
            let q: Vec<_> = c
                .inlets
                .iter()
                .map(|s| (s.flow, s.t(), s.state.vapor_fraction()))
                .collect();
            println!(
                "base {seed} {}: {:?} {} vapour {q:.2?}: {e}",
                c.kind, c.names, c.settings
            );
            return Some((c.kind, count));
        }
    };
    count.worst = imbalance(&base, &c.inlets);
    let n = c.settings["stages"].as_u64()? as usize;
    let wanted = c.settings["specs"].as_array().map_or(0, Vec::len);
    if wanted == 0 {
        return Some((c.kind, count));
    }
    // How its values answer to a little more of each specification says which of them pin the column down.
    let mut nudged = Vec::new();
    for k in 0..wanted {
        let mut s = c.settings.clone();
        for x in s["specs"][k].as_object_mut()?.values_mut() {
            *x = json!(x.as_f64()? * 1.01);
        }
        match solve(&c, s) {
            Ok(o) => nudged.push(o),
            Err(e) => {
                println!("beside {seed} {}: {k} {e}", c.kind);
                return Some((c.kind, count));
            }
        }
    }
    for _ in 0..2 {
        let mut specs: Vec<(Value, Vec<f64>)> = Vec::new();
        for _ in 0..50 {
            let (i, stage, kind) = (r.whole(0, c.names.len() - 1), r.whole(1, n), r.whole(0, 11));
            let Some((at, words)) = does(&c, &base, kind, i, stage) else {
                continue;
            };
            let by: Vec<f64> = nudged
                .iter()
                .filter_map(|o| Some((does(&c, o, kind, i, stage)?.0 - at) / 0.01))
                .collect();
            // A share this close to all or nothing is noise.
            if by.len() < wanted
                || !by.iter().all(|b| b.is_finite())
                || (matches!(kind, 4..=7 | 10) && at.abs() > 14.0)
            {
                continue;
            }
            // The least change of the values that a change of the column by its own size makes.
            let firm = match specs.first() {
                None if wanted == 1 => by[0].abs(),
                None => 1.0,
                Some((_, first)) => {
                    (first[0] * by[1] - first[1] * by[0]).abs()
                        / first[0].hypot(first[1]).max(by[0].hypot(by[1]))
                }
            };
            if firm < 0.1 {
                continue;
            }
            specs.push((words, by));
            if specs.len() == wanted {
                break;
            }
        }
        if specs.len() < wanted {
            continue;
        }
        let mut again = c.settings.clone();
        again["specs"] = specs.into_iter().map(|s| s.0).collect();
        count.tried[1] += 1;
        let begin = Instant::now();
        let out = solve(&c, again.clone());
        count.seconds += begin.elapsed().as_secs_f64();
        match out {
            Ok(o) => {
                count.worst = count.worst.max(imbalance(&o, &c.inlets));
                if !same(&o, &base) {
                    count.other += 1;
                    let twice = solve(&c, again.clone()).unwrap();
                    assert_eq!(
                        o.report, twice.report,
                        "{seed}: not the same column every time"
                    );
                    let get = |name: &str| base.report.get(name).cloned();
                    let reflux = get("reflux_ratio").filter(|_| wanted == 2);
                    if wanted == 1 || reflux.is_some() {
                        again["near"] = json!({"distillate": base.outlets[0].flow});
                        if let Some(reflux) = reflux {
                            again["near"]["reflux-ratio"] = reflux;
                        }
                        if !solve(&c, again.clone()).is_ok_and(|o| same(&o, &base)) {
                            count.lost += 1;
                            println!("lost {seed} {}: {}", c.kind, again);
                        }
                    }
                }
            }
            Err(e) => {
                count.failed[1] += 1;
                println!(
                    "again {seed} {}: {:?} {} for {}: {e}",
                    c.kind, c.names, c.settings, again["specs"]
                );
            }
        }
    }
    Some((c.kind, count))
}

#[test]
fn columns_do_again_what_they_did() {
    let number = |name: &str| std::env::var(name).ok().map(|v| v.parse::<u64>().unwrap());
    let seeds = match number("COLUMN") {
        Some(one) => one..one + 1,
        None => {
            let from = number("COLUMNS_FROM").unwrap_or(0);
            from..from + number("COLUMNS").unwrap_or(120)
        }
    };
    let done: Vec<_> = seeds.into_par_iter().filter_map(run).collect();
    let mut kinds: std::collections::BTreeMap<&str, Count> = Default::default();
    for (kind, c) in done {
        let all = kinds.entry(kind).or_default();
        for k in 0..2 {
            all.tried[k] += c.tried[k];
            all.failed[k] += c.failed[k];
        }
        all.other += c.other;
        all.lost += c.lost;
        all.worst = all.worst.max(c.worst);
        all.seconds += c.seconds;
    }
    for (kind, c) in &kinds {
        println!(
            "{kind}: failed {:?} of {:?}, {} others, {} not found by near, worst balance {:.1e}, {:.1} s",
            c.failed, c.tried, c.other, c.lost, c.worst, c.seconds
        );
    }
    let worst = kinds.values().fold(0.0, |m: f64, c| m.max(c.worst));
    assert!(worst < 1e-9, "a balance is off by {worst:e}");
    let failed: usize = kinds.values().map(|c| c.failed[1]).sum();
    let tried: usize = kinds.values().map(|c| c.tried[1]).sum();
    let count = |of: fn(&Count) -> usize| kinds.values().map(of).sum::<usize>();
    let (lost, other) = (count(|c| c.lost), count(|c| c.other));
    assert!(
        lost <= other / 50,
        "near led back to all but {lost} of {other}"
    );
    // Of thousands a few are still not found; of the first hundreds none.
    assert!(
        failed <= tried / 1000,
        "{failed} of {tried} columns that can be were not found"
    );
}
