//! Bent and pulled prints against what laboratories measured, with nothing tuned to them but the two figures in
//! `fill.rs` for skin that hangs over infill, which are from the beams.
//!
//! `cargo test --profile release-test -p strainworks --test prints -- --ignored --nocapture` prints the README's tables.
use strainworks::{Bent, Case, Choice, Fill, Material, Options, Pair, Part, Push, Triangle};

/// A flat shape as wide as `half` says on both sides of the x axis at each x, `high` thick.
fn plate(half: &[[f64; 2]], high: f64) -> Vec<Triangle> {
    let mut all = Vec::new();
    let mut quad = |a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]| {
        all.push([a, b, c]);
        all.push([a, c, d]);
    };
    for w in half.windows(2) {
        let ([x, a], [to, b]) = (w[0], w[1]);
        quad([x, -a, 0.0], [x, a, 0.0], [to, b, 0.0], [to, -b, 0.0]);
        quad([x, -a, high], [to, -b, high], [to, b, high], [x, a, high]);
        quad([x, -a, 0.0], [to, -b, 0.0], [to, -b, high], [x, -a, high]);
        quad([x, a, 0.0], [x, a, high], [to, b, high], [to, b, 0.0]);
    }
    let ([x, a], [to, b]) = (half[0], half[half.len() - 1]);
    quad([x, -a, 0.0], [x, -a, high], [x, a, high], [x, a, 0.0]);
    quad([to, -b, 0.0], [to, b, 0.0], [to, b, high], [to, -b, high]);
    all
}

fn bend(part: Vec<Triangle>, m: &Material, case: &Case, cell: f64, device: Choice) -> Bent {
    let options = Options {
        cell: Some(cell),
        compare: false,
        ..Options::default()
    };
    pollster::block_on(Part::new(part).unwrap().bend(m, case, &options, device)).unwrap()
}

/// Porter, Cain, Fox and Harvey (2019), Virtual and Physical Prototyping 14(2):148-159: PLA beams 25.4 mm wide on
/// supports 101.6 mm apart, two layers below and three on top. Thickness in mm, infill in %, and the measured stiffness
/// (EI) in kN mm²; most were read from the paper's figure 7.
const BEAMS: [[f64; 3]; 15] = [
    [2.55, 0.0, 63.0],
    [2.55, 5.0, 78.0],
    [2.55, 10.0, 85.0],
    [2.55, 15.0, 87.0],
    [2.55, 20.0, 90.1],
    [2.55, 30.0, 91.0],
    [2.55, 50.0, 99.0],
    [2.55, 70.0, 102.0],
    [2.55, 100.0, 111.9],
    [3.825, 0.0, 157.0],
    [3.825, 5.0, 198.0],
    [3.825, 10.0, 217.0],
    [3.825, 15.0, 224.0],
    [3.825, 20.0, 226.0],
    [3.825, 30.0, 238.0],
];

/// The stiffness of one of `BEAMS`: half of it, held in the middle and pushed at a support.
fn beam([high, infill, _]: [f64; 3], device: Choice) -> f64 {
    // The filament's maker gives 3283 MPa in bending. Holding the whole middle, not just a line across it, makes a
    // solid beam 5.1% stiffer than the formula, so that is taken off.
    let mut pla = Material::named("pla").unwrap();
    let scale = 3283.0 / 1.051 / pla.young.along;
    pla.young = Pair {
        along: pla.young.along * scale,
        across: pla.young.across * scale,
    };
    let case = Case {
        hold: vec!["x=88.6..89.2".parse().unwrap()],
        push: "x=139.4..140".parse().unwrap(),
        toward: [0.0, 0.0, -1.0],
        by: Push::Newtons(0.5),
        fill: Fill {
            infill: infill / 100.0,
            walls: 1.0,
            skins: 0.6375,
            line: 0.5,
            layer: 0.2125,
        },
    };
    let part = plate(&[[0.0, 12.7], [177.8, 12.7]], high);
    let r = bend(part, &pla, &case, 0.64, device).report;
    r.stiffness * 50.53f64.powi(3) / 3.0 / 1000.0
}

/// A pulled bar: its narrow part's width, thickness and length, the round into its heads, and their width, in mm.
type Shape = [f64; 5];
const ISO: Shape = [10.0, 4.0, 80.0, 22.8, 20.0];
const ASTM: Shape = [6.0, 2.0, 33.0, 14.0, 19.0];

/// Shape, walls and skins (mm), layer (mm), infill (%), and the measured stiffness (GPa) and strength (MPa).
type Bar = (&'static str, Shape, [f64; 3], f64, f64, f64);
/// Pandžić, Hodžić and Kadrić (2021), TEM Journal 10(3):1195-1201 (tough PLA); Pandžić and Hodžić (2021), IOP Conf.
/// Ser. 1208:012019 (PLA); Gonabadi, Yadav and Bull (2020), Int J Adv Manuf Technol 111:695-709 (PLA).
const BARS: [Bar; 13] = [
    ("Sarajevo, tough", ISO, [1.23, 1.2, 0.15], 100.0, 2.5, 49.5),
    ("Sarajevo, tough", ISO, [1.23, 1.2, 0.15], 80.0, 2.2, 41.6),
    ("Sarajevo, tough", ISO, [1.23, 1.2, 0.15], 60.0, 2.1, 38.9),
    ("Sarajevo, tough", ISO, [1.23, 1.2, 0.15], 20.0, 1.9, 35.4),
    (
        "Sarajevo, triangles",
        ISO,
        [1.0, 1.0, 0.15],
        60.0,
        2.2,
        39.9,
    ),
    ("Sarajevo, grid", ISO, [1.0, 1.0, 0.15], 60.0, 2.3, 45.53),
    ("Sarajevo, cubic", ISO, [1.0, 1.0, 0.15], 60.0, 2.2, 39.47),
    ("Newcastle", ASTM, [1.2, 0.6, 0.15], 100.0, 2.75, 38.0),
    ("Newcastle", ASTM, [1.2, 0.6, 0.15], 75.0, 2.5, 36.0),
    ("Newcastle", ASTM, [1.2, 0.6, 0.15], 50.0, 2.15, 30.0),
    ("Newcastle", ASTM, [1.2, 0.6, 0.15], 25.0, 2.05, 29.0),
    ("Newcastle, gyroid", ASTM, [1.2, 0.6, 0.15], 50.0, 2.2, 30.0),
    (
        "Newcastle, triangles",
        ASTM,
        [1.2, 0.6, 0.15],
        50.0,
        2.15,
        31.0,
    ),
];

/// The stiffness and strength of one of `BARS`, of the PLA that StrainWorks knows.
fn bar(&(_, shape, [walls, skins, layer], infill, ..): &Bar, device: Choice) -> (f64, f64) {
    let [wide, high, straight, round, head] = shape;
    let pla = Material::named("pla").unwrap();
    let case = Case {
        hold: vec!["x=min".parse().unwrap()],
        push: "x=max".parse().unwrap(),
        toward: [1.0, 0.0, 0.0],
        by: Push::Newtons(10.0 * wide * high),
        fill: Fill {
            infill: infill / 100.0,
            walls,
            skins,
            layer,
            ..Fill::default()
        },
    };
    let bend = |half: &[[f64; 2]]| bend(plate(half, high), &pla, &case, high / 6.0, device).report;
    // How much longer a longer one gets leaves out its ends.
    let give = |long: f64| bend(&[[0.0, wide / 2.0], [long, wide / 2.0]]).moved;
    let young = 10.0 * 20.0 / (give(40.0) - give(20.0)) / 1000.0;
    let rise = (head - wide) / 2.0;
    let long = (round * round - (round - rise).powi(2)).sqrt();
    let mut right = vec![[straight / 2.0, wide / 2.0]];
    for i in 1..=20 {
        let x = long * f64::from(i) / 20.0;
        let up = round - (round * round - x * x).sqrt();
        right.push([straight / 2.0 + x, wide / 2.0 + up]);
    }
    right.push([straight / 2.0 + long + 10.0, head / 2.0]);
    let mut half: Vec<[f64; 2]> = right.iter().rev().map(|[x, y]| [-x, *y]).collect();
    half.extend(right);
    (young, 10.0 * bend(&half).margin)
}

fn off(got: f64, want: f64) -> f64 {
    (got / want - 1.0) * 100.0
}

#[test]
fn beams_are_as_stiff_as_measured() {
    for n in [0, 2, 5, 10, 13] {
        let error = off(beam(BEAMS[n], Choice::Cpu), BEAMS[n][2]);
        assert!(error.abs() < 9.0, "{:?}: {error:.1}%", BEAMS[n]);
    }
}

/// Never stronger than measured, and as stiff.
#[test]
fn bars_hold_what_was_measured() {
    for n in [3, 7, 10] {
        let (_, _, _, _, young, strong) = BARS[n];
        let got = bar(&BARS[n], Choice::Cpu);
        let (e, s) = (off(got.0, young), off(got.1, strong));
        assert!(e.abs() < 9.0, "{:?}: {e:.1}%", BARS[n]);
        assert!((-40.0..0.0).contains(&s), "{:?}: {s:.1}%", BARS[n]);
    }
}

#[test]
#[ignore = "prints every one of them: some minutes on the CPU"]
fn all() {
    println!("| Thick | Infill | Measured EI | StrainWorks | Off by |");
    for b in BEAMS {
        let got = beam(b, Choice::Auto);
        println!(
            "| {} | {}% | {} | {got:.1} | {:+.0}% |",
            b[0],
            b[1],
            b[2],
            off(got, b[2])
        );
    }
    println!(
        "| Bar | Infill | E measured | StrainWorks | Off by | Strength measured | StrainWorks | Off by |"
    );
    for b in &BARS {
        let (e, s) = bar(b, Choice::Auto);
        println!(
            "| {} | {}% | {} | {e:.2} | {:+.0}% | {} | {s:.1} | {:+.0}% |",
            b.0,
            b.3,
            b.4,
            off(e, b.4),
            b.5,
            off(s, b.5)
        );
    }
}
