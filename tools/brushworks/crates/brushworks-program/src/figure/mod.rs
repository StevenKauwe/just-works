//! Articulated construction solids, their projected regions and their optional value plan.
mod canon;
mod data;
mod fit;
pub(crate) mod plan;
pub use plan::luminance;
pub(crate) mod pose;
mod project;

use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use serde::Serialize;

use crate::{
    Error, Program, Region,
    color::{Palette, lightness, srgb},
    region::Mask,
    schema::Color,
};
use canon::{positive, positive_axes, solid_path};
pub(crate) use data::{Canon, Joint, Shape, Solid};
use pose::{V3, frames, unit};
use project::{Lighting, View};

pub use data::Place;
pub(crate) use data::{Figure, FigureMap};

/// Construction in canvas coordinates. Faces are ordered from farthest to nearest.
#[derive(Clone, Debug, Serialize)]
pub struct FigureReport {
    pub name: String,
    pub canon: String,
    pub place: Place,
    pub pose: BTreeMap<String, [f64; 3]>,
    pub fit: Option<FitReport>,
    pub faces: Vec<FaceReport>,
    pub solids: Vec<SolidReport>,
    pub guides: Vec<GuideReport>,
    pub landmarks: Vec<ProjectedLandmark>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FitReport {
    pub rms: f64,
    pub landmarks: Vec<FitLandmark>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FitLandmark {
    pub name: String,
    pub placed: [f64; 2],
    pub fitted: [f64; 2],
    pub residual: [f64; 2],
    pub weight: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct FaceReport {
    pub region: String,
    pub solid: String,
    pub face: String,
    pub visible: bool,
    pub depth: f64,
    pub normal: [f64; 3],
    pub k: f64,
    pub class: &'static str,
    pub occlusion: f64,
    pub planned_l: Option<f64>,
    pub color: Option<Color>,
    pub points: Vec<[f32; 2]>,
    pub centroid: [f32; 2],
}

#[derive(Clone, Debug, Serialize)]
pub struct SolidReport {
    pub region: String,
    pub kind: &'static str,
    pub outline: Vec<[f32; 2]>,
}

#[derive(Clone, Debug, Serialize)]
pub struct GuideReport {
    pub name: String,
    pub segments: Vec<Vec<[f32; 2]>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProjectedLandmark {
    pub name: String,
    pub at: [f64; 2],
}

impl Figure {
    fn construct(&self, name: &str) -> Result<(FigureReport, Canon), Error> {
        let path = format!("figures.{name}");
        if name.is_empty() || name.contains('.') {
            return Err(Error::at(
                &path,
                "figure names must be nonempty and contain no dot",
            ));
        }
        let canon = Canon::load(&self.canon, &self.attach, &path)?;
        positive_axes(self.stretch, &format!("{path}.stretch"))?;
        if self.feather < 0. || !(self.feather as f32).is_finite() {
            return Err(Error::at(
                &format!("{path}.feather"),
                "expected a finite nonnegative region feather",
            ));
        }
        let root = &canon.joints[0].name;
        let mut pose: BTreeMap<String, V3> = canon
            .joints
            .iter()
            .map(|j| (j.name.clone(), [0.; 3]))
            .collect();
        for (joint, angles) in &self.pose {
            let target = pose
                .get_mut(joint)
                .ok_or_else(|| Error::at(&format!("{path}.pose.{joint}"), "unknown joint"))?;
            if joint == root && self.fit.is_some() {
                return Err(Error::at(
                    &format!("{path}.pose.{joint}"),
                    "fit supplies the root pose",
                ));
            }
            *target = *angles;
        }
        let (place, fit) = match (&self.place, &self.fit) {
            (Some(place), None) => {
                positive(place.scale, &format!("{path}.place.scale"))?;
                (*place, None)
            }
            (None, Some(targets)) => {
                let (angles, place, fit) = fit::fit(&canon, self, targets, &format!("{path}.fit"))?;
                pose.insert(root.clone(), angles);
                (place, Some(fit))
            }
            _ => return Err(Error::at(&path, "supply exactly one of place and fit")),
        };
        let mut lighting = Lighting {
            from: [0., 0., 1.],
            occlusion: canon.occlusion.clone(),
        };
        if let Some(light) = &self.light {
            light.validate(&format!("{path}.light"))?;
            lighting.from = unit(light.from).ok_or_else(|| {
                Error::at(
                    &format!("{path}.light.from"),
                    "expected a nonzero light direction",
                )
            })?;
            lighting
                .occlusion
                .extend(canon.occlusions(&light.occlusion, &format!("{path}.light.occlusion"))?);
        }
        let frames = frames(&canon.joints, self.stretch, &pose);
        let view = |joint: &str| View {
            frame: frames[joint],
            place,
            stretch: self.stretch,
        };
        let mut landmarks = Vec::new();
        for (name, landmark) in &canon.landmarks {
            let at = view(&landmark.joint).project(landmark.at);
            if !at.into_iter().all(f64::is_finite) {
                return Err(Error::at(
                    &format!("{path}.canon.landmarks.{name}"),
                    "landmark projection must be finite",
                ));
            }
            landmarks.push(ProjectedLandmark {
                name: name.clone(),
                at,
            });
        }
        let mut faces = Vec::new();
        let mut solids = Vec::new();
        let mut by_name = BTreeMap::new();
        for (i, solid) in canon.solids.iter().enumerate() {
            let field = format!(
                "{}.{}",
                solid_path(&path, i, canon.solids.len() - self.attach.len()),
                solid.shape.kind()
            );
            solids.push(view(&solid.joint).solid(
                solid,
                &format!("{name}.{}", solid.name),
                &field,
                &lighting,
                &mut faces,
            )?);
            by_name.insert(&solid.name, solid);
        }
        faces.sort_by(|a, b| {
            a.depth
                .partial_cmp(&b.depth)
                .unwrap()
                .then_with(|| a.region.cmp(&b.region))
        });
        let mut guides = Vec::new();
        for (i, guide) in canon.guides.iter().enumerate() {
            let solid = by_name[&guide.on];
            guides.push(view(&solid.joint).guide(
                guide,
                solid,
                &format!("{path}.canon.guides[{i}]"),
            )?);
        }
        Ok((
            FigureReport {
                name: name.to_owned(),
                canon: canon.name.clone(),
                place,
                pose,
                fit,
                faces,
                solids,
                guides,
                landmarks,
            },
            canon,
        ))
    }
}

pub(crate) type Regions = BTreeMap<String, Arc<Region>>;

/// A program's figures posed, projected and planned: their reports, and the regions and palette entries they add.
pub struct Construction<'a> {
    pub reports: Vec<FigureReport>,
    pub(crate) canons: BTreeMap<String, Canon>,
    pub regions: Cow<'a, Regions>,
    pub palette: Cow<'a, BTreeMap<String, Color>>,
}

impl<'a> Construction<'a> {
    pub fn new(program: &'a Program) -> Result<Self, Error> {
        let mut reports = Vec::new();
        let mut canons = BTreeMap::new();
        let mut regions = Cow::Borrowed(&program.regions);
        for (name, figure) in &program.figures {
            let (report, canon) = figure.construct(name)?;
            canons.insert(name.clone(), canon);
            let feather = figure.feather as f32;
            let solids = report
                .solids
                .iter()
                .map(|s| (&s.region, &s.outline, feather));
            let faces = report
                .faces
                .iter()
                .map(|f| (&f.region, &f.points, if f.visible { feather } else { 0. }));
            for (region, points, feather) in solids.chain(faces) {
                let path = format!("figures.{name}.canon");
                if regions.contains_key(region) {
                    let clash = if program.regions.contains_key(region) {
                        format!("regions.{region}")
                    } else {
                        format!("another figure region {region:?}")
                    };
                    return Err(Error::at(
                        &path,
                        format!("generated region {region:?} clashes with {clash}"),
                    ));
                }
                // An empty hull covers nothing. A point or an edge-on hull still needs three
                // entries to pass through the program's ordinary inline polygon representation.
                let feather = if points.is_empty() { 0. } else { feather };
                let mut points = points.clone();
                if points.len() < 3 {
                    points.resize(3, points.first().copied().unwrap_or_default());
                }
                let polygon = Region {
                    points,
                    feather,
                    smooth: false,
                };
                polygon.validate(&path)?;
                regions.to_mut().insert(region.clone(), Arc::new(polygon));
            }
            reports.push(report);
        }
        let mut palette = Cow::Borrowed(&program.palette);
        plan::plan_keys(&program.figures, &mut reports, &mut palette)?;
        Ok(Self {
            reports,
            canons,
            regions,
            palette,
        })
    }

    /// The canvas ground of `program` (this construction's), with the palette the figures' plans add to.
    pub fn ground(&self, program: &Program) -> Result<[f32; 3], Error> {
        Palette::new(&self.palette).color(&program.canvas.ground, "canvas.ground")
    }

    /// The mean CIE L* a painting (8-bit RGB, `size` pixels) gives each visible face, by the face region's coverage.
    pub fn painted_lightness(&self, rgb: &[u8], size: [usize; 2]) -> BTreeMap<String, f64> {
        let mut means = BTreeMap::new();
        for face in self
            .reports
            .iter()
            .flat_map(|r| &r.faces)
            .filter(|f| f.visible)
        {
            let mask = Mask::new(&self.regions[&face.region], size);
            let (mut sum, mut total) = (0., 0.);
            for (i, &coverage) in mask.data.iter().enumerate() {
                if coverage == 0. {
                    continue;
                }
                let x = mask.origin[0] as usize + i % mask.size[0];
                let y = mask.origin[1] as usize + i / mask.size[0];
                let at = 3 * (y * size[0] + x);
                let l = f64::from(lightness(srgb([rgb[at], rgb[at + 1], rgb[at + 2]])));
                sum += f64::from(coverage) * l;
                total += f64::from(coverage);
            }
            if total > 0. {
                means.insert(face.region.clone(), sum / total);
            }
        }
        means
    }
}

/// Pose and project every figure and compute its value plan, in figure-name order.
pub fn figures(program: &Program) -> Result<Vec<FigureReport>, Error> {
    Ok(Construction::new(program)?.reports)
}

#[cfg(test)]
mod tests;
