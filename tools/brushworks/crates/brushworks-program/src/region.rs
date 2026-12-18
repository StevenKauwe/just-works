use std::{
    borrow::Cow,
    hash::{Hash, Hasher},
};

use crate::{Error, check_number, check_points};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub points: Vec<[f32; 2]>,
    #[serde(default)]
    pub feather: f32,
    /// Trace a smooth closed curve through the points (a centripetal Catmull-Rom spline) instead of straight sides.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub smooth: bool,
}

impl Region {
    pub(crate) fn validate(&self, path: &str) -> Result<(), Error> {
        check_points(&self.points, 3, &format!("{path}.points"))?;
        check_number(
            self.feather,
            self.feather >= 0.,
            &format!("{path}.feather"),
            "feather must be nonnegative",
        )
    }

    /// The outline the region covers: its points, or with `smooth` the curve through them in pieces at most 1 px long.
    pub(crate) fn outline(&self) -> Cow<'_, [[f32; 2]]> {
        if self.smooth {
            Cow::Owned(smooth_closed(&self.points))
        } else {
            Cow::Borrowed(&self.points)
        }
    }

    // A value key for the mask cache, shared by named regions and equivalent inline polygons.
    fn bits(&self) -> impl Iterator<Item = u32> + '_ {
        [self.feather, f32::from(u8::from(self.smooth))]
            .into_iter()
            .chain(self.points.iter().flatten().copied())
            .map(|v| if v == 0. { 0 } else { v.to_bits() })
    }
}

impl PartialEq for Region {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
            || (self.points.len() == other.points.len() && self.bits().eq(other.bits()))
    }
}
impl Eq for Region {}
impl Hash for Region {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.points.len().hash(state);
        for n in self.bits() {
            n.hash(state);
        }
    }
}

/// The closed centripetal Catmull-Rom spline through `points` (Yuksel, Schaefer and Keyser, "Parameterization and
/// applications of Catmull-Rom curves", 2011: alpha 1/2, which never cusps or loops within a segment), each segment
/// as a cubic Hermite with the centripetal tangents, sampled so that no piece is longer than 1 px. Repeated points
/// are dropped first; fewer than three distinct points stay as they are.
fn smooth_closed(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut p: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for q in points.iter().map(|q| q.map(f64::from)) {
        if p.last() != Some(&q) {
            p.push(q);
        }
    }
    while p.len() > 1 && p.first() == p.last() {
        p.pop();
    }
    let n = p.len();
    if n < 3 {
        return p.iter().map(|q| q.map(|v| v as f32)).collect();
    }
    let sub = |a: [f64; 2], b: [f64; 2]| [a[0] - b[0], a[1] - b[1]];
    // the knot interval |b - a| ^ alpha, alpha 1/2
    let knot = |a: [f64; 2], b: [f64; 2]| sub(b, a)[0].hypot(sub(b, a)[1]).sqrt();
    let mut out = Vec::new();
    for i in 0..n {
        let [p0, p1, p2, p3] = [p[(i + n - 1) % n], p[i], p[(i + 1) % n], p[(i + 2) % n]];
        let (d0, d1, d2) = (knot(p0, p1), knot(p1, p2), knot(p2, p3));
        // tangents at p1 and p2 for the segment's own parameter 0..1
        let m1: [f64; 2] = std::array::from_fn(|k| {
            ((p1[k] - p0[k]) / d0 - (p2[k] - p0[k]) / (d0 + d1) + (p2[k] - p1[k]) / d1) * d1
        });
        let m2: [f64; 2] = std::array::from_fn(|k| {
            ((p2[k] - p1[k]) / d1 - (p3[k] - p1[k]) / (d1 + d2) + (p3[k] - p2[k]) / d2) * d1
        });
        // A cubic's speed is at most 3 times its longest Bezier control leg, so this many even steps of the
        // parameter keep every piece within 1 px.
        let len = |v: [f64; 2]| v[0].hypot(v[1]);
        let leg = (len(m1) / 3.).max(len(m2) / 3.).max(len(sub(
            sub(p2, p1),
            [(m1[0] + m2[0]) / 3., (m1[1] + m2[1]) / 3.],
        )));
        let steps = (3. * leg).ceil().max(1.) as usize;
        for s in 0..steps {
            let u = s as f64 / steps as f64;
            let (u2, u3) = (u * u, u * u * u);
            let (h00, h10, h01, h11) = (
                2. * u3 - 3. * u2 + 1.,
                u3 - 2. * u2 + u,
                -2. * u3 + 3. * u2,
                u3 - u2,
            );
            out.push(std::array::from_fn(|k| {
                (h00 * p1[k] + h10 * m1[k] + h01 * p2[k] + h11 * m2[k]) as f32
            }));
        }
    }
    out
}

#[derive(Clone, Copy)]
struct Edge {
    a: [f32; 2],
    b: [f32; 2],
    dx: f32,
    dy: f32,
    reciprocal: f32,
}

pub(crate) struct Polygon {
    edges: Vec<Edge>,
    feather: f32,
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl Polygon {
    pub fn new(region: &Region) -> Self {
        let points = region.outline();
        let edges = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&a, &b)| {
                let dx = b[0] - a[0];
                let dy = b[1] - a[1];
                Edge {
                    a,
                    b,
                    dx,
                    dy,
                    reciprocal: (dx * dx + dy * dy).recip(),
                }
            })
            .collect();
        let min =
            std::array::from_fn(|k| points.iter().map(|p| p[k]).fold(f32::INFINITY, f32::min));
        let max = std::array::from_fn(|k| {
            points
                .iter()
                .map(|p| p[k])
                .fold(f32::NEG_INFINITY, f32::max)
        });
        Self {
            edges,
            feather: region.feather,
            min,
            max,
        }
    }

    fn row(&self, y: f32) -> impl Iterator<Item = &Edge> {
        self.edges.iter().filter(move |e| {
            (e.a[1].min(e.b[1]) - self.feather..=e.a[1].max(e.b[1]) + self.feather).contains(&y)
        })
    }

    pub fn coverage(&self, [x, y]: [f32; 2]) -> f32 {
        self.coverage_in(x, y, self.row(y))
    }

    fn coverage_in<'a>(&self, x: f32, y: f32, edges: impl Iterator<Item = &'a Edge>) -> f32 {
        let f = self.feather;
        let mut inside = false;
        let mut near = f * f;
        for &Edge {
            a,
            b,
            dx,
            dy,
            reciprocal,
        } in edges
        {
            if (a[1] > y) != (b[1] > y) && x < a[0] + dx * (y - a[1]) / dy {
                inside = !inside;
            }
            if f > 0. && (a[0].min(b[0]) - f..=a[0].max(b[0]) + f).contains(&x) {
                let (ux, uy) = (x - a[0], y - a[1]);
                let t = if reciprocal.is_finite() {
                    ((ux * dx + uy * dy) * reciprocal).clamp(0., 1.)
                } else {
                    0.
                };
                near = near.min((ux - t * dx).powi(2) + (uy - t * dy).powi(2));
            }
        }
        if f == 0. {
            return f32::from(inside);
        }
        let signed = if inside { near.sqrt() } else { -near.sqrt() };
        let t = (0.5 + signed / (2. * f)).clamp(0., 1.);
        t * t * (3. - 2. * t)
    }
}

/// A region's coverage of a canvas, 0 to 1 per pixel, over the region's bounds (`origin`, `size`).
pub struct Mask {
    pub origin: [i32; 2],
    pub size: [usize; 2],
    pub data: Vec<f32>,
}

impl Mask {
    pub fn new(region: &Region, canvas: [usize; 2]) -> Self {
        let polygon = Polygon::new(region);
        let start: [usize; 2] = std::array::from_fn(|k| {
            (polygon.min[k] - region.feather)
                .floor()
                .clamp(0., canvas[k] as f32) as usize
        });
        let end: [usize; 2] = std::array::from_fn(|k| {
            (polygon.max[k] + region.feather)
                .ceil()
                .clamp(0., canvas[k] as f32) as usize
        });
        let size = [end[0] - start[0], end[1] - start[1]];
        let mut data = Vec::with_capacity(size[0] * size[1]);
        for y in start[1]..end[1] {
            let py = y as f32 + 0.5;
            let edges: Vec<_> = polygon.row(py).collect();
            for x in start[0]..end[0] {
                data.push(polygon.coverage_in(x as f32 + 0.5, py, edges.iter().copied()));
            }
        }
        Self {
            origin: start.map(|v| v as i32),
            size,
            data,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(n: usize, r: f32) -> Region {
        let points = (0..n)
            .map(|i| (i as f32 * std::f32::consts::TAU / n as f32).sin_cos())
            .map(|(s, c)| [100. + r * c, 100. + r * s])
            .collect();
        Region {
            points,
            feather: 0.,
            smooth: false,
        }
    }

    #[test]
    fn a_region_without_smooth_is_its_polygon() {
        let r = circle(8, 60.);
        assert!(matches!(r.outline(), Cow::Borrowed(p) if p == r.points.as_slice()));
        assert_eq!(
            serde_json::to_value(&r)
                .unwrap()
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            ["feather", "points"]
        );
    }

    #[test]
    fn a_smooth_region_traces_a_round_form_from_eight_points() {
        // paintings-B21: an 8-point ellipse filled as an octagon. Smoothed, its outline passes through the points,
        // stays within 0.6 px of the circle they sit on (the octagon's sides fall 4.6 px inside it), and runs in
        // pieces of at most 1 px, so a mask has no corners.
        let smooth = Region {
            smooth: true,
            ..circle(8, 60.)
        };
        let outline = smooth.outline();
        for p in &smooth.points {
            assert!(outline.contains(p), "the curve misses {p:?}");
        }
        for p in outline.iter() {
            let off = ((p[0] - 100.).hypot(p[1] - 100.) - 60.).abs();
            assert!(off < 0.6, "{p:?} is {off} px off the circle");
        }
        for (a, b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
            assert!((a[0] - b[0]).hypot(a[1] - b[1]) <= 1.0);
        }
        // Against a 720-point circle's mask, the octagon differs in a band about 4 px deep; the smoothed region only
        // at the edge.
        let true_circle = Mask::new(&circle(720, 60.), [200, 200]);
        let differ = |r: &Region| {
            let m = Mask::new(r, [200, 200]);
            assert_eq!((m.origin, m.size), (true_circle.origin, true_circle.size));
            m.data
                .iter()
                .zip(&true_circle.data)
                .filter(|(a, b)| a != b)
                .count()
        };
        let (octagon, smoothed) = (differ(&circle(8, 60.)), differ(&smooth));
        assert!(
            octagon > 1000 && smoothed * 10 < octagon,
            "octagon {octagon} pixels off, smoothed {smoothed}"
        );
    }

    #[test]
    fn smoothing_drops_repeated_points_and_keeps_a_corner_free_curve_closed() {
        let square = Region {
            points: vec![
                [10., 10.],
                [10., 10.],
                [90., 10.],
                [90., 90.],
                [10., 90.],
                [10., 10.],
            ],
            feather: 0.,
            smooth: true,
        };
        let outline = square.outline();
        assert!(outline.iter().all(|p| p.iter().all(|v| v.is_finite())));
        assert_eq!(outline[0], [10., 10.]);
        let last = outline.last().unwrap();
        assert!((last[0] - 10.).hypot(last[1] - 10.) <= 1.0);
        let two = Region {
            points: vec![[0., 0.], [5., 5.], [5., 5.]],
            feather: 0.,
            smooth: true,
        };
        assert_eq!(*two.outline(), [[0., 0.], [5., 5.]]);
    }
}
