//! One box of plastic: the forces its eight corners push back with when they are moved.
//!
//! A plain eight-corner box is far too stiff in bending. This one may also bulge inside (the "incompatible modes" of
//! Wilson and Taylor, which are worked out of the matrix once), and so bends as a beam does even when a wall is one
//! box thick. Every box of a part has the same size, so there is one matrix for all of them.
use crate::{Fill, Material};

/// Corner `a` of a box is on the high side of axis `k` when bit `k` of `a` is set.
pub fn side(a: usize, k: usize) -> f64 {
    if a >> k & 1 == 1 { 1.0 } else { -1.0 }
}

/// Where in a box the strain is read: the middle of each face. (Its middle knows nothing of the bending in it.)
pub const PLACES: [[f64; 3]; 6] = [
    [-1.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, -1.0],
    [0.0, 0.0, 1.0],
];

pub struct Element {
    pub size: [f64; 3],
    /// Force on the 24 corner movements (x, y, z of corner 0, then corner 1...) from those movements, N/mm.
    pub k: [[f64; 24]; 24],
    /// The same for a box all of infill, where that has a pattern: else nothing is made of it.
    pub infill: [[f64; 24]; 24],
    /// Strain (xx, yy, zz, and the doubled xy, yz, zx) at each of `PLACES` from the movements.
    pub strain: [[[f64; 24]; 6]; 6],
    /// What sliding between layers counts for next to pulling them apart: their squares add up to the square of the
    /// pull that is as hard on the bond.
    pub slide: f64,
}

/// Strain from the gradient `g` of a shape, for a movement along `axis`.
pub(crate) fn column(g: [f64; 3], axis: usize) -> [f64; 6] {
    let mut c = [0.0; 6];
    c[axis] = g[axis];
    for (s, (i, j)) in [(0, 1), (1, 2), (2, 0)].into_iter().enumerate() {
        if axis == i {
            c[3 + s] = g[j];
        } else if axis == j {
            c[3 + s] = g[i];
        }
    }
    c
}

/// Strain from the 24 corner movements and the 9 bulges, at a place in the box (-1 to 1 along each axis).
fn strains(size: [f64; 3], p: [f64; 3]) -> [[f64; 33]; 6] {
    let mut b = [[0.0; 33]; 6];
    let mut put = |at: usize, g: [f64; 3], axis: usize| {
        for (row, v) in b.iter_mut().zip(column(g, axis)) {
            row[at] = v;
        }
    };
    for a in 0..8 {
        let w: [f64; 3] = std::array::from_fn(|k| 1.0 + side(a, k) * p[k]);
        let g =
            std::array::from_fn(|k| side(a, k) * w[(k + 1) % 3] * w[(k + 2) % 3] / (4.0 * size[k]));
        for axis in 0..3 {
            put(a * 3 + axis, g, axis);
        }
    }
    for m in 0..3 {
        let mut g = [0.0; 3];
        g[m] = -4.0 * p[m] / size[m];
        for axis in 0..3 {
            put(24 + m * 3 + axis, g, axis);
        }
    }
    b
}

impl Element {
    pub fn new(material: &Material, size: [f64; 3], fill: &Fill) -> Element {
        let c = material.stiffness();
        let (k, strain) = made(&c, size);
        let infill = fill
            .pattern(&c)
            .map_or([[0.0; 24]; 24], |c| made(&c, size).0);
        // A bond takes 1/√3 in shear of what it takes in tension (von Mises).
        let slide = 3.0 * (c[4][4] / material.young.across).powi(2);
        Element {
            size,
            k,
            infill,
            strain,
            slide,
        }
    }
}

type Made = ([[f64; 24]; 24], [[[f64; 24]; 6]; 6]);

/// `Element::k` and `Element::strain` of a stuff that is stiff as `c` says.
fn made(c: &[[f64; 6]; 6], size: [f64; 3]) -> Made {
    let weight = size.iter().product::<f64>() / 8.0;
    let at = 1.0 / 3f64.sqrt();
    let mut full = [[0.0; 33]; 33];
    for g in 0..8 {
        let b = strains(size, std::array::from_fn(|k| side(g, k) * at));
        for i in 0..33 {
            let stress: [f64; 6] =
                std::array::from_fn(|r| (0..6).map(|s| c[r][s] * b[s][i]).sum::<f64>());
            for j in 0..33 {
                full[j][i] += weight * (0..6).map(|r| b[r][j] * stress[r]).sum::<f64>();
            }
        }
    }
    let inner: Vec<f64> = (0..81).map(|n| full[24 + n / 9][24 + n % 9]).collect();
    let inner = crate::dense::inverse(inner, 9).expect("a box with a size is stiff");
    // The bulges that go with the corner movements: those that nothing pushes on.
    let bulge: [[f64; 24]; 9] = std::array::from_fn(|m| {
        std::array::from_fn(|j| {
            -(0..9)
                .map(|n| inner[m * 9 + n] * full[24 + n][j])
                .sum::<f64>()
        })
    });
    let k = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            full[i][j] + (0..9).map(|m| full[i][24 + m] * bulge[m][j]).sum::<f64>()
        })
    });
    let strain = PLACES.map(|p| {
        let b = strains(size, p);
        std::array::from_fn(|r| {
            std::array::from_fn(|j| {
                b[r][j] + (0..9).map(|m| b[r][24 + m] * bulge[m][j]).sum::<f64>()
            })
        })
    });
    (k, strain)
}
