//! Each lint rule on a program that breaks it and one that doesn't.

use brushworks_program::{Focus, Program, Report, lint};

fn run(passes: &str, focus: Option<Focus>) -> Report {
    let json = format!(
        r##"{{"format":"brushworks-program/1","canvas":{{"width":160,"height":96,"ground":"#d8d0c0"}},"passes":[{passes}]}}"##
    );
    lint(&Program::from_json(&json).unwrap(), focus.as_ref()).unwrap()
}

fn rules(report: &Report) -> Vec<&'static str> {
    report.findings.iter().map(|f| f.rule).collect()
}

const DARK: &str = r##"{"stroke":{"seed":1,"tool":"flat","path":[[0,48],[160,48]],"width":110,"color":"#2a2420"}}"##;

fn light(wet: f32) -> String {
    format!(
        r##"{{"stroke":{{"seed":2,"tool":"flat","path":[[30,48],[130,48]],"width":14,"color":"#e8dcc0","wet":{wet}}}}}"##
    )
}

#[test]
fn a_light_laid_wet_into_open_dark_is_flagged() {
    let r = run(
        &format!(r#"{{"name":"dark","items":[{DARK},{}]}}"#, light(0.25)),
        None,
    );
    let f = r
        .findings
        .iter()
        .find(|f| f.rule == "light-into-open-dark")
        .expect("flagged");
    assert_eq!(f.at, r#"passes[0].items[1] (pass "dark")"#);
    assert!(f.principle.ends_with("principles.md#edges"));
    assert!(!f.fix.is_empty() && !f.risk.is_empty());
}

#[test]
fn a_light_at_wet_0_on_a_dry_pass_or_covered_later_is_not() {
    let at_zero = run(
        &format!(r#"{{"name":"dark","items":[{DARK},{}]}}"#, light(0.)),
        None,
    );
    assert!(!rules(&at_zero).contains(&"light-into-open-dark"));
    let dry = run(
        &format!(
            r#"{{"name":"dark","items":[{DARK}]}},{{"name":"lights","dry":true,"items":[{}]}}"#,
            light(0.25)
        ),
        None,
    );
    assert!(!rules(&dry).contains(&"light-into-open-dark"));
    // Dissolved, but a later stroke covers it: the finished painting doesn't show it.
    let cover = r##"{"stroke":{"seed":3,"tool":"flat","path":[[0,48],[160,48]],"width":60,"color":"#6a5040"}}"##;
    let covered = run(
        &format!(
            r#"{{"name":"dark","items":[{DARK},{},{cover}]}}"#,
            light(0.25)
        ),
        None,
    );
    assert!(!rules(&covered).contains(&"light-into-open-dark"));
    // A blend laid wetter than a light meant to hold is not this rule's business.
    let blend = run(
        &format!(r#"{{"name":"dark","items":[{DARK},{}]}}"#, light(0.8)),
        None,
    );
    assert!(!rules(&blend).contains(&"light-into-open-dark"));
}

fn halves(dark_load: f32, light_load: f32) -> String {
    format!(
        r##"{{"name":"halves","items":[
            {{"stroke":{{"seed":4,"tool":"flat","path":[[0,8],[0,88]],"width":160,"color":"#2a2420","load":{dark_load}}}}},
            {{"stroke":{{"seed":5,"tool":"flat","path":[[120,0],[120,96]],"width":80,"color":"#e8dcc0","load":{light_load}}}}}]}}"##
    )
}

#[test]
fn thin_lights_over_thick_darks_are_flagged() {
    let r = run(&halves(2., 0.3), None);
    assert!(r.thickness.light_over_dark < 1., "{:?}", r.thickness);
    let f = r
        .findings
        .iter()
        .find(|f| f.rule == "thickness-inverted")
        .expect("flagged");
    assert!(f.principle.ends_with("principles.md#thickness-plan"));
}

#[test]
fn thick_lights_over_thin_darks_are_not() {
    let r = run(&halves(0.3, 3.), None);
    assert!(r.thickness.light_over_dark > 2., "{:?}", r.thickness);
    assert!(!rules(&r).contains(&"thickness-inverted"));
}

#[test]
fn a_focus_no_thicker_than_the_rest_is_flagged_and_a_thick_one_is_not() {
    let focus = || Some(Focus::Box([100., 10., 150., 86.]));
    let thin = run(&halves(2., 0.3), focus());
    assert!(thin.thickness.focus_over_rest.unwrap() < 1.);
    assert!(
        thin.findings
            .iter()
            .any(|f| f.rule == "thickness-inverted" && f.message.contains("focus"))
    );
    let thick = run(&halves(0.3, 3.), focus());
    assert!(thick.thickness.focus_over_rest.unwrap() > 1.5);
    assert!(!rules(&thick).contains(&"thickness-inverted"));
}

fn carried(width: f32, step: usize) -> String {
    let path: Vec<String> = (0..=120 / step)
        .map(|i| format!("[{},48]", 20 + i * step))
        .collect();
    format!(
        r##"{{"name":"carry","items":[{{"stroke":{{"seed":6,"tool":"flat","path":[{}],"width":{width},"color":"#e8d2b0","carry":"#5a4030","pickup":0.9,"wet":0.6}}}}]}}"##,
        path.join(",")
    )
}

#[test]
fn a_broad_carry_stroke_with_points_far_apart_is_flagged() {
    let r = run(&carried(30., 40), None);
    assert!(
        r.findings
            .iter()
            .any(|f| f.rule == "carry-rungs" && f.principle.ends_with("principles.md#strokes"))
    );
}

#[test]
fn a_carry_stroke_with_close_points_or_a_thin_one_is_not() {
    assert!(!rules(&run(&carried(30., 2), None)).contains(&"carry-rungs"));
    assert!(!rules(&run(&carried(6., 40), None)).contains(&"carry-rungs"));
}

#[test]
fn an_unknown_focus_region_is_an_error() {
    let json = r##"{"format":"brushworks-program/1","canvas":{"width":32,"height":32,"ground":"#ffffff"},"passes":[]}"##;
    assert!(
        lint(
            &Program::from_json(json).unwrap(),
            Some(&Focus::Region("face".into()))
        )
        .is_err()
    );
}
