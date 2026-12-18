use std::{array::from_fn, collections::BTreeMap};

use super::{
    FaceReport, GuideReport, SolidReport,
    canon::{BOX_FACES, BOX_SIDES},
    data::{Curve, Guide, Place, Shape, Solid},
    pose::*,
};
use crate::Error;

fn point32(p: V2, path: &str) -> Result<[f32; 2], Error> {
    let p = p.map(|v| v as f32);
    if p.into_iter().all(f32::is_finite) {
        Ok(p)
    } else {
        Err(Error::at(
            path,
            "projection exceeds finite canvas coordinates",
        ))
    }
}

fn polygon(points: &[V2], path: &str) -> Result<Vec<[f32; 2]>, Error> {
    points.iter().map(|&p| point32(p, path)).collect()
}

fn circle(i: usize, n: usize) -> V2 {
    let (s, c) = sin_cos_degrees(360. * i as f64 / n as f64);
    [c, s]
}

// Andrew's monotone chain, excluding intermediate points on a straight side.
fn hull(mut points: Vec<V2>) -> Vec<V2> {
    points.sort_by(|a, b| {
        if a[0] == b[0] {
            a[1].total_cmp(&b[1])
        } else {
            a[0].total_cmp(&b[0])
        }
    });
    points.dedup();
    if points.len() <= 2 {
        return points;
    }
    fn half<'a>(points: impl Iterator<Item = &'a V2>) -> Vec<V2> {
        let mut chain: Vec<V2> = Vec::new();
        for &[x, y] in points {
            while let [.., [ax, ay], [bx, by]] = chain[..] {
                if (bx - ax) * (y - ay) > (by - ay) * (x - ax) {
                    break;
                }
                chain.pop();
            }
            chain.push([x, y]);
        }
        chain.pop(); // the other half supplies this endpoint
        chain
    }
    let mut outline = half(points.iter());
    outline.extend(half(points.iter().rev()));
    outline
}

#[derive(Clone, Copy)]
pub(super) struct View {
    pub frame: Frame,
    pub place: Place,
    pub stretch: V3,
}

impl View {
    pub fn project(self, p: V3) -> V2 {
        self.place.project(self.frame.point(mul(p, self.stretch)))
    }

    fn ellipse(self, centre: V3, radii: V3) -> Vec<V2> {
        let centre = self.project(centre);
        let radii = mul(radii, self.stretch);
        // Eigenvectors of the projected covariance M₂ M₂ᵀ. The cross product gives
        // the product of the two semi-axes without subtracting nearly equal eigenvalues.
        let [u, v, _] = self.frame.rotation.map(|row| mul(row, radii));
        // Factor out the longest coefficient before squaring, even at very small model scales.
        let magnitude = u.into_iter().chain(v).map(f64::abs).fold(0., f64::max);
        if magnitude == 0. {
            return vec![centre; 72];
        }
        let (u, v) = (u.map(|x| x / magnitude), v.map(|x| x / magnitude));
        let pixels = magnitude * self.place.scale;
        let (a, b, d) = (dot(u, u), dot(u, v), dot(v, v));
        let major = ((a + d + (a - d).hypot(2. * b)) / 2.).sqrt();
        let minor = norm(cross(u, v)) / major;
        let (s, c) = (0.5 * (2. * b).atan2(a - d)).sin_cos();
        (0..72)
            .map(|i| {
                let [x, y] = circle(i, 72);
                [
                    centre[0] + pixels * (major * c * x - minor * s * y),
                    centre[1] - pixels * (major * s * x + minor * c * y),
                ]
            })
            .collect()
    }

    pub fn solid(
        self,
        solid: &Solid,
        region: &str,
        path: &str,
        lighting: &Lighting,
        faces: &mut Vec<FaceReport>,
    ) -> Result<SolidReport, Error> {
        let outline = match &solid.shape {
            Shape::Sphere(s) => self.ellipse(s.centre, [s.radius; 3]),
            Shape::Ellipsoid(e) => self.ellipse(e.centre, e.radii),
            Shape::Capsule(c) => {
                let radius = c.stretched_radius(self.stretch) * self.place.scale;
                let ends = [self.project(c.from), self.project(c.to)];
                hull(
                    ends.into_iter()
                        .flat_map(|[x, y]| {
                            (0..72).map(move |i| {
                                let [dx, dy] = circle(i, 72);
                                [x + radius * dx, y + radius * dy]
                            })
                        })
                        .collect(),
                )
            }
            Shape::Box(b) => {
                let corners = b.corners();
                for (name, side) in BOX_FACES.into_iter().zip(BOX_SIDES) {
                    let points = side.map(|j| corners[j]);
                    faces.push(self.face(
                        &points,
                        b.centre,
                        name,
                        (&solid.name, region),
                        lighting,
                        path,
                    )?);
                }
                hull(corners.map(|p| self.project(p)).into())
            }
            Shape::Planes(p) => {
                for (name, vertices) in &p.faces {
                    let points: Vec<_> = vertices.iter().map(|v| p.vertices[v]).collect();
                    faces.push(self.face(
                        &points,
                        p.inside,
                        name,
                        (&solid.name, region),
                        lighting,
                        &format!("{path}.faces.{name}"),
                    )?);
                }
                hull(p.vertices.values().map(|v| self.project(*v)).collect())
            }
        };
        Ok(SolidReport {
            region: region.to_owned(),
            kind: solid.shape.kind(),
            outline: polygon(&outline, path)?,
        })
    }

    fn face(
        self,
        vertices: &[V3],
        inside: V3,
        name: &str,
        (solid, region): (&str, &str),
        lighting: &Lighting,
        path: &str,
    ) -> Result<FaceReport, Error> {
        let points: Vec<_> = vertices.iter().map(|&v| mul(v, self.stretch)).collect();
        let share = (points.len() as f64).recip();
        let centre = points.iter().map(|&p| times(p, share)).fold([0.; 3], add);
        // Translate and scale the loop before computing Newell's area vector.
        let extent = points
            .iter()
            .flat_map(|&p| sub(p, points[0]))
            .map(f64::abs)
            .fold(0., f64::max);
        let relative = |p| sub(p, points[0]).map(|v| v / extent);
        let mut area = [0.; 3];
        for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
            area = add(area, cross(relative(a), relative(b)));
        }
        let mut n = unit(area).ok_or_else(|| Error::at(path, "face has no finite normal"))?;
        if dot(n, sub(centre, mul(inside, self.stretch))) < 0. {
            n = times(n, -1.);
        }
        let normal = rotate(self.frame.rotation, n);
        let visible = normal[2] > 0.;
        let camera = self.frame.point(centre);
        if !camera[2].is_finite() {
            return Err(Error::at(path, "face depth must be finite"));
        }
        let centroid = point32(self.place.project(camera), path)?;
        let points = if visible {
            points
                .iter()
                .map(|&p| point32(self.place.project(self.frame.point(p)), path))
                .collect::<Result<_, _>>()?
        } else {
            vec![centroid; 3]
        };
        let k = dot(normal, lighting.from);
        let class = if k <= 0. {
            "shadow"
        } else if k < 0.5 {
            "half-tone"
        } else {
            "light"
        };
        Ok(FaceReport {
            region: format!("{region}.{name}"),
            solid: solid.to_owned(),
            face: name.to_owned(),
            visible,
            depth: camera[2],
            normal,
            k,
            class,
            occlusion: lighting.occlusion.get(name).copied().unwrap_or_default(),
            planned_l: None,
            color: None,
            points,
            centroid,
        })
    }

    pub fn guide(self, guide: &Guide, solid: &Solid, path: &str) -> Result<GuideReport, Error> {
        let segments = match (&guide.curve, &solid.shape) {
            (Curve::Section { normal, offset }, shape) => {
                let (centre, radii) = shape.ellipsoid().expect("validated section");
                self.section(centre, radii, *normal, *offset, path)?
            }
            (Curve::Through { through }, Shape::Planes(p)) => {
                let mut segments = Vec::new();
                let mut run = Vec::new();
                for pair in through.windows(2) {
                    let (a, b) = (p.vertices[&pair[0]], p.vertices[&pair[1]]);
                    let midpoint = sub(times(add(a, b), 0.5), p.inside);
                    if rotate(self.frame.rotation, mul(midpoint, self.stretch))[2] > 0. {
                        if run.is_empty() {
                            run.push(point32(self.project(a), path)?);
                        }
                        run.push(point32(self.project(b), path)?);
                    } else if !run.is_empty() {
                        segments.push(std::mem::take(&mut run));
                    }
                }
                if !run.is_empty() {
                    segments.push(run);
                }
                segments
            }
            _ => unreachable!("validated guide"),
        };
        Ok(GuideReport {
            name: guide.name.clone(),
            segments,
        })
    }

    fn section(
        self,
        centre: V3,
        radii: V3,
        normal: V3,
        offset: f64,
        path: &str,
    ) -> Result<Vec<Vec<[f32; 2]>>, Error> {
        // In unit-sphere coordinates the section is a circle in the plane (radii * n) · u = offset.
        let plane = mul(radii, unit(normal).unwrap());
        let axis = unit(plane).ok_or_else(|| Error::at(path, "invalid section normal"))?;
        let distance = offset / norm(plane);
        let arm = (1. - distance * distance).sqrt();
        let reference = if axis[0].abs() < 0.8 {
            [1., 0., 0.]
        } else {
            [0., 1., 0.]
        };
        let a = unit(cross(axis, reference)).unwrap();
        let b = cross(axis, a);
        let axes = mul(radii, self.stretch);
        let mut samples = Vec::with_capacity(240);
        for i in 0..240 {
            let [c, s] = circle(i, 240);
            let u = add(
                times(axis, distance),
                times(add(times(a, c), times(b, s)), arm),
            );
            let outward = from_fn(|j| u[j] / axes[j]);
            let visible = rotate(self.frame.rotation, outward)[2] > 0.;
            samples.push((
                point32(self.project(add(centre, mul(radii, u))), path)?,
                visible,
            ));
        }
        let Some(start) = samples.iter().position(|s| !s.1) else {
            let first = samples[0].0;
            let mut ring: Vec<_> = samples.into_iter().map(|(p, _)| p).collect();
            ring.push(first);
            return Ok(vec![ring]);
        };
        let mut runs = Vec::new();
        let mut run = Vec::new();
        // Start at a gap so a visible arc crossing the sampling seam is one polyline.
        for &(point, visible) in samples[start..].iter().chain(&samples[..start]) {
            if visible {
                run.push(point);
            } else if !run.is_empty() {
                runs.push(std::mem::take(&mut run));
            }
        }
        if !run.is_empty() {
            runs.push(run);
        }
        Ok(runs)
    }
}

pub(super) struct Lighting {
    pub from: V3,
    pub occlusion: BTreeMap<String, f64>,
}
