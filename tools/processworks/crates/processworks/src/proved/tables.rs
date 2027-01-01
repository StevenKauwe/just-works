//! The constants of the rules that step through time and add up curves. The proofs take them from here, number by number
//! (`proofs/src/Constants.antt`), and show what they are good for.

use super::rule::{Link, Node, Stage};

/// Gauss and Legendre's rule with 8 points between -1 and 1: where the 4 over 0 are, and their weights. The others are
/// their mirror images.
pub const GAUSS: [[f64; 2]; 4] = [
    [0.183_434_642_495_649_8, 0.362_683_783_378_362],
    [0.525_532_409_916_329, 0.313_706_645_877_887_3],
    [0.796_666_477_413_626_7, 0.222_381_034_453_374_48],
    [0.960_289_856_497_536_3, 0.101_228_536_290_376_26],
];

/// Stages of the main method for stiff equations: Kennedy and Carpenter's ESDIRK4(3)6L[2]SA.
pub const STAGES: usize = 6;
pub const GAMMA: f64 = 0.25;
pub const C: [f64; STAGES] = [0.0, 0.5, 83.0 / 250.0, 31.0 / 50.0, 17.0 / 20.0, 1.0];
/// The slopes before each stage's own. The last row is also the step itself.
pub const A: [[f64; 5]; STAGES] = [
    [0.0; 5],
    [0.25, 0.0, 0.0, 0.0, 0.0],
    [8611.0 / 62500.0, -1743.0 / 31250.0, 0.0, 0.0, 0.0],
    [
        5012029.0 / 34652500.0,
        -654441.0 / 2922500.0,
        174375.0 / 388108.0,
        0.0,
        0.0,
    ],
    [
        15267082809.0 / 155376265600.0,
        -71443401.0 / 120774400.0,
        730878875.0 / 902184768.0,
        2285395.0 / 8070912.0,
        0.0,
    ],
    [
        82889.0 / 524892.0,
        0.0,
        15625.0 / 83664.0,
        69875.0 / 102672.0,
        -2260.0 / 8211.0,
    ],
];
/// The step less the embedded third-order one.
pub const E: [f64; STAGES] = [
    31666707.0 / 9881966720.0,
    0.0,
    -256875.0 / 105007616.0,
    -2768025.0 / 128864768.0,
    169839.0 / 3864644.0,
    -5247.0 / 225920.0,
];

/// The diagonal of the plainer method, `1 − 1/√2`: L-stable, of second order (Alexander, *SIAM Journal on Numerical
/// Analysis* 14, 1977, 1006). Its first stage alone, over the whole step, gives the error.
pub const PLAIN: f64 = 1.0 - std::f64::consts::FRAC_1_SQRT_2;

/// [`GAUSS`] with the mirror images.
pub fn gauss() -> Vec<Node> {
    let both = |[x, w]: [f64; 2]| [Node { x: -x, w }, Node { x, w }];
    GAUSS.into_iter().flat_map(both).collect()
}

/// The stages of the main method, each with all the slopes that it is made of.
pub fn stages() -> Vec<Stage> {
    // A stage takes `GAMMA` of its own slope, but for the first, which is where the step starts.
    let links = |s: usize| {
        let before = (0..s).map(move |j| Link {
            a: A[s][j],
            c: C[j],
        });
        before
            .chain((s > 0).then_some(Link { a: GAMMA, c: C[s] }))
            .collect()
    };
    let weights = step();
    (0..STAGES)
        .map(|s| Stage {
            b: weights[s].w,
            c: C[s],
            links: links(s),
        })
        .collect()
}

/// The times of the main method's stages, and their weights in the step: those of the last stage.
pub fn step() -> Vec<Node> {
    (0..STAGES)
        .map(|s| Node {
            x: C[s],
            w: if s + 1 < STAGES {
                A[STAGES - 1][s]
            } else {
                GAMMA
            },
        })
        .collect()
}

/// The same for the error that the main method finds in itself.
pub fn error() -> Vec<Node> {
    (0..STAGES).map(|s| Node { x: C[s], w: E[s] }).collect()
}

/// The same for the plainer method, whose stages are after [`PLAIN`] and at the end of the step.
pub fn plain() -> Vec<Node> {
    vec![
        Node {
            x: PLAIN,
            w: 1.0 - PLAIN,
        },
        Node { x: 1.0, w: PLAIN },
    ]
}
