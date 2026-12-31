//! Which way up a part is strongest.
use strainworks::{Case, Choice, Fill, Material, Options, Part, Push, gauge};

/// A post on the corner of the ring, pushed over at its top: printed as drawn its layers are pulled apart where it
/// starts, so it is stronger lying down. Turned or not, it is the same part.
#[test]
fn a_post_is_strongest_lying_down() {
    let part: Part = gauge();
    let case = Case {
        hold: vec!["z<6".parse().unwrap()],
        push: "z=max".parse().unwrap(),
        toward: [0.0, 1.0, 0.0],
        by: Push::Newtons(5.0),
        fill: Fill::SOLID,
    };
    let options = Options {
        cell: Some(1.5),
        compare: false,
        breaks: false,
        ..Options::default()
    };
    let petg = Material::named("petg").unwrap();
    let ways = pollster::block_on(part.ways(&petg, &case, &options, Choice::Cpu)).unwrap();
    assert_eq!(ways.len(), 3);
    assert_eq!(ways[2].up, 'z', "{ways:?}");
    assert!(ways[0].report.margin > 1.2 * ways[2].report.margin);
    for way in &ways {
        // The place is told on the model as it was given: at the post's foot, on the side that is pulled.
        let at = way.report.stretched.at;
        assert!(at[2] < 10.0 && at[1] < 3.0 && at[0] < 10.0, "{way:?}");
    }
    let alone = pollster::block_on(part.bend(&petg, &case, &options, Choice::Cpu)).unwrap();
    assert_eq!(alone.report, ways[2].report);
}
