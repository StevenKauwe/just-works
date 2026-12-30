//! Simple solids, made rather than read.

pub type Triangle = [[f64; 3]; 3];

/// A box from one corner to the other.
pub fn block(min: [f64; 3], max: [f64; 3]) -> Vec<Triangle> {
    let side = [
        [min[0], min[1]],
        [max[0], min[1]],
        [max[0], max[1]],
        [min[0], max[1]],
    ];
    prism(&[&side], min[2], max[2], &[[0, 1, 2], [0, 2, 3]])
}

/// Outlines pulled up from one height to another. The outer one runs counterclockwise and holes clockwise; `cover`
/// has the triangles that fill them, numbering the corners through all the outlines.
pub fn prism(outlines: &[&[[f64; 2]]], low: f64, high: f64, cover: &[[usize; 3]]) -> Vec<Triangle> {
    let mut out = Vec::new();
    for line in outlines {
        for (i, &a) in line.iter().enumerate() {
            let b = line[(i + 1) % line.len()];
            let at = |p: [f64; 2], z| [p[0], p[1], z];
            out.push([at(a, low), at(b, low), at(b, high)]);
            out.push([at(a, low), at(b, high), at(a, high)]);
        }
    }
    let all: Vec<[f64; 2]> = outlines.concat();
    for t in cover {
        let [a, b, c] = t.map(|i| all[i]);
        out.push([[a[0], a[1], high], [b[0], b[1], high], [c[0], c[1], high]]);
        out.push([[a[0], a[1], low], [c[0], c[1], low], [b[0], b[1], low]]);
    }
    out
}

/// The volume inside a closed surface.
pub fn volume(triangles: &[Triangle]) -> f64 {
    let six: f64 = triangles
        .iter()
        .map(|[a, b, c]| {
            a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0])
        })
        .sum();
    six.abs() / 6.0
}
