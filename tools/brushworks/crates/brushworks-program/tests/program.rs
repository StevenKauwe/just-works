use brushworks_program::{Brushstroke, Program, StrokeWidth, render, render_with};
use serde_json::{Value, json};

const EXAMPLE: &str = include_str!("fixtures/example.json");

fn program(items: Value) -> Value {
    json!({"format":"brushworks-program/1","canvas":{"width":96,"height":64,"ground":"#d2b890"},
        "regions":{"area":{"points":[[0,0],[96,0],[96,64],[0,64]]}},
        "passes":[{"name":"paint","items":items}]})
}

fn read(v: &Value) -> Program {
    Program::from_json(&v.to_string()).unwrap()
}

fn strokes(v: &Value) -> Vec<Brushstroke> {
    read(v).expand().unwrap().remove(0).strokes
}

fn stroke() -> Value {
    json!({"stroke":{"seed":4294967295u32,"tool":"round","path":[[6,16],[72,22]],"width":6,"color":"#87b64e"}})
}

fn scatter() -> Value {
    json!({"scatter":{"seed":37,"region":"area","tool":"filbert","spacing":8,"size":[2,5],"color":"#738ca8"}})
}

fn square_scatter(side: u32, size: [u32; 2]) -> Value {
    let mut p = program(json!([scatter()]));
    p["canvas"]["width"] = json!(side);
    p["canvas"]["height"] = json!(side);
    p["regions"]["area"]["points"] = json!([[0, 0], [side, 0], [side, side], [0, side]]);
    let s = &mut p["passes"][0]["items"][0]["scatter"];
    s["spacing"] = json!(10);
    s["size"] = json!(size);
    p
}

fn touch_center(s: &Brushstroke) -> [f32; 2] {
    std::array::from_fn(|k| s.path[0][k].midpoint(s.path[1][k]))
}

fn fill() -> Value {
    json!({"fill":{"seed":5,"region":"area","tool":"flat","spacing":7,"width":7,"length":16,"color":"#c9b458"}})
}

#[test]
fn documented_program_round_trips_and_replays_its_explicit_strokes() {
    let doc = include_str!("../../../docs/program-format.md");
    let (_, example) = doc.split_once("```json\n").unwrap();
    assert_eq!(example.split_once("```").unwrap().0, EXAMPLE);
    let original = Program::from_json(EXAMPLE).unwrap();
    let json = serde_json::to_string_pretty(&original).unwrap();
    assert_eq!(Program::from_json(&json).unwrap(), original);
    assert_eq!(serde_json::from_str::<Program>(&json).unwrap(), original);
    assert_eq!(
        serde_json::from_value::<Program>(serde_json::to_value(&original).unwrap()).unwrap(),
        original
    );

    let expanded = original.expanded_program();
    let data = serde_json::to_value(&expanded).unwrap();
    for key in ["palette", "brushes", "regions"] {
        assert_eq!(data[key], json!({}));
    }
    assert_eq!(
        data["notes"],
        json!(["Two layers share the same shoreline."])
    );
    assert_eq!(data["canvas"]["ground"], "#d9d2c0");
    assert_eq!(
        data["passes"][0]["items"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["stroke"]["load"],
        json!(1.6f32)
    );
    for pass in data["passes"].as_array().unwrap() {
        for item in pass["items"].as_array().unwrap() {
            let s: Brushstroke = serde_json::from_value(item.clone()).unwrap();
            assert_eq!(serde_json::to_value(s).unwrap(), *item);
            assert!(item["stroke"].get("brush").is_none());
            assert!(item["stroke"]["color"].as_str().unwrap().starts_with('#'));
            if let Some(clip) = item["stroke"].get("clip") {
                assert!(clip["points"].is_array());
            }
        }
    }
    let reread = Program::from_json(&serde_json::to_string_pretty(&expanded).unwrap()).unwrap();
    assert_eq!(original.expand().unwrap(), reread.expand().unwrap());
    let a = render(&original).unwrap();
    let b = render(&reread).unwrap();
    assert_eq!(
        (a.brushstrokes, a.pieces, a.passes),
        (b.brushstrokes, b.pieces, 2)
    );
    assert!(a.pieces > a.brushstrokes);
    assert_eq!(a.rgb, b.rgb);
}

#[test]
fn rendering_twice_is_identical() {
    let p = Program::from_json(EXAMPLE).unwrap();
    assert_eq!(render(&p).unwrap().rgb, render(&p).unwrap().rgb);
}

#[test]
fn laying_the_expanded_strokes_matches_the_render() {
    let clipped = json!({"stroke":{"seed":42,"tool":"flat","path":[[4,32],[50,18],[90,26]],"width":14,"color":"#d94466",
        "clip":{"points":[[24,8],[60,8],[60,40],[24,40]],"feather":2}}});
    let mut doc = program(json!([stroke(), clipped]));
    doc["canvas"] =
        json!({"width":96,"height":64,"ground":"#d2b890","weave":0.04,"varnish":1.1,"body":0.7});
    let p = read(&doc);
    let mut painting =
        brushworks::Painting::with_size(96, 64, [210u8, 184, 144].map(|v| f32::from(v) / 255.));
    painting.weave = 0.04;
    painting.varnish = 1.1;
    painting.body = 0.7;
    painting.weave_grain = true;
    // (the renderer's canvas keeps its paint open, so a translucent sweep's pieces cover once)
    painting.keep_wet();
    let pieces: usize = p.expand().unwrap()[0]
        .strokes
        .iter()
        .map(|s| s.lay(&mut painting))
        .sum();
    let rendered = render(&p).unwrap();
    assert_eq!(pieces, rendered.pieces);
    assert_eq!(painting.lit(), rendered.rgb);
}

#[test]
fn laying_lit_with_no_change_is_laying() {
    let passes = Program::from_json(EXAMPLE).unwrap().expand().unwrap();
    // The water pass ends with a clipped stroke carrying a colour through both pieces.
    let stroke = passes[0].strokes.last().unwrap();
    let mut plain = brushworks::Painting::with_size(144, 96, [0.8; 3]);
    let mut lit = brushworks::Painting::with_size(144, 96, [0.8; 3]);
    plain.keep_wet();
    lit.keep_wet();
    let count = stroke.lay(&mut plain);
    assert_eq!(count, 2);
    assert_eq!(stroke.lay_lit(&mut lit, &|_, c| c), count);
    assert_eq!(lit.lit(), plain.lit());
    // and one whose second bristle colour differs from its colour, on half its bristles
    let mut two = stroke.clone();
    two.alt = [0.1, 0.2, 0.9];
    two.brush.alt_share = 0.5;
    two.lay(&mut plain);
    two.lay_lit(&mut lit, &|_, c| c);
    assert_eq!(lit.lit(), plain.lit());
}

#[test]
fn a_lit_stroke_is_its_lit_colour() {
    let stroke = strokes(&program(json!([stroke()]))).remove(0);
    let mut plain = brushworks::Painting::with_size(96, 64, [0.8; 3]);
    let mut lit = brushworks::Painting::with_size(96, 64, [0.8; 3]);
    stroke.lay(&mut plain);
    stroke.lay_lit(&mut lit, &|_, _| [0.0, 0.0, 1.0]);
    let [x, y] = touch_center(&stroke).map(|v| v as usize);
    let blue_minus_red = |painting: &brushworks::Painting| {
        let pixels = painting.lit();
        let i = (y * 96 + x) * 3;
        (f32::from(pixels[i + 2]) - f32::from(pixels[i])) / 255.0
    };
    let (plain, lit) = (blue_minus_red(&plain), blue_minus_red(&lit));
    assert!(
        lit - plain > 0.5,
        "blue minus red was {plain} without light and {lit} with blue light"
    );
}

#[test]
fn a_translucent_fill_has_no_joint() {
    // One horizontal cell, with enough space to sample the same bristles on both sides of its joint.
    let p = read(&program(
        json!([{"fill":{"seed":5,"region":"area","tool":"flat","color":"#16389b",
        "length":96,"length_jitter":0,"spacing":64,"width":32,"opacity":0.6}}]),
    ));
    let passes = p.expand().unwrap();
    let [stroke] = passes[0].strokes.as_slice() else {
        panic!("expected one fill stroke")
    };
    let [_, joint, _] = stroke.path.as_slice() else {
        panic!("expected a three-point sweep")
    };
    let [x, y] = joint.map(|v| v.round() as usize);
    let rendered = render(&p).unwrap();
    let mean = |x: usize| {
        let mut sum = [0u32; 3];
        for row in y - 4..y + 4 {
            for col in x - 1..=x + 1 {
                let i = 3 * (row * rendered.width + col);
                for (k, s) in sum.iter_mut().enumerate() {
                    *s += u32::from(rendered.rgb[i + k]);
                }
            }
        }
        sum.map(|v| v as f32 / (8. * 3. * 255.))
    };
    let difference =
        |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0., f32::max);
    let (left, middle, right) = (mean(x - 12), mean(x), mean(x + 12));
    let joint_difference = difference(middle, std::array::from_fn(|k| (left[k] + right[k]) / 2.));
    let side_difference = difference(left, right);
    assert!(
        joint_difference <= side_difference + 0.01,
        "at ({x}, {y}) joint difference {joint_difference:.6}, side difference {side_difference:.6}"
    );
}

#[test]
fn inserting_a_stroke_only_changes_its_footprint() {
    let mut p = program(json!([fill(), stroke()]));
    let before = render(&read(&p)).unwrap().rgb;
    p["passes"][0]["items"].as_array_mut().unwrap().insert(
        0,
        json!({"stroke":{
            "seed":431,"tool":"flat","color":"#de4436","width":6,"path":[[20,41],[50,41]]
        }}),
    );
    let after = render(&read(&p)).unwrap().rgb;
    assert_ne!(before, after);
    for (i, (a, b)) in before
        .as_chunks::<3>()
        .0
        .iter()
        .zip(after.as_chunks::<3>().0)
        .enumerate()
    {
        let (x, y) = (i % 96, i / 96);
        if !(13..=57).contains(&x) || !(34..=48).contains(&y) {
            assert_eq!(a, b, "pixel ({x},{y})");
        }
    }
}

#[test]
fn growing_a_polygon_preserves_cell_strokes_and_their_relative_order() {
    for (kind, mut item) in [("fill", fill()), ("scatter", scatter())] {
        // A clip follows the edited polygon. Turn it off to compare the entire strokes.
        item[kind]["clip"] = json!(false);
        item[kind]["angle"] = json!(31);
        item[kind]["angle_jitter"] = json!(8);
        let mut p = program(json!([item]));
        p["regions"]["area"] =
            json!({"points":[[-40,-36],[70,-18],[65,98],[-16,65]],"feather":2.5});
        let old = strokes(&p);
        p["regions"]["area"]["points"][1] = json!([152, -46]);
        let new = strokes(&p);
        assert!(old.len() > 10 && new.len() > old.len());
        let mut rest = new.iter();
        for s in &old {
            assert!(
                rest.any(|next| next == s),
                "lost {} stroke {}",
                kind,
                s.seed
            );
        }
    }
}

#[test]
fn scatter_weights_and_density_sample_canvas_anchored_cells() {
    let mut item = scatter();
    let s = &mut item["scatter"];
    s.as_object_mut().unwrap().remove("color");
    s["colors"] = json!([["#ff0000", 3], ["#0000ff", 1]]);
    s["spacing"] = json!(4);
    let mut p = program(json!([item]));
    p["regions"]["area"]["points"] = json!([[0, 0], [256, 0], [256, 256], [0, 256]]);
    let all = strokes(&p);
    assert_eq!(all.len(), 4096);
    let reds = all.iter().filter(|s| s.color == [1., 0., 0.]).count() as f64 / all.len() as f64;
    for (observed, weight) in [(reds, 0.75), (1. - reds, 0.25)] {
        assert!((observed - weight).abs() <= 0.1 * weight);
    }
    assert!(
        all.iter()
            .all(|s| s.color == [1., 0., 0.] || s.color == [0., 0., 1.])
    );
    p["passes"][0]["items"][0]["scatter"]["density"] = json!(0.5);
    let half = strokes(&p);
    assert!((half.len() as f64 / all.len() as f64 - 0.5).abs() < 0.05);
    let mut rest = all.iter();
    for s in &half {
        assert!(rest.any(|next| next == s));
    }
}

fn check_one_place(kind: &str, item: Value) {
    let list = json!([["#a14131", 2], ["cool", 3.5], ["#e89651", 1]]);
    let mut p = program(json!([item]));
    p["palette"] = json!({"cool":"#6772b3"});
    let g = &mut p["passes"][0]["items"][0][kind];
    g.as_object_mut().unwrap().remove("color");
    g["colors"] = list.clone();
    if kind == "scatter" {
        g["alt"] = json!("cool");
    }
    let expected = serde_json::to_vec_pretty(&read(&p).expanded_program()).unwrap();
    let g = &mut p["passes"][0]["items"][0][kind];
    g.as_object_mut().unwrap().remove("colors");
    g["colors_by"] = json!({"reach":0.01,"places":[{"at":[-9000,8000],"colors":list}]});
    let planned = read(&p);
    assert_eq!(read(&serde_json::to_value(&planned).unwrap()), planned);
    let actual = serde_json::to_vec_pretty(&planned.expanded_program()).unwrap();
    assert!(
        expected == actual,
        "{kind}: one-place colors_by changed the expanded bytes"
    );
}

#[test]
fn one_place_fill_expands_byte_identically_to_colors() {
    check_one_place("fill", fill());
}

#[test]
fn one_place_scatter_expands_byte_identically_to_colors() {
    check_one_place("scatter", scatter());
}

fn two_places(y: f32) -> Value {
    json!({"reach":40,"places":[
        {"at":[64,y-200.],"colors":[["#ff0000",17]]},
        {"at":[64,y+200.],"colors":[["#0000ff",1]]}
    ]})
}

#[test]
fn touches_near_each_place_take_its_colors() {
    let mut p = program(json!([scatter()]));
    p["regions"]["area"]["points"] = json!([[0, 0], [128, 0], [128, 512], [0, 512]]);
    let g = &mut p["passes"][0]["items"][0]["scatter"];
    g.as_object_mut().unwrap().remove("color");
    g["spacing"] = json!(4);
    g["colors_by"] = two_places(256.);
    let touches = strokes(&p);
    for (y, color) in [(56., [1., 0., 0.]), (456., [0., 0., 1.])] {
        let near: Vec<_> = touches
            .iter()
            .filter(|s| {
                let [x, cy] = touch_center(s);
                (x - 64.).hypot(cy - y) <= 60.
            })
            .collect();
        let own = near.iter().filter(|s| s.color == color).count();
        eprintln!(
            "at y={y}: {own}/{} touches within 60 px took the place's colour",
            near.len()
        );
        assert!(
            near.len() > 600 && own * 100 >= 99 * near.len(),
            "at y={y}: {own}/{} within 60 px",
            near.len()
        );
    }
}

#[test]
fn touches_on_the_perpendicular_bisector_split_evenly() {
    let mut p = program(json!([]));
    p["regions"]["area"]["points"] = json!([[0, 0], [1024, 0], [1024, 1024], [0, 1024]]);
    let probes: Vec<_> = (0..1024)
        .map(|seed| {
            let mut item = scatter();
            item["scatter"]["seed"] = json!(seed);
            item["scatter"]["spacing"] = json!(1024);
            item
        })
        .collect();
    p["passes"][0]["items"] = json!(probes);
    // One horizontal touch per seed. Its y is exactly 1024 * unit(2).
    // Translate the two places together to put each jittered touch exactly
    // on the bisector. Up to y=824 both y±200 are representable in f32.
    let planned: Vec<_> = probes
        .into_iter()
        .zip(strokes(&p))
        .filter_map(|(mut item, s)| {
            let y = s.path[0][1];
            if y > 824. {
                return None;
            }
            let g = &mut item["scatter"];
            g.as_object_mut().unwrap().remove("color");
            g["colors_by"] = two_places(y);
            Some(item)
        })
        .collect();
    p["passes"][0]["items"] = json!(planned);
    let touches = strokes(&p);
    let n = touches.len();
    assert!(n > 750);
    for color in [[1., 0., 0.], [0., 0., 1.]] {
        let count = touches.iter().filter(|s| s.color == color).count();
        let share = count as f64 / n as f64;
        eprintln!("bisector {color:?}: {count}/{n} = {share:.3}");
        assert!(
            (share - 0.5).abs() <= 0.08,
            "bisector share {count}/{n} = {share:.3}, expected 0.50 ± 0.08"
        );
    }
}

#[test]
fn coincident_places_concatenate_their_normalized_lists_in_order() {
    let mut p = square_scatter(160, [2, 4]);
    let g = &mut p["passes"][0]["items"][0]["scatter"];
    g.as_object_mut().unwrap().remove("color");
    g["colors"] = json!([
        ["#cc0000", 1],
        ["#00cc00", 3],
        ["#0000cc", 3],
        ["#cc0000", 1]
    ]);
    let expected = strokes(&p);
    let g = &mut p["passes"][0]["items"][0]["scatter"];
    g.as_object_mut().unwrap().remove("colors");
    g["colors_by"] = json!({"reach":1e-30,"places":[
        {"at":[-10000,0],"colors":[["#cc0000",2],["#00cc00",6]]},
        {"at":[-10000,0],"colors":[["#0000cc",3],["#cc0000",1]]}
    ]});
    assert_eq!(strokes(&p), expected);
}

#[test]
fn growing_a_colors_by_scatter_preserves_surviving_strokes() {
    let mut p = program(json!([scatter()]));
    let g = &mut p["passes"][0]["items"][0]["scatter"];
    g.as_object_mut().unwrap().remove("color");
    g["colors_by"] = two_places(32.);
    let old = strokes(&p);
    p["regions"]["area"]["points"] = json!([[-36, -20], [168, -20], [168, 100], [-36, 100]]);
    let new = strokes(&p);
    assert!(old.len() > 50 && new.len() > old.len());
    assert!(old.iter().any(|s| s.color != old[0].color));
    let mut rest = new.iter();
    for s in old {
        assert!(
            rest.any(|next| *next == s),
            "lost or changed stroke {}",
            s.seed
        );
    }
}

#[test]
fn scatter_clumps_gather_touches() {
    let dispersion = |touches: &[Brushstroke]| {
        let mut counts = [0_u32; 100];
        for stroke in touches {
            let [x, y] = touch_center(stroke).map(|v| (v / 60.).floor() as usize);
            counts[y * 10 + x] += 1;
        }
        let mean = touches.len() as f64 / counts.len() as f64;
        let variance = counts
            .iter()
            .map(|&n| (f64::from(n) - mean).powi(2))
            .sum::<f64>()
            / counts.len() as f64;
        variance / mean
    };
    let mut p = square_scatter(600, [4, 6]);
    let even = strokes(&p);
    assert_eq!(even.len(), 3600);
    let even_ratio = dispersion(&even);
    assert!(even_ratio < 1., "unclumped variance/mean {even_ratio}");

    p["passes"][0]["items"][0]["scatter"]["clump"] = json!({"size":60,"amount":1});
    let clumped_ratio = dispersion(&strokes(&p));
    assert!(clumped_ratio > 2., "clumped variance/mean {clumped_ratio}");
    p["passes"][0]["items"][0]["scatter"]["clump"]["amount"] = json!(0);
    assert_eq!(strokes(&p), even);
}

#[test]
fn clump_coverage_half_is_the_default() {
    let mut p = square_scatter(240, [2, 5]);
    p["passes"][0]["items"][0]["scatter"]["clump"] = json!({"size":60,"amount":1});
    let default = serde_json::to_vec_pretty(&read(&p).expanded_program()).unwrap();
    p["passes"][0]["items"][0]["scatter"]["clump"]["coverage"] = json!(0.5);
    let half = read(&p);
    assert_eq!(
        serde_json::to_value(&half).unwrap()["passes"][0]["items"][0]["scatter"]["clump"]["coverage"],
        json!(0.5)
    );
    assert!(
        default == serde_json::to_vec_pretty(&half.expanded_program()).unwrap(),
        "explicit half coverage changed the expanded bytes"
    );
}

#[test]
fn clump_coverage_sets_the_clumped_share() {
    let side = 1200;
    let spacing = 4;
    let mut p = square_scatter(side, [2, 5]);
    p["passes"][0]["items"][0]["scatter"]["spacing"] = json!(spacing);
    p["passes"][0]["items"][0]["scatter"]["density"] = json!(1);
    let cells = (side / spacing).pow(2);
    for coverage in [0.1, 0.3, 0.7, 0.9] {
        p["passes"][0]["items"][0]["scatter"]["clump"] =
            json!({"size":60,"amount":1,"coverage":coverage});
        let kept = strokes(&p).len();
        let share = kept as f64 / f64::from(cells);
        eprintln!("coverage {coverage:.2} kept {kept}/{cells} touches ({share:.6})");
        assert!(
            (share - coverage).abs() <= 0.04,
            "coverage {coverage} kept a share of {share}"
        );
    }
}

#[test]
fn clump_coverage_interpolates_at_both_ends_of_the_table() {
    let mut p = square_scatter(240, [2, 5]);
    p["passes"][0]["items"][0]["scatter"]["spacing"] = json!(4);
    // Reference counts use the endpoint quantiles and their linearly interpolated midpoints.
    for (coverage, expected) in [(0.05, 107), (0.075, 167), (0.925, 3296), (0.95, 3395)] {
        p["passes"][0]["items"][0]["scatter"]["clump"] =
            json!({"size":60,"amount":1,"coverage":coverage});
        assert_eq!(strokes(&p).len(), expected, "coverage {coverage}");
    }
}

#[test]
fn sparse_clumps_keep_their_density() {
    // This 60 px square lies in the first lattice cell of both octaves. For this seed
    // their corner minima exceed 0.8988 and 0.5743, so c >= 0.8146 throughout the square.
    // That clears the upper window edge q(0.90) + 0.08, giving a multiplier of 1 everywhere.
    let side = 60;
    let mut p = square_scatter(side, [2, 5]);
    let s = &mut p["passes"][0]["items"][0]["scatter"];
    s["seed"] = json!(103825);
    s["spacing"] = json!(2);
    s["density"] = json!(1);
    let density = |p: &Value| strokes(p).len() as f64 / f64::from(side * side);
    let unclumped = density(&p);
    assert_eq!(unclumped, 0.25);
    p["passes"][0]["items"][0]["scatter"]["clump"] = json!({"size":128,"amount":1,"coverage":0.1});
    let inside = density(&p);
    eprintln!("touches per square pixel, clump interior {inside}, unclumped {unclumped}");
    assert!((inside - unclumped).abs() <= 0.1 * unclumped);
}

#[test]
fn clump_octaves_select_cells_on_both_sides_of_the_origin() {
    let mut p = program(json!([scatter()]));
    p["regions"]["area"]["points"] = json!([[-16, -16], [16, -16], [16, 16], [-16, 16]]);
    let s = &mut p["passes"][0]["items"][0]["scatter"];
    s["clump"] = json!({"size":17.5,"amount":0.625});
    s["density"] = json!(0.75);
    let cells = |p: &Value| {
        let mut cells: Vec<_> = strokes(p)
            .iter()
            .map(|s| touch_center(s).map(|v| (v / 8.).floor() as i32))
            .collect();
        cells.sort_unstable();
        cells
    };
    assert_eq!(
        cells(&p),
        [
            [-2, -2],
            [-2, -1],
            [-2, 1],
            [-1, -2],
            [-1, -1],
            [0, -2],
            [0, -1],
            [0, 0],
            [1, 0]
        ]
    );

    // At this scale the lattice indices exceed i64, but the hash still takes their low 32 bits.
    p["passes"][0]["items"][0]["scatter"]["clump"]["size"] = json!(f32::MIN_POSITIVE);
    assert_eq!(
        cells(&p),
        [[-2, -2], [-2, -1], [-1, -2], [-1, -1], [0, 0], [1, 0]]
    );
}

#[test]
fn a_clump_is_the_same_in_any_region() {
    let mut p = square_scatter(600, [4, 6]);
    let s = &mut p["passes"][0]["items"][0]["scatter"];
    s.as_object_mut().unwrap().remove("color");
    s["colors"] = json!([["#ffffff", 1], ["#4785b3", 2]]);
    s["clump"] = json!({"size":60,"amount":1});
    p["regions"]["area"]["points"] = json!([[-300, -300], [300, -300], [300, 300], [-300, 300]]);
    let mut large = strokes(&p);

    // The smaller square cuts through cells and crosses both canvas axes.
    p["regions"]["area"]["points"] = json!([[-93, -71], [107, -71], [107, 129], [-93, 129]]);
    let small = strokes(&p);
    large.retain(|s| {
        let [x, y] = touch_center(s);
        (-93.0..107.0).contains(&x) && (-71.0..129.0).contains(&y)
    });
    assert!(!small.is_empty());
    assert_eq!(small, large);
}

#[test]
fn size_bias_favours_small_touches() {
    let median_width = |touches: &[Brushstroke]| {
        assert_eq!(touches.len(), 400);
        let mut widths: Vec<_> = touches
            .iter()
            .map(|s| match s.width {
                StrokeWidth::Even(w) => w,
                _ => panic!("expected an even scatter width"),
            })
            .collect();
        widths.sort_unstable_by(f32::total_cmp);
        widths[199].midpoint(widths[200])
    };
    let mut p = square_scatter(200, [4, 40]);
    let default = strokes(&p);
    p["passes"][0]["items"][0]["scatter"]["size_bias"] = json!(1);
    let uniform = strokes(&p);
    assert_eq!(uniform, default);
    let median = median_width(&uniform);
    assert!(
        18. < median && median < 26.,
        "median width at bias 1 was {median}"
    );

    p["passes"][0]["items"][0]["scatter"]["size_bias"] = json!(3);
    let median = median_width(&strokes(&p));
    assert!(median < 12., "median width at bias 3 was {median}");
}

#[test]
fn scatter_settings_round_trip_and_defaults_are_omitted() {
    let mut p = program(json!([scatter()]));
    let default = read(&p);
    p["passes"][0]["items"][0]["scatter"]["size_bias"] = json!(1);
    assert_eq!(read(&p), default);
    let data = serde_json::to_value(&default).unwrap();
    let s = &data["passes"][0]["items"][0]["scatter"];
    assert!(s.get("clump").is_none() && s.get("size_bias").is_none());

    let s = &mut p["passes"][0]["items"][0]["scatter"];
    s["clump"] = json!({"size":32.5,"amount":0.75});
    s["size_bias"] = json!(2.5);
    let original = read(&p);
    let data = serde_json::to_value(&original).unwrap();
    let stored = &data["passes"][0]["items"][0]["scatter"];
    for key in ["clump", "size_bias"] {
        assert_eq!(stored[key], p["passes"][0]["items"][0]["scatter"][key]);
    }
    assert_eq!(read(&data), original);
    let expanded = serde_json::to_string(&original.expanded_program()).unwrap();
    assert_eq!(
        Program::from_json(&expanded).unwrap().expand().unwrap(),
        original.expand().unwrap()
    );
}

#[test]
fn generator_alt_changes_only_the_alternate_bristles() {
    for (kind, item, white) in [
        ("scatter", scatter(), json!("#ffffff")),
        ("fill", fill(), json!({"mix": [["white", 1]]})),
    ] {
        let mut p = program(json!([item]));
        p["palette"] = json!({"white":"#ffffff"});
        let generator = &mut p["passes"][0]["items"][0][kind];
        generator.as_object_mut().unwrap().remove("color");
        generator["colors"] = json!([["#ff0000", 1], ["#0000ff", 1]]);
        generator["alt_share"] = json!(0.5);
        let original = read(&p);
        p["passes"][0]["items"][0][kind]["alt"] = white;
        let alternate = read(&p);

        let mut expected = original.expand().unwrap();
        for stroke in &mut expected[0].strokes {
            assert_eq!(stroke.alt, stroke.color);
            stroke.alt = [1.; 3];
        }
        assert_eq!(alternate.expand().unwrap(), expected);
        assert_ne!(
            render(&alternate).unwrap().rgb,
            render(&original).unwrap().rgb
        );
    }
}

#[test]
fn fill_follows_fixed_angles_and_axial_flow() {
    let mut p = program(json!([fill()]));
    p["passes"][0]["items"][0]["fill"]["angle_jitter"] = json!(8);
    let angle = |s: &Brushstroke| {
        let (a, b) = (s.path[0], s.path[2]);
        (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees()
    };
    for s in strokes(&p) {
        assert!(angle(&s).abs() < 8.001);
    }

    p["passes"][0]["items"][0]["fill"]["angle"] = json!(37);
    for s in strokes(&p) {
        assert!((angle(&s) - 37.).abs() < 8.001);
    }
    p["passes"][0]["items"][0]["fill"]
        .as_object_mut()
        .unwrap()
        .remove("angle");
    let f = &mut p["passes"][0]["items"][0]["fill"];
    f["flow"] = json!([[20, 32, 0], [76, 32, 90]]);
    f["angle_jitter"] = json!(0);
    let mut near = [0; 2];
    for s in strokes(&p) {
        let [x, y] = s.path[1];
        for (i, ax) in [20., 76.].into_iter().enumerate() {
            if (x - ax).hypot(y - 32.) < 20. {
                assert!((angle(&s).abs() - 90. * i as f32).abs() < 0.001);
                near[i] += 1;
            }
        }
    }
    assert!(near.iter().all(|&n| n >= 3));

    // The midpoint of +85 and -85 degrees is vertical in doubled-angle space.
    p["passes"][0]["items"][0]["fill"]["flow"] = json!([[20, 32, 85], [76, 32, -85]]);
    assert!(strokes(&p).iter().all(|s| angle(s).abs() >= 84.99));
}

fn rectangle(item: Value, w: u32, h: u32) -> Value {
    let mut p = program(json!([item]));
    p["canvas"]["width"] = json!(w);
    p["canvas"]["height"] = json!(h);
    p["regions"]["area"]["points"] = json!([[0, 0], [w, 0], [w, h], [0, h]]);
    p
}

fn form_fill(field: Value, w: u32, h: u32) -> Value {
    rectangle(
        json!({"fill":{"seed":5,"tool":"flat","region":"area","color":"#c9b458",
        "field":field,"follow":true,"width":12,"length":120,"length_jitter":0}}),
        w,
        h,
    )
}

fn center(s: &Brushstroke) -> [f32; 2] {
    s.path[s.path.len() / 2]
}

fn from_field_center([x, y]: [f32; 2]) -> [f64; 2] {
    [f64::from(x) - 300., f64::from(y) - 300.]
}

#[test]
fn a_followed_stroke_stays_on_its_circle() {
    let mut p = form_fill(json!({"around":[300,300]}), 600, 600);
    let radius = |p| {
        let [x, y] = from_field_center(p);
        x.hypot(y)
    };
    for follow in [true, false] {
        p["passes"][0]["items"][0]["fill"]["follow"] = json!(follow);
        let (mut count, mut max_px, mut max_fraction) = (0, 0_f64, 0_f64);
        for s in strokes(&p) {
            let r = radius(center(&s));
            if r < 100. {
                continue;
            }
            assert_eq!(s.path.len(), if follow { 9 } else { 3 });
            count += 1;
            for point in s.path {
                let deviation = (radius(point) - r).abs();
                max_px = max_px.max(deviation);
                max_fraction = max_fraction.max(deviation / r);
            }
        }
        eprintln!(
            "circle follow={follow}, {count} sweeps, max {max_px:.6} px, max {:.6}%",
            100. * max_fraction
        );
        assert!(count > 100);
        if follow {
            assert!(max_fraction < 0.02);
        } else {
            assert!(max_fraction > 0.05);
        }
    }
}

#[test]
fn radial_strokes_point_at_their_centre() {
    // The centre is below the rectangle, so a backward trace cannot pass through it.
    let p = form_fill(json!({"radial":[300,300]}), 600, 200);
    let sweeps = strokes(&p);
    assert!(sweeps.len() > 50);
    let mut max_angle = 0_f64;
    for s in sweeps {
        let [cx, cy] = from_field_center(center(&s));
        assert_eq!(s.path.len(), 9);
        for point in s.path {
            let [x, y] = from_field_center(point);
            let angle = (cx * y - cy * x).atan2(cx * x + cy * y).to_degrees().abs();
            max_angle = max_angle.max(angle);
        }
    }
    eprintln!("radial max bearing deviation {max_angle:.6} degrees");
    assert!(max_angle < 1.);
}

#[test]
fn centred_fields_give_angle_zero_at_the_centre() {
    let mut p = program(
        json!([{"scatter":{"seed":5,"tool":"flat","region":"area","color":"#c9b458","spacing":1,"size":[1,1],"follow":true}}]),
    );
    // In scatter cell (0,0) with unit spacing both centre coordinates are exact 24-bit samples.
    p["regions"]["area"]["points"] = json!([[0, 0], [1, 0], [1, 1], [0, 1]]);
    let cell = center(&strokes(&p)[0]);
    for source in ["around", "radial"] {
        let scatter = &mut p["passes"][0]["items"][0]["scatter"];
        scatter["field"] = json!({source:cell, "squash":0.5});
        scatter["follow"] = json!(false);
        let sweeps = strokes(&p);
        let [s] = sweeps.as_slice() else {
            panic!("expected one cell")
        };
        let [a, b] = s.path.as_slice() else {
            panic!("expected two endpoints")
        };
        assert_eq!([a[1], b[1]], [cell[1]; 2]);
        assert!(a[0] < cell[0] && cell[0] < b[0]);
    }
}

#[test]
fn squash_makes_ellipses() {
    let p = form_fill(json!({"around":[300,300],"squash":0.5}), 180, 600);
    let ellipse = |p| {
        let [x, y] = from_field_center(p);
        x * x + (y / 0.5).powi(2)
    };
    let sweeps = strokes(&p);
    assert!(sweeps.len() > 50);
    let mut max_fraction = 0_f64;
    for s in sweeps {
        let r2 = ellipse(center(&s));
        assert_eq!(s.path.len(), 9);
        for point in s.path {
            max_fraction = max_fraction.max((ellipse(point) - r2).abs() / r2);
        }
    }
    eprintln!(
        "ellipse max squared-radius deviation {:.6}%",
        100. * max_fraction
    );
    assert!(max_fraction < 0.03);
}

#[test]
fn outline_along_follows_the_edges() {
    let mut p = rectangle(
        json!({"fill":{"seed":5,"tool":"flat","region":"area","color":"#c9b458",
        "width":10,"spacing":12,"field":{"outline":"along"}}}),
        400,
        200,
    );
    let along = strokes(&p);
    p["passes"][0]["items"][0]["fill"]["field"]["outline"] = json!("across");
    let across = strokes(&p);
    assert_eq!(along.len(), across.len());
    let axis = |s: &Brushstroke| {
        let [a, _, b] = s.path.as_slice() else {
            panic!("expected three points")
        };
        (b[1] - a[1]).atan2(b[0] - a[0])
    };
    let (mut horizontal, mut vertical) = (0, 0);
    let (mut edge_error, mut perpendicular_error) = (0_f32, 0_f32);
    for (a, b) in along.iter().zip(&across) {
        let [x, y] = center(a);
        assert_eq!(center(b), [x, y]);
        let angle = axis(a);
        perpendicular_error =
            perpendicular_error.max((axis(b) - angle).cos().abs().asin().to_degrees());
        if y.min(200. - y) <= 15. {
            horizontal += 1;
            edge_error = edge_error.max(angle.sin().abs().asin().to_degrees());
        }
        if x.min(400. - x) <= 15. && y.min(200. - y) > 40. {
            vertical += 1;
            edge_error = edge_error.max(angle.cos().abs().asin().to_degrees());
        }
    }
    eprintln!(
        "outline {horizontal} horizontal, {vertical} vertical, max edge error {edge_error:.6} degrees, perpendicular error {perpendicular_error:.6} degrees"
    );
    assert!(horizontal > 0 && vertical > 0);
    assert!(edge_error < 5. && perpendicular_error < 0.001);
}

#[test]
fn a_lost_edge_thins_out() {
    let mut p = rectangle(
        json!({"fill":{"seed":5,"tool":"flat","region":"area","color":"#c9b458","width":10}}),
        400,
        400,
    );
    p["regions"]["area"]["feather"] = json!(40);
    let coverage = |s: &Brushstroke| {
        let [x, y] = center(s);
        let dx = (-x).max(x - 400.);
        let dy = (-y).max(y - 400.);
        let signed = -dx.max(0.).hypot(dy.max(0.)) - dx.max(dy).min(0.);
        let t = (0.5 + signed / 80.).clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let fill = "/passes/0/items/0/fill";
    let kept = strokes(&p);
    assert!(kept.iter().all(|s| s.clip.is_some() && coverage(s) >= 0.5));
    p.pointer_mut(fill).unwrap()["edge"] = json!("lost");
    let lost = strokes(&p);
    assert!(lost.iter().all(|s| s.clip.is_none() && coverage(s) > 0.));
    assert!(lost.iter().any(|s| coverage(s) > 0.02 && coverage(s) < 0.5));
    p.pointer_mut(fill).unwrap()["clip"] = json!(true);
    let clipped = strokes(&p);
    assert_eq!(clipped.len(), lost.len());
    for (mut s, expected) in clipped.into_iter().zip(&lost) {
        assert!(s.clip.take().is_some());
        assert_eq!(&s, expected);
    }

    // The larger solid square supplies every candidate in the original feather band.
    p["regions"]["area"] = json!({"points":[[-50,-50],[450,-50],[450,450],[-50,450]]});
    let bins = |sweeps: &[Brushstroke]| {
        let mut counts = [0; 4];
        for c in sweeps.iter().map(coverage).filter(|&c| c > 0. && c < 1.) {
            counts[(4. * c) as usize] += 1;
        }
        counts
    };
    let candidates = bins(&strokes(&p));
    let accepted = bins(&lost);
    let fractions: [f64; 4] = std::array::from_fn(|i| {
        assert!(candidates[i] > 0 && accepted[i] <= candidates[i]);
        f64::from(accepted[i]) / f64::from(candidates[i])
    });
    eprintln!(
        "lost edge by coverage quartile, accepted {accepted:?} of {candidates:?}, fractions {fractions:.4?}"
    );
    assert!(fractions.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn width_jitter_varies_widths() {
    let mut p = rectangle(
        json!({"fill":{"seed":5,"tool":"flat","region":"area","color":"#c9b458","width":10,"width_jitter":0}}),
        400,
        400,
    );
    let nominal = strokes(&p);
    p["passes"][0]["items"][0]["fill"]["width_jitter"] = json!(0.3);
    let varied = strokes(&p);
    assert_eq!(nominal.len(), varied.len());
    let mut widths = Vec::new();
    for (a, b) in nominal.iter().zip(varied) {
        assert_eq!(a.width, StrokeWidth::Even(10.));
        assert_eq!((a.seed, &a.path), (b.seed, &b.path));
        let StrokeWidth::Even(w) = b.width else {
            panic!("expected an even width")
        };
        assert!((7.0..=13.0).contains(&w));
        widths.push(w);
    }
    widths.sort_by(f32::total_cmp);
    widths.dedup();
    eprintln!(
        "{} distinct widths, {:.6} to {:.6} px",
        widths.len(),
        widths[0],
        widths.last().unwrap()
    );
    assert!(widths.len() >= 10);
}

#[test]
fn followed_wobble_uses_the_local_normal_on_both_halves() {
    let mut p = form_fill(json!({"around":[300,300]}), 600, 600);
    let trace = strokes(&p);
    p["passes"][0]["items"][0]["fill"]["wobble"] = json!(8);
    let wobbled = strokes(&p);
    p["passes"][0]["items"][0]["fill"]["follow"] = json!(false);
    let straight = strokes(&p);
    let mut largest_wobble = 0_f64;
    for ((s, w), line) in trace.iter().zip(wobbled).zip(straight) {
        let [x, y] = from_field_center(center(s));
        let r = x.hypot(y);
        if r < 100. {
            continue;
        }
        assert_eq!(center(&w), center(&line));
        let [wx, wy] = from_field_center(center(&w));
        let amplitude = -((wx - x) * x + (wy - y) * y) / r;
        largest_wobble = largest_wobble.max(amplitude.abs());
        let last = s.path.len() - 1;
        assert_eq!([s.path[0], s.path[last]], [w.path[0], w.path[last]]);
        for i in 1..last {
            let [x, y] = from_field_center(s.path[i]);
            let angle = std::f64::consts::PI * i as f64 / last as f64;
            let offset = amplitude * angle.sin() / x.hypot(y);
            let [wx, wy] = from_field_center(w.path[i]);
            assert!((wx - (x - offset * x)).hypot(wy - (y - offset * y)) < 0.0002);
        }
    }
    assert!(largest_wobble > 7.);
}

#[test]
fn followed_scatter_uses_its_sampled_width_length_and_jitter() {
    let mut item = scatter();
    let s = &mut item["scatter"];
    s["angle"] = json!(35);
    s["angle_jitter"] = json!(25);
    s["aspect"] = json!([0.5, 12]);
    let mut p = program(json!([item]));
    let straight = strokes(&p);
    p["passes"][0]["items"][0]["scatter"]["follow"] = json!(true);
    let mut sizes = [false; 4];
    for (s, traced) in straight.iter().zip(strokes(&p)) {
        assert_eq!((s.seed, &s.width), (traced.seed, &traced.width));
        let StrokeWidth::Even(w) = s.width else {
            panic!("expected an even width")
        };
        let [a, b] = s.path.as_slice() else {
            panic!("expected a straight touch")
        };
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let n = ((dx.hypot(dy) * 0.5 / w).ceil() as usize).clamp(1, 4);
        sizes[n - 1] = true;
        assert_eq!(traced.path.len(), 2 * n + 1);
        for (i, [x, y]) in traced.path.iter().enumerate() {
            let t = i as f32 / (2 * n) as f32;
            assert!((x - (a[0] + t * dx)).hypot(y - (a[1] + t * dy)) < 0.0001);
        }
    }
    assert_eq!(sizes, [true; 4]);
}

#[test]
fn a_followed_flow_keeps_its_heading_across_the_angle_wrap() {
    let p = program(
        json!([{"scatter":{"seed":5,"tool":"round","region":"area","color":"#c9b458","spacing":16,
        "size":[8,8],"aspect":[10,10],"flow":[[48,0,85],[48,64,95]],"follow":true}}]),
    );
    let mut crossings = 0;
    for s in strokes(&p) {
        assert_eq!(s.path.len(), 9);
        let sign = (s.path[1][1] - s.path[0][1]).signum();
        // The doubled-angle mean wraps from +90 to -90 degrees at y = 32.
        if (s.path[0][1] - 32.) * (s.path[8][1] - 32.) < 0. {
            crossings += 1;
            assert!(
                s.path
                    .windows(2)
                    .all(|pair| sign * (pair[1][1] - pair[0][1]) > 9.9)
            );
        }
    }
    assert!(crossings > 0);
}

#[test]
fn a_tight_turn_keeps_consecutive_midpoint_steps_aligned() {
    let mut p = form_fill(json!({"around":[300,300],"squash":0.1}), 600, 600);
    p["passes"][0]["items"][0]["fill"]["spacing"] = json!(6);
    for s in strokes(&p) {
        let n = s.path.len() / 2;
        for half in [&s.path[..=n], &s.path[n..]] {
            for triple in half.windows(3) {
                let (a, b, c) = (triple[0], triple[1], triple[2]);
                let dot = (b[0] - a[0]) * (c[0] - b[0]) + (b[1] - a[1]) * (c[1] - b[1]);
                assert!(dot >= -0.001, "reversed step in {:?}", triple);
            }
        }
    }
}

#[test]
fn field_options_round_trip_and_skip_defaults() {
    let mut p = program(json!([fill(), scatter()]));
    let default = read(&p);
    let fill = &mut p["passes"][0]["items"][0]["fill"];
    fill["edge"] = json!("kept");
    fill["width_jitter"] = json!(0);
    fill["follow"] = json!(false);
    assert_eq!(read(&p), default);
    let saved = serde_json::to_value(&default).unwrap();
    for key in ["field", "follow", "edge", "width_jitter"] {
        assert!(saved["passes"][0]["items"][0]["fill"].get(key).is_none());
    }
    let fill = &mut p["passes"][0]["items"][0]["fill"];
    fill["field"] = json!({"around":[2,3],"squash":1});
    fill["follow"] = json!(true);
    fill["edge"] = json!("lost");
    fill["width_jitter"] = json!(0.5);
    p["passes"][0]["items"][1]["scatter"]["follow"] = json!(true);
    for field in [
        json!({"radial":[3,4],"squash":0.6}),
        json!({"outline":"along"}),
        json!({"outline":"across"}),
    ] {
        p["passes"][0]["items"][1]["scatter"]["field"] = field;
        let source = read(&p);
        let saved = serde_json::to_value(&source).unwrap();
        assert_eq!(
            saved["passes"][0]["items"][0]["fill"]["field"],
            json!({"around":[2.,3.]})
        );
        assert_eq!(read(&saved), source);
        let expanded = serde_json::to_value(source.expanded_program()).unwrap();
        assert_eq!(read(&expanded).expand().unwrap(), source.expand().unwrap());
    }
}

#[test]
fn mixtures_match_spectral_pigments_and_one_part_preserves_the_input() {
    let mut p = program(json!([stroke(), stroke()]));
    p["palette"] =
        json!({"blue":"#244db3","yellow":"#f2d23b","green":{"mix":[["blue",1],["yellow",1]]}});
    p["passes"][0]["items"][0]["stroke"]["color"] = json!("green");
    p["passes"][0]["items"][1]["stroke"]["color"] = json!({"mix":[["blue",7]]});
    let colors = strokes(&p);
    let blue = [36u8, 77, 179].map(|c| f32::from(c) / 255.);
    let yellow = [242u8, 210, 59].map(|c| f32::from(c) / 255.);
    let a = brushworks_kit::spectral::ks(blue.map(f64::from));
    let b = brushworks_kit::spectral::ks(yellow.map(f64::from));
    let expected =
        brushworks_kit::spectral::colour(&std::array::from_fn(|i| 0.5 * a[i] + 0.5 * b[i]))
            .0
            .map(|v| (v * 255.).round() as f32 / 255.);
    let green = |c: [f32; 3]| c[1] - c[0].max(c[2]);
    assert!(green(expected) > green(blue) && green(expected) > green(yellow));
    assert_eq!(colors[0].color, expected);
    assert_eq!(colors[1].color, blue);
}

#[test]
fn frames_count_whole_sweeps_and_dry_between_passes() {
    let mut p = program(json!([stroke(), stroke()]));
    p["passes"][0]["items"][0]["stroke"]["path"] = json!([[6, 15], [42, 18], [72, 22]]);
    p["passes"][0]["items"][0]["stroke"]["width"] = json!(18);
    let wet = json!({"stroke":{"seed":42,"tool":"flat","path":[[6,16],[72,22]],"width":12,"color":"#d94466","wet":1}});
    p["passes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"top","dry":true,"items":[wet]}));
    let original = read(&p);
    let mut frames = Vec::new();
    let result = render_with(&original, Some(2), &mut |f| frames.push(f)).unwrap();
    assert_eq!(
        (result.brushstrokes, result.pieces, result.passes),
        (3, 4, 2)
    );
    assert_eq!(
        frames
            .iter()
            .map(|f| (f.strokes_laid, f.after_pass.as_deref()))
            .collect::<Vec<_>>(),
        [(2, None), (2, Some("paint")), (3, Some("top"))]
    );
    assert_eq!(frames[0].rgb, frames[1].rgb);
    assert_eq!(frames[2].rgb, result.rgb);
    assert_eq!(result.rgb, render(&original).unwrap().rgb);
    p["passes"][1]["dry"] = json!(false);
    assert_ne!(result.rgb, render(&read(&p)).unwrap().rgb);
    assert!(render_with(&original, Some(0), &mut |_| {}).is_err());
}

#[test]
fn nib_carry_clip_and_brush_settings_reach_the_engine() {
    use brushworks::{Nib, Painting, Picked, Sweep, Tool, Width, sweep_path};
    let item = json!({"stroke":{"seed":28,"tool":"flat","nib":{"width":14,"angle":30,"edge":0.2},
        "path":[[8,18],[35,32],[66,22]],"color":"#ff0000","alt":"#ffff00","carry":"#0000ff",
        "load":1.5,"opacity":0.9,"pickup":1.5,"bend":0.1,"wet":0.8,"tooth":0.1,"alt_share":0.6,"softness":5,"ridges":0.5,
        "clip":{"points":[[12,12],[50,12],[50,50],[12,50]],"feather":2}}});
    let p = read(&program(json!([item])));
    assert!(matches!(
        p.expand().unwrap()[0].strokes[0],
        Brushstroke {
            width: StrokeWidth::Nib(_),
            brush: brushworks_program::Brush {
                softness: Some(5.),
                ridges: Some(0.5),
                ..
            },
            ..
        }
    ));
    let mut painting = Painting::with_size(96, 64, [210u8, 184, 144].map(|v| f32::from(v) / 255.));
    painting.weave_grain = true;
    painting.keep_wet();
    let ground = painting.lit();
    let rgb = [1., 0., 0.];
    let swept = Sweep {
        alt: [1., 1., 0.],
        picked: Picked::Along(&|t| [1. - t, 0., t]),
        load: 1.5,
        opacity: 0.9,
        pickup: 1.5,
        bend: 0.1,
        wet: 0.8,
        tooth: 0.1,
        alt_share: 0.6,
        softness: Some(5.),
        ridges: 0.5,
        ..Sweep::new(
            Tool::Flat,
            Width::Nib(Nib {
                width: 14.,
                angle: 30f32.to_radians(),
                edge: 0.2,
            }),
            rgb,
            28,
        )
    };
    let mut mask = Vec::new();
    for y in 10..52 {
        for x in 10..52 {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = (12. - x).max(x - 50.);
            let dy = (12. - y).max(y - 50.);
            let signed = -dx.max(0.).hypot(dy.max(0.)) - dx.max(dy).min(0.);
            let t = (0.5 + signed / 4.).clamp(0., 1.);
            mask.push(t * t * (3. - 2. * t));
        }
    }
    for piece in sweep_path(&[[8., 18.], [35., 32.], [66., 22.]], &swept) {
        painting.stroke(&piece, Some((&mask, [10, 10], [42, 42])));
    }
    let expected = painting.lit();
    assert_ne!(expected, ground);
    assert_eq!(render(&p).unwrap().rgb, expected);
}

#[test]
fn softness_is_optional_inherited_and_changes_only_the_strokes_that_set_it() {
    // paintings-B22. Unset, a stroke keeps the tool's own soft margin and the expanded program writes no softness;
    // set on a stroke or a named brush, it reaches every stroke that uses it and moves pixels.
    let plain = program(json!([stroke(), fill()]));
    let unset = read(&plain);
    assert!(strokes(&plain).iter().all(|s| s.brush.softness.is_none()));
    assert!(
        !serde_json::to_string(&unset.expanded_program())
            .unwrap()
            .contains("softness")
    );
    let mut soft = plain.clone();
    soft["passes"][0]["items"][0]["stroke"]["softness"] = json!(2.5);
    soft["brushes"] = json!({"broad":{"tool":"flat","softness":3}});
    soft["passes"][0]["items"][1]["fill"]["brush"] = json!("broad");
    let laid = strokes(&soft);
    assert_eq!(laid[0].brush.softness, Some(2.5));
    assert!(laid[1..].iter().all(|s| s.brush.softness == Some(3.)));
    let expanded = read(&soft).expanded_program();
    assert_eq!(
        read(&serde_json::to_value(&expanded).unwrap())
            .expand()
            .unwrap()[0]
            .strokes,
        laid
    );
    assert_ne!(
        render(&read(&soft)).unwrap().rgb,
        render(&unset).unwrap().rgb
    );
}

#[test]
fn ridges_is_optional_inherited_and_changes_only_the_strokes_that_set_it() {
    // paintings-C13. Unset keeps the brush's own relief and writes no ridges in the expanded program.
    // A fill inherits its named brush's relief and a stroke can override it.
    let plain = program(json!([stroke(), fill()]));
    let unset = read(&plain);
    assert!(strokes(&plain).iter().all(|s| s.brush.ridges.is_none()));
    assert!(
        !serde_json::to_string(&unset.expanded_program())
            .unwrap()
            .contains("ridges")
    );
    let mut level = plain.clone();
    level["brushes"] = json!({"broad":{"tool":"flat","ridges":0.5}});
    level["passes"][0]["items"][0]["stroke"]["brush"] = json!("broad");
    level["passes"][0]["items"][0]["stroke"]["ridges"] = json!(0.0);
    level["passes"][0]["items"][1]["fill"]["brush"] = json!("broad");
    let laid = strokes(&level);
    assert_eq!(laid[0].brush.ridges, Some(0.0));
    assert!(laid[1..].iter().all(|s| s.brush.ridges == Some(0.5)));
    let expanded = read(&level).expanded_program();
    assert_eq!(
        read(&serde_json::to_value(&expanded).unwrap())
            .expand()
            .unwrap()[0]
            .strokes,
        laid
    );
    assert_ne!(
        render(&read(&level)).unwrap().rgb,
        render(&unset).unwrap().rgb
    );
}

#[test]
fn a_knife_end_reaches_the_engine_and_only_the_knife_takes_it() {
    // paintings-B15. `end` (degrees) is the engine's `Sweep::end` (radians); unset keeps the knife's own ends and
    // writes nothing; a brush other than the knife refuses it, named or inline.
    use brushworks::{Painting, Sweep, Tool, Width, sweep_path};
    let slab = json!({"stroke":{"seed":9,"tool":"knife","path":[[20,32],[76,32]],"width":20,"color":"#e8e0d0","end":25}});
    let p = read(&program(json!([slab])));
    let laid = p.expand().unwrap().remove(0).strokes;
    assert_eq!(laid[0].brush.end, Some(25.));
    assert_eq!(
        read(&serde_json::to_value(p.expanded_program()).unwrap())
            .expand()
            .unwrap()[0]
            .strokes,
        laid
    );
    let mut painting = Painting::with_size(96, 64, [210u8, 184, 144].map(|v| f32::from(v) / 255.));
    painting.weave_grain = true;
    painting.keep_wet();
    let sweep = Sweep {
        end: Some(25f32.to_radians()),
        ..Sweep::new(
            Tool::Knife,
            Width::Even(20.),
            [232u8, 224, 208].map(|v| f32::from(v) / 255.),
            9,
        )
    };
    for piece in sweep_path(&[[20., 32.], [76., 32.]], &sweep) {
        painting.stroke(&piece, None);
    }
    assert_eq!(render(&p).unwrap().rgb, painting.lit());
    let mut own = slab.clone();
    own["stroke"].as_object_mut().unwrap().remove("end");
    let own = read(&program(json!([own])));
    assert!(
        !serde_json::to_string(&own.expanded_program())
            .unwrap()
            .contains("\"end\"")
    );
    assert_ne!(render(&own).unwrap().rgb, render(&p).unwrap().rgb);
    let mut flat = slab.clone();
    flat["stroke"]["tool"] = json!("flat");
    let error = Program::from_json(&program(json!([flat])).to_string())
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("passes[0].items[0].stroke.end:"),
        "{error}"
    );
    let mut named = program(
        json!([{"stroke":{"seed":9,"brush":"flat","path":[[20,32],[76,32]],"width":20,"color":"#e8e0d0","end":0}}]),
    );
    named["brushes"] = json!({"flat":{"tool":"flat"}});
    assert!(
        Program::from_json(&named.to_string())
            .unwrap_err()
            .to_string()
            .starts_with("passes[0].items[0].stroke.end:")
    );
    named["brushes"] = json!({"flat":{"tool":"flat","end":0}});
    assert!(
        Program::from_json(&named.to_string())
            .unwrap_err()
            .to_string()
            .starts_with("brushes.flat.end:")
    );
}

#[test]
fn a_smooth_region_round_trips_and_paints_a_curve() {
    // paintings-B21. `smooth` is written back only when set, survives expansion into each clipped stroke, and
    // changes what an 8-point ellipse's fill covers.
    let octagon: Vec<_> = (0..8)
        .map(|i| (f64::from(i) * std::f64::consts::TAU / 8.).sin_cos())
        .map(|(s, c)| [48. + 40. * c, 32. + 24. * s])
        .collect();
    let mut p = program(
        json!([{"fill":{"seed":5,"region":"jug","tool":"flat","spacing":4,"width":5,"length":10,"color":"#3a2a1a","clip":true}}]),
    );
    p["regions"]["jug"] = json!({"points": octagon});
    let plain = read(&p);
    assert!(!serde_json::to_string(&plain).unwrap().contains("smooth"));
    p["regions"]["jug"]["smooth"] = json!(true);
    let smooth = read(&p);
    let laid = smooth.expand().unwrap().remove(0).strokes;
    assert!(
        laid.iter()
            .all(|s| s.clip.as_ref().is_some_and(|r| r.smooth))
    );
    let expanded = serde_json::to_value(smooth.expanded_program()).unwrap();
    assert_eq!(read(&expanded).expand().unwrap()[0].strokes, laid);
    assert_eq!(
        render(&read(&expanded)).unwrap().rgb,
        render(&smooth).unwrap().rgb
    );
    assert_ne!(render(&smooth).unwrap().rgb, render(&plain).unwrap().rgb);
    p["regions"]["jug"]["smooth"] = json!(1);
    assert!(
        Program::from_json(&p.to_string())
            .unwrap_err()
            .to_string()
            .starts_with("regions.jug")
    );
}

#[test]
fn signed_cell_seeds_are_laid_in_hash_order() {
    let mut p = program(json!([scatter()]));
    p["regions"]["area"]["points"] = json!([[-8, -8], [16, -8], [16, 8], [-8, 8]]);
    let seeds: Vec<_> = strokes(&p).iter().map(|s| s.seed).collect();
    // Six cells at i = -1..=1 and j = -1..=0, sorted by channel 99.
    assert_eq!(
        seeds,
        [
            0x0b2d4724, 0xda76e217, 0xcef4e78b, 0xd7690f24, 0x05172081, 0xf59202d0
        ]
    );
}
