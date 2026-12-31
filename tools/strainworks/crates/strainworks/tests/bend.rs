//! Bent parts against answers that are known without a computer.
use strainworks::{
    Bent, Case, Choice, Fill, Material, Options, Pair, Part, Pattern, Push, Triangle, Verdict,
};

/// A box from one corner to the other.
fn block(min: [f64; 3], max: [f64; 3]) -> Vec<Triangle> {
    let p = |i: usize| -> [f64; 3] {
        std::array::from_fn(|k| if i >> k & 1 == 0 { min[k] } else { max[k] })
    };
    [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ]
    .iter()
    .flat_map(|q| {
        let [a, b, c, d] = q.map(p);
        [[a, b, c], [a, c, d]]
    })
    .collect()
}

/// The same stiffness every way, and never too much: the formulas know no breaking.
fn even(young: f64, poisson: f64) -> Material {
    let mut m = Material::named("pla").unwrap();
    m.young = Pair {
        along: young,
        across: young,
    };
    m.poisson = poisson;
    m.strain_break = None;
    m.strain_once = Pair {
        along: 1e3,
        across: 1e3,
    };
    m
}

fn case(hold: &str, push: &str, toward: [f64; 3], by: Push) -> Case {
    Case {
        hold: vec![hold.parse().unwrap()],
        push: push.parse().unwrap(),
        toward,
        by,
        fill: Fill::SOLID,
    }
}

fn cells(cell: f64) -> Options {
    Options {
        cell: Some(cell),
        compare: false,
        breaks: false,
        ..Options::default()
    }
}

fn bend(part: &[Triangle], m: &Material, case: &Case, options: &Options) -> Bent {
    let part = Part::new(part.to_vec()).unwrap();
    pollster::block_on(part.bend(m, case, options, Choice::Cpu)).unwrap()
}

fn near(got: f64, want: f64, share: f64) {
    assert!(
        (got / want - 1.0).abs() < share,
        "{got} is not within {share} of {want}"
    );
}

const DOWN: [f64; 3] = [0.0, 0.0, -1.0];

/// A bar pulled 1% longer: stiffness times area times strain.
#[test]
fn a_pulled_bar_follows_hooke() {
    let bar = block([0.0; 3], [40.0, 5.0, 4.0]);
    let pull = case("x=min", "x=max", [1.0, 0.0, 0.0], Push::Millimetres(0.4));
    let r = bend(&bar, &even(1000.0, 0.0), &pull, &cells(1.0)).report;
    near(r.force, 1000.0 * 20.0 * 0.01, 0.002);
    near(r.stretched.strain, 0.01, 0.002);
}

/// A strip bent a little: the beam formula with its shear; the strain where it is held, too. One box through the
/// thickness is enough, and so is a strip a hundred times as long as it is thick.
#[test]
fn a_strip_bends_as_beam_theory_says() {
    for (size, cell) in [
        ([40.0, 6.0, 4.0], 1.0),
        ([40.0, 6.0, 4.0], 4.0),
        ([100.0, 5.0, 1.0], 1.0),
    ] {
        let [l, w, t] = size;
        let inertia = w * t * t * t / 12.0;
        let force = 0.01 * 1000.0 * inertia / (l * l);
        let push = case("x=min", "x=max", DOWN, Push::Newtons(force));
        let r = bend(
            &block([0.0; 3], size),
            &even(1000.0, 0.0),
            &push,
            &cells(cell),
        )
        .report;
        let bent =
            force * l.powi(3) / (3.0 * 1000.0 * inertia) + force * l / (5.0 / 6.0 * 500.0 * w * t);
        near(r.moved, bent, 0.01);
        // Read in the middle of the first box, half a box from where it is held.
        let first = l / (l / cell).round() / 2.0;
        near(
            r.stretched.strain,
            force * (l - first) * t / 2.0 / (1000.0 * inertia),
            0.03,
        );
    }
}

/// A strip bent right over, against the published table (Mattiasson 1981), pushed with a force and by a distance.
#[test]
fn a_strip_bent_far_follows_the_elastica() {
    let strip = block([0.0; 3], [100.0, 4.0, 4.0]);
    let m = even(1000.0, 0.3);
    let stiff = 1000.0 * 256.0 / 12.0;
    for (load, sideways) in [(1.0, 30.172), (5.0, 71.379)] {
        let force = load * stiff / 1e4;
        let r = bend(
            &strip,
            &m,
            &case("x=min", "x=max", DOWN, Push::Newtons(force)),
            &cells(4.0),
        )
        .report;
        near(r.moved, sideways, 0.004);
        let r = bend(
            &strip,
            &m,
            &case("x=min", "x=max", DOWN, Push::Millimetres(sideways)),
            &cells(4.0),
        )
        .report;
        near(r.force, force, 0.02);
    }
}

/// A quarter of a ring that lies across the boxes at every angle, held at one end and pushed at the other along that
/// end: (3π/4 - 2) P R³ / E I, for bending, and π/4 P R / E A for being drawn out.
#[test]
fn a_curved_strip_follows_its_formula() {
    let (r, t, w) = (30.0, 3.0, 4.0);
    let at = |i: usize, r: f64, y: f64| {
        let a = i as f64 / 90.0 * std::f64::consts::FRAC_PI_2;
        [r * a.sin(), y, r * (1.0 - a.cos()) + (30.0 - r)]
    };
    let (inner, outer) = (r - t / 2.0, r + t / 2.0);
    let mut ring = Vec::new();
    let mut quad = |a, b, c, d| ring.extend([[a, b, c], [a, c, d]]);
    for i in 0..90 {
        let j = i + 1;
        quad(
            at(i, outer, 0.0),
            at(j, outer, 0.0),
            at(j, inner, 0.0),
            at(i, inner, 0.0),
        );
        quad(
            at(i, inner, w),
            at(j, inner, w),
            at(j, outer, w),
            at(i, outer, w),
        );
        quad(
            at(i, outer, w),
            at(j, outer, w),
            at(j, outer, 0.0),
            at(i, outer, 0.0),
        );
        quad(
            at(i, inner, 0.0),
            at(j, inner, 0.0),
            at(j, inner, w),
            at(i, inner, w),
        );
    }
    quad(
        at(0, outer, 0.0),
        at(0, inner, 0.0),
        at(0, inner, w),
        at(0, outer, w),
    );
    quad(
        at(90, inner, 0.0),
        at(90, outer, 0.0),
        at(90, outer, w),
        at(90, inner, w),
    );
    let force = 0.05;
    let push = case("x=min", "z=max", [0.0, 0.0, 1.0], Push::Newtons(force));
    let inertia = w * t * t * t / 12.0;
    let pi = std::f64::consts::PI;
    let want = (0.75 * pi - 2.0) * force * r.powi(3) / (1000.0 * inertia)
        + pi / 4.0 * force * r / (1000.0 * w * t)
        + pi / 4.0 * force * r / (5.0 / 6.0 * 500.0 * w * t);
    let r = bend(&ring, &even(1000.0, 0.0), &push, &cells(0.5)).report;
    near(r.moved, want, 0.04);
}

/// Printed on end, the same strip is as stiff as its layers are across, and its layers are what gives.
#[test]
fn layers_count() {
    let mut m = even(2000.0, 0.0);
    m.young.across = 1000.0;
    m.strain_once = Pair {
        along: 0.02,
        across: 0.005,
    };
    m.strain_often = Pair {
        along: 0.012,
        across: 0.003,
    };
    let by = Push::Millimetres(2.0);
    let lying = bend(
        &block([0.0; 3], [40.0, 6.0, 2.0]),
        &m,
        &case("x=min", "x=max", DOWN, by),
        &cells(1.0),
    );
    let standing = bend(
        &block([0.0; 3], [2.0, 6.0, 40.0]),
        &m,
        &case("z=min", "z=max", [1.0, 0.0, 0.0], by),
        &cells(1.0),
    );
    let (lying, standing) = (lying.report, standing.report);
    near(lying.force / standing.force, 2.0, 0.01);
    near(lying.stretched.strain, standing.layers.strain, 0.02);
    assert_eq!(lying.verdict, Verdict::SpringsBack);
    assert_eq!(standing.verdict, Verdict::Once);
    near(standing.margin, 0.005 / standing.layers.strain, 1e-9);
}

/// Every accelerated answer is held against the CPU's: measured 7e-6 apart (RTX 3090, Vulkan).
#[test]
fn the_gpu_agrees_with_the_cpu() {
    if let Err(why) = pollster::block_on(jw_device::gpu()) {
        eprintln!("no GPU here: {why}");
        return;
    }
    // A plate with a rib, bent far enough to turn.
    let mut part = block([0.0; 3], [30.0, 20.0, 1.5]);
    part.extend(block([0.0, 8.0, 1.0], [15.0, 11.0, 6.0]));
    let part = Part::new(part).unwrap();
    let m = Material::named("petg").unwrap();
    let options = Options {
        breaks: true,
        ..cells(0.75)
    };
    for pattern in [Pattern::Grid, Pattern::AdaptiveCubic] {
        let mut push = case("x=min", "near=30,3,1,4", DOWN, Push::Newtons(20.0));
        push.fill = Fill {
            infill: 0.4,
            pattern,
            walls: 0.9,
            ..Fill::default()
        };
        let [cpu, gpu] = [Choice::Cpu, Choice::Gpu]
            .map(|device| pollster::block_on(part.bend(&m, &push, &options, device)).unwrap());
        assert!(matches!(gpu.device, strainworks::Ran::Gpu { .. }));
        let apart = (gpu.report.moved / cpu.report.moved - 1.0).abs();
        let strain = (gpu.report.stretched.strain / cpu.report.stretched.strain - 1.0).abs();
        println!("apart: movement {apart:.1e}, strain {strain:.1e}");
        assert!(apart < 5e-4 && strain < 2e-3, "{apart} {strain}");
        let [cpu, gpu] = [cpu, gpu].map(|b| b.report.breaks.unwrap().force);
        println!("breaks at {cpu:.2} N and {gpu:.2} N");
        assert!((gpu / cpu - 1.0).abs() < 2e-3, "{gpu} {cpu}");
    }
}

/// A thick block squeezed: adaptive cubic is emptier in its middle than cubic, and so softer, but not by as much as a
/// block that is as thin as that all through.
#[test]
fn adaptive_cubic_is_softer_than_cubic() {
    let part = block([0.0; 3], [60.0, 50.0, 40.0]);
    let m = Material::named("pla").unwrap();
    let moved = |infill, pattern| {
        let mut push = case("z=min", "z=max", DOWN, Push::Newtons(1000.0));
        push.fill = Fill {
            infill,
            pattern,
            ..Fill::default()
        };
        bend(&part, &m, &push, &cells(2.0)).report.moved
    };
    let cubic = moved(0.3, Pattern::Cubic);
    let adaptive = moved(0.3, Pattern::AdaptiveCubic);
    let half = moved(0.12, Pattern::Cubic);
    println!("{cubic:.5} {adaptive:.5} {half:.5}");
    assert!(cubic * 1.2 < adaptive && adaptive < half);
}

/// A solid bar pulled: it breaks when all of its middle gives, a little after its most strained place does.
#[test]
fn a_pulled_bar_breaks_when_all_of_it_gives() {
    let bar = block([0.0; 3], [40.0, 6.0, 4.0]);
    let m = Material::named("pla").unwrap();
    let options = Options {
        breaks: true,
        ..cells(1.0)
    };
    let pull = case("x=min", "x=max", [1.0, 0.0, 0.0], Push::Newtons(100.0));
    let r = bend(&bar, &m, &pull, &options).report;
    near(r.breaks.unwrap().force, 39.0 * 24.0, 0.06);
    // Held and pushed the same way, a plastic with no such figure says nothing.
    assert!(
        bend(&bar, &Material::named("tpu").unwrap(), &pull, &options)
            .report
            .breaks
            .is_none()
    );
}

#[test]
fn what_nothing_holds_is_left_out_and_said() {
    let mut part = block([0.0; 3], [20.0, 4.0, 4.0]);
    part.extend(block([0.0, 10.0, 0.0], [20.0, 14.0, 4.0]));
    let m = Material::named("pla").unwrap();
    let by = Push::Newtons(1.0);
    let r = bend(
        &part,
        &m,
        &case("x=min,y<5", "x=max,y<5", DOWN, by),
        &cells(1.0),
    )
    .report;
    assert_eq!(r.cells, 320);
    assert!(r.notes[0].contains("nothing holds"), "{:?}", r.notes);
    let part = Part::new(part).unwrap();
    let fails = |hold, push| {
        let result = pollster::block_on(part.bend(
            &m,
            &case(hold, push, DOWN, by),
            &cells(1.0),
            Choice::Cpu,
        ));
        result.err().unwrap().to_string()
    };
    assert!(fails("x=min,y<5", "x=max,y>9").contains("piece that nothing holds"));
    assert!(fails("x>50", "x=max").contains("nothing of the part"));
    assert!(fails("near=0,0,0,0.1", "x=max").contains("spin"));
    assert!(fails("x=min", "x=min").contains("pushed"));
}

/// The part to draw follows the movements, and stays closed when its long triangles are split.
#[test]
fn the_shape_bends_and_stays_closed() {
    let strip = block([0.0; 3], [60.0, 6.0, 3.0]);
    let m = Material::named("tpu").unwrap();
    let bent = bend(
        &strip,
        &m,
        &case("x=min", "x=max", DOWN, Push::Millimetres(20.0)),
        &cells(1.5),
    );
    let shape = bent.shape(&strip, 1.0);
    assert_eq!(shape.share.len() * 3, shape.positions.len());
    let low = shape
        .positions
        .iter()
        .skip(2)
        .step_by(3)
        .copied()
        .fold(f32::INFINITY, f32::min);
    assert!((-21.0..-19.0).contains(&low), "{low}");
    let corners = shape
        .positions
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| p.map(f64::from))
        .collect();
    let report = meshworks::Mesh::from_corners(corners)
        .unwrap()
        .check(&meshworks::Options::default())
        .unwrap();
    assert!(report.mesh.watertight);
}

#[test]
fn far_beyond_the_plastic_it_stops_and_says_so() {
    let part = Part::new(block([0.0; 3], [60.0, 10.0, 4.0])).unwrap();
    let bent = |newtons| {
        let case = Case {
            hold: vec!["x=min".parse().unwrap()],
            push: "x=max".parse().unwrap(),
            toward: [0.0, 0.0, -1.0],
            by: Push::Newtons(newtons),
            fill: Fill::SOLID,
        };
        let options = Options {
            cells: 2000,
            breaks: false,
            ..Options::default()
        };
        let pla = Material::named("pla").unwrap();
        pollster::block_on(part.bend(&pla, &case, &options, Choice::Cpu))
            .unwrap()
            .report
    };
    let (little, huge) = (bent(5.0), bent(1e6));
    assert_eq!((little.share, little.verdict), (1.0, Verdict::SpringsBack));
    assert_eq!(huge.verdict, Verdict::TooMuch);
    assert!(huge.share < 1e-3 && (huge.force / (1e6 * huge.share) - 1.0).abs() < 1e-9);
    // Not so far beyond that it says nothing of where the part breaks.
    let most = huge.stretched.strain / huge.stretched.once;
    assert!((3.0..9.0).contains(&most), "{most}");
}

/// A bar with walls, skins and infill side by side is as stiff as the three together. How much longer a longer bar gets
/// leaves out what happens at the ends, where the infill bulges.
#[test]
fn walls_and_infill_carry_their_share() {
    let fill = Fill {
        infill: 0.3,
        walls: 2.0,
        skins: 1.0,
        // Layers so thin that none is lost over the infill.
        layer: 0.01,
        ..Fill::default()
    };
    let give = |long: f64, toward, fill| {
        let push = Case {
            fill,
            ..case("x=min", "x=max", toward, Push::Newtons(1.0))
        };
        let bar = block([0.0; 3], [long, 20.0, 10.0]);
        let r = bend(&bar, &even(1000.0, 0.0), &push, &cells(1.0)).report;
        r.moved / r.force
    };
    let along = [1.0, 0.0, 0.0];
    let pulled = |fill| (give(80.0, along, fill) - give(40.0, along, fill)) / 40.0;
    near(pulled(Fill::SOLID), 1.0 / (1000.0 * 200.0), 0.002);
    let (core, soft) = (16.0 * 8.0, 0.3 * 0.3);
    near(
        pulled(fill),
        1.0 / (1000.0 * (200.0 - core * (1.0 - soft))),
        0.01,
    );
    // Bent, the skins do most of the work; the infill gives way sideways too, so it is softer than beam theory says.
    let share = 1.0 - 16.0 * 8f64.powi(3) / (20.0 * 1000.0) * (1.0 - soft);
    let got = give(80.0, DOWN, Fill::SOLID) / give(80.0, DOWN, fill);
    assert!(
        got < share * 1.01 && got > share * 0.85,
        "{got} and {share}"
    );
}

/// A stubby bar shears its infill, and says so.
#[test]
fn it_says_when_the_infill_gives_way_first() {
    let pla = Material::named("pla").unwrap();
    let bar = block([0.0; 3], [20.0, 20.0, 10.0]);
    for (fill, blamed) in [(Fill::default(), true), (Fill::SOLID, false)] {
        let push = Case {
            fill,
            ..case("x=min", "x=max", DOWN, Push::Newtons(1500.0))
        };
        let r = bend(&bar, &pla, &push, &cells(0.8)).report;
        assert_eq!(r.notes.join(" ").contains("infill"), blamed, "{r:?}");
    }
}

/// A low block whose top is pushed along: its layers slide, and nothing pulls them apart in the middle.
#[test]
fn layers_slide_as_well_as_pull_apart() {
    let slab = block([0.0; 3], [40.0, 40.0, 4.0]);
    let push = case("z=min", "z=max", [1.0, 0.0, 0.0], Push::Millimetres(0.04));
    let layers = bend(&slab, &even(1000.0, 0.0), &push, &cells(1.0))
        .report
        .layers;
    // A slope of 0.01 is a stress of 500 × 0.01, as hard on the bond as √3 times that in tension.
    let slid = 0.01 * 500.0 * 3f64.sqrt() / 1000.0;
    assert!(layers.strain > 0.95 * slid, "{layers:?} and {slid}");
}
