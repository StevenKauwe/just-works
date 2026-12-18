//! A timeline carries the resolved rest painting. Generators never see a posed region.
use std::{
    array::from_fn,
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

use crate::{
    Brushstroke, Error, ExpandedPass, Place, Program, Region,
    expand::Resolved,
    figure::{
        FaceReport, Joint, Shape, Solid,
        pose::{Frame, Matrix, V2, V3, add, dot, frames, mul, norm, rotate, sub, times, unit},
    },
    schema::{Ease, Item, KeyValue, Timeline, Track},
};

const FADE_MARGIN: f64 = 0.2;
const FORWARD: V3 = [0., 0., 1.];

impl KeyValue {
    fn components(&self) -> &[f64] {
        match self {
            Self::Number(n) => std::slice::from_ref(n),
            Self::Vector(v) => v,
        }
    }
}

impl Track {
    fn validate(
        &self,
        arity: usize,
        opacity: bool,
        duration: f64,
        path: &str,
    ) -> Result<(), Error> {
        if self.keys.is_empty() {
            return Err(Error::at(path, "expected at least one key"));
        }
        let mut previous = None;
        for (i, (t, value)) in self.keys.iter().enumerate() {
            let field = format!("{path}[{i}]");
            if !(0.0..=duration).contains(t) || previous.is_some_and(|prev| *t <= prev) {
                return Err(Error::at(
                    &field,
                    "key times must increase strictly within [0,duration]",
                ));
            }
            let v = value.components();
            if v.len() != arity
                || (arity == 1) != matches!(value, KeyValue::Number(_))
                || !v.iter().all(|n| n.is_finite())
            {
                return Err(Error::at(
                    &field,
                    if arity == 1 {
                        "expected a finite number".into()
                    } else {
                        format!("expected {arity} finite components")
                    },
                ));
            }
            if opacity && !(0.0..=1.0).contains(&v[0]) {
                return Err(Error::at(&field, "opacity must be from 0 to 1"));
            }
            previous = Some(*t);
        }
        Ok(())
    }

    fn evaluate(&self, t: f64, timeline: &Timeline) -> V3 {
        let keys = &self.keys;
        let last = keys.len() - 1;
        let right = keys.partition_point(|(time, _)| *time < t);
        let mut value = [0.; 3];
        if right == 0 || right > last || keys[right].0 == t {
            let v = keys[right.min(last)].1.components();
            value[..v.len()].copy_from_slice(v);
            return value;
        }
        let left = right - 1;
        let h = keys[right].0 - keys[left].0;
        let s = (t - keys[left].0) / h;
        let periodic = timeline.looping
            && last >= 2
            && keys[0].0 == 0.
            && keys[last].0 == timeline.duration
            && keys[0].1 == keys[last].1;
        let tangent_term = |i: usize, axis: usize, basis: f64| {
            let (a, b, dt) = if i > 0 && i < last {
                (i - 1, i + 1, keys[i + 1].0 - keys[i - 1].0)
            } else if periodic {
                (
                    last - 1,
                    1,
                    keys[1].0 + (timeline.duration - keys[last - 1].0),
                )
            } else {
                return 0.;
            };
            // h/dt is at most one, even for a very short segment. Form the
            // weighted tangent directly so the derivative need not fit on its own.
            let weight = basis * (h / dt);
            weight * keys[b].1.components()[axis] - weight * keys[a].1.components()[axis]
        };
        for (axis, (&a, &b)) in keys[left]
            .1
            .components()
            .iter()
            .zip(keys[right].1.components())
            .enumerate()
        {
            value[axis] = match self.ease {
                Ease::Linear => {
                    if a == b {
                        a
                    } else {
                        (1. - s) * a + s * b
                    }
                }
                Ease::Smooth => {
                    let blend = s * s * (3. - 2. * s);
                    let base = if a == b {
                        a
                    } else {
                        (1. - blend) * a + blend * b
                    };
                    base + tangent_term(left, axis, s * (1. - s).powi(2))
                        - tangent_term(right, axis, s * s * (1. - s))
                }
            };
        }
        value
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Animation {
    pub ground: [f32; 3],
    pub rest: Vec<ExpandedPass>,
    items: Vec<Vec<BoundItem>>,
    figures: BTreeMap<String, BoundFigure>,
}

#[derive(Debug, PartialEq)]
struct BoundItem {
    end: usize,
    opacity: Option<usize>,
    phase: Option<usize>,
}

#[derive(Debug, PartialEq)]
struct BoundFigure {
    joints: Vec<Joint>,
    stretch: V3,
    pose: BTreeMap<String, V3>,
    place: Place,
    joint_tracks: Vec<(String, usize)>,
    at_track: Option<usize>,
    solids: BTreeMap<String, BoundSolid>,
}

#[derive(Debug, PartialEq)]
struct BoundSolid {
    joint: String,
    frame: Frame,
    inverse: Matrix,
    surface: Surface,
    /// The solid's own depth range at rest: a lifted depth never leaves it, so a point far outside the
    /// outline (where the front surface's continuation runs steeply away) still moves as a point near the solid.
    depth: [f64; 2],
}

#[derive(Debug, PartialEq)]
enum Surface {
    Ellipsoid {
        centre: V3,
        radius: f64,
        axes: V3,
        ray: V3,
        ray_length: f64,
    },
    Capsule {
        from: V3,
        to: V3,
        radius: f64,
    },
    Planes(Vec<(V3, V3)>), // (normal, vertex) in face order
}

impl Animation {
    pub fn bind(
        program: &Program,
        timeline: &Timeline,
        resolved: Resolved<'_>,
    ) -> Result<Self, Error> {
        if timeline.duration <= 0. || !timeline.duration.is_finite() {
            return Err(Error::at(
                "timeline.duration",
                "expected positive finite seconds",
            ));
        }
        if !(1..=120).contains(&timeline.fps) {
            return Err(Error::at(
                "timeline.fps",
                "expected 1 to 120 frames per second",
            ));
        }
        let count = timeline.duration * f64::from(timeline.fps);
        let n = count.round();
        if n < 1. || n >= 2_f64.powi(usize::BITS as i32) || (n - count).abs() > 1e-6 {
            return Err(Error::at(
                "timeline.duration",
                "duration × fps must give a positive whole frame count that fits usize",
            ));
        }
        let mut construction = resolved.construction;
        let mut figures = BTreeMap::new();
        for report in construction.reports {
            let canon = construction.canons.remove(&report.name).unwrap();
            let stretch = program.figures[&report.name].stretch;
            let frames = frames(&canon.joints, stretch, &report.pose);
            let solids = canon
                .solids
                .iter()
                .map(|s| {
                    let solid =
                        BoundSolid::new(s, frames[s.joint.as_str()], stretch, &report.faces);
                    (s.name.clone(), solid)
                })
                .collect();
            figures.insert(
                report.name,
                BoundFigure {
                    joints: canon.joints,
                    stretch,
                    pose: report.pose,
                    place: report.place,
                    joint_tracks: Vec::new(),
                    at_track: None,
                    solids,
                },
            );
        }
        let mut ids = BTreeMap::new();
        let mut items = Vec::new();
        for (p, pass) in program.passes.iter().enumerate() {
            let mut bindings = Vec::new();
            for (i, item) in pass.items.iter().enumerate() {
                if let Some(id) = item.binding().1 {
                    ids.insert(id, (p, i));
                }
                bindings.push(BoundItem {
                    end: resolved.item_ends[p][i],
                    opacity: None,
                    phase: None,
                });
            }
            items.push(bindings);
        }
        let mut targets = BTreeSet::new();
        for (i, track) in timeline.tracks.iter().enumerate() {
            let path = format!("timeline.tracks[{i}].target");
            let unknown = || Error::at(&path, format!("unknown target {:?}", track.target));
            if !targets.insert(&track.target) {
                return Err(Error::at(
                    &path,
                    format!("duplicate target {:?}", track.target),
                ));
            }
            let (arity, opacity) = if let Some((name, field)) = track
                .target
                .strip_prefix("figures.")
                .and_then(|s| s.split_once('.'))
            {
                let figure = figures.get_mut(name).ok_or_else(unknown)?;
                if let Some(joint) = field
                    .strip_prefix("pose.")
                    .filter(|joint| figure.pose.contains_key(*joint))
                {
                    if joint == figure.joints[0].name && program.figures[name].fit.is_some() {
                        return Err(Error::at(&path, "fit supplies the root pose"));
                    }
                    figure.joint_tracks.push((joint.to_owned(), i));
                    (3, false)
                } else if field == "place.at" && program.figures[name].place.is_some() {
                    figure.at_track = Some(i);
                    (2, false)
                } else {
                    return Err(unknown());
                }
            } else if let Some((id, field)) = track
                .target
                .strip_prefix("items.")
                .and_then(|s| s.rsplit_once('.'))
            {
                let &(p, index) = ids.get(id).ok_or_else(unknown)?;
                let item = &mut items[p][index];
                match field {
                    "opacity" => item.opacity = Some(i),
                    "phase" if matches!(program.passes[p].items[index], Item::Stream(_)) => {
                        item.phase = Some(i)
                    }
                    _ => return Err(unknown()),
                }
                (1, field == "opacity")
            } else {
                return Err(unknown());
            };
            track.validate(
                arity,
                opacity,
                timeline.duration,
                &format!("timeline.tracks[{i}].keys"),
            )?;
        }
        Ok(Self {
            ground: resolved.ground,
            rest: resolved.passes,
            items,
            figures,
        })
    }

    fn expand(
        &self,
        program: &Program,
        timeline: &Timeline,
        t: f64,
    ) -> Result<Vec<ExpandedPass>, Error> {
        if !t.is_finite() {
            return Err(Error::at("t", "expected finite seconds"));
        }
        let mut values = Vec::with_capacity(timeline.tracks.len());
        for (i, track) in timeline.tracks.iter().enumerate() {
            let value = track.evaluate(t, timeline);
            if !value.iter().all(|v| v.is_finite()) {
                return Err(Error::at(
                    &format!("timeline.tracks[{i}]"),
                    "interpolation exceeds finite numbers",
                ));
            }
            values.push(value);
        }
        let mut moving = BTreeMap::new();
        for (name, figure) in &self.figures {
            let mut pose = figure.pose.clone();
            for (joint, track) in &figure.joint_tracks {
                *pose.get_mut(joint).unwrap() = values[*track];
            }
            let mut place = figure.place;
            if let Some(i) = figure.at_track {
                place.at = [values[i][0], values[i][1]];
            }
            let frames = frames(&figure.joints, figure.stretch, &pose);
            for (solid_name, solid) in &figure.solids {
                let frame = frames[solid.joint.as_str()];
                if !solid.unchanged(frame, figure.place, place) {
                    moving.insert(
                        (name.as_str(), solid_name.as_str()),
                        Motion {
                            solid,
                            rest: figure.place,
                            frame,
                            place,
                            clips: HashMap::new(),
                        },
                    );
                }
            }
        }
        let mut passes = self.rest.clone();
        for (p, pass) in passes.iter_mut().enumerate() {
            let mut start = 0;
            for (i, binding) in self.items[p].iter().enumerate() {
                let strokes = &mut pass.strokes[start..binding.end];
                start = binding.end;
                let item = &program.passes[p].items[i];
                let opacity = binding.opacity.map(|k| values[k][0].clamp(0., 1.) as f32);
                if let Item::Stream(s) = item
                    && (opacity.is_some() || binding.phase.is_some())
                {
                    let base = opacity.unwrap_or_else(|| {
                        s.fields
                            .opacity
                            .or_else(|| {
                                s.brush
                                    .as_ref()
                                    .and_then(|name| program.brushes[name].opacity)
                            })
                            .unwrap_or(1.)
                    });
                    s.slide(
                        strokes,
                        binding.phase.map_or(s.phase, |k| values[k][0]),
                        f64::from(base),
                    );
                } else if let Some(opacity) = opacity {
                    for stroke in &mut *strokes {
                        stroke.brush.opacity = opacity;
                    }
                }
                if let Some(motion) = item
                    .binding()
                    .2
                    .and_then(|on| moving.get_mut(&on.split_once('.')?))
                {
                    for stroke in strokes {
                        motion.carry(stroke)?;
                    }
                }
            }
        }
        Ok(passes)
    }
}

impl BoundSolid {
    fn new(solid: &Solid, frame: Frame, stretch: V3, faces: &[FaceReport]) -> Self {
        let world = |p| frame.point(mul(p, stretch));
        let inverse = from_fn(|i| frame.rotation.map(|row| row[i]));
        let surface = match &solid.shape {
            Shape::Capsule(c) => Surface::Capsule {
                from: world(c.from),
                to: world(c.to),
                radius: c.stretched_radius(stretch),
            },
            Shape::Box(_) | Shape::Planes(_) => {
                let normals: BTreeMap<_, _> = faces
                    .iter()
                    .filter(|f| f.solid == solid.name)
                    .map(|f| (f.face.as_str(), f.normal))
                    .collect();
                let planes = solid
                    .shape
                    .face_vertices()
                    .into_iter()
                    .filter_map(|(name, vertex)| {
                        let n = normals[name];
                        (n[2] > 1e-9).then(|| (n, world(vertex)))
                    })
                    .collect();
                Surface::Planes(planes)
            }
            Shape::Sphere(_) | Shape::Ellipsoid(_) => {
                let (centre, radii) = solid.shape.ellipsoid().unwrap();
                // Scale D by the shortest radius. The transformed sphere now has
                // that radius, and no inverse axis or squared ray length can overflow.
                let radii = mul(radii, stretch);
                let radius = radii.into_iter().fold(f64::INFINITY, f64::min);
                let axes = radii.map(|r| radius / r);
                let b = mul(axes, rotate(inverse, FORWARD));
                let ray_length = norm(b);
                Surface::Ellipsoid {
                    centre: mul(centre, stretch),
                    radius,
                    axes,
                    ray: b.map(|v| v / ray_length),
                    ray_length,
                }
            }
        };
        let range = |zs: &mut dyn Iterator<Item = f64>| {
            zs.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], z| {
                [lo.min(z), hi.max(z)]
            })
        };
        let depth = match &solid.shape {
            Shape::Capsule(c) => {
                let r = c.stretched_radius(stretch);
                let [lo, hi] = range(&mut [world(c.from)[2], world(c.to)[2]].into_iter());
                [lo - r, hi + r]
            }
            Shape::Box(b) => range(&mut b.corners().into_iter().map(|v| world(v)[2])),
            Shape::Planes(p) => range(&mut p.vertices.values().map(|&v| world(v)[2])),
            Shape::Sphere(_) | Shape::Ellipsoid(_) => {
                let (centre, radii) = solid.shape.ellipsoid().unwrap();
                let z = world(centre)[2];
                let r = mul(radii, stretch).into_iter().fold(0., f64::max);
                [z - r, z + r]
            }
        };
        Self {
            joint: solid.joint.clone(),
            frame,
            inverse,
            surface,
            depth,
        }
    }

    fn unchanged(&self, frame: Frame, rest: Place, place: Place) -> bool {
        let bits = |m: Matrix| m.map(|row| row.map(f64::to_bits));
        bits(self.frame.rotation) == bits(frame.rotation)
            && self.frame.origin.map(f64::to_bits) == frame.origin.map(f64::to_bits)
            && rest.at.map(f64::to_bits) == place.at.map(f64::to_bits)
    }

    /// Front depth and world normal at a rest view ray. Depth continues past the silhouette.
    fn lift(&self, x: f64, y: f64) -> Result<(f64, V3), Error> {
        let (z, n) = self.surface_at(x, y)?;
        Ok((z.clamp(self.depth[0], self.depth[1]), n))
    }

    fn surface_at(&self, x: f64, y: f64) -> Result<(f64, V3), Error> {
        match &self.surface {
            Surface::Ellipsoid {
                centre,
                radius,
                axes,
                ray,
                ray_length,
            } => {
                let a = mul(
                    *axes,
                    sub(
                        rotate(self.inverse, sub([x, y, 0.], self.frame.origin)),
                        *centre,
                    ),
                );
                let closest = -dot(a, *ray);
                let u = add(a, times(*ray, closest));
                let d = norm(u) / radius;
                let front = if d < 1. {
                    radius * ((1. - d) * (1. + d)).sqrt()
                } else {
                    0.
                };
                let n = rotate(self.frame.rotation, mul(*axes, add(u, times(*ray, front))));
                Ok((
                    (closest + front) / ray_length,
                    unit(n).ok_or_else(|| {
                        Error::at(&self.joint, "ellipsoid lift exceeds finite geometry")
                    })?,
                ))
            }
            Surface::Capsule { from, to, radius } => {
                let delta = sub(*to, *from);
                let length = delta[0].hypot(delta[1]);
                let s = if length == 0. {
                    0.
                } else {
                    (((x - from[0]) * (delta[0] / length) + (y - from[1]) * (delta[1] / length))
                        / length)
                        .clamp(0., 1.)
                };
                let c = add(*from, times(delta, s));
                let (dx, dy) = (x - c[0], y - c[1]);
                let d = dx.hypot(dy) / radius;
                let dz = if d < 1. {
                    radius * ((1. - d) * (1. + d)).sqrt()
                } else {
                    0.
                };
                Ok((c[2] + dz, unit([dx, dy, dz]).unwrap_or(FORWARD)))
            }
            Surface::Planes(planes) => {
                let mut front = None;
                for &(n, v) in planes {
                    let z = v[2] - (n[0] * (x - v[0]) + n[1] * (y - v[1])) / n[2];
                    if front.is_none_or(|(depth, _)| z < depth) {
                        front = Some((z, n));
                    }
                }
                Ok(front.unwrap_or((self.frame.origin[2], FORWARD)))
            }
        }
    }
}

struct Motion<'a> {
    solid: &'a BoundSolid,
    rest: Place,
    frame: Frame,
    place: Place,
    // The rest painting owns these regions for the whole frame.
    clips: HashMap<*const Region, Arc<Region>>,
}

impl Motion<'_> {
    fn xy(&self, p: V2) -> V2 {
        [
            (p[0] - self.rest.at[0]) / self.rest.scale,
            (self.rest.at[1] - p[1]) / self.rest.scale,
        ]
    }

    fn point(&self, p: [f32; 2]) -> Result<[f32; 2], Error> {
        let [x, y] = self.xy(p.map(f64::from));
        let (z, _) = self.solid.lift(x, y)?;
        let local = rotate(self.solid.inverse, sub([x, y, z], self.solid.frame.origin));
        let screen = self.place.project(self.frame.point(local));
        if screen.iter().any(|v| v.is_nan()) {
            return Err(Error::at(
                &self.solid.joint,
                "carry exceeds finite geometry",
            ));
        }
        Ok(screen.map(|v| v.clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32))
    }

    fn carry(&mut self, stroke: &mut Brushstroke) -> Result<(), Error> {
        let anchor = from_fn(|i| {
            stroke.path.iter().map(|p| f64::from(p[i])).sum::<f64>() / stroke.path.len() as f64
        });
        let [x, y] = self.xy(anchor);
        let (_, n) = self.solid.lift(x, y)?;
        let turned = rotate(self.frame.rotation, rotate(self.solid.inverse, n));
        let f = ((turned[2] + FADE_MARGIN) / (n[2] + FADE_MARGIN)).clamp(0., 1.);
        stroke.brush.opacity = (f64::from(stroke.brush.opacity) * (f * f * (3. - 2. * f))) as f32;
        for p in &mut stroke.path {
            *p = self.point(*p)?;
        }
        if let Some(clip) = &mut stroke.clip {
            let key = Arc::as_ptr(clip);
            if let Some(posed) = self.clips.get(&key) {
                *clip = Arc::clone(posed);
            } else {
                let points = clip
                    .points
                    .iter()
                    .map(|&p| self.point(p))
                    .collect::<Result<_, _>>()?;
                *clip = Arc::new(Region {
                    points,
                    feather: clip.feather,
                    smooth: clip.smooth,
                });
                self.clips.insert(key, Arc::clone(clip));
            }
        }
        Ok(())
    }
}

impl Program {
    /// Expand at time t in seconds, carrying the strokes and clips from the authored rest pose.
    pub fn expand_at(&self, t: f64) -> Result<Vec<ExpandedPass>, Error> {
        Ok(self.resolve_at(t)?.1)
    }

    /// As [`resolve`](Self::resolve), at time t in seconds.
    pub fn resolve_at(&self, t: f64) -> Result<([f32; 3], Vec<ExpandedPass>), Error> {
        let Some(timeline) = &self.timeline else {
            return self.resolve();
        };
        let animation = self
            .animation
            .as_ref()
            .expect("timeline is bound at construction");
        Ok((animation.ground, animation.expand(self, timeline, t)?))
    }

    /// Whether the painting has a timeline (and so frames to animate).
    pub fn has_timeline(&self) -> bool {
        self.timeline.is_some()
    }

    /// The canvas size in pixels, `[width, height]`.
    pub fn size(&self) -> [usize; 2] {
        [self.canvas.width, self.canvas.height]
    }

    /// How many passes the painting is laid in.
    pub fn pass_count(&self) -> usize {
        self.passes.len()
    }

    /// Number of timeline frames, or one for a static painting.
    pub fn frame_count(&self) -> usize {
        self.timeline
            .as_ref()
            .map_or(1, |tl| (tl.duration * f64::from(tl.fps)).round() as usize)
    }

    /// Frame k's time in seconds, or zero for a static painting.
    pub fn frame_time(&self, k: usize) -> f64 {
        self.timeline
            .as_ref()
            .map_or(0., |tl| k as f64 / f64::from(tl.fps))
    }
}
