use std::{array::from_fn, collections::BTreeMap};

use super::data::{Joint, Place};

pub(crate) type V3 = [f64; 3];
pub(crate) type V2 = [f64; 2];
pub(crate) type Matrix = [V3; 3];

pub(crate) fn add(a: V3, b: V3) -> V3 {
    from_fn(|i| a[i] + b[i])
}
pub(crate) fn sub(a: V3, b: V3) -> V3 {
    from_fn(|i| a[i] - b[i])
}
pub(crate) fn mul(a: V3, b: V3) -> V3 {
    from_fn(|i| a[i] * b[i])
}
pub(crate) fn times(a: V3, s: f64) -> V3 {
    a.map(|v| v * s)
}
pub(crate) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(super) fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(crate) fn norm(v: V3) -> f64 {
    v[0].hypot(v[1]).hypot(v[2])
}
pub(crate) fn unit(v: V3) -> Option<V3> {
    let max = v.into_iter().map(f64::abs).fold(0., f64::max);
    if max == 0. || !v.into_iter().all(f64::is_finite) {
        return None;
    }
    let v = v.map(|x| x / max);
    Some(times(v, norm(v).recip()))
}

pub(crate) fn rotate(m: Matrix, v: V3) -> V3 {
    m.map(|row| dot(row, v))
}

fn product(a: Matrix, b: Matrix) -> Matrix {
    a.map(|row| from_fn(|j| dot(row, b.map(|r| r[j]))))
}

// Exact quarter turns keep an edge-on face or a guide point on the horizon at z = 0.
pub(super) fn sin_cos_degrees(angle: f64) -> (f64, f64) {
    match angle % 360. {
        0. => (0., 1.),
        90. | -270. => (1., 0.),
        -90. | 270. => (-1., 0.),
        180. | -180. => (0., -1.),
        a => a.to_radians().sin_cos(),
    }
}

pub(super) fn rotation([yaw, pitch, roll]: V3) -> Matrix {
    let (sy, cy) = sin_cos_degrees(yaw);
    let (sp, cp) = sin_cos_degrees(-pitch);
    let (sr, cr) = sin_cos_degrees(-roll);
    let ry = [[cy, 0., sy], [0., 1., 0.], [-sy, 0., cy]];
    let rx = [[1., 0., 0.], [0., cp, -sp], [0., sp, cp]];
    let rz = [[cr, -sr, 0.], [sr, cr, 0.], [0., 0., 1.]];
    product(product(ry, rx), rz)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub rotation: Matrix,
    pub origin: V3,
}

impl Frame {
    pub fn point(self, p: V3) -> V3 {
        add(self.origin, rotate(self.rotation, p))
    }
}

pub(crate) fn frames<'a>(
    joints: &'a [Joint],
    stretch: V3,
    pose: &BTreeMap<String, V3>,
) -> BTreeMap<&'a str, Frame> {
    let mut frames = BTreeMap::<&str, Frame>::new();
    for joint in joints {
        let r = rotation(pose.get(&joint.name).copied().unwrap_or_default());
        let frame = match &joint.parent {
            None => Frame {
                origin: [0.; 3],
                rotation: r,
            },
            Some(name) => {
                let parent = frames[name.as_str()];
                Frame {
                    origin: parent.point(mul(joint.at, stretch)),
                    rotation: product(parent.rotation, r),
                }
            }
        };
        frames.insert(&joint.name, frame);
    }
    frames
}

impl Place {
    pub(crate) fn project(self, [x, y, _]: V3) -> V2 {
        [self.at[0] + self.scale * x, self.at[1] - self.scale * y]
    }
}
