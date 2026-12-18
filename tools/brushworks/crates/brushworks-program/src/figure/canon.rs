use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use super::{data::*, pose::*};
use crate::{Error, schema::Named};

pub(super) const BOX_FACES: [&str; 6] = ["front", "back", "left", "right", "top", "bottom"];
pub(super) const BOX_SIDES: [[usize; 4]; 6] = [
    [4, 5, 7, 6],
    [0, 2, 3, 1],
    [1, 3, 7, 5],
    [0, 4, 6, 2],
    [2, 6, 7, 3],
    [0, 1, 5, 4],
];

impl Capsule {
    pub fn stretched_radius(&self, stretch: V3) -> f64 {
        self.radius * stretch.into_iter().map(f64::cbrt).product::<f64>()
    }
}

impl Shape {
    /// The first vertex of each face, in the same order used by projection.
    pub fn face_vertices(&self) -> Vec<(&str, V3)> {
        match self {
            Self::Box(b) => {
                let corners = b.corners();
                BOX_FACES
                    .into_iter()
                    .zip(BOX_SIDES.map(|side| corners[side[0]]))
                    .collect()
            }
            Self::Planes(p) => p
                .faces
                .iter()
                .map(|(name, vertices)| (name.as_str(), p.vertices[&vertices[0]]))
                .collect(),
            _ => Vec::new(),
        }
    }
}

impl BoxSolid {
    pub fn corners(&self) -> [V3; 8] {
        // Corner bits in increasing order are +x, +y, +z.
        std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                self.centre[j]
                    + if i & (1 << j) == 0 {
                        -0.5 * self.size[j]
                    } else {
                        0.5 * self.size[j]
                    }
            })
        })
    }
}

pub(super) fn solid_path(figure: &str, index: usize, canon_solids: usize) -> String {
    if index < canon_solids {
        format!("{figure}.canon.solids[{index}]")
    } else {
        format!("{figure}.attach[{}]", index - canon_solids)
    }
}

fn right(name: &str) -> Option<String> {
    name.strip_suffix("-l").map(|stem| format!("{stem}-r"))
}

fn mirrored_vertex(name: &str) -> String {
    right(name).unwrap_or_else(|| name.to_owned())
}

fn reflect_x([x, y, z]: V3) -> V3 {
    [-x, y, z]
}

fn mirror<T>(
    map: &mut BTreeMap<String, T>,
    path: &str,
    reflect: impl Fn(&T) -> T,
) -> Result<(), Error> {
    let copies: Vec<_> = map
        .iter()
        .filter_map(|(name, v)| Some((right(name)?, reflect(v))))
        .collect();
    for (name, value) in copies {
        match map.entry(name) {
            Entry::Occupied(e) => {
                return Err(Error::at(
                    &format!("{path}.{}", e.key()),
                    "duplicate mirrored name",
                ));
            }
            Entry::Vacant(e) => {
                e.insert(value);
            }
        }
    }
    Ok(())
}

pub(super) fn positive(n: f64, path: &str) -> Result<(), Error> {
    if n.is_finite() && n > 0. {
        Ok(())
    } else {
        Err(Error::at(path, "expected a positive finite number"))
    }
}

pub(super) fn positive_axes(axes: V3, path: &str) -> Result<(), Error> {
    for (i, n) in axes.into_iter().enumerate() {
        positive(n, &format!("{path}[{i}]"))?;
    }
    Ok(())
}

impl Shape {
    pub fn ellipsoid(&self) -> Option<(V3, V3)> {
        match self {
            Self::Sphere(s) => Some((s.centre, [s.radius; 3])),
            Self::Ellipsoid(e) => Some((e.centre, e.radii)),
            _ => None,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Sphere(_) => "sphere",
            Self::Ellipsoid(_) => "ellipsoid",
            Self::Capsule(_) => "capsule",
            Self::Box(_) => "box",
            Self::Planes(_) => "planes",
        }
    }
}

fn check_vertices(
    names: &[String],
    vertices: &BTreeMap<String, V3>,
    path: &str,
) -> Result<(), Error> {
    for name in names {
        if !vertices.contains_key(name) {
            return Err(Error::at(path, format!("unknown vertex {name:?}")));
        }
    }
    Ok(())
}

impl Canon {
    pub fn load(
        source: &Named<Box<Self>>,
        attach: &[Solid],
        figure_path: &str,
    ) -> Result<Self, Error> {
        let path = &format!("{figure_path}.canon");
        let mut canon = match source {
            Named::Name(name) if matches!(name.as_str(), "loomis-head" | "loomis-bust") => {
                let mut head: Canon =
                    serde_json::from_str(include_str!("../../canons/loomis-head.json"))
                        .map_err(|e| Error::at(path, e))?;
                if name == "loomis-bust" {
                    #[derive(serde::Deserialize)]
                    struct Bust {
                        notes: Vec<String>,
                        joints: Vec<Joint>,
                        solids: Vec<Solid>,
                        landmarks: BTreeMap<String, Landmark>,
                    }
                    let bust: Bust = serde_json::from_str(include_str!("../../canons/bust.json"))
                        .map_err(|e| Error::at(path, e))?;
                    head.name.clone_from(name);
                    head.joints = bust.joints;
                    head.solids.extend(bust.solids);
                    head.notes.extend(bust.notes);
                    for (name, landmark) in bust.landmarks {
                        if head.landmarks.insert(name.clone(), landmark).is_some() {
                            return Err(Error::at(path, format!("duplicate landmark {name:?}")));
                        }
                    }
                }
                head
            }
            Named::Name(name) => return Err(Error::at(path, format!("unknown canon {name:?}"))),
            Named::Inline(c) => (**c).clone(),
        };
        let canon_solids = canon.solids.len();
        canon.solids.extend_from_slice(attach);
        canon.prepare(figure_path, canon_solids)?;
        Ok(canon)
    }

    fn prepare(&mut self, figure_path: &str, canon_solids: usize) -> Result<(), Error> {
        let path = format!("{figure_path}.canon");
        if self.joints.is_empty() {
            return Err(Error::at(
                &format!("{path}.joints"),
                "expected a root joint",
            ));
        }
        let mut joints = BTreeSet::new();
        for (i, joint) in self.joints.iter().enumerate() {
            let parent_ok = match &joint.parent {
                None => i == 0,
                Some(p) => joints.contains(p.as_str()),
            };
            if !parent_ok {
                return Err(Error::at(
                    &format!("{path}.joints[{i}].parent"),
                    "the root has no parent and every child needs an earlier parent",
                ));
            }
            if !joints.insert(joint.name.as_str()) {
                return Err(Error::at(
                    &format!("{path}.joints[{i}].name"),
                    format!("duplicate joint {:?}", joint.name),
                ));
            }
        }
        let mut solids = BTreeMap::new();
        for (i, solid) in self.solids.iter_mut().enumerate() {
            let at = solid_path(figure_path, i, canon_solids);
            if !joints.contains(solid.joint.as_str()) {
                return Err(Error::at(
                    &format!("{at}.joint"),
                    format!("unknown joint {:?}", solid.joint),
                ));
            }
            if solids.insert(solid.name.clone(), i).is_some() {
                return Err(Error::at(
                    &format!("{at}.name"),
                    format!("duplicate solid {:?}", solid.name),
                ));
            }
            match &mut solid.shape {
                Shape::Sphere(s) => positive(s.radius, &format!("{at}.sphere.radius"))?,
                Shape::Ellipsoid(e) => positive_axes(e.radii, &format!("{at}.ellipsoid.radii"))?,
                Shape::Capsule(c) => positive(c.radius, &format!("{at}.capsule.radius"))?,
                Shape::Box(b) => positive_axes(b.size, &format!("{at}.box.size"))?,
                Shape::Planes(p) => {
                    mirror(&mut p.vertices, &format!("{at}.planes.vertices"), |v| {
                        reflect_x(*v)
                    })?;
                    mirror(&mut p.faces, &format!("{at}.planes.faces"), |v| {
                        v.iter().rev().map(|n| mirrored_vertex(n)).collect()
                    })?;
                    for (face, vertices) in &p.faces {
                        let field = format!("{at}.planes.faces.{face}");
                        check_vertices(vertices, &p.vertices, &field)?;
                        if vertices.iter().collect::<BTreeSet<_>>().len() < 3 {
                            return Err(Error::at(
                                &field,
                                "expected at least three distinct vertices",
                            ));
                        }
                    }
                }
            }
        }
        let mut guides = BTreeSet::new();
        let mut expanded = Vec::new();
        for (i, guide) in self.guides.drain(..).enumerate() {
            let at = format!("{path}.guides[{i}]");
            let &index = solids.get(guide.on.as_str()).ok_or_else(|| {
                Error::at(&format!("{at}.on"), format!("unknown solid {:?}", guide.on))
            })?;
            let shape = &self.solids[index].shape;
            let reflected = right(&guide.name).map(|name| {
                let curve = match &guide.curve {
                    Curve::Through { through } => Curve::Through {
                        through: through.iter().map(|n| mirrored_vertex(n)).collect(),
                    },
                    Curve::Section { normal, offset } => Curve::Section {
                        normal: reflect_x(*normal),
                        offset: *offset,
                    },
                };
                Guide {
                    name,
                    on: guide.on.clone(),
                    curve,
                }
            });
            for g in [Some(guide), reflected].into_iter().flatten() {
                if !guides.insert(g.name.clone()) {
                    return Err(Error::at(
                        &format!("{at}.name"),
                        format!("duplicate guide {:?}", g.name),
                    ));
                }
                match (&g.curve, shape) {
                    (Curve::Through { through }, Shape::Planes(p)) => {
                        if through.len() < 2 {
                            return Err(Error::at(
                                &format!("{at}.through"),
                                "expected at least two vertices",
                            ));
                        }
                        check_vertices(through, &p.vertices, &format!("{at}.through"))?;
                    }
                    (Curve::Section { normal, offset }, shape) if shape.ellipsoid().is_some() => {
                        let direction = unit(*normal).ok_or_else(|| {
                            Error::at(&format!("{at}.normal"), "expected a nonzero normal")
                        })?;
                        let (_, radii) = shape.ellipsoid().unwrap();
                        if offset.abs() >= norm(mul(direction, radii)) {
                            return Err(Error::at(
                                &format!("{at}.offset"),
                                "guide plane must cut the solid",
                            ));
                        }
                    }
                    _ => {
                        return Err(Error::at(
                            &format!("{at}.on"),
                            "through needs a planes solid and a section needs a sphere or ellipsoid",
                        ));
                    }
                }
                expanded.push(g);
            }
        }
        self.guides = expanded;
        for (name, landmark) in &self.landmarks {
            if !joints.contains(landmark.joint.as_str()) {
                return Err(Error::at(
                    &format!("{path}.landmarks.{name}.joint"),
                    format!("unknown joint {:?}", landmark.joint),
                ));
            }
            positive(landmark.weight, &format!("{path}.landmarks.{name}.weight"))?;
        }
        mirror(&mut self.landmarks, &format!("{path}.landmarks"), |l| {
            Landmark {
                at: reflect_x(l.at),
                ..l.clone()
            }
        })?;
        self.occlusion = self.occlusions(&self.occlusion, &format!("{path}.occlusion"))?;
        Ok(())
    }

    pub fn occlusions(
        &self,
        authored: &BTreeMap<String, f64>,
        path: &str,
    ) -> Result<BTreeMap<String, f64>, Error> {
        let mut values = authored.clone();
        mirror(&mut values, path, |v| *v)?;
        for (name, value) in &values {
            let face_exists = self.solids.iter().any(|s| match &s.shape {
                Shape::Planes(p) => p.faces.contains_key(name),
                Shape::Box(_) => BOX_FACES.contains(&name.as_str()),
                _ => false,
            });
            if !face_exists {
                return Err(Error::at(&format!("{path}.{name}"), "unknown face"));
            }
            if !(0.0..=1.0).contains(value) {
                return Err(Error::at(
                    &format!("{path}.{name}"),
                    "expected occlusion from 0 to 1",
                ));
            }
        }
        Ok(values)
    }
}
