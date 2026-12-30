//! Made-up parts whose answers can be worked out by hand.
#![allow(dead_code)]
use std::f64::consts::TAU;

pub type P = [f64; 3];
/// Triangles as corners, three to each.
pub type Part = Vec<P>;

fn quad(out: &mut Part, [a, b, c, d]: [P; 4]) {
    out.extend([a, b, c, a, c, d]);
}

/// A box from one corner to the other.
pub fn block(min: P, max: P) -> Part {
    let p =
        |i: usize| -> P { std::array::from_fn(|k| if i >> k & 1 == 0 { min[k] } else { max[k] }) };
    let mut out = Part::new();
    for side in [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ] {
        quad(&mut out, side.map(p));
    }
    out
}

/// A side view (x, z), counterclockwise, pulled from y = 0 to `depth`: one closed shell.
pub fn extrude(side: &[[f64; 2]], depth: f64) -> Part {
    let mut out = Part::new();
    let n = side.len();
    let at = |i: usize, y: f64| [side[i % n][0], y, side[i % n][1]];
    for i in 0..n {
        quad(
            &mut out,
            [at(i, 0.0), at(i, depth), at(i + 1, depth), at(i + 1, 0.0)].map(|p| p),
        );
    }
    // Cut the ears off the side view for the two ends.
    let mut left: Vec<usize> = (0..n).collect();
    let turn = |a: usize, b: usize, c: usize| {
        let [a, b, c] = [a, b, c].map(|i| side[i]);
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    while left.len() >= 3 {
        let m = left.len();
        let ear = (0..m)
            .find(|&i| {
                let (a, b, c) = (left[(i + m - 1) % m], left[i], left[(i + 1) % m]);
                turn(a, b, c) > 0.0
                    && left.iter().all(|&p| {
                        [a, b, c].contains(&p)
                            || turn(a, b, p) < 0.0
                            || turn(b, c, p) < 0.0
                            || turn(c, a, p) < 0.0
                    })
            })
            .expect("a simple side view has an ear");
        let (a, b, c) = (left[(ear + m - 1) % m], left[ear], left[(ear + 1) % m]);
        out.extend([at(a, 0.0), at(b, 0.0), at(c, 0.0)]);
        out.extend([at(a, depth), at(c, depth), at(b, depth)]);
        left.remove(ear);
    }
    out
}

/// A profile (radius, z) from bottom to top, turned around the z axis in `n` flats; it starts and ends on the axis.
pub fn turned(profile: &[[f64; 2]], n: usize) -> Part {
    let mut out = Part::new();
    let at = |[r, z]: [f64; 2], i: usize| {
        let a = TAU * (i % n) as f64 / n as f64;
        if r == 0.0 {
            [0.0, 0.0, z]
        } else {
            [r * a.cos(), r * a.sin(), z]
        }
    };
    for w in profile.windows(2) {
        for i in 0..n {
            let [a, b, c, d] = [at(w[0], i), at(w[0], i + 1), at(w[1], i + 1), at(w[1], i)];
            if a != b {
                out.extend([a, b, c]);
            }
            if c != d {
                out.extend([a, c, d]);
            }
        }
    }
    out
}

pub fn ball(radius: f64, rings: usize, n: usize) -> Part {
    let mut profile: Vec<[f64; 2]> = (0..=rings)
        .map(|i| {
            let a = std::f64::consts::PI * i as f64 / rings as f64;
            [radius * a.sin(), radius - radius * a.cos()]
        })
        .collect();
    (profile[0][0], profile[rings][0]) = (0.0, 0.0);
    turned(&profile, n)
}

/// Facing the other way.
pub fn inward(part: Part) -> Part {
    part.as_chunks::<3>()
        .0
        .iter()
        .flat_map(|t| [t[0], t[2], t[1]])
        .collect()
}

pub fn moved(part: Part, by: P) -> Part {
    part.into_iter()
        .map(|p| std::array::from_fn(|k| p[k] + by[k]))
        .collect()
}

/// Turned around the z axis, by degrees.
pub fn spun(part: Part, degrees: f64) -> Part {
    let (s, c) = degrees.to_radians().sin_cos();
    part.into_iter()
        .map(|[x, y, z]| [x * c - y * s, x * s + y * c, z])
        .collect()
}

/// As a binary STL.
pub fn stl(part: &Part) -> Vec<u8> {
    let mut out = vec![0u8; 80];
    out.extend(((part.len() / 3) as u32).to_le_bytes());
    for t in part.as_chunks::<3>().0 {
        out.extend([0; 12]);
        for c in t.iter().flatten() {
            out.extend((*c as f32).to_le_bytes());
        }
        out.extend([0; 2]);
    }
    out
}

/// A ball with waves on it, standing on its flattened bottom: hills, hollows and overhangs all over.
pub fn bumpy(radius: f64, rings: usize, n: usize) -> Part {
    let ball = ball(1.0, rings, n);
    ball.into_iter()
        .map(|[x, y, z]| {
            let (z, a) = (z - 1.0, y.atan2(x));
            let r = radius * (1.0 + 0.03 * (24.0 * a).sin() * (1.0 - z * z) * (z * 40.0).sin());
            [x * r, y * r, (z * r).max(-0.8 * radius)]
        })
        .collect()
}

/// The parts are drawn once and checked as drawn, off the grid, and turned.
pub fn placed(part: &Part) -> [Part; 4] {
    [
        part.clone(),
        moved(part.clone(), [3.377, -71.013, 12.3456]),
        moved(spun(part.clone(), 17.0), [-0.00013, 0.77, -300.1]),
        moved(spun(part.clone(), 123.4), [1000.0, 0.0, 0.0]),
    ]
}

/// What [`extrude`] makes, stood up: its side view seen from above.
pub fn upright(part: Part) -> Part {
    part.into_iter().map(|[x, y, z]| [x, -z, y]).collect()
}
