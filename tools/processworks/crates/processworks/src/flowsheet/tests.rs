//! Flowsheets of simple units whose exact answers are known, solved in every shape a recycle can take.

use super::file::File;
use super::{Flowsheet, Progress, Solution};
use crate::units::Ports;
use crate::{
    Error, Expression, Model, Outcome, Path, Result, Stream, Unit, compounds, flash, numeric,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Random numbers that are the same every time (SplitMix64).
pub(crate) struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Random(seed)
    }

    /// 0 to 1.
    pub fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.unit() * n as f64) as usize
    }
}

/// The units of these tests.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
enum Simple {
    /// All inlets into one stream, without heat, at the lowest pressure.
    Mix {},
    /// `share` of the inlet into the first outlet.
    Split { share: f64 },
    /// This share of each compound (0 if not named) into the first outlet, at the inlet's temperature and pressure.
    Part { shares: BTreeMap<String, f64> },
    /// To a temperature, with a loss of pressure.
    Heat { t: f64, drop: f64 },
    /// Vapour and liquid.
    Drum { t: f64, p: f64 },
    /// This share of benzene and three times as much hydrogen become propane and propane (the masses don't matter).
    Leak { share: f64 },
}

fn parse(kind: &str, settings: Value, _: &dyn Model) -> Result<Box<dyn Unit>> {
    let simple: Simple = serde_json::from_value(json!({ kind: settings }))
        .map_err(|e| Error::input(format!("{kind}: {e}")))?;
    if let Simple::Split { share } = simple
        && !(0.0..=1.0).contains(&share)
    {
        return Err(Error::input("a share is 0 to 1"));
    }
    Ok(Box::new(simple))
}

impl Unit for Simple {
    fn ports(&self) -> Ports {
        match self {
            Simple::Mix {} => Ports {
                inlets: (1, usize::MAX),
                outlets: (1, 1),
            },
            Simple::Heat { .. } | Simple::Leak { .. } => Ports::exactly(1, 1),
            _ => Ports::exactly(1, 2),
        }
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _: usize) -> Result<Outcome> {
        let feed = &inlets[0];
        let stream = |flow: f64, state: &crate::Equilibrium| Stream {
            flow,
            state: state.clone(),
        };
        let outlets = match self {
            Simple::Mix {} => {
                let flow: f64 = inlets.iter().map(|s| s.flow).sum();
                if flow == 0.0 {
                    vec![feed.clone()]
                } else {
                    let mut z = vec![0.0; feed.z().len()];
                    for s in inlets {
                        z.iter_mut()
                            .zip(s.moles())
                            .for_each(|(z, f)| *z += f / flow);
                    }
                    let p = inlets.iter().map(Stream::p).fold(f64::INFINITY, f64::min);
                    let h = inlets.iter().map(Stream::enthalpy).sum::<f64>() / flow;
                    vec![stream(flow, &flash::ph(model, p, h, &z)?)]
                }
            }
            Simple::Split { share } => vec![
                stream(share * feed.flow, &feed.state),
                stream((1.0 - share) * feed.flow, &feed.state),
            ],
            Simple::Part { shares } => {
                let to_first: Vec<f64> = model
                    .compounds()
                    .iter()
                    .map(|c| shares.get(&c.name).copied().unwrap_or(0.0))
                    .collect();
                let part = |share: &dyn Fn(usize) -> f64| {
                    let moles: Vec<f64> = feed
                        .moles()
                        .enumerate()
                        .map(|(i, f)| f * share(i))
                        .collect();
                    let flow: f64 = moles.iter().sum();
                    if flow == 0.0 {
                        return Ok(stream(0.0, &feed.state));
                    }
                    let z: Vec<f64> = moles.iter().map(|f| f / flow).collect();
                    Ok(stream(flow, &flash::tp(model, feed.t(), feed.p(), &z)?))
                };
                vec![part(&|i| to_first[i])?, part(&|i| 1.0 - to_first[i])?]
            }
            Simple::Heat { t, drop } => {
                vec![stream(
                    feed.flow,
                    &flash::tp(model, *t, feed.p() - drop, feed.z())?,
                )]
            }
            Simple::Drum { t, p } => {
                let state = flash::tp(model, *t, *p, feed.z())?;
                let v = state.vapor_fraction();
                let of = |fraction: f64, x: Option<&Vec<f64>>| {
                    let x = x.unwrap_or(&state.z);
                    Ok::<_, Error>(stream(fraction * feed.flow, &flash::tp(model, *t, *p, x)?))
                };
                vec![
                    of(v, state.vapor().map(|v| &v.x))?,
                    of(1.0 - v, state.liquids().next().map(|l| &l.x))?,
                ]
            }
            Simple::Leak { share } => vec![stream(share * feed.flow, &feed.state)],
        };
        let enthalpy = |s: &[Stream]| s.iter().map(Stream::enthalpy).sum::<f64>();
        Ok(Outcome {
            heat: enthalpy(&outlets) - enthalpy(inlets),
            report: [("inlets".into(), inlets.len().into())]
                .into_iter()
                .collect(),
            outlets,
            ..Outcome::default()
        })
    }
}

const GASES: [&str; 3] = ["methane", "propane", "nitrogen"];

fn read(file: &Value) -> Result<Flowsheet> {
    Flowsheet::assemble(&File::read(&file.to_string())?, compounds::find, parse)
}

fn quiet(_: Progress) {}

fn solve(file: &Value) -> Result<Solution> {
    read(file)?.solve(None, &quiet)
}

fn value(solution: &Solution, text: &str) -> f64 {
    solution.value(&Expression::parse(text).unwrap()).unwrap()
}

#[track_caller]
fn near(got: f64, want: f64, relative: f64) {
    assert!(
        (got - want).abs() <= relative * want.abs(),
        "got {got}, want {want}"
    );
}

fn gas_feed(flow: f64) -> Value {
    json!({"t": 300.0, "p": 1e5, "flow": flow,
           "composition": {"methane": 0.6, "propane": 0.3, "nitrogen": 0.1}})
}

/// A flowsheet of `units` random units, joined at random, that has a way in and a way out of every loop.
fn random_sheet(random: &mut Random, units: usize) -> Value {
    // Every unit takes whatever streams are drawn for it, and mixes them first.
    let mut into: Vec<Vec<String>> = vec![Vec::new(); units];
    let mut sheet = serde_json::Map::new();
    for u in 0..units {
        into[u].push(format!("feed{u}"));
        let mut outlets = Vec::new();
        for port in 0..2 {
            let name = format!("s{u}-{port}");
            // The second outlet of every third unit is a product; other streams go anywhere, back or ahead.
            if !(port == 1 && u % 3 == 0) {
                into[random.below(units)].push(name.clone());
            }
            outlets.push(name);
        }
        let settings = if random.unit() < 0.5 {
            json!({"kind": "split", "share": 0.05 + 0.9 * random.unit()})
        } else {
            let shares: BTreeMap<&str, f64> = GASES
                .iter()
                .map(|g| (*g, 0.02 + 0.96 * random.unit()))
                .collect();
            json!({"kind": "part", "shares": shares})
        };
        let mut unit = settings;
        unit["in"] = json!([format!("mixed{u}")]);
        unit["out"] = json!(outlets);
        sheet.insert(format!("unit{u}"), unit);
    }
    let mut feeds = serde_json::Map::new();
    for (u, names) in into.iter().enumerate() {
        feeds.insert(format!("feed{u}"), gas_feed(0.1 + random.unit()));
        sheet.insert(
            format!("mix{u}"),
            json!({"kind": "mix", "in": names, "out": [format!("mixed{u}")]}),
        );
    }
    json!({"compounds": GASES, "model": "pr", "feeds": feeds, "units": sheet})
}

/// The flow of `compound` in every stream, by solving all the balances of a [`random_sheet`] at once.
fn exact(file: &Value, sheet: &Flowsheet, compound: &str) -> Option<Vec<f64>> {
    let names: Vec<&str> = sheet.streams().collect();
    let n = names.len();
    let at = |name: &Value| names.iter().position(|x| name == x).unwrap();
    let (mut a, mut b) = (vec![0.0; n * n], vec![0.0; n]);
    (0..n).for_each(|i| a[i * n + i] = 1.0);
    for (name, feed) in file["feeds"].as_object().unwrap() {
        let share = feed["composition"][compound].as_f64().unwrap();
        b[at(&name.as_str().into())] = share * feed["flow"].as_f64().unwrap();
    }
    for unit in file["units"].as_object().unwrap().values() {
        let list =
            |key: &str| -> Vec<usize> { unit[key].as_array().unwrap().iter().map(at).collect() };
        let share = unit["share"]
            .as_f64()
            .or(unit["shares"][compound].as_f64())
            .unwrap_or(1.0);
        for (out, share) in list("out").into_iter().zip([share, 1.0 - share]) {
            list("in").into_iter().for_each(|i| a[out * n + i] -= share);
        }
    }
    numeric::solve(&mut a, &mut b).then_some(b)
}

#[test]
fn random_recycles_match_the_linear_algebra() {
    let mut random = Random::new(11);
    let (mut solved, mut guessed, mut passes, mut worst) = (0, 0, 0, 0.0f64);
    for round in 0..150 {
        let file = random_sheet(&mut random, 2 + round % 7);
        // Without a way out of some loop it is an error, and there is no answer to compare with.
        let sheet = match read(&file) {
            Ok(sheet) => sheet,
            Err(e) => {
                assert!(e.to_string().contains("nothing leaves"), "{e}");
                continue;
            }
        };
        let solution = sheet
            .solve(None, &quiet)
            .unwrap_or_else(|e| panic!("{round}: {e}\n{file}"));
        solved += 1;
        for l in &solution.loops {
            guessed += l.guessed.len();
            passes += l.passes;
        }
        for compound in GASES {
            let want = exact(&file, &sheet, compound).unwrap();
            for (name, want) in sheet.streams().zip(want) {
                let got = value(&solution, &format!("streams.{name}.flows.{compound}"));
                worst = worst.max((got / want - 1.0).abs());
            }
        }
    }
    println!(
        "{solved} solved, {guessed} streams guessed, {passes} passes, worst error {worst:.1e}"
    );
    assert!(solved > 100 && guessed > 200);
    assert!(worst < 1e-7, "{worst}");
}

/// Feed and recycle mixed, `stay` of the mixture sent back, the rest let out.
fn purge(stay: f64) -> Value {
    json!({
        "compounds": GASES, "model": "pr", "feeds": {"feed": gas_feed(1.0)},
        "units": {
            "mix": {"kind": "mix", "in": ["feed", "back"], "out": ["mixed"]},
            "split": {"kind": "split", "in": ["mixed"], "out": ["back", "purge"], "share": stay},
        },
    })
}

#[test]
fn a_recycle_a_million_times_the_feed_converges() {
    for stay in [0.0, 0.5, 0.999, 0.999_999] {
        let solution = solve(&purge(stay)).unwrap();
        let error = value(&solution, "streams.back.flow") * (1.0 - stay) / stay.max(1e-9) - 1.0;
        println!(
            "{stay}: {} passes, off by {error:.1e}",
            solution.loops[0].passes
        );
        assert!(stay == 0.0 || error.abs() < 1e-6, "{stay}: {error}");
        assert!(solution.loops[0].passes < 40);
        near(value(&solution, "streams.purge.flow"), 1.0, 1e-6);
    }
}

/// Benzene and toluene boil in a drum; the liquid is heated and goes back, but for a bleed.
fn boiler() -> Value {
    json!({
        "compounds": ["benzene", "toluene", "hydrogen"], "model": "pr",
        "feeds": {"feed": {"t": 300.0, "p": 3e5, "flow": 10.0,
                           "composition": {"benzene": 0.5, "toluene": 0.4, "hydrogen": 0.1}}},
        "units": {
            "mix": {"kind": "mix", "in": ["feed", "back"], "out": ["mixed"]},
            "drum": {"kind": "drum", "in": ["mixed"], "out": ["vapor", "liquid"], "t": 365.0, "p": 1.2e5},
            "bleed": {"kind": "split", "in": ["liquid"], "out": ["kept", "heavy"], "share": 0.8},
            "heat": {"kind": "heat", "in": ["kept"], "out": ["back"], "t": 370.0, "drop": 0.0},
        },
    })
}

#[test]
fn a_recycle_that_boils_ends_where_going_round_for_ever_does() {
    let solution = solve(&boiler()).unwrap();
    // The same by hand: each pass starts from what the last one left.
    let sheet = read(&boiler()).unwrap();
    let model = sheet.model();
    let run = |unit: Simple, inlets: &[Stream]| unit.solve(model, inlets, 0).unwrap().outlets;
    let feed = solution.stream("feed").unwrap().clone();
    let mut inlets = vec![feed];
    let mut last = Vec::new();
    for _ in 0..400 {
        let mixed = run(Simple::Mix {}, &inlets);
        last = run(Simple::Drum { t: 365.0, p: 1.2e5 }, &mixed);
        let split = run(Simple::Split { share: 0.8 }, &last[1..]);
        inlets.truncate(1);
        inlets.extend(run(
            Simple::Heat {
                t: 370.0,
                drop: 0.0,
            },
            &split[..1],
        ));
    }
    for (name, want) in [
        ("vapor", &last[0]),
        ("liquid", &last[1]),
        ("back", &inlets[1]),
    ] {
        let got = solution.stream(name).unwrap();
        near(got.flow, want.flow, 1e-7);
        near(got.z()[2], want.z()[2], 1e-7);
        near(got.enthalpy(), want.enthalpy(), 1e-7);
    }
    assert!(solution.loops[0].passes < 25, "{:?}", solution.loops);
    assert!(solution.mass_error < 1e-8 && solution.energy_error < 1e-8);
}

#[test]
fn specs_inside_a_recycle_match_the_algebra() {
    let mut file = purge(0.3);
    file["specs"] = json!([{"vary": "units.split.share", "from": 0, "to": 0.99,
                            "until": "streams.back.flow", "equals": "9 mol/s"}]);
    let solution = solve(&file).unwrap();
    near(solution.varied[0].value, 0.9, 1e-8);
    println!("one spec: {:?}", solution.loops);

    // Two at once: the methane that comes back, and the flow of the feed that makes the purge what it should be.
    file["specs"][0]["until"] = "streams.back.flows.methane".into();
    file["specs"][0]["equals"] = 2.4.into();
    file["specs"].as_array_mut().unwrap().push(
        json!({"vary": "feeds.feed.flow", "from": 0.1, "to": 5, "until": "streams.purge.flow", "equals": 2}),
    );
    let solution = solve(&file).unwrap();
    near(solution.varied[0].value, 2.0 / 3.0, 1e-8);
    near(solution.varied[1].value, 2.0, 1e-8);
    println!("two specs: {:?}", solution.loops);

    // One without any recycle, on a temperature: the drum's vapour is asked for.
    let mut file = boiler();
    file["specs"] = json!([{"vary": "units.drum.t", "from": 340, "to": 385,
                            "until": "streams.heavy.flow", "equals": 1.0}]);
    let solution = solve(&file).unwrap();
    near(value(&solution, "streams.heavy.flow"), 1.0, 1e-8);
    println!("boiling: {:?}", solution.loops);
}

#[test]
fn a_spec_that_cannot_be_met_says_what_can() {
    let mut file = purge(0.3);
    file["specs"] = json!([{"vary": "units.split.share", "from": 0, "to": 0.5,
                            "until": "streams.back.flow", "equals": 9}]);
    let error = solve(&file).unwrap_err().to_string();
    assert!(error.contains("from 0.000000e0 to 1.000000e0"), "{error}");
}

#[test]
fn recycles_without_an_answer_are_explained() {
    let explained = |file: &Value, words: &[&str]| {
        let error = solve(file).unwrap_err().to_string();
        assert!(words.iter().all(|w| error.contains(w)), "{error}");
    };
    // Nitrogen always goes back.
    let mut file = purge(0.5);
    file["units"]["split"] = json!({"kind": "part", "in": ["mixed"], "out": ["back", "out"],
                                    "shares": {"nitrogen": 1.0, "methane": 0.5}});
    explained(&file, &["nitrogen builds up", "mix, split"]);

    let mut file = purge(0.5);
    file["units"]["split"]["out"] = json!(["half", "purge"]);
    file["units"]["pipe"] =
        json!({"kind": "heat", "in": ["half"], "out": ["back"], "t": 300, "drop": 5e3});
    explained(&file, &["pressure of", "falls", "fixed outlet pressure"]);

    let mut file = purge(0.5);
    file["units"]["mix"]["in"] = json!(["back"]);
    explained(&file, &["has no feed"]);

    let file = json!({
        "compounds": GASES, "model": "pr", "feeds": {"feed": gas_feed(1.0)},
        "units": {"mix": {"kind": "mix", "in": ["feed", "back"], "out": ["back"]}},
    });
    explained(&file, &["nothing leaves the loop through mix"]);
}

#[test]
fn a_unit_that_loses_material_is_an_error() {
    let file = json!({
        "compounds": GASES, "model": "pr", "feeds": {"feed": gas_feed(1.0)},
        "units": {"hole": {"kind": "leak", "in": ["feed"], "out": ["left"], "share": 0.999}},
    });
    let error = solve(&file).unwrap_err().to_string();
    assert!(error.starts_with("hole: the balance of methane"), "{error}");
}

#[test]
fn the_number_of_threads_changes_nothing() {
    let mut random = Random::new(23);
    let mut files: Vec<Value> = (0..12).map(|_| random_sheet(&mut random, 9)).collect();
    files.push(boiler());
    let all = |threads: usize| -> Vec<String> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            files
                .iter()
                .map(|f| solve(f).map_or_else(|e| e.to_string(), |s| s.to_json().to_string()))
                .collect()
        })
    };
    let one = all(1);
    assert!(one.iter().filter(|r| r.starts_with('{')).count() > 5);
    for threads in [2, 5, 12, 12] {
        assert_eq!(one, all(threads));
    }
}

#[test]
fn a_solution_near_by_makes_no_difference_to_the_answer() {
    let sheet = read(&boiler()).unwrap();
    let start = sheet.solve(None, &quiet).unwrap();
    let path = Path::parse("units.bleed.share").unwrap();
    let mut amount = sheet.setting(&path).unwrap();
    amount.value = 0.82;
    let changed = sheet.with_setting(&path, &amount).unwrap();
    assert_eq!(
        changed.solve(Some(&start), &quiet).unwrap().to_json(),
        changed.solve(None, &quiet).unwrap().to_json()
    );
    // Nothing changed: nothing is worked out again.
    let same = sheet.solve(Some(&start), &quiet).unwrap();
    assert!(same.loops.is_empty());
    assert_eq!(same.stream("back"), start.stream("back"));
}

#[test]
fn mistakes_in_a_file_are_named_with_what_was_meant() {
    let cases: &[(&str, Value, &[&str])] = &[
        (
            "/units/mix/in/1",
            json!("bak"),
            &["mix", "\"bak\"", "did you mean \"back\"?"],
        ),
        (
            "/units/mix/in/1",
            json!("feed"),
            &["\"feed\" goes to both", "split it first"],
        ),
        ("/units/split/out/1", json!("back"), &["comes out of both"]),
        ("/units/split/out", json!(["back"]), &["split", "2 outlet"]),
        ("/units/split/share", json!("half"), &["split"]),
        ("/units/split/kind", json!(3), &["split", "\"kind\" is 3"]),
        ("/units/split", json!(1), &["split", "object"]),
        ("/model", json!("pro"), &["did you mean \"pr\"?"]),
        (
            "/model",
            json!({"kind": "pr", "pairs": [{"of": ["methan", "propane"], "k": 0.1}]}),
            &["did you mean \"methane\"?"],
        ),
        (
            "/model",
            json!({"kind": "pr", "pears": []}),
            &["pears", "pairs"],
        ),
        ("/compounds/0", json!("propane"), &["are the same"]),
        (
            "/feeds/feed/t",
            json!("80 bar"),
            &["feed", "\"bar\" is not a unit of temperature"],
        ),
        (
            "/feeds/feed/flow",
            json!("1 m3/h"),
            &["feed", "kmol/h", "kg/h"],
        ),
        ("/feeds/feed/flow", json!(-1), &["feed", "flow of -1"]),
        (
            "/feeds/feed/composition/methane",
            json!(0.5),
            &["add up to 0.9"],
        ),
        (
            "/feeds/feed/composition",
            json!({"metane": 1.0}),
            &["did you mean \"methane\"?"],
        ),
        ("/feeds/feed/p", json!(null), &["exactly two"]),
        (
            "/specs",
            json!([{"vary": "units.split.shar", "from": 0, "to": 1, "until": "streams.back.flow", "equals": 1}]),
            &["did you mean \"share\"?"],
        ),
        (
            "/specs",
            json!([{"vary": "units.split.share", "from": 0, "to": 1, "until": "streams.feed.flow", "equals": 1}]),
            &["nothing it changes is connected"],
        ),
        (
            "/specs",
            json!([{"vary": "units.split.share", "from": 0, "to": 1, "until": "streams.back.flw", "equals": 1}]),
            &["did you mean \"flow\"?"],
        ),
        (
            "/specs",
            json!([{"vary": "feeds.feed.t", "from": "20 C", "to": "300 K", "until": "streams.back.t", "equals": 1}]),
            &["same unit"],
        ),
    ];
    for (place, value, words) in cases {
        let mut file = purge(0.5);
        file["specs"] = json!([]);
        *file.pointer_mut(place).unwrap() = value.clone();
        let error = read(&file).map(drop).unwrap_err().to_string();
        assert!(
            words.iter().all(|w| error.contains(w)),
            "{place} {value}: {error}"
        );
    }
    let twice =
        r#"{"compounds": ["methane"], "model": "pr", "feeds": {"a": {"t": 300, "t": 310}}}"#;
    let error = File::read(twice).map(drop).unwrap_err().to_string();
    assert!(
        error.contains("\"t\" is there twice") && error.contains("line 1"),
        "{error}"
    );
    let error = File::read(r#"{"feds": {}}"#)
        .map(drop)
        .unwrap_err()
        .to_string();
    assert!(error.contains("feds") && error.contains("feeds"), "{error}");
}

/// Files broken in every way a slip of the hand (or a hostile one) can break them never panic.
#[test]
fn broken_files_are_errors() {
    let mut seeds = vec![purge(0.5).to_string(), boiler().to_string()];
    let mut with_specs = purge(0.3);
    with_specs["specs"] = json!([{"vary": "units.split.share", "from": 0, "to": 0.9,
        "until": "2 * streams.back.flow + units.split.heat", "equals": 1}]);
    seeds.push(with_specs.to_string());
    let words = [
        "null",
        "-1",
        "1e308",
        "1e-308",
        "0",
        "\"\"",
        "\"rest\"",
        "[]",
        "{}",
        "\"80 C\"",
        "\"back\"",
        "true",
        "\"units.split.share\"",
        "\"feed\"",
        "99999999999999999999",
        "0.01",
        "0.99",
        "1",
        "150",
        "300",
        "360",
        "1e3",
        "3e6",
    ];
    let mut random = Random::new(17);
    let (mut read_fine, mut solved) = (0, 0);
    for round in 0..6000 {
        let mut text = seeds[round % seeds.len()].clone().into_bytes();
        for _ in 0..1 + random.below(3) {
            let at = random.below(text.len());
            match random.below(12).saturating_sub(8) {
                // Another value where there is one.
                0 => {
                    let mut value: Value = match serde_json::from_slice(&text) {
                        Ok(value) => value,
                        Err(_) => continue,
                    };
                    let mut places = Vec::new();
                    leaves(&value, String::new(), &mut places);
                    if places.is_empty() {
                        continue;
                    }
                    let place = &places[random.below(places.len())];
                    if let Ok(word) = serde_json::from_str(words[random.below(words.len())]) {
                        *value.pointer_mut(place).unwrap() = word;
                    }
                    text = value.to_string().into_bytes();
                }
                1 => text[at] = b"{}[]\",:0.-e\\ \xff"[random.below(14)],
                2 => {
                    text.remove(at);
                }
                _ => {
                    let end = (at + 1 + random.below(40)).min(text.len());
                    let part = text[at..end].to_vec();
                    text.splice(at..at, part);
                }
            }
        }
        let text = String::from_utf8_lossy(&text);
        let Ok(sheet) =
            File::read(&text).and_then(|f| Flowsheet::assemble(&f, compounds::find, parse))
        else {
            continue;
        };
        read_fine += 1;
        if let Ok(solution) = sheet.solve(None, &quiet) {
            solved += 1;
            // JSON has no NaN: one would show up as a null.
            let (json, mut places) = (solution.to_json(), Vec::new());
            leaves(&json, String::new(), &mut places);
            for place in places
                .iter()
                .filter(|p| json.pointer(p).is_none_or(Value::is_null))
            {
                assert!(
                    place.ends_with("/from") || place.ends_with("/to"),
                    "{place}: {text}"
                );
            }
        }
    }
    println!("{read_fine} still made sense, {solved} of them have a solution");
    assert!(solved > 100 && solved < read_fine);
    for text in ["", "[", &"[".repeat(100_000), &"{\"a\":".repeat(100_000)] {
        assert!(File::read(text).is_err());
    }
}

/// The JSON pointers of everything in `value` that is not an object or list.
fn leaves(value: &Value, at: String, into: &mut Vec<String>) {
    match value {
        Value::Object(o) => o
            .iter()
            .for_each(|(k, v)| leaves(v, format!("{at}/{k}"), into)),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, v)| leaves(v, format!("{at}/{i}"), into)),
        _ => into.push(at),
    }
}

#[test]
fn a_recycle_starts_from_what_the_file_guesses() {
    let plain = solve(&purge(0.9)).unwrap();
    let mut file = purge(0.9);
    let guess = |flow: f64| {
        let mut stream = gas_feed(flow);
        stream["p"] = json!("1 bar");
        stream
    };
    // Whichever stream of the recycle it is for, the answer is the same, and a good guess takes less to get there.
    for (name, flow) in [("back", 9.0), ("mixed", 10.0)] {
        file["guesses"] = json!({name: guess(flow)});
        let solution = solve(&file).unwrap();
        assert_eq!(solution.loops[0].guessed, [name]);
        assert!(solution.loops[0].passes < plain.loops[0].passes);
        near(value(&solution, "streams.back.flow"), 9.0, 1e-6);
    }
    // A bad one does no harm.
    file["guesses"] = json!({"back": guess(1e6)});
    near(
        value(&solve(&file).unwrap(), "streams.back.flow"),
        9.0,
        1e-6,
    );
    for (name, why) in [("purge", "not part of a recycle"), ("bcak", "did you mean")] {
        file["guesses"] = json!({name: guess(1.0)});
        let error = read(&file).map(drop).unwrap_err().to_string();
        assert!(error.contains(why) && error.contains(name), "{error}");
    }
}
