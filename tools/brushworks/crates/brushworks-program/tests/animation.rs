use brushworks_program::{Brushstroke, Program, figures, render, render_at};
use serde_json::{Value, json};

fn study() -> Value {
    serde_json::from_str(include_str!("fixtures/animation.json")).unwrap()
}

fn parse(v: &Value) -> Program {
    Program::from_json(&v.to_string()).unwrap()
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f64 {
    (f64::from(a[0]) - f64::from(b[0])).hypot(f64::from(a[1]) - f64::from(b[1]))
}

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected}, tolerance {tolerance}"
    );
}

#[test]
fn the_rest_frame_is_the_static_painting() {
    let mut doc = study();
    let tracks = doc["timeline"]["tracks"].as_array_mut().unwrap();
    tracks.extend([
        json!({"target":"figures.maid.place.at","keys":[[0,[80,108]],[2,[82,107]]]}),
        json!({"target":"items.milk.phase","keys":[[0,0],[2,1]]}),
        json!({"target":"items.milk.opacity","keys":[[0,0.8],[2,0.3]]}),
        json!({"target":"items.face.light.opacity","keys":[[0,0.8],[2,0.25]]}),
    ]);
    let p = parse(&doc);
    let rest = p.expand().unwrap();
    assert_eq!(p.expand_at(0.).unwrap(), rest);
    let rgb = render(&p).unwrap().rgb;
    assert_eq!(render_at(&p, 0.).unwrap().rgb, rgb);
    let report = figures(&p).unwrap().pop().unwrap();
    assert_eq!(report.canon, "loomis-bust");
    assert_eq!(
        report
            .solids
            .iter()
            .map(|s| s.region.as_str())
            .collect::<Vec<_>>(),
        [
            "maid.ball",
            "maid.head",
            "maid.ribcage",
            "maid.shoulders",
            "maid.neck",
            "maid.cap"
        ]
    );
    assert!(report.landmarks.iter().any(|l| l.name == "shoulder-r"));
    assert!(
        report
            .faces
            .iter()
            .any(|f| f.region == "maid.head.forehead-r" && f.color.is_some())
    );

    doc.as_object_mut().unwrap().remove("timeline");
    for pass in doc["passes"].as_array_mut().unwrap() {
        for item in pass["items"].as_array_mut().unwrap() {
            let fields = item
                .as_object_mut()
                .unwrap()
                .values_mut()
                .next()
                .unwrap()
                .as_object_mut()
                .unwrap();
            fields.remove("id");
            fields.remove("on");
        }
    }
    let plain = parse(&doc);
    assert_eq!(plain.frame_count(), 1);
    assert_eq!(plain.frame_time(123), 0.);
    assert_eq!(plain.expand_at(123.).unwrap(), rest);
    assert_eq!(render(&plain).unwrap().rgb, rgb);
    let explicit = serde_json::to_value(p.expanded_program()).unwrap();
    assert!(explicit.get("timeline").is_none() && explicit.get("figures").is_none());
    for pass in explicit["passes"].as_array().unwrap() {
        for item in pass["items"].as_array().unwrap() {
            let stroke = item["stroke"].as_object().unwrap();
            assert!(!stroke.contains_key("id") && !stroke.contains_key("on"));
        }
    }
    assert_eq!(parse(&explicit).expand().unwrap(), rest);
}

#[test]
fn a_repose_moves_strokes_rather_than_replacing_them() {
    let p = parse(&study());
    let rest = p.expand().unwrap();
    assert_eq!(p.frame_count(), 48);
    assert!(rest.iter().all(|pass| !pass.strokes.is_empty()));
    // Each half of the loop traverses 8° in 24 steps with zero end tangents.
    // Smoothstep's maximum slope is 1.5, so Δyaw <= 0.5° per frame. At scale 50
    // the cap paths reach |x| <= 20 + 4 px and |z| <= 17.5 px from the head
    // pivot. The face path has |x| <= 2 and front depth < 16 px. Both yaw
    // lever arms are under 30 px. Arc length bounds chord length and its projection.
    let bound = 30. * 0.5_f64.to_radians() + 0.00002;
    let mut previous = rest.clone();
    let mut moved = [0_f64; 2];
    for k in 0..=p.frame_count() {
        let t = p.frame_time(k);
        assert_eq!(t, k as f64 / 12.);
        let frame = p.expand_at(t).unwrap();
        assert_eq!(frame.len(), rest.len());
        for (index, pass) in frame.iter().enumerate() {
            assert_eq!(pass.strokes.len(), rest[index].strokes.len());
            if index >= 2 {
                assert_eq!(pass, &rest[index]); // chest, stream and background hold still
                assert_eq!(
                    serde_json::to_vec(&pass.strokes).unwrap(),
                    serde_json::to_vec(&rest[index].strokes).unwrap()
                );
                continue;
            }
            for ((s, r), prev) in pass
                .strokes
                .iter()
                .zip(&rest[index].strokes)
                .zip(&previous[index].strokes)
            {
                assert_eq!(s.path.len(), r.path.len());
                for ((&point, &rest_point), &prev_point) in
                    s.path.iter().zip(&r.path).zip(&prev.path)
                {
                    let step = distance(point, prev_point);
                    assert!(step <= bound, "frame {k}, {} px > {bound}", step);
                    if k == 24 {
                        moved[index] = moved[index].max(distance(point, rest_point));
                    }
                }
                let (clip, rest_clip) = (s.clip.as_ref().unwrap(), r.clip.as_ref().unwrap());
                assert_eq!(
                    (clip.feather, clip.smooth),
                    (rest_clip.feather, rest_clip.smooth)
                );
                if k == 24 {
                    assert_ne!(clip.points, rest_clip.points);
                }
                let mut expected: Brushstroke = r.clone();
                expected.path.clone_from(&s.path);
                expected.clip.clone_from(&s.clip);
                expected.brush.opacity = s.brush.opacity;
                assert_eq!(s, &expected); // includes order, seed, colours, widths and every other brush setting
            }
        }
        previous = frame;
    }
    assert!(moved.iter().all(|&d| d > 0.5), "{moved:?}");

    // A translated parent carries both child solids and the chest. A clip vertex
    // follows exactly the same map as a path point at the same rest position.
    let mut doc = study();
    doc["timeline"]["tracks"] = json!([{"target":"figures.maid.place.at","keys":[[1,[83,106]]]}]);
    let translated = parse(&doc).expand_at(0.).unwrap();
    for (p, original) in translated.iter().zip(&rest).take(3) {
        for (s, r) in p.strokes.iter().zip(&original.strokes) {
            let vertices = |s: &Brushstroke| s.clip.as_ref().unwrap().points.clone();
            let rest_clip = vertices(r);
            let clip = vertices(s);
            for (&[x, y], &posed) in r
                .path
                .iter()
                .chain(&rest_clip)
                .zip(s.path.iter().chain(&clip))
            {
                assert!(distance(posed, [x + 3., y - 2.]) < 0.00002);
            }
        }
    }

    // Opacity replaces every touch's brush value. Smooth overshoot is clipped
    // at either end of the opacity range, and times outside the keys hold.
    doc["timeline"]["tracks"] = json!([
        {"target":"items.cap.opacity","ease":"smooth","keys":[[1,0],[2,1],[3,1],[4,0]]},
        {"target":"items.flecks.opacity","ease":"smooth","keys":[[1,1],[2,0],[3,0],[4,1]]},
        {"target":"items.face.light.opacity","keys":[[1,0.25],[3,0.75]]}
    ]);
    let p = parse(&doc);
    for (t, cap, flecks, face) in [
        (-1., 0., 1., 0.25),
        (2.5, 1., 0., 0.625),
        (10., 0., 1., 0.75),
    ] {
        let frame = p.expand_at(t).unwrap();
        assert!(frame[0].strokes.iter().all(|s| s.brush.opacity == cap));
        assert!(frame[4].strokes.iter().all(|s| s.brush.opacity == flecks));
        assert_eq!(frame[1].strokes[0].brush.opacity, face);
    }
    doc["timeline"]["tracks"] =
        json!([{"target":"figures.maid.place.at","keys":[[0,[1e40,-1e40]]]}]);
    let frame = parse(&doc).expand_at(0.).unwrap();
    let s = &frame[1].strokes[0];
    assert!(
        s.path
            .iter()
            .chain(&s.clip.as_ref().unwrap().points)
            .all(|&p| p == [f32::MAX, -f32::MAX])
    );
}

#[test]
fn a_plane_turning_away_fades_out_without_a_pop() {
    let mut doc = study();
    let stroke = &mut doc["passes"][1]["items"][0]["stroke"];
    stroke["on"] = json!("maid.ball");
    stroke["path"] = json!([[78, 60], [82, 60]]); // anchor on the ball's forward normal
    doc["timeline"]["tracks"] =
        json!([{"target":"figures.maid.pose.head","keys":[[0,[0,0,0]],[4,[120,0,0]]]}]);
    let p = parse(&doc);
    let original = p.expand().unwrap()[1].strokes[0].brush.opacity;
    let mut previous = original;
    for yaw in 0..=120 {
        let opacity = p.expand_at(f64::from(yaw) / 30.).unwrap()[1].strokes[0]
            .brush
            .opacity;
        let z = f64::from(yaw).to_radians().cos();
        let f = ((z + 0.2) / 1.2).clamp(0., 1.);
        near(
            f64::from(opacity),
            f64::from(original) * f * f * (3. - 2. * f),
            1e-6,
        );
        assert!(opacity <= previous && previous - opacity <= 0.1);
        if yaw == 0 {
            assert_eq!(opacity, original);
        } else if z <= -0.2 {
            assert_eq!(opacity, 0.);
        }
        previous = opacity;
    }
}

#[test]
fn a_stream_touch_wraps_invisibly() {
    let mut doc = study();
    doc["timeline"]["tracks"] = json!([
        {"target":"items.milk.phase","keys":[[0,0],[1,1]]},
        {"target":"items.milk.opacity","keys":[[0,0.6]]}
    ]);
    let p = parse(&doc);
    let rest = p.expand().unwrap();
    let base = 0.6_f32;
    // Channel zero at (k, 0) for stream seed 23, in touch order.
    assert_eq!(
        rest[3].strokes.iter().map(|s| s.seed).collect::<Vec<_>>(),
        [
            0x9647051b, 0xe0c5ec5a, 0xeaa1fe0f, 0xd0868b7e, 0x782801ca, 0x85ea88c6, 0x912dde96,
            0x161ddb37
        ]
    );
    let mut previous = p.expand_at(0.).unwrap()[3].strokes.clone();
    let mut wraps = [0; 8];
    for step in 1..=200 {
        let t = f64::from(step) / 200.;
        let frame = p.expand_at(t).unwrap();
        assert_eq!(frame[3].strokes.len(), 8);
        for (k, s) in frame[3].strokes.iter().enumerate() {
            assert_eq!(s.seed, rest[3].strokes[k].seed);
            let centre = (k as f64 / 8. + t).fract() * 60.;
            let x = (centre.min(60. - centre) / 8.).clamp(0., 1.);
            near(
                f64::from(s.brush.opacity),
                f64::from(base) * x * x * (3. - 2. * x),
                1e-6,
            );
            let (lo, hi) = ((centre - 4.).max(0.), (centre + 4.).min(60.));
            assert_eq!(s.path.len(), 5);
            for (i, &point) in s.path.iter().enumerate() {
                let arc = lo + (hi - lo) * i as f64 / 4.;
                let expected = [
                    (20. + arc.min(30.)) as f32,
                    (130. - (arc - 30.).max(0.)) as f32,
                ];
                assert!(distance(point, expected) < 0.00002);
            }
            let prev = &previous[k];
            if distance(s.path[2], prev.path[2]) > 20. {
                assert!(s.brush.opacity.max(prev.brush.opacity) <= 0.02 * base);
                wraps[k] += 1;
            } else {
                assert!((s.brush.opacity - prev.brush.opacity).abs() <= 0.1);
            }
        }
        previous.clone_from(&frame[3].strokes);
    }
    assert_eq!(wraps, [1; 8]);
    doc["timeline"]["tracks"][0]["keys"] = json!([[0, -0.5], [2, 1.5]]);
    let shifted = parse(&doc);
    assert_eq!(
        shifted.expand_at(0.).unwrap()[3],
        shifted.expand_at(2.).unwrap()[3]
    );
    assert_ne!(
        shifted.expand_at(0.).unwrap()[3].strokes[0].path,
        previous[0].path
    );
    doc["passes"][3]["items"][0]["stream"]["path"] = json!([[9, 8], [9, 8], [9, 8]]);
    doc["passes"][3]["items"][0]["stream"]["fade"] = json!(0);
    let still = parse(&doc).expand_at(1.).unwrap();
    assert_eq!(still[3].strokes.len(), 8);
    assert!(
        still[3]
            .strokes
            .iter()
            .all(|s| s.path == [[9., 8.]; 5] && s.brush.opacity == base)
    );
}

#[test]
fn a_loop_is_seamless() {
    let mut doc = study();
    doc["passes"][1]["items"][0]["stroke"]["path"] = json!([[0, 60], [2, 60]]);
    doc["timeline"]["tracks"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "target":"figures.maid.place.at", "ease":"smooth",
            "keys":[[0,[80,108]],[0.5,[83,108]],[3,[77,108]],[4,[80,108]]]
        }));
    // The chest stays unrotated, so the x displacement of its probe reads the
    // translation curve directly through the public API, even close to the seam.
    doc["passes"][1]["items"][0]["stroke"]["on"] = json!("maid.ribcage");
    let p = parse(&doc);
    let x = |t| f64::from(p.expand_at(t).unwrap()[1].strokes[0].path[0][0]);
    assert_eq!(x(4.), x(0.));
    // This four-sample one-sided derivative is exact for each cubic segment.
    // The nonuniform periodic tangent is (83 - 77) / (0.5 + 4 - 3) = 4 px/s.
    let derivative =
        |t, h| (-11. * x(t) + 18. * x(t + h) - 9. * x(t + 2. * h) + 2. * x(t + 3. * h)) / (6. * h);
    let (left, right) = (derivative(4., -1. / 16.), derivative(0., 1. / 16.));
    near(left, 4., 4e-6);
    near(right, left, left.abs() * 1e-6);
    let start = p.expand_at(0.).unwrap();
    let end = p.expand_at(4.).unwrap();
    for (a, b) in start.iter().zip(&end) {
        for (s, r) in a.strokes.iter().zip(&b.strokes) {
            assert!(
                s.path
                    .iter()
                    .zip(&r.path)
                    .all(|(&p, &q)| distance(p, q) < 1e-4)
            );
        }
    }
}

#[test]
fn depth_is_continuous_across_an_outline() {
    let mut doc = study();
    let figure = &mut doc["figures"]["maid"];
    figure["place"] = json!({"at":[80,146],"scale":128});
    figure["stretch"] = json!([1, 1, 0.75]);
    figure["attach"][0]["ellipsoid"] =
        json!({"centre":[0,0.0625,-0.0625],"radii":[0.375,0.25,0.5]});
    // A quarter turn about the chest exposes rest world depth as canvas x.
    doc["timeline"]["tracks"] =
        json!([{"target":"figures.maid.pose.chest","keys":[[0,[0,0,0]],[1,[90,0,0]]]}]);
    let radius = 0.16 * 0.75_f64.cbrt();
    for (solid, x0, y, rx, rz, z0) in [
        (
            "cap",
            0.,
            0.96 + 0.0625,
            0.375,
            0.375,
            (0.02 - 0.0625) * 0.75,
        ),
        ("shoulders", 0.78, -0.14, radius, radius, -0.16 * 0.75),
    ] {
        let edge = 80. + (x0 + rx) * 128.;
        let line: Vec<_> = (-40..=40)
            .map(|i| {
                [
                    (edge + 0.05 * f64::from(i)) as f32,
                    (146. - 128. * y) as f32,
                ]
            })
            .collect();
        let stroke = &mut doc["passes"][1]["items"][0]["stroke"];
        stroke["on"] = json!(format!("maid.{solid}"));
        stroke["path"] = json!(line);
        stroke.as_object_mut().unwrap().remove("widths");
        stroke["width"] = json!(1);
        let posed = parse(&doc).expand_at(1.).unwrap();
        let depths: Vec<_> = posed[1].strokes[0]
            .path
            .iter()
            .map(|p| (f64::from(p[0]) - 80.) / 128.)
            .collect();
        for (&[x, _], &z) in line.iter().zip(&depths) {
            let u = ((f64::from(x) - 80.) / 128. - x0) / rx;
            near(z, z0 + rz * (1. - u * u).max(0.).sqrt(), 2e-6);
        }
        // The steepest step ends at the silhouette. With d = 0.05 / 128,
        // ΔZ <= rz sqrt(2d/rx): 0.0172 head units for the cap, 0.0107 for
        // the shoulder end. 0.02 includes f32 coordinate rounding.
        assert!(
            depths.windows(2).all(|z| (z[0] - z[1]).abs() < 0.02),
            "{solid}"
        );
    }

    // For a tilted ellipse, closest-approach depth itself varies outside the
    // outline. A further quarter turn reads that depth relative to the head.
    doc["figures"]["maid"]["pose"]["head"] = json!([30, 0, 0]);
    doc["figures"]["maid"]["attach"][0]["ellipsoid"] =
        json!({"centre":[0,0,0],"radii":[0.5,0.35,0.25]});
    doc["timeline"]["tracks"][0] =
        json!({"target":"figures.maid.pose.head","keys":[[0,[30,0,0]],[1,[120,0,0]]]});
    let (rx, rz) = (0.5_f64, 0.25 * 0.75_f64);
    let (sin, cos) = 30_f64.to_radians().sin_cos();
    let variance = (rx * cos).powi(2) + (rz * sin).powi(2);
    let slope = sin * cos * (rz.powi(2) - rx.powi(2)) / variance;
    let path =
        [-0.6, -0.2, 0., 0.25, 0.6].map(|x| [(80. + 128. * x) as f32, (146. - 128. * 0.96) as f32]);
    doc["passes"][1]["items"][0]["stroke"]["on"] = json!("maid.cap");
    doc["passes"][1]["items"][0]["stroke"]["path"] = json!(path);
    let frame = parse(&doc).expand_at(1.).unwrap();
    for (&[x, _], p) in path.iter().zip(&frame[1].strokes[0].path) {
        let x = (f64::from(x) - 80.) / 128.;
        let depth = slope * x + rx * rz / variance.sqrt() * (1. - x * x / variance).max(0.).sqrt();
        near((f64::from(p[0]) - 80.) / 128., depth, 2e-6);
    }

    // For a box yawed 45°, the two front-facing planes meet at x = 0.
    // Their lower envelope continues on both sides beyond the projected box.
    doc["figures"]["maid"]["stretch"] = json!([1, 1, 1]);
    doc["figures"]["maid"]["pose"]["head"] = json!([45, 0, 0]);
    doc["figures"]["maid"]["attach"][0] =
        json!({"name":"cap","joint":"head","box":{"centre":[0,0,0],"size":[0.5,0.5,0.5]}});
    doc["timeline"]["tracks"][0]["keys"] = json!([[0, [45, 0, 0]], [1, [135, 0, 0]]]);
    let frame = parse(&doc).expand_at(1.).unwrap();
    for (&[x, _], p) in path.iter().zip(&frame[1].strokes[0].path) {
        near(
            (f64::from(p[0]) - 80.) / 128.,
            0.25 * 2_f64.sqrt() - ((f64::from(x) - 80.) / 128.).abs(),
            2e-6,
        );
    }
}

#[test]
fn a_point_far_outside_its_solid_moves_like_a_point_beside_it() {
    // A stroke on the head's planes whose end lies far outside their outline (the case that threw a cap stroke
    // 150 px in one frame of the Milkmaid: the front planes' continuation runs steeply away past the silhouette).
    // Its depth is held within the solid's own depth range, so a 4° yaw moves each point by at most
    // (its distance from the head's axis + the solid's depth extent) × sin 4°.
    let mut doc = study();
    doc["passes"] = json!([{"name": "far", "items": [
        {"stroke": {"on": "maid.head", "seed": 3, "tool": "round", "color": "light", "width": 3, "path": [[80, 50], [150, 20], [155, 150]]}}
    ]}]);
    doc["timeline"]["tracks"] =
        json!([{"target": "figures.maid.pose.head", "keys": [[0, [0, 0, 0]], [4, [4, 0, 0]]]}]);
    let p = parse(&doc);
    let rest = p.expand().unwrap();
    let turned = p.expand_at(4.).unwrap();
    let head_x = 80.;
    let depth_extent = 0.53 * 50. * 2.; // the planes' vertices reach about 0.53 head units either side of the joint
    for (&a, &b) in rest[0].strokes[0]
        .path
        .iter()
        .zip(&turned[0].strokes[0].path)
    {
        let lever = (f64::from(a[0]) - head_x).abs() + depth_extent;
        let bound = lever * 4_f64.to_radians().sin() + 0.5;
        assert!(
            distance(a, b) <= bound,
            "{a:?} -> {b:?}: {} px > {bound}",
            distance(a, b)
        );
    }
}
