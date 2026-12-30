use brushworks_program::Program;
use serde_json::{Value, json};

fn example() -> Value {
    serde_json::from_str(include_str!("fixtures/example.json")).unwrap()
}
fn invalid(v: &Value, path: &str) {
    let error = Program::from_json(&v.to_string()).unwrap_err().to_string();
    assert!(
        error.starts_with(&format!("{path}:")),
        "expected {path}, got {error}"
    );
}

fn invalid_scatter(key: &str, value: Value, field_path: &str) {
    let mut p = example();
    p["passes"][1]["items"][0]["scatter"][key] = value;
    invalid(&p, &format!("passes[1].items[0].scatter.{field_path}"));
}

#[test]
fn both_program_decoders_reject_repeated_top_level_fields() {
    let source = example().to_string();
    for key in ["passes", r"pa\u0073ses", "canvas"] {
        let duplicate = format!(r#"{{"{key}":null,{}"#, &source[1..]);
        let message = if key == "canvas" {
            "duplicate field `canvas`"
        } else {
            "duplicate field `passes`"
        };
        for error in [
            Program::from_json(&duplicate).unwrap_err().to_string(),
            serde_json::from_str::<Program>(&duplicate)
                .unwrap_err()
                .to_string(),
        ] {
            assert!(error.contains(message), "{error}");
        }
    }
}

#[test]
fn both_program_decoders_reject_repeated_named_entries() {
    let source = example().to_string();
    for (map, name, escaped, first) in [
        ("palette", "blue", r"bl\u0075e", json!("#ff0000")),
        ("brushes", "broad", r"br\u006fad", json!({"tool":"round"})),
        (
            "regions",
            "water",
            r"wa\u0074er",
            json!({"points":[[0,0],[144,0],[144,96]]}),
        ),
    ] {
        let start = format!(r#""{map}":{{"#);
        assert!(source.contains(&start));
        for spelling in [name, escaped] {
            let duplicate = source.replacen(&start, &format!(r#"{start}"{spelling}":{first},"#), 1);
            let expected = format!("duplicate field `{name}`");
            for error in [
                Program::from_json(&duplicate).unwrap_err().to_string(),
                serde_json::from_str::<Program>(&duplicate)
                    .unwrap_err()
                    .to_string(),
            ] {
                assert!(error.contains(map) && error.contains(&expected), "{error}");
            }
        }
    }
}

#[test]
fn unknown_fields_name_their_object_and_key() {
    for (pointer, path) in [
        ("", "bogus"),
        ("/canvas", "canvas.bogus"),
        ("/brushes/broad", "brushes.broad.bogus"),
        ("/regions/water", "regions.water.bogus"),
        ("/palette/shallows", "palette.shallows.bogus"),
        ("/passes/0", "passes[0].bogus"),
        ("/passes/0/items/0/fill", "passes[0].items[0].fill.bogus"),
        (
            "/passes/1/items/0/scatter",
            "passes[1].items[0].scatter.bogus",
        ),
        (
            "/passes/0/items/1/stroke",
            "passes[0].items[1].stroke.bogus",
        ),
    ] {
        let mut v = example();
        v.pointer_mut(pointer).unwrap()["bogus"] = json!(1);
        invalid(&v, path);
    }
}

#[test]
fn unknown_palette_name() {
    let mut p = example();
    p["passes"][0]["items"][1]["stroke"]["alt"] = json!("missing");
    invalid(&p, "passes[0].items[1].stroke.alt");
}

#[test]
fn unknown_palette_name_in_scatter_alt() {
    let mut p = example();
    p["passes"].as_array_mut().unwrap().remove(0);
    let scatter = &mut p["passes"][0]["items"][0]["scatter"];
    scatter["density"] = json!(0);
    scatter["alt"] = json!("missing");
    invalid(&p, "passes[0].items[0].scatter.alt");
}

#[test]
fn unknown_brush_name() {
    let mut p = example();
    p["passes"][0]["items"][0]["fill"]["brush"] = json!("missing");
    invalid(&p, "passes[0].items[0].fill.brush");
}

#[test]
fn unknown_region_name() {
    let mut p = example();
    p["passes"][1]["items"][0]["scatter"]["region"] = json!("missing");
    invalid(&p, "passes[1].items[0].scatter.region");
}

#[test]
fn conflicting_width_forms() {
    let mut p = example();
    p["passes"][0]["items"][1]["stroke"]["width"] = json!(6);
    invalid(&p, "passes[0].items[1].stroke.width");
}

#[test]
fn widths_must_match_points() {
    let mut p = example();
    p["passes"][0]["items"][1]["stroke"]["widths"] = json!([1, 2]);
    invalid(&p, "passes[0].items[1].stroke.widths");
}

#[test]
fn canvas_limits() {
    for (field, v) in [("width", 2049), ("height", 15)] {
        let mut p = example();
        p["canvas"][field] = json!(v);
        invalid(&p, &format!("canvas.{field}"));
    }
}

#[test]
fn too_many_or_too_few_points() {
    for n in [1, 4097] {
        let mut p = example();
        p["passes"][0]["items"][1]["stroke"]["path"] = json!(vec![[0, 0]; n]);
        invalid(&p, "passes[0].items[1].stroke.path");
        p = example();
        p["regions"]["water"]["points"] = json!(vec![[0, 0]; n]);
        invalid(&p, "regions.water.points");
    }
}

#[test]
fn cycle_names_the_palette_entry() {
    let mut p = example();
    p["palette"]["a"] = json!({"mix":[["b",1]]});
    p["palette"]["b"] = json!({"mix":[["a",1]]});
    invalid(&p, "palette.b.mix[0][0]");
}

#[test]
fn palette_depth_is_checked_even_after_resolving_an_entry() {
    let mut p = example();
    p["palette"]["a0"] = json!("#4d9922");
    for i in 1..8 {
        p["palette"][format!("a{i}")] = json!(format!("a{}", i - 1));
    }
    assert!(Program::from_json(&p.to_string()).is_ok());
    p["palette"]["a8"] = json!("a7");
    invalid(&p, "palette.a1");
}

#[test]
fn brush_ranges_and_required_tool() {
    for (field, value) in [
        ("load", 4.01),
        ("load", -0.01),
        ("opacity", 1.01),
        ("pickup", 2.01),
        ("wet", 1.01),
        ("tooth", 2.01),
        ("alt_share", 1.01),
        ("bend", -2.01),
        ("bend", 2.01),
        ("softness", 0.0),
        ("softness", 600.01),
        ("ridges", -0.01),
        ("ridges", 1.01),
        ("end", 60.01),
        ("end", -60.01),
    ] {
        let mut p = example();
        p["brushes"]["unused"][field] = json!(value);
        invalid(&p, &format!("brushes.unused.{field}"));
        let mut p = example();
        p["passes"][0]["items"][1]["stroke"][field] = json!(value);
        invalid(&p, &format!("passes[0].items[1].stroke.{field}"));
    }
    let mut p = example();
    p["brushes"]["broad"]
        .as_object_mut()
        .unwrap()
        .remove("tool");
    invalid(&p, "passes[0].items[0].fill.tool");
}

#[test]
fn generation_and_width_limits() {
    for (field, value) in [
        ("size", json!([5, 2])),
        ("size", json!([1, 1201])),
        ("size", json!([0, 1])),
        ("spacing", json!(0)),
        ("aspect", json!([-1, 1])),
        ("density", json!(1.1)),
        ("bend", json!([-3, 0])),
        ("angle_jitter", json!(-1)),
        ("flow", json!([])),
    ] {
        let mut p = example();
        p["passes"][1]["items"][0]["scatter"][field] = value;
        invalid(&p, &format!("passes[1].items[0].scatter.{field}"));
    }
    let mut malformed = example();
    malformed["passes"][1]["items"][0]["scatter"]["flow"] = json!([[2, 1]]);
    invalid(&malformed, "passes[1].items[0].scatter.flow[0]");
    for (field, value) in [
        ("length", -1.),
        ("spacing", 0.),
        ("length_jitter", 1.1),
        ("width", 1200.1),
        ("wobble", -1.),
    ] {
        let mut p = example();
        p["passes"][0]["items"][0]["fill"][field] = json!(value);
        invalid(&p, &format!("passes[0].items[0].fill.{field}"));
    }
    let mut p = example();
    p["passes"][0]["items"][0]["fill"]["flow"] = json!([[0, 0, 45]]);
    invalid(&p, "passes[0].items[0].fill.flow");
}

fn field_program(field: Value) -> Value {
    let mut p = example();
    let f = &mut p["passes"][0]["items"][0]["fill"];
    f.as_object_mut().unwrap().remove("angle");
    f["field"] = field;
    p
}

#[test]
fn field_requires_an_object_with_exactly_one_source() {
    for field in [
        Value::Null,
        json!("along"),
        json!([]),
        json!({}),
        json!({"squash":2}),
        json!({"around":[0,0],"radial":[1,1]}),
        json!({"radial":[1,1],"outline":"across"}),
        json!({"outline":"along","squash":1}),
    ] {
        invalid(&field_program(field), "passes[0].items[0].fill.field");
    }
    for (field, suffix) in [
        (json!({"unknown":true}), "unknown"),
        (json!({"around":[10]}), "around"),
        (json!({"radial":[5,"x"]}), "radial[1]"),
        (json!({"radial":null,"around":[0,0]}), "radial"),
        (json!({"around":[0,0],"squash":null}), "squash"),
    ] {
        invalid(
            &field_program(field),
            &format!("passes[0].items[0].fill.field.{suffix}"),
        );
    }
}

#[test]
fn field_excludes_angle() {
    let mut p = field_program(json!({"around":[10,10]}));
    p["passes"][0]["items"][0]["fill"]["angle"] = json!(0);
    invalid(&p, "passes[0].items[0].fill.field");
}

#[test]
fn field_excludes_flow() {
    let mut p = example();
    p["passes"][1]["items"][0]["scatter"]["field"] = json!({"outline":"across"});
    invalid(&p, "passes[1].items[0].scatter.field");
}

#[test]
fn field_centre_must_be_finite() {
    for key in ["around", "radial"] {
        invalid(
            &field_program(json!({key:[1e40, 0]})),
            &format!("passes[0].items[0].fill.field.{key}"),
        );
    }
}

#[test]
fn squash_must_be_positive() {
    for k in [0., -0.5] {
        invalid(
            &field_program(json!({"radial":[0,0],"squash":k})),
            "passes[0].items[0].fill.field.squash",
        );
    }
}

#[test]
fn squash_must_be_finite() {
    invalid(
        &field_program(json!({"around":[0,0],"squash":1e40})),
        "passes[0].items[0].fill.field.squash",
    );
}

#[test]
fn unknown_outline_mode_names_the_field() {
    for mode in [json!("diagonal"), json!({"along":null})] {
        invalid(
            &field_program(json!({"outline":mode})),
            "passes[0].items[0].fill.field.outline",
        );
    }
}

#[test]
fn width_jitter_must_be_in_range() {
    let mut p = example();
    for jitter in [-0.01, 0.91] {
        p["passes"][0]["items"][0]["fill"]["width_jitter"] = json!(jitter);
        invalid(&p, "passes[0].items[0].fill.width_jitter");
    }
}

#[test]
fn jittered_widths_must_fit_an_explicit_stroke() {
    let mut p = example();
    let fill = &mut p["passes"][0]["items"][0]["fill"];
    fill["width"] = json!(1200);
    fill["width_jitter"] = json!(0.9);
    invalid(&p, "passes[0].items[0].fill.width_jitter");
}

#[test]
fn unknown_edge_mode_names_the_fill_field() {
    let mut p = example();
    for mode in [json!("hard"), json!({"lost":null})] {
        p["passes"][0]["items"][0]["fill"]["edge"] = mode;
        invalid(&p, "passes[0].items[0].fill.edge");
    }
}

#[test]
fn flattened_follow_requires_a_boolean() {
    let mut p = example();
    p["passes"][1]["items"][0]["scatter"]["follow"] = json!(1);
    invalid(&p, "passes[1].items[0].scatter.follow");
}

#[test]
fn clump_size_must_be_positive() {
    invalid_scatter("clump", json!({"size":0,"amount":0}), "clump.size");
}

#[test]
fn clump_size_must_be_a_number() {
    invalid_scatter("clump", json!({"size":"NaN","amount":1}), "clump.size");
}

#[test]
fn clump_amount_must_be_at_most_one() {
    invalid_scatter("clump", json!({"size":60,"amount":1.5}), "clump.amount");
}

#[test]
fn clump_amount_rejects_an_array() {
    invalid_scatter("clump", json!({"size":60,"amount":[]}), "clump.amount");
}

#[test]
fn clump_coverage_requires_a_finite_number_in_range() {
    for coverage in [
        json!(0.01),
        json!(0.99),
        json!(1e40),
        json!("0.5"),
        Value::Null,
    ] {
        invalid_scatter(
            "clump",
            json!({"size":60,"amount":1,"coverage":coverage}),
            "clump.coverage",
        );
    }
}

#[test]
fn size_bias_must_be_positive() {
    invalid_scatter("size_bias", json!(0), "size_bias");
}

#[test]
fn size_bias_must_be_at_most_ten() {
    invalid_scatter("size_bias", json!(11), "size_bias");
}

#[test]
fn size_bias_rejects_an_object() {
    invalid_scatter("size_bias", json!({}), "size_bias");
}

#[test]
fn clump_rejects_unknown_keys() {
    invalid_scatter(
        "clump",
        json!({"size":60,"amount":1,"coverage":0.5,"bogus":0}),
        "clump.bogus",
    );
}

#[test]
fn clump_requires_an_object() {
    invalid_scatter("clump", json!([60, 1]), "clump");
}

#[test]
fn positive_weights_and_feather() {
    let mut p = example();
    p["palette"]["shallows"]["mix"][1][1] = json!(0);
    invalid(&p, "palette.shallows.mix[1][1]");
    let mut p = example();
    p["passes"][0]["items"][0]["fill"]["colors"][0][1] = json!(-1.);
    invalid(&p, "passes[0].items[0].fill.colors[0][1]");
    let mut p = example();
    p["regions"]["water"]["feather"] = json!(-1);
    invalid(&p, "regions.water.feather");
}

#[test]
fn generators_require_exactly_one_color_source() {
    for (i, kind) in [(0, "fill"), (1, "scatter")] {
        for extra in [None, Some("color"), Some("colors")] {
            let mut p = example();
            let g = p["passes"][i]["items"][0][kind].as_object_mut().unwrap();
            g.remove("color");
            g.remove("colors");
            if let Some(key) = extra {
                g.insert(
                    key.into(),
                    if key == "color" {
                        json!("blue")
                    } else {
                        json!([["blue", 1]])
                    },
                );
                g.insert(
                    "colors_by".into(),
                    json!({"reach":30,"places":[{"at":[0,0],"colors":[["blue",1]]}]}),
                );
            }
            let error = Program::from_json(&p.to_string()).unwrap_err().to_string();
            assert_eq!(
                error,
                format!(
                    "passes[{i}].items[0].{kind}.colors: supply exactly one of color, colors and colors_by"
                )
            );
        }
    }
}

#[test]
fn colors_by_validates_each_place_at_its_path() {
    let place = json!({"at":[0,0],"colors":[["blue",1]]});
    let valid = json!({"reach":30,"places":[place]});
    for (pointer, value, suffix) in [
        ("/places", json!([]), ".places"),
        ("/places/0/colors", json!([]), ".places[0].colors"),
        ("/places/0/colors/0/1", json!(0), ".places[0].colors[0][1]"),
        ("/places/0/colors/0/1", json!(-1), ".places[0].colors[0][1]"),
        (
            "/places/0/colors/0/0",
            json!("missing"),
            ".places[0].colors[0][0]",
        ),
        (
            "/places/0/colors/0/0",
            json!("#zz1122"),
            ".places[0].colors[0][0]",
        ),
        ("/reach", json!(0), ".reach"),
        ("/reach", json!(-3), ".reach"),
        ("/reach", json!(1e40), ".reach"),
        ("/places/0/at", json!([1e40, 0]), ".places[0].at"),
        (
            "/places/0",
            json!({"at":[0,0],"colors":[["blue",1]],"extra":0}),
            ".places[0].extra",
        ),
        ("", json!({"reach":30,"places":[place],"extra":0}), ".extra"),
        ("/places/0", json!({"colors":[["blue",1]]}), ".places[0].at"),
        ("/places/0", json!({"at":[0,0]}), ".places[0].colors"),
        ("/places/0", json!([[0, 0], [["blue", 1]]]), ".places[0]"),
        ("", json!([30, [place]]), ""),
        ("", Value::Null, ""),
    ] {
        let mut plan = valid.clone();
        *plan.pointer_mut(pointer).unwrap() = value;
        let mut p = example();
        let g = &mut p["passes"][0]["items"][0]["fill"];
        g.as_object_mut().unwrap().remove("colors");
        g["colors_by"] = plan;
        invalid(&p, &format!("passes[0].items[0].fill.colors_by{suffix}"));
    }
    let mut p = example();
    p["passes"][0]["items"][1]["stroke"]["colors_by"] = valid;
    invalid(&p, "passes[0].items[1].stroke.colors_by");
}

#[test]
fn overflowing_place_weight_names_the_entry() {
    let mut p = example();
    let g = &mut p["passes"][0]["items"][0]["fill"];
    g.as_object_mut().unwrap().remove("colors");
    g["colors_by"] = json!({"reach":20,"places":[{"at":[0,0],"colors":[["blue","overflow"]]}]});
    let raw = p.to_string().replace("\"overflow\"", "1e999");
    let error = Program::from_json(&raw).unwrap_err().to_string();
    assert!(
        error.starts_with("passes[0].items[0].fill.colors_by.places[0].colors[0][1]:"),
        "{error}"
    );
}

#[test]
fn cell_budget_counts_examined_cells_even_at_zero_density() {
    let mut p = example();
    p["passes"][1]["items"][0]["scatter"]["density"] = json!(0);
    p["passes"][1]["items"][0]["scatter"]["spacing"] = json!(0.01);
    invalid(&p, "passes[1].items[0].scatter");
}

#[test]
fn stroke_budget_is_shared_across_passes() {
    let mut p = example();
    p["regions"]["water"] = json!({"points":[[0,0],[400,0],[400,250],[0,250]]});
    let s = json!({"scatter":{"region":"water","spacing":1,"size":[1,1],"seed":0,"tool":"flat","color":"#000000"}});
    p["passes"] = json!([{"name":"first","items":[s]},{"name":"second","items":[s]},
        {"name":"last","items":[{"stroke":{"seed":0,"tool":"flat","color":"#000000","width":1,"path":[[0,0],[1,1]]}}]}]);
    invalid(&p, "passes[2].items[0].stroke");
}

#[test]
fn seed_is_an_unsigned_32_bit_integer() {
    for bad in [json!(-1), json!(4_294_967_296u64)] {
        let mut p = example();
        p["passes"][0]["items"][1]["stroke"]["seed"] = bad;
        invalid(&p, "passes[0].items[1].stroke.seed");
    }
}

#[test]
fn format_required_keys_and_nested_field_types() {
    let mut p = example();
    p["format"] = json!("brushworks-program/2");
    invalid(&p, "format");
    let mut p = example();
    p["passes"][0]["items"][1]["stroke"]
        .as_object_mut()
        .unwrap()
        .remove("seed");
    invalid(&p, "passes[0].items[1].stroke.seed");
    let mut p = example();
    p["passes"][0]["items"][0]["fill"]["region"] = json!({"feather":1});
    invalid(&p, "passes[0].items[0].fill.region.points");
    let mut p = example();
    p["passes"][0]["items"][0]["fill"]["colors"][1][0] = json!({"mix":[[{"other":true},1]]});
    invalid(&p, "passes[0].items[0].fill.colors[1][0].mix[0][0].other");
}

#[test]
fn width_nib_and_clip_errors() {
    let mut p = example();
    let s = &mut p["passes"][0]["items"][1]["stroke"];
    s.as_object_mut().unwrap().remove("widths");
    s["width"] = json!(0);
    invalid(&p, "passes[0].items[1].stroke.width");
    let s = &mut p["passes"][0]["items"][1]["stroke"];
    s.as_object_mut().unwrap().remove("width");
    s["nib"] = json!({"width":1,"angle":35,"edge":1.1});
    invalid(&p, "passes[0].items[1].stroke.nib.edge");
    p["passes"][0]["items"][1]["stroke"]["nib"]["edge"] = json!(0.1);
    p["passes"][0]["items"][1]["stroke"]["clip"] = json!("missing");
    invalid(&p, "passes[0].items[1].stroke.clip");
}

#[test]
fn named_and_inline_mixtures_share_the_depth_limit() {
    let mut p = example();
    let mut component = json!("blue");
    for _ in 0..7 {
        component = json!({"mix":[[component,1]]});
    }
    p["canvas"]["ground"] = component.clone();
    assert!(Program::from_json(&p.to_string()).is_ok());
    p["canvas"]["ground"] = json!({"mix":[[component,1]]});
    invalid(&p, &format!("canvas.ground{}", ".mix[0][0]".repeat(8)));
}

#[test]
fn exactly_four_million_cells_fit() {
    let mut p = example();
    let mut item = p["passes"][1]["items"][0].clone();
    item["scatter"]["region"] = json!({"points":[[0,0],[2000,0],[2000,2000],[0,2000]]});
    item["scatter"]["spacing"] = json!(1);
    item["scatter"]["density"] = json!(0);
    p["passes"] = json!([{"name":"area","items":[item]}]);
    assert!(Program::from_json(&p.to_string()).is_ok());
    p["passes"][0]["items"][0]["scatter"]["region"]["points"][1][0] = json!(2001);
    invalid(&p, "passes[0].items[0].scatter");
}

#[test]
fn objects_require_field_names() {
    for (pointer, replacement, path) in [
        ("/canvas", json!([16, 16, "#000000"]), "canvas"),
        ("/passes/0", json!(["name", false, []]), "passes[0]"),
        (
            "/brushes/broad",
            json!(["flat", 1, 1, 0, 0, 0, 0, 0]),
            "brushes.broad",
        ),
        (
            "/regions/water",
            json!([[[0, 0], [1, 1], [2, 0]], 0]),
            "regions.water",
        ),
    ] {
        let mut p = example();
        *p.pointer_mut(pointer).unwrap() = replacement;
        invalid(&p, path);
    }
    let mut p = example();
    p["passes"][0]["items"][1]["stroke"]["nib"] = json!([7, 5, 0.3]);
    invalid(&p, "passes[0].items[1].stroke.nib");
}

fn animated() -> Value {
    serde_json::from_str(include_str!("fixtures/animation.json")).unwrap()
}

#[test]
fn item_bindings_identify_both_duplicate_paths_and_require_a_solid() {
    let mut p = animated();
    p["passes"][4]["items"][0]["scatter"]["id"] = json!("cap");
    let error = Program::from_json(&p.to_string()).unwrap_err().to_string();
    assert!(
        error.starts_with("passes[4].items[0].scatter.id:")
            && error.contains("passes[0].items[0].fill.id"),
        "{error}"
    );
    p["passes"][4]["items"][0]["scatter"]["id"] = json!("");
    invalid(&p, "passes[4].items[0].scatter.id");
    let mut p = animated();
    p.as_object_mut().unwrap().remove("timeline");
    for on in ["absent.cap", "maid.missing", "maid.head.cheek-l", "cap"] {
        p["passes"][3]["items"][0]["stream"]["on"] = json!(on);
        invalid(&p, "passes[3].items[0].stream.on");
    }
    for (field, value) in [("name", "head"), ("joint", "missing")] {
        let mut p = animated();
        p["figures"]["maid"]["attach"][0][field] = json!(value);
        invalid(&p, &format!("figures.maid.attach[0].{field}"));
    }
}

#[test]
fn timelines_validate_frame_counts_targets_and_keys() {
    for (field, value) in [
        ("duration", json!(0)),
        ("duration", json!(0.001)),
        ("duration", json!(0.11)),
        ("duration", json!(1e20)),
        ("fps", json!(0)),
        ("fps", json!(121)),
        ("fps", json!(1.5)),
        ("loop", json!(1)),
    ] {
        let mut p = animated();
        p["timeline"][field] = value;
        invalid(&p, &format!("timeline.{field}"));
    }
    for (target, keys, path) in [
        (
            "figures.stranger.pose.head",
            json!([[0, [0, 0, 0]]]),
            "target",
        ),
        (
            "figures.maid.pose.missing",
            json!([[0, [0, 0, 0]]]),
            "target",
        ),
        ("figures.maid.place.scale", json!([[0, 2]]), "target"),
        ("items.missing.opacity", json!([[0, 1]]), "target"),
        ("items.cap.phase", json!([[0, 0]]), "target"),
        ("items.cap.opacity", json!([[0, 1.01]]), "keys[0]"),
        ("items.cap.opacity", json!([[0, -0.1]]), "keys[0]"),
        ("items.cap.opacity", json!([[0, [1]]]), "keys[0]"),
        ("items.milk.phase", json!([[2, 0], [2, 1]]), "keys[1]"),
        ("items.milk.phase", json!([[3, 0], [1, 1]]), "keys[1]"),
        ("items.milk.phase", json!([[-1, 0]]), "keys[0]"),
        ("items.milk.phase", json!([[4.1, 0]]), "keys[0]"),
        ("items.milk.phase", json!([]), "keys"),
        ("figures.maid.pose.head", json!([[0, [1, 2]]]), "keys[0]"),
        ("figures.maid.place.at", json!([[0, 1]]), "keys[0]"),
    ] {
        let mut p = animated();
        p["timeline"]["tracks"] = json!([{"target":target,"keys":keys}]);
        invalid(&p, &format!("timeline.tracks[0].{path}"));
    }
    let mut p = animated();
    let track = p["timeline"]["tracks"][0].clone();
    p["timeline"]["tracks"].as_array_mut().unwrap().push(track);
    invalid(&p, "timeline.tracks[1].target");
    let mut p = animated();
    p["timeline"]["tracks"][0]["ease"] = json!("cubic");
    invalid(&p, "timeline.tracks[0].ease");
    p["timeline"]["tracks"][0] = json!(["items.milk.phase", "linear", [[0, 1]]]);
    invalid(&p, "timeline.tracks[0]");
}

#[test]
fn a_fit_supplies_the_root_and_placement_for_animation() {
    let mut p = animated();
    let figure = &mut p["figures"]["maid"];
    figure.as_object_mut().unwrap().remove("place");
    figure["fit"] =
        json!({"pit":[80,108],"shoulder-l":[123,115],"shoulder-r":[37,115],"brow":[80,59.25]});
    for target in ["figures.maid.pose.chest", "figures.maid.place.at"] {
        p["timeline"]["tracks"][0]["target"] = json!(target);
        invalid(&p, "timeline.tracks[0].target");
    }
    p["timeline"]["tracks"][0]["target"] = json!("figures.maid.pose.head");
    let p = Program::from_json(&p.to_string()).unwrap();
    assert_eq!(p.expand_at(0.).unwrap(), p.expand().unwrap());
    assert_eq!(p.expand_at(2.).unwrap()[2], p.expand().unwrap()[2]);
    assert_ne!(
        p.expand_at(2.).unwrap()[1].strokes[0].path,
        p.expand().unwrap()[1].strokes[0].path
    );
}

#[test]
fn streams_validate_touch_geometry_and_share_the_stroke_budget() {
    for (field, value) in [
        ("length", json!(0)),
        ("length", json!(1201)),
        ("count", json!(0)),
        ("count", json!(513)),
        ("width", json!(0)),
        ("fade", json!(-1)),
        ("path", json!([[0, 0]])),
        ("widths", json!([1, 1])),
        ("nib", json!({"width":1,"angle":0,"edge":1})),
        ("bend", json!(2.1)),
        ("color", json!("missing")),
    ] {
        let mut p = animated();
        p["passes"][3]["items"][0]["stream"][field] = value;
        invalid(&p, &format!("passes[3].items[0].stream.{field}"));
    }
    let mut p = example();
    let stream = json!({"stream":{"seed":0,"path":[[0,0],[2,0]],"count":512,"length":1,"width":1,"color":"blue","tool":"round"}});
    p["passes"] =
        json!([{"name":"full","items":vec![&stream;390]},{"name":"overflow","items":[stream]}]);
    invalid(&p, "passes[1].items[0].stream");
}
