use super::*;
use crate::{
    Focus,
    color::{Palette, lightness},
    lint, render,
    schema::Named,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn document(figure: Value) -> Value {
    json!({"format":"brushworks-program/1", "canvas":{"width":144,"height":128,"ground":"#aabbaa"},
        "palette":{"dark":"#383838","light":"#c8c8c8"}, "figures":{"maid":figure}, "passes":[]})
}
fn head(angles: V3) -> Value {
    json!({"canon":"loomis-head","place":{"at":[72,54],"scale":104},"pose":{"head":angles}})
}
fn parse(v: &Value) -> Program {
    Program::from_json(&v.to_string()).unwrap()
}
fn report(f: Value) -> FigureReport {
    figures(&parse(&document(f))).unwrap().pop().unwrap()
}
fn face<'a>(r: &'a FigureReport, name: &str) -> &'a FaceReport {
    r.faces.iter().find(|f| f.region == name).unwrap()
}
fn mark(r: &FigureReport, name: &str) -> [f64; 2] {
    r.landmarks.iter().find(|l| l.name == name).unwrap().at
}
fn close(a: f64, b: f64, epsilon: f64) {
    assert!((a - b).abs() <= epsilon, "{a} vs {b} (tolerance {epsilon})");
}
fn solid_figure(solids: Value) -> Value {
    json!({"canon":{"name":"study","joints":[{"name":"root"}],"solids":solids,"landmarks":{}}, "place":{"at":[70,60],"scale":20}})
}
fn bounds(points: &[[f32; 2]], axis: usize) -> [f64; 2] {
    points
        .iter()
        .map(|p| f64::from(p[axis]))
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], v| {
            [lo.min(v), hi.max(v)]
        })
}

#[test]
fn round_solids_project_to_their_orthographic_ellipses() {
    let mut figure = solid_figure(json!([
        {"name":"ball","joint":"root","sphere":{"centre":[0.5,0.25,0],"radius":0.75}},
        {"name":"egg","joint":"root","ellipsoid":{"centre":[0,0,0],"radii":[2,1,1]}}
    ]));
    let r = report(figure.clone());
    assert_eq!(r.solids[0].outline.len(), 72);
    for &[x, y] in &r.solids[0].outline {
        close((f64::from(x) - 80.).hypot(f64::from(y) - 55.), 15., 1e-3);
    }
    figure["pose"] = json!({"root":[90,0,0]});
    let r = report(figure);
    let [lo, hi] = bounds(&r.solids[1].outline, 0);
    close((hi - lo) / 2., 20., 1e-3);
}

#[test]
fn the_head_turns_lifts_and_tips_in_canvas_coordinates() {
    let yaw = report(head([30., 0., 0.]));
    assert!(mark(&yaw, "nose")[0] > mark(&yaw, "brow")[0]);
    let relative_y = |r: &FigureReport| mark(r, "nose")[1] - mark(r, "eye-l")[1];
    assert!(relative_y(&report(head([0., 20., 0.]))) < relative_y(&report(head([0.; 3]))));
    let roll = report(head([0., 0., 20.]));
    let cranium = face(&roll, "maid.head.cranium-l");
    assert!(cranium.visible);
    assert!(f64::from(cranium.points[3][0]) > mark(&roll, "chin")[0]); // crown
}

#[test]
fn mirrored_faces_vertices_guides_and_landmarks() {
    let canon = Canon::load(&Named::Name("loomis-head".into()), &[], "figures.maid").unwrap();
    let data::Shape::Planes(p) = &canon.solids[1].shape else {
        panic!()
    };
    for (a, b) in p.faces["cheek-l"]
        .iter()
        .zip(p.faces["cheek-r"].iter().rev())
    {
        let [x, y, z] = p.vertices[a];
        assert_eq!([-x, y, z], p.vertices[b]);
    }
    let r = report(head([0.; 3]));
    let (a, b) = (face(&r, "maid.head.cheek-l"), face(&r, "maid.head.cheek-r"));
    assert!(a.visible && b.visible);
    for (left, right) in a.points.iter().zip(b.points.iter().rev()) {
        close(f64::from(left[0] + right[0]), 2. * r.place.at[0], 1e-4);
        assert_eq!(left[1], right[1]);
    }
    assert_eq!(mark(&r, "eye-l")[1], mark(&r, "eye-r")[1]);
    for (name, sign) in [("side-l", 1.), ("side-r", -1.)] {
        let g = r.guides.iter().find(|g| g.name == name).unwrap();
        assert_eq!(g.segments.len(), 1);
        assert!(g.segments[0].len() >= 119 && g.segments[0].len() <= 121);
        for p in &g.segments[0] {
            close(f64::from(p[0]), 72. + sign * 104. * 0.3194, 1e-4);
        }
    }
    assert!(r.faces.windows(2).all(
        |p| p[0].depth < p[1].depth || (p[0].depth == p[1].depth && p[0].region < p[1].region)
    ));
}

fn targets(r: &FigureReport) -> Value {
    Value::Object(
        r.landmarks
            .iter()
            .map(|l| (l.name.clone(), json!(l.at)))
            .collect(),
    )
}

#[test]
fn fit_recovers_the_camera_and_unweighted_residuals() {
    let angles = [-25., -12., 9.];
    let mut f = head(angles);
    f["place"] = json!({"at":[500,400],"scale":180});
    let placed = report(f);
    let mut fit = targets(&placed);
    fit["ear-l"] = json!([mark(&placed, "ear-l")[0], mark(&placed, "ear-l")[1], 3]);
    let r = report(json!({"canon":"loomis-head","fit":fit}));
    for (actual, expected) in r.pose["head"].into_iter().zip(angles) {
        close(actual, expected, 0.01);
    }
    close(r.place.at[0], 500., 0.01);
    close(r.place.at[1], 400., 0.01);
    close(r.place.scale, 180., 0.01);
    let fit = r.fit.unwrap();
    assert!(fit.rms < 1e-3);
    for l in fit.landmarks {
        assert_eq!(l.placed, mark(&placed, &l.name));
        assert_eq!(
            l.residual,
            [l.fitted[0] - l.placed[0], l.fitted[1] - l.placed[1]]
        );
        if l.name == "chin" {
            assert_eq!(l.weight, 0.5);
        }
        if l.name == "ear-l" {
            assert_eq!(l.weight, 3.);
        }
    }
}

#[test]
fn hidden_face_clip_covers_no_paint() {
    let mut p = document(head([0.; 3]));
    let empty = render(&parse(&p)).unwrap().rgb;
    p["passes"] = json!([{"name":"check","items":[{"stroke":{"seed":2,"path":[[10,48],[130,48]],"width":80,"tool":"flat","color":"dark","clip":"maid.head.back-l"}}]}]);
    let program = parse(&p);
    let f = &figures(&program).unwrap()[0];
    let back = face(f, "maid.head.back-l");
    assert!(!back.visible);
    assert_eq!(back.points, vec![back.centroid; 3]);
    let passes = program.expand().unwrap();
    assert_eq!(passes[0].strokes[0].clip.as_ref().unwrap().feather, 0.);
    assert_eq!(render(&program).unwrap().rgb, empty);
    p["passes"][0]["items"][0]["stroke"]
        .as_object_mut()
        .unwrap()
        .remove("clip");
    assert_ne!(render(&parse(&p)).unwrap().rgb, empty);
}

fn boxes() -> Value {
    let mut f = solid_figure(json!([
        {"name":"central","joint":"root","box":{"centre":[0,0,0],"size":[1,1,1]}},
        {"name":"turned","joint":"child","box":{"centre":[0,0,0],"size":[1,1,1]}}
    ]));
    f["canon"]["joints"] = json!([{"name":"root"},{"name":"child","parent":"root","at":[1,0,0]}]);
    f["pose"] = json!({"child":[75,0,0]});
    f["light"] = json!({"from":[0,0,3],"key":["light","dark"]});
    f
}

#[test]
fn value_plan_endpoints_bands_and_resolved_half_tone() {
    let mut f = boxes();
    let program = parse(&document(f.clone()));
    let r = &figures(&program).unwrap()[0];
    let mut palette = Palette::new(&program.palette);
    let key_l = |v: u8| f64::from(lightness([f32::from(v) / 255.; 3]));
    let (lo, hi) = (key_l(56), key_l(200));
    let mut faces = r.faces.clone();
    faces.sort_by(|a, b| a.k.total_cmp(&b.k));
    let mut prev = lo;
    for face in &faces {
        let l = face.planned_l.unwrap();
        assert!(l >= prev - 1e-10);
        prev = l;
        if face.k <= 0. {
            close(l, lo, 1e-10);
        }
        if face.k == 1. {
            close(l, hi, 1e-10);
        }
    }
    let half = face(r, "maid.turned.front");
    assert_eq!(half.class, "half-tone");
    let color = half.color.as_ref().unwrap();
    let Named::Inline(mix) = color else {
        panic!("expected a mix");
    };
    assert_eq!(mix.mix[0].0, Named::Name("dark".into()));
    assert_eq!(mix.mix[1].0, Named::Name("light".into()));
    close(
        f64::from(lightness(palette.color(color, "test").unwrap())),
        half.planned_l.unwrap(),
        0.6,
    );
    f["light"]["steps"] = json!(3);
    let r = report(f.clone());
    assert_eq!(
        r.faces
            .iter()
            .map(|face| face.planned_l.unwrap().to_bits())
            .collect::<BTreeSet<_>>()
            .len(),
        3
    );
    for face in &r.faces {
        let band = (face.planned_l.unwrap() - lo) * 3. / (hi - lo) - 0.5;
        close(band, band.round(), 1e-12);
    }
    f["light"] = json!({"from":[0,0,1],"key":["dark","light"],"core":{"width":0.5,"depth":4},"reflect":8,"occlusion":{"front":0.5}});
    let r = report(f);
    close(
        face(&r, "maid.central.back").planned_l.unwrap(),
        lo + 8.,
        1e-8,
    );
    let k = half.k;
    let expected = 116.
        * (plan::luminance(lo) + (plan::luminance(hi) - plan::luminance(lo)) * k * 0.5).cbrt()
        - 16.
        - 4. * (1. - k / 0.5);
    close(
        face(&r, "maid.turned.front").planned_l.unwrap(),
        expected,
        1e-8,
    );
}

#[test]
fn fitted_regions_and_colours_expand_to_identical_pixels() {
    let mut p: Value =
        serde_json::from_str(include_str!("../../tests/fixtures/figure.json")).unwrap();
    let source = figures(&parse(&p)).unwrap().pop().unwrap();
    let f = p["figures"]["maid"].as_object_mut().unwrap();
    f.remove("place");
    f.remove("pose");
    f.insert("fit".into(), targets(&source));
    p["palette"]["cheek"] = json!("maid.head.cheek-l");
    p["passes"] = json!([{"name":"planes","items":[{"fill":{"seed":4,"tool":"flat","width":3,"region":"maid.head.cheek-l","color":"maid.head.cheek-l"}}]}]);
    let program = parse(&p);
    assert_eq!(
        serde_json::from_str::<Program>(&serde_json::to_string(&program).unwrap()).unwrap(),
        program
    );
    let painted = render(&program).unwrap();
    assert!(painted.brushstrokes > 0);
    let expanded = serde_json::to_value(program.expanded_program()).unwrap();
    assert!(expanded.get("figures").is_none());
    assert_eq!(render(&parse(&expanded)).unwrap().rgb, painted.rgb);
    assert!(lint(&program, Some(&Focus::Region("maid.head.cheek-l".into()))).is_ok());
    p["figures"]["maid"]["light"]
        .as_object_mut()
        .unwrap()
        .remove("key");
    p["palette"].as_object_mut().unwrap().remove("cheek");
    invalid(&p, "passes[0].items[0].fill.color", "unknown palette name");
}

fn invalid(doc: &Value, path: &str, message: &str) {
    let err = Program::from_json(&doc.to_string())
        .unwrap_err()
        .to_string();
    assert!(
        err.starts_with(&format!("{path}:")) && err.contains(message),
        "expected {path} ({message}), got {err}"
    );
}

#[test]
fn invalid_figures_identify_the_field_and_the_conflicting_name() {
    let mut p = document(head([0.; 3]));
    p["regions"]["maid.head"] = json!({"points":[[0,0],[1,0],[0,1]]});
    let err = Program::from_json(&p.to_string()).unwrap_err().to_string();
    assert!(err.contains("figures.maid") && err.contains("regions.maid.head"));
    let mut p = document(boxes());
    p["palette"]["maid.turned.front"] = json!("dark");
    invalid(&p, "figures.maid.light.key", "palette.maid.turned.front");
    let mut f = head([0.; 3]);
    f.as_object_mut().unwrap().remove("pose");
    f["fit"] = json!({"nose":[0,0],"chin":[0,1],"missing":[1,0]});
    invalid(&document(f.clone()), "figures.maid", "place and fit");
    f.as_object_mut().unwrap().remove("place");
    invalid(
        &document(f.clone()),
        "figures.maid.fit.missing",
        "unknown landmark",
    );
    f["pose"] = json!({"head":[0,0,0]});
    invalid(&document(f), "figures.maid.pose.head", "fit");

    let canon: Value = serde_json::from_str(include_str!("../../canons/loomis-head.json")).unwrap();
    for (pointer, value, path) in [
        (
            "/joints/0",
            json!({"name":"head","parent":"self"}),
            "joints[0].parent",
        ),
        (
            "/solids/0/sphere/radius",
            json!(0),
            "solids[0].sphere.radius",
        ),
        ("/solids/0/sphere/bad", json!(0), "solids[0].sphere.bad"),
        (
            "/solids/1/planes/faces/cheek-l",
            json!(["ala-l", "ala-l", "ala-l"]),
            "solids[1].planes.faces.cheek-l",
        ),
        (
            "/solids/1/planes/faces/cheek-l",
            json!(["nose", "chin", "ala-l"]),
            "solids[1].planes.faces.cheek-l",
        ),
        (
            "/solids/1/planes/vertices/ala-r",
            json!([0, 0, 0]),
            "solids[1].planes.vertices.ala-r",
        ),
        ("/guides/0/offset", json!(1), "guides[0].offset"),
        ("/occlusion/bogus", json!(0.5), "occlusion.bogus"),
        ("/landmarks/nose/weight", json!(0), "landmarks.nose.weight"),
    ] {
        let mut c = canon.clone();
        let (parent, field) = pointer.rsplit_once('/').unwrap();
        if let Ok(i) = field.parse::<usize>() {
            c.pointer_mut(parent).unwrap()[i] = value;
        } else {
            c.pointer_mut(parent).unwrap()[field] = value;
        }
        let mut f = head([0.; 3]);
        f["canon"] = c;
        invalid(&document(f), &format!("figures.maid.canon.{path}"), "");
    }
}

#[test]
fn articulated_solids_stretch_in_each_local_frame() {
    let mut f = solid_figure(json!([
        {"name":"arm","joint":"child","capsule":{"from":[0,0,0],"to":[1,0,0],"radius":0.5}},
        {"name":"block","joint":"child","box":{"centre":[0,0,0],"size":[2,2,2]}}
    ]));
    f["canon"]["joints"] = json!([{"name":"root"},{"name":"child","parent":"root","at":[1,0,1]}]);
    f["canon"]["landmarks"] = json!({
        "joint":{"joint":"child","at":[0,0,0]},"end":{"joint":"child","at":[1,0,0]},
        "tip":{"joint":"child","at":[0,0,1]},"base":{"joint":"root","at":[0,0,0]},
        "side":{"joint":"root","at":[1,0,0]},"top":{"joint":"root","at":[0,1,0]}
    });
    f["stretch"] = json!([2, 3, 4]);
    f["pose"] = json!({"root":[90,0,0],"child":[0,0,90]});
    let r = report(f.clone());
    assert_eq!(mark(&r, "joint"), [150., 60.]);
    assert_eq!(mark(&r, "end"), [150., 100.]);
    assert_eq!(mark(&r, "tip"), [230., 60.]);
    let radius = 10. * 24f64.cbrt();
    for (axis, expected) in [
        (0, [150. - radius, 150. + radius]),
        (1, [60. - radius, 100. + radius]),
    ] {
        let b = bounds(&r.solids[0].outline, axis);
        close(b[0], expected[0], 1e-4);
        close(b[1], expected[1], 1e-4);
    }
    assert_eq!(r.solids[1].outline.len(), 4);
    assert_eq!(bounds(&r.solids[1].outline, 0), [70., 230.]);
    assert_eq!(bounds(&r.solids[1].outline, 1), [20., 100.]);
    assert_eq!(r.faces.iter().filter(|s| s.visible).count(), 1);
    assert_eq!(face(&r, "maid.block.bottom").normal, [0., 0., 1.]);

    f["pose"]["root"] = json!([-25, -12, 9]);
    let posed = report(f.clone());
    f.as_object_mut().unwrap().remove("place");
    f["pose"].as_object_mut().unwrap().remove("root");
    f["fit"] = targets(&posed);
    let fitted = report(f.clone());
    for (a, b) in posed.pose["root"].into_iter().zip(fitted.pose["root"]) {
        close(a, b, 0.01);
    }
    assert_eq!(fitted.pose["child"], [0., 0., 90.]);
    assert!(fitted.fit.unwrap().rms < 1e-3);

    // Finite weights can overflow an unscaled sum. Also check RMS on imperfect observations.
    for target in f["fit"].as_object_mut().unwrap().values_mut() {
        target.as_array_mut().unwrap().push(json!(1e308));
    }
    f["fit"]["end"][0] = json!(mark(&posed, "end")[0] + 2.);
    let fit = report(f).fit.unwrap();
    let mean: f64 = fit
        .landmarks
        .iter()
        .map(|l| l.residual[0].powi(2) + l.residual[1].powi(2))
        .sum::<f64>()
        / fit.landmarks.len() as f64;
    close(fit.rms, mean.sqrt(), 1e-10);
    assert!(fit.rms > 0.1);
}

#[test]
fn oblique_ellipsoid_sections_and_through_guide_gaps() {
    let mut f = solid_figure(json!([
        {"name":"form","joint":"root","ellipsoid":{"centre":[0.25,0,0],"radii":[2,1,0.5]}},
        {"name":"rim","joint":"root","planes":{"inside":[0,0,0],"vertices":{
            "a-l":[1,0,1],"b-l":[2,0,1],"c-l":[3,0,-3],"d-l":[4,0,-3],"e-l":[5,0,8]},"faces":{}}}
    ]));
    f["stretch"] = json!([2, 3, 4]);
    f["canon"]["guides"] = json!([
        {"name":"section","on":"form","normal":[1,1,0],"offset":1.25},
        {"name":"front","on":"form","normal":[0,0,1],"offset":0.25},
        {"name":"far","on":"form","normal":[0,0,1],"offset":-0.25},
        {"name":"seam-l","on":"rim","through":["a-l","b-l","c-l","d-l","e-l"]}
    ]);
    let r = report(f);
    let sections = &r.guides[0].segments;
    assert_eq!(sections.len(), 1);
    assert!(sections[0].len() >= 119 && sections[0].len() <= 121);
    for &[x, y] in &sections[0] {
        let dx = (f64::from(x) - 70.) / 40. - 0.25;
        let dy = (60. - f64::from(y)) / 60.;
        close((dx + dy) / 2f64.sqrt(), 1.25, 1e-6);
    }
    assert_eq!(r.guides[1].segments[0].len(), 241);
    assert_eq!(r.guides[1].segments[0][0], r.guides[1].segments[0][240]);
    assert!(r.guides[2].segments.is_empty());
    assert_eq!(
        r.guides[3].segments,
        vec![
            vec![[110., 60.], [150., 60.]],
            vec![[230., 60.], [270., 60.]]
        ]
    );
    assert_eq!(
        r.guides[4].segments,
        vec![
            vec![[30., 60.], [-10., 60.]],
            vec![[-90., 60.], [-130., 60.]]
        ]
    );
}

#[test]
fn keys_keep_their_authored_names_and_never_read_another_figures_colours() {
    let mut p = document(boxes());
    p["palette"]["alias"] = json!("light");
    let low = json!({"mix":[["dark",1],["#414141",2]]});
    p["figures"]["maid"]["light"]["key"] = json!(["alias", low]);
    p["canvas"]["ground"] = json!("maid.turned.front");
    let program = parse(&p);
    let reports = figures(&program).unwrap();
    let half = face(&reports[0], "maid.turned.front");
    let color = serde_json::to_value(&half.color).unwrap();
    assert_eq!(
        serde_json::from_value::<Color>(color["mix"][0][0].clone()).unwrap(),
        serde_json::from_value::<Color>(low).unwrap()
    );
    assert_eq!(color["mix"][1][0], "alias");
    let expanded = serde_json::to_value(program.expanded_program()).unwrap();
    assert!(
        expanded["canvas"]["ground"]
            .as_str()
            .unwrap()
            .starts_with('#')
    );
    p["figures"]["other"] = p["figures"]["maid"].clone();
    p["figures"]["maid"]["light"]["key"][0] = json!("other.central.front");
    invalid(&p, "figures.maid.light.key[0]", "unknown palette name");
}

#[test]
fn figure_data_rejects_duplicate_names_and_invalid_options() {
    let mut f = head([0.; 3]);
    f["light"] = json!({"from":[0,0,1],"key":["dark","light"]});
    for (field, value, path) in [
        ("from", json!([0, 0, 0]), "from"),
        ("core", json!({"width":0,"depth":1}), "core.width"),
        ("reflect", json!(-1), "reflect"),
        ("steps", json!(1), "steps"),
        ("steps", json!(2.5), "steps"),
        ("key", json!(["dark"]), "key"),
        ("key", json!(["dark", "no-such"]), "key[1]"),
        (
            "occlusion",
            json!({"cheek-l":0.5,"cheek-r":0.2}),
            "occlusion.cheek-r",
        ),
    ] {
        let mut fig = f.clone();
        fig["light"][field] = value;
        invalid(&document(fig), &format!("figures.maid.light.{path}"), "");
    }
    let mut p = document(f.clone());
    p["figures"] = json!({"bad.name":f});
    invalid(&p, "figures.bad.name", "no dot");
    let raw = document(head([0.; 3])).to_string().replace(
        "\"head\":[0.0,0.0,0.0]",
        "\"head\":[1,2,3],\"head\":[4,5,6]",
    );
    assert!(
        Program::from_json(&raw)
            .unwrap_err()
            .to_string()
            .starts_with("figures.maid.pose.head:")
    );
    let mut f = solid_figure(
        json!([{"name":"bad","joint":"root","sphere":{"centre":[0,0,0],"radius":1},"box":{"centre":[0,0,0],"size":[1,1,1]}}]),
    );
    invalid(
        &document(f.clone()),
        "figures.maid.canon.solids[0]",
        "exactly one",
    );
    f["canon"]["solids"] = json!([]);
    f["canon"]["joints"] =
        json!([{"name":"a"},{"name":"b","parent":"c"},{"name":"c","parent":"a"}]);
    invalid(
        &document(f),
        "figures.maid.canon.joints[1].parent",
        "earlier",
    );
}
