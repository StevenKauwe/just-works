//! Sweeps and optima whose answers are known by algebra.

use processworks::study::{Goal, Sweep, Vary, grid, one_at_a_time, optimize};
use processworks::{Condition, Expression, Flowsheet};
use serde_json::json;

/// One mole a second of a gas joined by what goes round: `r` of all that passes the splitter.
fn round() -> Flowsheet {
    let file = json!({
        "compounds": ["methane", "propane"], "model": "pr",
        "feeds": {"feed": {"t": 300, "p": "1 bar", "flow": 1, "composition": {"methane": 0.7, "propane": "rest"}}},
        "units": {
            "mixer": {"kind": "mixer", "in": ["feed", "back"], "out": ["mixed"]},
            "splitter": {"kind": "splitter", "in": ["mixed"], "out": ["back", "out"], "ratios": [0.2]},
            "heater": {"kind": "heater", "in": ["out"], "out": ["hot"], "outlet-temperature": "350 K"},
        },
    });
    Flowsheet::parse(&file.to_string()).unwrap()
}

fn drum() -> Flowsheet {
    let text = include_str!("../../../examples/starter.json");
    let mut file: serde_json::Value = serde_json::from_str(text).unwrap();
    file["specs"] = json!([]);
    Flowsheet::parse(&file.to_string()).unwrap()
}

fn expression(text: &str) -> Expression {
    Expression::parse(text).unwrap()
}

fn least(text: &str) -> Goal {
    Goal::Minimize(expression(text))
}

fn conditions(texts: &[&str]) -> Vec<Condition> {
    texts.iter().map(|t| Condition::parse(t).unwrap()).collect()
}

#[track_caller]
fn near(got: f64, want: f64, by: f64) {
    assert!((got - want).abs() <= by, "got {got}, want {want}");
}

const BACK: &str = "units.splitter.ratios.0=0..0.9";

#[test]
fn a_grid_matches_the_algebra_on_any_number_of_threads() {
    let vary = [
        Vary::parse("units.splitter.ratios.0=0..0.9:4").unwrap(),
        Vary::parse("feeds.feed.flow=2 mol/s,5 mol/s,-1 mol/s").unwrap(),
    ];
    let show = [
        expression("streams.back.flow"),
        expression("streams.hot.flows.propane"),
    ];
    let run = |threads: usize| -> Sweep {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| grid(&round(), &vary, &show, &|_, _| ()).unwrap())
    };
    let sweep = run(1);
    assert_eq!(sweep.rows.len(), 12);
    for row in &sweep.rows {
        let (r, flow) = (row.settings[0].value, row.settings[1].value);
        match &row.values {
            Ok(values) => {
                near(values[0], flow * r / (1.0 - r), 1e-6 * flow);
                near(values[1], 0.3 * flow, 1e-7 * flow);
            }
            Err(e) => assert!(flow < 0.0 && e.to_string().contains("flow of -1"), "{e}"),
        }
    }
    let same = sweep.to_json().to_string();
    assert!(
        same.contains("\"0.6\"") && same.contains("\"5 mol/s\""),
        "{same}"
    );
    for threads in [3, 12] {
        assert_eq!(run(threads).to_json().to_string(), same);
    }
}

#[test]
fn what_matters_most_comes_first() {
    let vary = [
        Vary::parse("units.splitter.ratios.0=0.1,0.3").unwrap(),
        Vary::parse("units.heater.outlet-temperature=340 K..400 K:3").unwrap(),
        Vary::parse("feeds.feed.flow=0.5,1.5").unwrap(),
    ];
    let show = [expression("streams.hot.t"), expression("streams.back.flow")];
    let sweep = one_at_a_time(&round(), &vary, &show, &|_, _| ()).unwrap();
    assert_eq!(sweep.rows.len(), 7);
    let order = |e: usize| {
        sweep.ranking[e]
            .iter()
            .map(|i| i.setting)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(0)[0], 1);
    // Nothing else moves the temperature at all.
    assert!(sweep.ranking[0][1..].iter().all(|i| i.least == i.most));
    // b = f r/(1 − r) around f = 1 and r = 0.2: the share moves it by 0.3175, the feed by 0.25.
    assert_eq!(order(1), [0, 2, 1]);
    near(
        sweep.ranking[1][0].most - sweep.ranking[1][0].least,
        0.3 / 0.7 - 0.1 / 0.9,
        1e-7,
    );
    near(
        sweep.ranking[1][1].most - sweep.ranking[1][1].least,
        0.25,
        1e-7,
    );
}

#[test]
fn a_mistake_is_found_before_anything_is_solved() {
    let show = [expression("streams.back.flow")];
    let ask = |vary: &str| {
        let vary = Vary::parse(vary)?;
        grid(&round(), &[vary], &show, &|_, _| panic!("solved something"))
    };
    for (vary, words) in [
        ("units.spliter.ratios.0=0,1", "did you mean \"splitter\"?"),
        ("units.splitter.ratios.7=0,1", "no \"7\""),
        ("units.splitter.ratios.0=0..1", "say how many values"),
        ("units.splitter.ratios.0=0..1:1", "values from 2 to"),
        ("feeds.feed.t=20 C..300 K:3", "same unit"),
        ("feeds.feed.t", "write a setting"),
    ] {
        let error = ask(vary).unwrap_err().to_string();
        assert!(error.contains(words), "{vary}: {error}");
    }
}

#[test]
fn a_setting_that_a_spec_changes_cannot_be_swept() {
    let mut file: serde_json::Value =
        serde_json::from_str(include_str!("../../../examples/starter.json")).unwrap();
    let vary = [Vary::parse("units.drum.temperature=85 C..105 C:9").unwrap()];
    let show = [expression("streams.vapor.flow")];
    let sweep = |file: &serde_json::Value| {
        let sheet = processworks::Flowsheet::parse(&file.to_string()).unwrap();
        grid(&sheet, &vary, &show, &|_, _| ())
    };
    let error = sweep(&file).unwrap_err().to_string();
    assert!(error.contains("changed by the spec"), "{error}");
    file["specs"] = serde_json::json!([]);
    assert!(sweep(&file).unwrap().rows.iter().all(|r| r.values.is_ok()));
}

/// b + 4/(1 + b), with b = r/(1 − r) going round, is least (3) at b = 1, r = 0.5.
#[test]
fn optima_match_the_algebra() {
    let goal = "streams.back.flow + 4 / (1 + streams.back.flow)";
    let best = optimize(&round(), &[BACK], least(goal), &[], &|_| ()).unwrap();
    println!("solved {} times", best.solved);
    near(best.value, 3.0, 1e-7);
    near(best.settings[0].value, 0.5, 1e-4);

    // Kept at b ≥ 2: 2 + 4/3 at r = 2/3.
    let kept = conditions(&["streams.back.flow >= 2"]);
    let best = optimize(&round(), &[BACK], least(goal), &kept, &|_| ()).unwrap();
    near(best.value, 10.0 / 3.0, 1e-6);
    near(best.settings[0].value, 2.0 / 3.0, 1e-6);

    // As much as goes round while no more than 3 mol/s come out, with the feed free too: f = 3, r at its end.
    let vary = [BACK, "feeds.feed.flow=0.5..9"];
    let goal = Goal::Maximize(expression("streams.back.flow"));
    let best = optimize(
        &round(),
        &vary,
        goal,
        &conditions(&["streams.hot.flow <= 3"]),
        &|_| (),
    )
    .unwrap();
    near(best.value, 27.0, 1e-4);

    let never = conditions(&["streams.hot.flow = 2"]);
    let error = optimize(
        &round(),
        &[BACK],
        least("streams.back.flow"),
        &never,
        &|_| (),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("\"streams.hot.flow = 2\" comes closest"),
        "{error}"
    );
}

/// The most vapour that still holds 60 % benzene is what the drum gives at the temperature a spec finds for 60 %.
#[test]
fn an_optimum_at_a_limit_is_where_a_spec_for_that_limit_leads() {
    let best = optimize(
        &drum(),
        &["units.drum.temperature=88 C..104 C"],
        Goal::Maximize(expression("streams.vapor.flow")),
        &conditions(&["streams.vapor.z.benzene >= 0.6"]),
        &|_| (),
    )
    .unwrap();
    let mut file: serde_json::Value =
        serde_json::from_str(include_str!("../../../examples/starter.json")).unwrap();
    file["specs"][0]["until"] = "streams.vapor.z.benzene".into();
    file["specs"][0]["equals"] = 0.6.into();
    let spec = Flowsheet::parse(&file.to_string())
        .unwrap()
        .solve(None, &|_| ())
        .unwrap();
    near(best.value, spec.stream("vapor").unwrap().flow, 1e-4);
    near(
        best.solution.stream("vapor").unwrap().t(),
        spec.stream("vapor").unwrap().t(),
        1e-5,
    );
}

#[test]
fn a_study_that_can_say_nothing_is_an_error() {
    let sheet = Flowsheet::parse(include_str!("../../../examples/starter.json")).unwrap();
    // The spec sets this one already, so every row would fail alike.
    let vary = [Vary::parse("units.drum.temperature=90 C,95 C").unwrap()];
    let show = [Expression::parse("streams.vapor.flow").unwrap()];
    let error = grid(&sheet, &vary, &show, &|_, _| ()).unwrap_err();
    assert!(error.to_string().contains("changed by the spec"), "{error}");
    // What leaves at the bottom follows from the feed and the vapour, whatever goes round.
    let goal = Goal::Minimize(Expression::parse("streams.bottoms.flow").unwrap());
    let vary = ["units.splitter.ratios.0=0..0.8"];
    let error = optimize(&sheet, &vary, goal, &[], &|_| ()).unwrap_err();
    assert!(
        error.to_string().contains("whatever the settings"),
        "{error}"
    );
}

/// Where the search creeps along an edge without coming to an end, it says how far it came.
#[test]
fn a_search_without_an_end_says_what_it_found() {
    let state = |flow: f64, compound: &str| json!({"t": 300, "p": 1e5, "flow": flow, "composition": {compound: 1}});
    let file = json!({
        "compounds": ["benzene", "toluene"], "model": "ideal",
        "feeds": {"a": state(0.3, "benzene"), "b": state(0.6, "toluene")},
        "units": {"mixer": {"kind": "mixer", "in": ["a", "b"], "out": ["mixed"]}},
    });
    let error = optimize(
        &Flowsheet::parse(&file.to_string()).unwrap(),
        &["feeds.a.flow=0.05..2", "feeds.b.flow=0.05..2"],
        least("max(streams.a.flow + streams.b.flow, 3 * streams.a.flow - 2 * streams.b.flow + 1)"),
        &[],
        &|_| (),
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("feeds.a.flow = ") && error.contains("the best it saw"),
        "{error}"
    );
}

/// Each row is what the file solved with those settings gives, to the last digit and with the same errors: not what
/// comes of starting from its neighbour.
#[test]
fn rows_are_what_single_runs_give() {
    let file = json!({
        "compounds": ["propane", "butane"], "model": "pr",
        "feeds": {"feed": {"t": 300, "p": 1e6, "flow": 1, "composition": {"propane": 0.5, "butane": 0.5}}},
        "units": {
            "mix": {"kind": "mixer", "in": ["feed", "back"], "out": ["all"], "outlet-pressure": 8e5},
            "drum": {"kind": "flash", "in": ["all"], "out": ["vapor", "liquid"], "temperature": 325, "pressure-drop": 0},
            "split": {"kind": "splitter", "in": ["liquid"], "out": ["round", "product"], "ratios": [0.5]},
            "valve": {"kind": "valve", "in": ["round"], "out": ["back"], "pressure-drop": 0},
        },
    });
    let sheet = Flowsheet::parse(&file.to_string()).unwrap();
    let vary = [Vary::parse("feeds.feed.p=5e5..3e6:11").unwrap()];
    let show = [
        expression("streams.vapor.flow"),
        expression("streams.all.p"),
    ];
    let sweep = grid(&sheet, &vary, &show, &|_, _| ()).unwrap();
    let mut failed = 0;
    for row in &sweep.rows {
        let alone = sheet
            .with_setting(&vary[0].path, &row.settings[0])
            .and_then(|sheet| sheet.solve(None, &|_| ()))
            .and_then(|s| {
                show.iter()
                    .map(|e| s.value(e))
                    .collect::<Result<Vec<_>, _>>()
            });
        failed += usize::from(alone.is_err());
        assert_eq!(row.values, alone);
    }
    assert!(failed > 0 && failed < 11, "{failed}");
}
