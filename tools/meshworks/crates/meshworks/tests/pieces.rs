//! Separate pieces whose answers are worked out by hand: whether they fit the printer, hold on to the bed and keep clear
//! of one another. The defaults: a printer of 256 mm each way, and 0.3 mm between pieces.
mod made;

use made::*;
use meshworks::{Finding, Kind, Mesh, Options, Report, Severity};

fn check_with(part: &Part, options: &Options) -> Report {
    let mesh = Mesh::from_corners(part.clone()).unwrap();
    mesh.check(options).unwrap()
}

fn check(part: &Part) -> Report {
    check_with(part, &Options::default())
}

fn of(r: &Report, kind: Kind) -> Vec<&Finding> {
    r.findings.iter().filter(|f| f.kind == kind).collect()
}

#[track_caller]
fn near(got: f64, want: f64, within: f64) {
    assert!(
        (got - want).abs() <= within,
        "{got} is not {want} ± {within}"
    );
}

/// How far apart the only two pieces that are too close are, if any are.
#[track_caller]
fn gap(part: &Part, pieces: usize) -> Option<f64> {
    let r = check(part);
    assert_eq!(r.pieces, Some(pieces));
    let found = of(&r, Kind::Gap);
    assert!(found.len() <= 1, "{found:#?}");
    found.first().map(|f| {
        assert_eq!(f.severity, Severity::Warning);
        f.gap.unwrap()
    })
}

#[test]
fn a_part_fits_the_printer_or_does_not() {
    let fit = |part: Part| {
        let r = check(&part);
        of(&r, Kind::Fit)
            .iter()
            .map(|f| (f.severity, f.turn))
            .collect::<Vec<_>>()
    };
    let bar = |long: f64, tall: f64| block([0.0; 3], [long, 10.0, tall]);
    assert_eq!(fit(bar(256.0, 256.0)), []);
    // Too tall, whichever way it is turned; and longer than from corner to corner (362 mm).
    assert_eq!(fit(bar(50.0, 257.0)), [(Severity::Error, None)]);
    assert_eq!(fit(bar(380.0, 10.0)), [(Severity::Error, None)]);
    // 300 mm fits slantwise, from where 300 cos a + 10 sin a is 256: 33.3 degrees.
    let [(Severity::Note, Some(turn))] = fit(bar(300.0, 10.0))[..] else {
        panic!("a turn was wanted");
    };
    near(turn.abs(), 33.5, 0.01);
    // Laid along the bed again, which half degrees would miss.
    let exact = spun(block([0.0; 3], [256.0, 256.0, 10.0]), -17.3);
    let [(Severity::Note, Some(turn))] = fit(exact)[..] else {
        panic!("a turn was wanted");
    };
    near(turn, 17.3, 1e-6);
    // Two that fit by themselves, and not side by side.
    let two = [
        block([0.0; 3], [200.0, 200.0, 10.0]),
        block([210.0, 0.0, 0.0], [410.0, 200.0, 10.0]),
    ];
    assert_eq!(fit(two.concat()), [(Severity::Warning, None)]);
}

#[test]
fn a_tall_piece_wants_a_wide_foot() {
    // The pull at the edge of a foot a by a, pushed at the top with 1 N, is 6 h / a^3: over 1 N/mm2 it may come loose,
    // over 10 it will.
    for (wide, tall, severity) in [
        (10.0, 100.0, None),
        (5.0, 20.0, None),
        (5.0, 21.0, Some(Severity::Warning)),
        (2.0, 13.0, Some(Severity::Warning)),
        (2.0, 14.0, Some(Severity::Error)),
    ] {
        for part in placed(&block([0.0; 3], [wide, wide, tall])) {
            let r = check(&part);
            let found = of(&r, Kind::Bed);
            assert_eq!(found.first().map(|f| f.severity), severity);
            if let [f] = found[..] {
                near(f.area.unwrap(), wide * wide, 0.01);
                near(f.height[1], tall, 1e-6);
            }
        }
    }
    // A long wall is as weak as it is thin: 6 * 50 / (100 * 1 * 1) is 3.
    let wall = check(&block([0.0; 3], [100.0, 1.0, 50.0]));
    assert_eq!(of(&wall, Kind::Bed)[0].severity, Severity::Warning);
    // Four thin legs far apart hold one another up.
    let mut table = block([0.0, 0.0, 30.0], [40.0, 40.0, 32.0]);
    for [x, y] in [[0.0, 0.0], [38.0, 0.0], [0.0, 38.0], [38.0, 38.0]] {
        table.extend(block([x, y, 0.0], [x + 2.0, y + 2.0, 30.0]));
    }
    assert!(of(&check(&table), Kind::Bed).is_empty());
    // Of two pieces only the one that is weak is meant.
    let two = [
        block([0.0; 3], [30.0, 30.0, 30.0]),
        block([50.0, 0.0, 0.0], [52.0, 2.0, 30.0]),
    ];
    let r = check(&two.concat());
    let [f] = of(&r, Kind::Bed)[..] else {
        panic!("one was wanted");
    };
    assert_eq!((f.bounds.min[0], f.bounds.max[0]), (50.0, 52.0));
}

#[test]
fn pieces_side_by_side_may_fuse() {
    for (apart, found) in [(0.1, true), (0.29, true), (0.31, false), (2.0, false)] {
        let two = [
            block([0.0; 3], [10.0, 10.0, 10.0]),
            block([10.0 + apart, 2.0, 0.0], [20.0, 8.0, 5.0]),
        ];
        for part in placed(&two.concat()) {
            let got = gap(&part, 2);
            assert_eq!(got.is_some(), found);
            if let Some(got) = got {
                near(got, apart, 1e-4);
            }
        }
    }
    // Where: only the stretch where they face each other.
    let two = [
        block([0.0; 3], [10.0, 10.0, 10.0]),
        block([10.2, 2.0, 0.0], [20.0, 8.0, 5.0]),
    ];
    let r = check(&two.concat());
    let b = of(&r, Kind::Gap)[0].bounds;
    for (got, want) in b
        .min
        .iter()
        .chain(&b.max)
        .zip([10.0, 2.0, 0.0, 10.2, 8.0, 5.0])
    {
        near(*got, want, 1e-6);
    }
    let wider = Options {
        gap: 0.1,
        ..Options::default()
    };
    assert!(of(&check_with(&two.concat(), &wider), Kind::Gap).is_empty());
}

/// Less than a layer apart, one above the other: the layers alone take them for one.
#[test]
fn pieces_above_one_another_may_fuse() {
    for apart in [0.05, 0.15, 0.25] {
        let two = [
            block([0.0; 3], [10.0, 10.0, 10.0]),
            block([1.0, 1.0, 10.0 + apart], [9.0, 9.0, 15.0]),
        ];
        near(gap(&two.concat(), 2).unwrap(), apart, 1e-9);
    }
    // Two bars crossed, edge over edge.
    let bar = extrude(&[[5.0, 0.0], [10.0, 5.0], [5.0, 10.0], [0.0, 5.0]], 30.0);
    let over = moved(spun(bar.clone(), 90.0), [20.0, 10.0, 10.2]);
    near(gap(&[bar, over].concat(), 2).unwrap(), 0.2, 1e-9);
}

#[test]
fn what_touches_or_overlaps_is_one_piece() {
    for into in [0.0, 1.0] {
        let two = [
            block([0.0; 3], [10.0, 10.0, 10.0]),
            block([10.0 - into, 0.0, 0.0], [20.0, 10.0, 10.0]),
        ];
        assert_eq!(gap(&two.concat(), 1), None);
    }
    // A bar right through a block, with no corner of either in the other.
    let through = [
        block([0.0; 3], [10.0, 10.0, 10.0]),
        block([-5.0, 4.0, 4.0], [15.0, 6.0, 6.0]),
    ];
    assert_eq!(gap(&through.concat(), 1), None);
    // One buried in another, far from its sides.
    let buried = [
        block([0.0; 3], [10.0, 10.0, 10.0]),
        block([4.0; 3], [6.0; 3]),
    ];
    assert_eq!(gap(&buried.concat(), 1), None);
}

#[test]
fn a_loose_piece_in_a_hollow_is_apart_from_it() {
    // Walls 0.2 mm thick around a hollow are one piece, though its two shells are so close.
    let hollow = [
        block([0.0; 3], [10.4, 10.4, 10.4]),
        inward(block([0.2; 3], [10.2; 3])),
    ]
    .concat();
    assert_eq!(gap(&hollow, 1), None);
    // A block in it with 0.15 mm to spare on one side, and one with plenty.
    let near_side = [hollow.clone(), block([0.35, 3.0, 3.0], [7.0, 7.0, 7.0])].concat();
    near(gap(&near_side, 2).unwrap(), 0.15, 1e-9);
    let middle = [hollow, block([3.0; 3], [7.0; 3])].concat();
    assert_eq!(gap(&middle, 2), None);
}
