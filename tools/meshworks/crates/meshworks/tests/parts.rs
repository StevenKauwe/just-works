//! Parts whose answers are worked out by hand, beside each. Every one is checked four ways: as drawn, moved off the
//! grid, and turned around the z axis twice. Outlines are smoothed by up to 0.0015 mm, so lengths may be off by twice
//! that and a little rounding. The defaults: 0.2 mm layers, 0.4 mm lines, 45 degrees, 10 mm bridges.
mod made;

use made::*;
use meshworks::{Finding, Kind, Mesh, Options, Report, Severity, Verdict};

fn check_with(part: &Part, options: &Options) -> Report {
    Mesh::from_corners(part.clone())
        .unwrap()
        .check(options)
        .unwrap()
}

/// Check a part in its four places, and hand each report over.
fn each(part: Part, look: impl Fn(&Report)) {
    for p in placed(&part) {
        look(&check_with(&p, &Options::default()));
    }
}

/// The findings that come from the layers, without those about the mesh or its foot.
fn printed(r: &Report) -> Vec<&Finding> {
    let mesh = [Kind::Hole, Kind::NonManifold, Kind::Flipped, Kind::Bed];
    r.findings
        .iter()
        .filter(|f| !mesh.contains(&f.kind))
        .collect()
}

fn only(r: &Report) -> &Finding {
    let found = printed(r);
    assert_eq!(found.len(), 1, "{found:#?}");
    found[0]
}

#[track_caller]
fn near(got: f64, want: f64, within: f64) {
    assert!(
        (got - want).abs() <= within,
        "{got} is not {want} ± {within}"
    );
}

#[track_caller]
fn heights(f: &Finding, from: f64, to: f64) {
    near(f.height[0], from, 1e-3);
    near(f.height[1], to, 1e-3);
}

#[test]
fn a_box_prints() {
    each(block([0.0; 3], [10.0, 20.0, 5.0]), |r| {
        assert_eq!(r.verdict, Verdict::Good);
        assert!(r.findings.is_empty(), "{:?}", r.findings);
        assert_eq!((r.layers, r.guessed_layers), (25, 0));
        near(r.bed_area, 200.0, 0.01);
        near(r.mesh.volume, 1000.0, 0.05);
        near(r.mesh.area, 2.0 * (200.0 + 50.0 + 100.0), 0.01);
        assert!(r.mesh.watertight);
        let m = &r.mesh;
        assert_eq!((m.triangles, m.vertices, m.shells), (12, 8, 1));
        assert_eq!(
            (
                m.open_edges,
                m.non_manifold_edges,
                m.flipped_triangles,
                m.degenerate_triangles
            ),
            (0, 0, 0, 0)
        );
        assert_eq!(
            (m.nested_shells, m.cavities, m.inside_out_shells),
            (Some(0), Some(0), Some(0))
        );
    });
}

/// Two posts 2 mm thick, `gap` apart, with a beam 2 mm thick over them from 10 mm up; 10 mm deep.
fn bridge(gap: f64) -> Part {
    let (a, b) = (2.0 + gap, 4.0 + gap);
    extrude(
        &[
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 10.0],
            [a, 10.0],
            [a, 0.0],
            [b, 0.0],
            [b, 12.0],
            [0.0, 12.0],
        ],
        10.0,
    )
}

#[test]
fn a_bridge_is_as_long_as_its_gap() {
    for (gap, severity) in [
        (3.0, Severity::Note),
        (9.9, Severity::Note),
        (10.1, Severity::Warning),
        (19.9, Severity::Warning),
        (20.1, Severity::Error),
    ] {
        each(bridge(gap), |r| {
            let f = only(r);
            assert_eq!((f.kind, f.severity), (Kind::Bridge, severity));
            near(f.span.unwrap(), gap, 0.002);
            near(f.area.unwrap(), gap * 10.0, 0.05);
            heights(f, 10.0, 10.2);
        });
    }
    // Where it is, as drawn.
    let r = check_with(&bridge(16.0), &Options::default());
    let b = only(&r).bounds;
    for (got, want) in b
        .min
        .iter()
        .chain(&b.max)
        .zip([2.0, 0.0, 10.0, 18.0, 10.0, 10.2])
    {
        near(*got, want, 0.001);
    }
}

/// The same bridge from three boxes that touch, and from three that overlap: what a slicer makes one.
#[test]
fn shells_that_touch_or_overlap_are_one() {
    for into in [0.0, 0.5] {
        let part = [
            block([0.0; 3], [2.0, 10.0, 10.0 + into]),
            block([18.0, 0.0, 0.0], [20.0, 10.0, 10.0 + into]),
            block([0.0, 0.0, 10.0], [20.0, 10.0, 12.0]),
        ];
        each(part.concat(), |r| {
            assert_eq!(r.mesh.shells, 3);
            assert_eq!(r.verdict, Verdict::Warnings);
            let f = only(r);
            assert_eq!((f.kind, f.severity), (Kind::Bridge, Severity::Warning));
            near(f.span.unwrap(), 16.0, 0.002);
        });
    }
    // Two boxes through each other: 2 × 100 - 25 mm² on the bed, and nothing to find.
    let boxes = [
        block([0.0; 3], [10.0; 3]),
        block([5.0, 5.0, 0.0], [15.0, 15.0, 10.0]),
    ];
    each(boxes.concat(), |r| {
        assert_eq!(r.verdict, Verdict::Good, "{:?}", r.findings);
        near(r.bed_area, 175.0, 0.05);
        near(r.mesh.volume, 2000.0, 0.1);
        assert_eq!(r.mesh.nested_shells, Some(0));
    });
}

#[test]
fn a_ledge_reaches_as_far_as_it_sticks_out() {
    for deep in [0.5, 5.0] {
        let part = extrude(
            &[
                [0.0, 0.0],
                [5.0, 0.0],
                [5.0, 10.0],
                [5.0 + deep, 10.0],
                [5.0 + deep, 12.0],
                [0.0, 12.0],
            ],
            8.0,
        );
        each(part, |r| {
            let f = only(r);
            assert_eq!(f.kind, Kind::Overhang);
            // Over two lines wide it is an error.
            assert_eq!(
                f.severity,
                if deep > 0.8 {
                    Severity::Error
                } else {
                    Severity::Warning
                }
            );
            near(f.reach.unwrap(), deep, 0.002);
            near(f.area.unwrap(), deep * 8.0, 0.02);
            near(f.angle.unwrap(), (deep / 0.2).atan().to_degrees(), 0.1);
            heights(f, 10.0, 10.2);
        });
    }
}

/// A 20 mm top on four 2 mm legs in its corners. A band 2 mm wide between two legs, on each of two sides, is held at
/// both ends 16 mm apart; the rest is not. The farthest place from a leg is the middle, √2 × 8 = 11.31 mm.
#[test]
fn a_table_top_hangs_between_its_legs() {
    let leg = |x: f64, y: f64| block([x, y, 0.0], [x + 2.0, y + 2.0, 10.0]);
    let part = [
        leg(0.0, 0.0),
        leg(18.0, 0.0),
        leg(0.0, 18.0),
        leg(18.0, 18.0),
        block([0.0, 0.0, 10.0], [20.0, 20.0, 12.0]),
    ];
    each(part.concat(), |r| {
        let found = printed(r);
        assert_eq!(found.len(), 2, "{found:#?}");
        let (over, bridge) = (found[0], found[1]);
        assert_eq!(
            (over.kind, over.severity),
            (Kind::Overhang, Severity::Error)
        );
        // Bridges run along the sides, 2 mm wide, and from corner to corner, 2.83 mm wide. Between them are four triangles
        // with sides of 12, 8.49 and 8.49 mm, and in the middle of one it is 2.49 mm to its sides.
        near(over.reach.unwrap(), 2.485, 0.3);
        // From corner to corner, more than twice the longest bridge.
        assert_eq!(
            (bridge.kind, bridge.severity),
            (Kind::Bridge, Severity::Error)
        );
        near(bridge.span.unwrap(), 512f64.sqrt(), 0.02);
        near(over.area.unwrap(), 4.0 * 36.0, 15.0);
        near(over.area.unwrap() + bridge.area.unwrap(), 400.0 - 16.0, 0.5);
        heights(over, 10.0, 10.2);
    });
}

/// A slab over two walls 20 mm apart that also sticks out 5 mm past them all around: both a bridge and an overhang.
#[test]
fn a_lip_beside_a_bridge_hangs_off_the_bridge() {
    let part = |lip: f64| {
        let part = [
            block([0.0, 0.0, 0.0], [4.0, 20.0, 10.0]),
            block([22.0, 0.0, 0.0], [26.0, 20.0, 10.0]),
            block([-lip, -lip, 10.0], [26.0 + lip, 20.0 + lip, 14.0]),
        ];
        part.concat()
    };
    // Within the angle, it is no finding of its own.
    each(part(0.1), |r| assert_eq!(only(r).kind, Kind::Bridge));
    each(part(0.5), |r| {
        let found = printed(r);
        assert_eq!(found.len(), 2, "{found:#?}");
        let (bridge, lip) = match found[0].kind {
            Kind::Bridge => (found[0], found[1]),
            _ => (found[1], found[0]),
        };
        assert_eq!(
            (bridge.kind, bridge.severity),
            (Kind::Bridge, Severity::Warning)
        );
        near(bridge.span.unwrap(), 18.0, 0.01);
        assert_eq!(
            (lip.kind, lip.severity),
            (Kind::Overhang, Severity::Warning)
        );
        near(lip.reach.unwrap(), 0.5f64.sqrt(), 0.01); // The corners: half a millimetre both ways.
    });
}

/// Pillars under one slab, `nx` by `ny` of them and `gap` apart, that sticks out `rim` around them.
fn pillars(outline: &[[f64; 2]], wide: f64, gap: f64, [nx, ny]: [usize; 2], rim: f64) -> Part {
    let one = upright(extrude(outline, 5.0));
    let low = one.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let size = |n: usize| n as f64 * (wide + gap) - gap;
    let mut part = block([-rim, -rim, 5.0], [size(nx) + rim, size(ny) + rim, 7.0]);
    for i in 0..nx * ny {
        let at = [i % nx, i / nx].map(|k| k as f64 * (wide + gap));
        // Seen from above, a side view is mirrored.
        part.extend(
            one.iter()
                .map(|[x, y, z]| [x + at[0], y + wide + at[1], z - low]),
        );
    }
    part
}

/// A rectangle seen from above, its corners rounded, from 0 to `wide` each way.
fn rounded(wide: [f64; 2], radius: f64, steps: u32) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for (corner, [x, y]) in [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]]
        .into_iter()
        .enumerate()
    {
        let middle = |at: f64, wide: f64| radius + at * (wide - 2.0 * radius);
        for i in 0..=steps {
            let a = (corner as f64 - 1.0 + f64::from(i) / f64::from(steps))
                * std::f64::consts::FRAC_PI_2;
            let p = [
                middle(x, wide[0]) + radius * a.cos(),
                middle(y, wide[1]) + radius * a.sin(),
            ];
            if radius * 2.0 < wide[0] || i < steps {
                out.push(p);
            }
        }
    }
    out
}

/// Only a bridge, and as wide as it should be: from `least` to `most`.
fn only_bridges(r: &Report, least: f64, most: f64) {
    let found = printed(r);
    assert!(!found.is_empty());
    for f in found {
        assert_eq!(
            (f.kind, f.severity),
            (Kind::Bridge, Severity::Note),
            "{f:#?}"
        );
        let span = f.span.unwrap();
        assert!(least - 0.02 <= span && span <= most + 0.02, "{span}");
    }
}

#[test]
fn where_gaps_cross_each_place_is_judged_by_itself() {
    // Along the gaps they are as wide as they are, and where they cross at most what is between the pillars' corners.
    for (wide, gap) in [(30.0, 4.0), (20.0, 6.0)] {
        let square = [[0.0, 0.0], [wide, 0.0], [wide, wide], [0.0, wide]];
        for n in [[2, 1], [2, 2], [3, 2], [3, 3], [4, 2], [5, 3], [6, 3]] {
            let most = if n[1] == 1 { gap } else { gap * 2f64.sqrt() };
            each(pillars(&square, wide, gap, n, 0.0), |r| {
                only_bridges(r, gap, most)
            });
        }
        // A slab that sticks out by a hair is no overhang; by 3 mm it is, 4.24 mm at the corners.
        each(pillars(&square, wide, gap, [3, 2], 0.05), |r| {
            only_bridges(r, gap, gap * 2f64.sqrt())
        });
        each(pillars(&square, wide, gap, [3, 2], 3.0), |r| {
            let found = printed(r);
            assert_eq!(found.len(), 2, "{found:#?}");
            assert_eq!(
                (found[0].kind, found[0].severity),
                (Kind::Overhang, Severity::Error)
            );
            near(found[0].reach.unwrap(), 18f64.sqrt(), 0.02);
            only_bridges(
                &Report {
                    findings: vec![found[1].clone()],
                    ..r.clone()
                },
                gap,
                gap * 2f64.sqrt(),
            );
        });
        // Rounded corners, 4 mm: farther apart at the crossings.
        let corner = (gap + 8.0) * 2f64.sqrt() - 8.0;
        if corner < 10.0 {
            each(
                pillars(&rounded([wide; 2], 4.0, 8), wide, gap, [3, 3], 0.0),
                |r| {
                    let bridges: Vec<_> = printed(r)
                        .into_iter()
                        .filter(|f| f.kind == Kind::Bridge)
                        .collect();
                    assert_eq!(bridges.len(), 1);
                    // At the slab's own edge, the rounded corners are up to 8 mm farther apart than the gap is wide.
                    let span = bridges[0].span.unwrap();
                    assert!((corner - 0.02..=gap + 8.0).contains(&span), "{span}");
                },
            );
        }
    }
}

#[test]
fn a_gap_that_turns_or_meets_another_is_still_as_wide() {
    let slab = |x: f64, y: f64| block([0.0, 0.0, 5.0], [x, y, 7.0]);
    let on = |x: [f64; 2], y: [f64; 2]| block([x[0], y[0], 0.0], [x[1], y[1], 5.0]);
    // All the way round: a frame, and a block in the middle, 5 mm apart; 7.07 mm at the corners.
    let ring = [
        on([0.0, 3.0], [0.0, 40.0]),
        on([37.0, 40.0], [0.0, 40.0]),
        on([3.0, 37.0], [0.0, 3.0]),
        on([3.0, 37.0], [37.0, 40.0]),
        on([8.0, 32.0], [8.0, 32.0]),
        slab(40.0, 40.0),
    ];
    each(ring.concat(), |r| only_bridges(r, 5.0, 50f64.sqrt()));
    // A T: a circle that touches the far wall and both corners is 5 mm across.
    let tee = [
        on([0.0, 44.0], [24.0, 40.0]),
        on([0.0, 20.0], [0.0, 20.0]),
        on([24.0, 44.0], [0.0, 20.0]),
        slab(44.0, 40.0),
    ];
    each(tee.concat(), |r| only_bridges(r, 5.0, 5.0));
    // A plus that does not reach the edges.
    let plus = [
        on([0.0, 18.0], [0.0, 18.0]),
        on([22.0, 40.0], [0.0, 18.0]),
        on([0.0, 18.0], [22.0, 40.0]),
        on([22.0, 40.0], [22.0, 40.0]),
        on([0.0, 5.0], [17.0, 23.0]),
        on([35.0, 40.0], [17.0, 23.0]),
        on([17.0, 23.0], [0.0, 5.0]),
        on([17.0, 23.0], [35.0, 40.0]),
        slab(40.0, 40.0),
    ];
    each(plus.concat(), |r| {
        only_bridges(r, 32f64.sqrt() - 0.02, 32f64.sqrt())
    });
}

#[test]
fn a_shelf_open_in_front_is_as_long_as_its_ends_are_apart() {
    // 5 mm deep, held at the back and at both ends, 40 mm apart.
    let part = [
        block([0.0, 5.0, 0.0], [44.0, 8.0, 20.0]),
        block([0.0, 0.0, 0.0], [2.0, 5.0, 20.0]),
        block([42.0, 0.0, 0.0], [44.0, 5.0, 20.0]),
        block([0.0, 0.0, 15.0], [44.0, 8.0, 17.0]),
    ];
    each(part.concat(), |r| {
        let f = only(r);
        assert_eq!((f.kind, f.severity), (Kind::Bridge, Severity::Error));
        near(f.span.unwrap(), 40.0, 0.01);
    });
}

#[test]
fn round_pillars_are_bridged_between_and_overhung_around() {
    // 20 mm across and 6 mm apart. Inside, the widest circle is between four of them: 26 √2 - 20 = 16.77 mm.
    let round = rounded([20.0; 2], 10.0, 24);
    for n in [[2, 2], [3, 3], [4, 2]] {
        each(pillars(&round, 20.0, 6.0, n, 0.0), |r| {
            let bridges: Vec<_> = printed(r)
                .into_iter()
                .filter(|f| f.kind == Kind::Bridge)
                .collect();
            assert_eq!(bridges.len(), 1);
            // At the slab's own edge the pillars are farther apart: up to 26 mm.
            let span = bridges[0].span.unwrap();
            assert!((16.7..=26.0).contains(&span), "{span}");
        });
    }
}

#[test]
fn feet_are_judged_alike_at_every_layer_height() {
    let feet = rounded([30.0; 2], 3.0, 8);
    let square = [[0.0, 0.0], [30.0, 0.0], [30.0, 30.0], [0.0, 30.0]];
    for n in [[1, 2], [2, 2], [3, 2], [5, 3]] {
        for height in [0.1, 0.16, 0.2, 0.28] {
            let options = Options {
                layer_height: height,
                ..Options::default()
            };
            let of = |outline: &[[f64; 2]], rim| {
                check_with(&pillars(outline, 30.0, 4.0, n, rim), &options)
            };
            for rim in [0.0, 0.05] {
                only_bridges(&of(&square, rim), 4.0, 32f64.sqrt());
            }
            assert_eq!(of(&square, 3.0).verdict, Verdict::Errors);
            // Rounded feet, 3 mm, under a slab rounded like them, as under a storage bin. In between the feet it is
            // 10 mm wide at most, at the very edge.
            let mut bin = pillars(&feet, 30.0, 4.0, n, 0.0).split_off(36);
            let size = n.map(|n| n as f64 * 34.0 - 4.0);
            let slab = upright(extrude(&rounded(size, 3.0, 8), 2.0));
            let low = slab.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
            bin.extend(
                slab.iter()
                    .map(|[x, y, z]| [*x, y + size[1], z - low + 5.0]),
            );
            for part in placed(&bin) {
                only_bridges(&check_with(&part, &options), 4.0, 10.0);
            }
        }
    }
}

#[test]
fn a_flare_is_as_bad_in_thin_layers_as_in_thick() {
    // 15 mm out at 82 degrees.
    let rise = 15.0 * 8f64.to_radians().tan();
    let flare = [
        [0.0, 0.0],
        [5.0, 0.0],
        [5.0, 10.0],
        [20.0, 10.0 + rise],
        [20.0, 14.0 + rise],
        [0.0, 14.0 + rise],
    ];
    for height in [0.08, 0.1, 0.2, 0.3] {
        let options = Options {
            layer_height: height,
            first_layer: height,
            ..Options::default()
        };
        let r = check_with(&turned(&flare, 96), &options);
        let f = only(&r);
        assert_eq!(
            (f.kind, f.severity),
            (Kind::Overhang, Severity::Error),
            "{height}"
        );
        near(f.angle.unwrap(), 82.0, 0.5);
    }
}

#[test]
fn many_pits_are_each_a_bridge() {
    // A plate with pits from below, 30 by 30 of them.
    let mut part = block([0.0, 0.0, 2.0], [60.0, 60.0, 3.0]);
    let line = |i: usize| i as f64 * 2.0;
    for i in 0..=30 {
        let wide = |k: usize| [(line(k) - 0.5).max(0.0), (line(k) + 0.5).min(60.0)];
        let [a, b] = wide(i);
        part.extend(block([a, 0.0, 0.0], [b, 60.0, 2.5]));
        part.extend(block([0.0, a, 0.0], [60.0, b, 2.5]));
    }
    let r = check_with(&part, &Options::default());
    let found = printed(&r);
    assert_eq!(found.len(), 900);
    for f in found {
        assert_eq!((f.kind, f.severity), (Kind::Bridge, Severity::Note));
        near(f.span.unwrap(), 1.0, 0.001);
    }
}

#[test]
fn a_slab_both_spans_and_sticks_out() {
    let part = [
        block([5.0, 5.0, 0.0], [7.0, 25.0, 10.0]),
        block([27.0, 5.0, 0.0], [29.0, 25.0, 10.0]),
        block([0.0, 0.0, 10.0], [34.0, 30.0, 12.0]),
    ];
    each(part.concat(), |r| {
        let found = printed(r);
        assert_eq!(found.len(), 2, "{found:#?}");
        let of = |kind| *found.iter().find(|f| f.kind == kind).unwrap();
        near(of(Kind::Bridge).span.unwrap(), 20.0, 0.01);
        near(of(Kind::Bridge).area.unwrap(), 400.0, 10.0);
        // Farthest: the corners, 5 mm out both ways. Between the walls the front edge is 5 mm from the bridge.
        near(of(Kind::Overhang).reach.unwrap(), 50f64.sqrt(), 0.01);
        near(
            of(Kind::Overhang).area.unwrap(),
            34.0 * 30.0 - 80.0 - 400.0,
            10.0,
        );
    });
}

#[test]
fn a_mushroom_hangs_out_all_around() {
    // A cap of radius 10 on a stem of radius 3: 7 mm out; the area of a 96-sided ring.
    let cap = [
        [0.0, 0.0],
        [3.0, 0.0],
        [3.0, 10.0],
        [10.0, 10.0],
        [10.0, 12.0],
        [0.0, 12.0],
    ];
    let ring = 48.0 * (std::f64::consts::TAU / 96.0).sin() * (100.0 - 9.0);
    each(turned(&cap, 96), |r| {
        let f = only(r);
        assert_eq!((f.kind, f.severity), (Kind::Overhang, Severity::Error));
        near(f.reach.unwrap(), 7.0, 0.01);
        near(f.area.unwrap(), ring, 0.2);
    });
}

#[test]
fn what_starts_in_mid_air_is_an_island() {
    // On its own, 5 mm up: it never meets the rest.
    let part = [
        block([0.0; 3], [10.0; 3]),
        block([20.0, 0.0, 5.0], [25.0, 5.0, 10.0]),
    ];
    each(part.concat(), |r| {
        let f = only(r);
        assert_eq!((f.kind, f.severity), (Kind::Island, Severity::Error));
        near(f.area.unwrap(), 25.0, 0.01);
        assert_eq!(f.joins_at, None);
        heights(f, 5.0, 5.2);
    });
    // The point of a hook: it starts 5 mm up, and a bridge ties it to the post at 10 mm.
    let hook = [
        [0.0, 0.0],
        [4.0, 0.0],
        [4.0, 10.0],
        [8.0, 10.0],
        [8.0, 5.0],
        [10.0, 5.0],
        [10.0, 14.0],
        [0.0, 14.0],
    ];
    each(extrude(&hook, 6.0), |r| {
        let found = printed(r);
        assert_eq!(found.len(), 2, "{found:#?}");
        assert_eq!((found[0].kind, found[1].kind), (Kind::Island, Kind::Bridge));
        near(found[0].area.unwrap(), 12.0, 0.01);
        near(found[0].joins_at.unwrap(), 10.0, 1e-6);
        near(found[1].span.unwrap(), 4.0, 0.004);
    });
    // Two islands that meet each other at 8 mm and the rest at 10 mm are two findings, both joined at 10.
    let two = [
        block([0.0; 3], [4.0, 4.0, 14.0]),
        block([8.0, 0.0, 5.0], [10.0, 4.0, 14.0]),
        block([14.0, 0.0, 6.0], [16.0, 4.0, 14.0]),
        block([8.0, 0.0, 8.0], [16.0, 4.0, 14.0]),
        block([0.0, 0.0, 10.0], [16.0, 4.0, 14.0]),
    ];
    each(two.concat(), |r| {
        let islands: Vec<_> = r
            .findings
            .iter()
            .filter(|f| f.kind == Kind::Island)
            .collect();
        assert_eq!(islands.len(), 2, "{islands:#?}");
        islands
            .iter()
            .for_each(|f| near(f.joins_at.unwrap(), 10.0, 1e-6));
    });
}

/// A ball in mid-air is one island, with the part of it that flares out too fast; on the bed, one overhang. With a
/// radius of 10 and 45 degrees it is steep enough from 10 - 10 / √2 = 2.93 mm up.
#[test]
fn a_ball_is_one_finding() {
    each(ball(10.0, 90, 180), |r| {
        let f = only(r);
        assert_eq!((f.kind, f.severity), (Kind::Overhang, Severity::Error));
        heights(f, 0.2, 3.0);
    });
    let part = [
        block([0.0; 3], [20.0, 20.0, 4.0]),
        moved(ball(10.0, 90, 180), [10.0, 10.0, 8.0]),
    ];
    each(part.concat(), |r| {
        let f = only(r);
        assert_eq!((f.kind, f.joins_at), (Kind::Island, None));
        heights(f, 8.0, 11.0);
        near(f.bounds.max[0] - f.bounds.min[0], 2.0 * 7.0, 0.3);
    });
}

/// A cone that widens upwards leans out by its own angle in every layer.
#[test]
fn a_cone_is_judged_by_its_angle() {
    let cone = |degrees: f64| {
        let top = 5.0 + 4.0 * degrees.to_radians().tan();
        turned(&[[0.0, 0.0], [5.0, 0.0], [top, 4.0], [0.0, 4.0]], 128)
    };
    for degrees in [10.0, 30.0, 44.0, 45.0] {
        each(cone(degrees), |r| {
            assert_eq!(r.verdict, Verdict::Good, "{degrees}: {:?}", r.findings)
        });
    }
    for degrees in [46.5, 50.0, 60.0, 70.0, 80.0] {
        each(cone(degrees), |r| {
            let f = only(r);
            assert_eq!(f.kind, Kind::Overhang);
            near(f.angle.unwrap(), degrees, 0.6);
            near(f.reach.unwrap(), 0.2 * degrees.to_radians().tan(), 0.006);
            heights(f, 0.2, 4.0);
            // 0.8 mm in one layer of 0.2 is 76 degrees.
            assert_eq!(f.severity == Severity::Error, degrees > 76.0);
        });
    }
    // The angle is an option, and a pyramid's edges, which lean out more than its sides, count as its sides.
    let options = Options {
        overhang: 60.5,
        ..Options::default()
    };
    assert_eq!(check_with(&cone(60.0), &options).verdict, Verdict::Good);
    let pyramid = turned(
        &[
            [0.0, 0.0],
            [5.0, 0.0],
            [5.0 + 2f64.sqrt() * 3.99, 4.0],
            [0.0, 4.0],
        ],
        4,
    );
    each(pyramid, |r| {
        assert_eq!(r.verdict, Verdict::Good, "{:?}", r.findings)
    });
}

/// A wall 8 mm high and 6 mm long on a plate.
#[test]
fn a_wall_is_thin_under_one_line() {
    let wall = |wide: f64| {
        [
            block([0.0; 3], [10.0, 10.0, 2.0]),
            block([2.0, 2.0, 2.0], [2.0 + wide, 8.0, 10.0]),
        ]
        .concat()
    };
    for wide in [0.05, 0.1, 0.19, 0.3, 0.38] {
        each(wall(wide), |r| {
            let f = only(r);
            assert_eq!(f.kind, Kind::Thin);
            assert_eq!(
                f.severity,
                if wide < 0.2 {
                    Severity::Error
                } else {
                    Severity::Warning
                }
            );
            near(f.width.unwrap(), wide, 0.001);
            near(f.area.unwrap(), wide * 6.0, 0.01);
            heights(f, 2.0, 10.0);
        });
    }
    for wide in [0.4, 0.41, 0.8, 3.0] {
        each(wall(wide), |r| {
            assert_eq!(r.verdict, Verdict::Good, "{wide}: {:?}", r.findings)
        });
    }
    let options = Options {
        line_width: 0.25,
        ..Options::default()
    };
    assert_eq!(check_with(&wall(0.3), &options).verdict, Verdict::Good);
    // A thin web between two thick blocks: only the web, 5 mm of it.
    let web = [
        block([0.0; 3], [5.0; 3]),
        block([10.0, 0.0, 0.0], [15.0, 5.0, 5.0]),
        block([4.0, 2.0, 0.0], [11.0, 2.3, 5.0]),
    ];
    each(web.concat(), |r| {
        let f = only(r);
        near(f.width.unwrap(), 0.3, 0.001);
        near(f.area.unwrap(), 5.0 * 0.3, 0.01);
    });
    // A pipe with a wall of 0.3 mm.
    let pipe = [
        turned(&[[0.0, 0.0], [5.0, 0.0], [5.0, 8.0], [0.0, 8.0]], 90),
        inward(turned(
            &[[0.0, 0.0], [4.7, 0.0], [4.7, 8.0], [0.0, 8.0]],
            90,
        )),
    ];
    let r = check_with(&pipe.concat(), &Options::default());
    let f = r.findings.iter().find(|f| f.kind == Kind::Thin).unwrap();
    near(f.width.unwrap(), 0.3, 0.002);
    // A bar with a round bite out of its side, that leaves a neck.
    for radius in [0.7, 2.0, 5.0] {
        for neck in [0.1, 0.25, 0.3, 0.35] {
            let mut side = vec![[-8.0, 0.0], [8.0, 0.0], [8.0, neck + radius]];
            side.extend((0..=60).map(|i| {
                let a = -std::f64::consts::PI * f64::from(i) / 60.0;
                [radius * a.cos(), neck + radius + radius * a.sin()]
            }));
            side.push([-8.0, neck + radius]);
            each(upright(extrude(&side, 5.0)), |r| {
                let f = only(r);
                assert_eq!(f.kind, Kind::Thin);
                near(f.width.unwrap(), neck, 0.01);
                let severe = if neck < 0.2 {
                    Severity::Error
                } else {
                    Severity::Warning
                };
                assert_eq!(f.severity, severe);
            });
        }
    }
}

/// Sharp but sound corners, and the tips of cones, are not walls.
#[test]
fn corners_and_tips_are_not_thin() {
    for sides in [3, 4, 5, 6, 40] {
        let prism = turned(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]], sides);
        each(prism, |r| {
            assert_eq!(r.verdict, Verdict::Good, "{sides} sides: {:?}", r.findings)
        });
    }
    // Sharp corners, seen from above.
    for angle in [12.0f64, 20.0, 28.0, 35.0] {
        let (x, y) = (
            angle.to_radians().cos() * 20.0,
            angle.to_radians().sin() * 20.0,
        );
        each(
            upright(extrude(&[[0.0, 0.0], [20.0, 0.0], [x, y]], 5.0)),
            |r| assert!(r.findings.is_empty(), "{angle}°: {:?}", r.findings),
        );
    }
    // The ridge of a roof, and a spire: a note at most.
    let roof = |rise: f64| extrude(&[[-10.0, 0.0], [10.0, 0.0], [0.0, rise]], 50.0);
    let spire = turned(&[[0.0, 0.0], [5.0, 0.0], [0.0, 40.0]], 48);
    for part in [roof(7.0), roof(10.0), roof(17.32), spire] {
        each(part, |r| {
            assert_eq!(r.verdict, Verdict::Good, "{:?}", r.findings);
        });
    }
    let tip = turned(&[[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]], 60);
    each(tip, |r| {
        assert_eq!(r.verdict, Verdict::Good, "{:?}", r.findings)
    });
}

/// A box with a closed hollow: its roof is a bridge the short way across.
#[test]
fn a_roof_is_a_bridge_the_short_way() {
    let part = [
        block([0.0; 3], [12.0, 44.0, 20.0]),
        inward(block([2.0; 3], [10.0, 42.0, 18.0])),
    ];
    each(part.concat(), |r| {
        let f = only(r);
        assert_eq!((f.kind, f.severity), (Kind::Bridge, Severity::Note));
        near(f.span.unwrap(), 8.0, 0.002);
        near(f.area.unwrap(), 320.0, 0.1);
        heights(f, 18.0, 18.2);
        assert_eq!(
            (r.mesh.shells, r.mesh.nested_shells, r.mesh.cavities),
            (2, Some(1), Some(1))
        );
        assert_eq!(r.mesh.inside_out_shells, Some(0));
        near(r.mesh.volume, 12.0 * 44.0 * 20.0 - 8.0 * 40.0 * 16.0, 0.5);
    });
    // Round, 16 mm across.
    let round = [
        turned(&[[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]], 120),
        inward(turned(
            &[[0.0, 2.0], [8.0, 2.0], [8.0, 18.0], [0.0, 18.0]],
            120,
        )),
    ];
    each(round.concat(), |r| {
        let f = only(r);
        assert_eq!((f.kind, f.severity), (Kind::Bridge, Severity::Warning));
        near(f.span.unwrap(), 16.0, 0.02);
    });
}

/// A flat face exactly where a layer is cut (halfway up it), just above and just below: no ghost of it, and never
/// more than half a layer off.
#[test]
fn a_face_at_the_cut_makes_no_ghost() {
    for z in [10.0, 10.05, 10.1, 10.100001, 10.15, 10.2] {
        let part = [
            block([0.0; 3], [2.0, 10.0, z]),
            block([10.0, 0.0, 0.0], [12.0, 10.0, z]),
            block([0.0, 0.0, z], [12.0, 10.0, z + 3.0]),
        ];
        let r = check_with(&part.concat(), &Options::default());
        let f = only(&r);
        assert_eq!((f.kind, f.severity), (Kind::Bridge, Severity::Note));
        near(f.span.unwrap(), 8.0, 0.002);
        near(f.area.unwrap(), 80.0, 0.02);
        near(f.height[0], z, 0.1001);
        near(f.height[1] - f.height[0], 0.2, 1e-6);
        // As one shell, with the face inside gone.
        let r = check_with(
            &extrude(
                &[
                    [0.0, 0.0],
                    [2.0, 0.0],
                    [2.0, z],
                    [10.0, z],
                    [10.0, 0.0],
                    [12.0, 0.0],
                    [12.0, z + 3.0],
                    [0.0, z + 3.0],
                ],
                10.0,
            ),
            &Options::default(),
        );
        near(only(&r).area.unwrap(), 80.0, 0.02);
    }
    // A plate whose top lies on the cut of a layer: that layer is there or not, whole.
    for (high, layers) in [(1.0999, 5), (1.1, 6), (1.1001, 6)] {
        let r = check_with(&block([0.0; 3], [10.0, 10.0, high]), &Options::default());
        assert_eq!((r.layers, r.verdict), (layers, Verdict::Good));
    }
    // Thinner than half the first layer, nothing of it is printed.
    let r = check_with(&block([0.0; 3], [10.0, 10.0, 0.05]), &Options::default());
    assert_eq!((r.layers, r.verdict), (0, Verdict::Errors));
}

/// A first layer of another height: the ledge is still where it is, and the angle over the step between them right.
#[test]
fn layers_can_have_other_heights() {
    let options = Options {
        layer_height: 0.3,
        first_layer: 0.1,
        ..Options::default()
    };
    let r = check_with(&bridge(16.0), &options);
    heights(only(&r), 10.0, 10.3);
    let cone = turned(
        &[
            [0.0, 0.0],
            [5.0, 0.0],
            [5.0 + 4.0 * 3f64.sqrt(), 4.0],
            [0.0, 4.0],
        ],
        128,
    );
    let r = check_with(&cone, &options);
    near(only(&r).angle.unwrap(), 60.0, 0.6);
    for bad in [0.0, -0.2, f64::NAN, f64::INFINITY] {
        let options = Options {
            layer_height: bad,
            ..Options::default()
        };
        let error = Mesh::from_corners(bridge(16.0))
            .unwrap()
            .check(&options)
            .unwrap_err();
        assert!(error.to_string().contains("layer height"), "{error}");
    }
}

#[test]
fn an_open_mesh_says_so() {
    // A box without its last side, at x = 10: a square of 40 mm of open edges. The outline is closed over it.
    let mut part = block([0.0; 3], [10.0; 3]);
    part.truncate(part.len() - 6);
    each(part, |r| {
        assert!(!r.mesh.watertight);
        assert_eq!((r.mesh.open_edges, r.verdict), (4, Verdict::Errors));
        let [f] = &r.findings[..] else {
            panic!("{:?}", r.findings)
        };
        assert_eq!((f.kind, f.edges), (Kind::Hole, Some(4)));
        near(f.length.unwrap(), 40.0, 0.01);
        assert_eq!(r.guessed_layers, r.layers);
        near(r.bed_area, 100.0, 0.01);
    });
    // Without its top no outline is open.
    let mut part = block([0.0; 3], [10.0; 3]);
    part.drain(6..12);
    let r = check_with(&part, &Options::default());
    assert_eq!((r.mesh.open_edges, r.guessed_layers), (4, 0));
    // Two holes are two findings.
    let mut part = block([0.0; 3], [10.0; 3]);
    part.drain(0..12);
    assert_eq!(check_with(&part, &Options::default()).findings.len(), 2);
}

#[test]
fn triangles_that_face_the_wrong_way_are_counted() {
    // One triangle of twelve turned over: found, and the slices are the same.
    let mut part = bridge(16.0);
    part.swap(1, 2);
    each(part, |r| {
        assert_eq!(r.mesh.flipped_triangles, 1);
        assert!(r.mesh.watertight);
        let flipped: Vec<_> = r
            .findings
            .iter()
            .filter(|f| f.kind == Kind::Flipped)
            .collect();
        assert_eq!((flipped.len(), flipped[0].triangles), (1, Some(1)));
        near(only(r).span.unwrap(), 16.0, 0.002);
        assert_eq!(r.guessed_layers, 0);
    });
    // All of it inside out: said, and taken as the solid it is.
    each(inward(bridge(16.0)), |r| {
        assert_eq!(
            (r.mesh.flipped_triangles, r.mesh.inside_out_shells),
            (0, Some(1))
        );
        assert!(r.mesh.volume > 0.0);
        let flipped = r.findings.iter().find(|f| f.kind == Kind::Flipped).unwrap();
        assert_eq!(flipped.triangles, Some(r.mesh.triangles));
        assert!(flipped.message.contains("inside out"));
        near(only(r).span.unwrap(), 16.0, 0.002);
    });
    // A post sunk into a block, inside out: still one solid with it.
    let block_and = |post: Part| [block([0.0; 3], [20.0, 20.0, 10.0]), post].concat();
    let post = block([8.0, 8.0, 9.0], [12.0, 12.0, 20.0]);
    each(block_and(post.clone()), |r| assert!(r.findings.is_empty()));
    each(block_and(inward(post)), |r| {
        assert_eq!((r.findings.len(), r.findings[0].kind), (1, Kind::Flipped));
        near(r.mesh.volume, 4000.0 + 16.0 * 11.0, 0.01);
    });
}

#[test]
fn corners_that_differ_by_rounding_are_one() {
    // A round post whose last corner is worked out at a full turn, not at none.
    let at = |i: usize, z: f64| {
        let a = std::f64::consts::TAU * i as f64 / 64.0;
        [10.0 * a.cos(), 10.0 * a.sin(), z]
    };
    let mut part = Part::new();
    for i in 0..64 {
        let [a, b, c, d] = [at(i, 0.0), at(i + 1, 0.0), at(i + 1, 10.0), at(i, 10.0)];
        part.extend([a, b, c, a, c, d, [0.0; 3], b, a, [0.0, 0.0, 10.0], d, c]);
    }
    assert_ne!(at(0, 0.0), at(64, 0.0));
    each(part, |r| {
        assert!(
            r.mesh.watertight && r.findings.is_empty(),
            "{:?}",
            r.findings
        );
        assert_eq!(r.mesh.vertices, 2 * 64 + 2);
    });
}

#[test]
fn edges_with_many_triangles_are_told_apart() {
    // Two boxes that share an edge: each closed, so it is only a note.
    let part = [
        block([0.0; 3], [5.0; 3]),
        block([5.0, 5.0, 0.0], [10.0, 10.0, 5.0]),
    ];
    each(part.concat(), |r| {
        assert_eq!((r.mesh.non_manifold_edges, r.mesh.shells), (1, 2));
        assert_eq!(r.verdict, Verdict::Good);
        assert!(r.mesh.watertight);
    });
    // Four cubes in a square, face on face, and a pile of three: as many shells as cubes, however they touch.
    let cube = |x: f64, y: f64, z: f64| moved(block([0.0; 3], [5.0; 3]), [x, y, z]);
    let square = [
        cube(0.0, 0.0, 0.0),
        cube(5.0, 0.0, 0.0),
        cube(0.0, 5.0, 0.0),
        cube(5.0, 5.0, 0.0),
    ];
    let pile = [
        cube(0.0, 0.0, 0.0),
        cube(0.0, 0.0, 5.0),
        cube(0.0, 0.0, 10.0),
    ];
    for (part, shells) in [(square.concat(), 4), (pile.concat(), 3)] {
        for part in [
            part.clone(),
            part.iter().map(|&[x, y, z]| [z, x, y]).collect(),
            spun(part, 30.0),
        ] {
            let r = check_with(&part, &Options::default());
            assert_eq!((r.mesh.shells, r.mesh.nested_shells), (shells, Some(0)));
            assert_eq!(r.verdict, Verdict::Good, "{:?}", r.findings);
        }
    }
    // A loose triangle on the edge of a box: the edge has three, and the triangle two open ones.
    let mut part = block([0.0; 3], [5.0; 3]);
    part.extend([[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [2.0, -3.0, 2.0]]);
    let r = check_with(&part, &Options::default());
    assert_eq!((r.mesh.non_manifold_edges, r.mesh.open_edges), (1, 3));
    // Triangles without area are counted and do no harm.
    let mut part = block([0.0; 3], [5.0; 3]);
    part.extend([[1.0; 3], [1.0; 3], [2.0; 3]]);
    let r = check_with(&part, &Options::default());
    assert_eq!((r.mesh.triangles, r.mesh.degenerate_triangles), (13, 1));
    assert!(r.mesh.watertight);
}

#[test]
fn a_report_is_the_same_every_time() {
    let part = bumpy(10.0, 60, 120);
    let report = || serde_json::to_string(&check_with(&part, &Options::default())).unwrap();
    let first = report();
    assert!((0..5).all(|_| report() == first));
}
