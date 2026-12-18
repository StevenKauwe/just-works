//! A painting written as JSON, expanded into seeded brushstrokes and laid on the CPU.

mod animate;
mod color;
mod expand;
mod figure;
mod generate;
mod lint;
mod region;
mod render;
mod schema;

use std::{fmt, sync::Arc};

use brushworks::Tool;
use serde::{Deserialize, Serialize};

pub use color::bytes;
pub use figure::luminance;
pub use figure::{
    Construction, FaceReport, FigureReport, FitLandmark, FitReport, GuideReport, Place,
    ProjectedLandmark, SolidReport, figures,
};
pub use lint::{Finding, Focus, Report, Thickness, lint};
pub use region::{Mask, Region};
pub use render::{Frame, Rendered, render, render_at, render_frames, render_with};
pub use schema::{Color, Program};

/// The target this build was compiled for. A program paints the same bytes every time on one target; the checked-in
/// paintings pin their fingerprints to the target they were painted on.
pub const TARGET: &str = env!("TARGET");

#[derive(Debug)]
pub struct Error(String);

impl Error {
    /// An error at a place in the program (a JSON path such as `passes[2].items[0]`) or on the command line.
    pub fn at(path: &str, message: impl fmt::Display) -> Self {
        Self(format!("{path}: {message}"))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nib {
    pub width: f32,
    /// Degrees from the positive x axis, with y increasing down the canvas.
    pub angle: f32,
    pub edge: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StrokeWidth {
    Even(f32),
    Points(Vec<f32>),
    Nib(Nib),
}

/// One whole sweep. Serde writes a single stroke item, including its outer "stroke" key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, into = "schema::Item", try_from = "schema::Item")]
pub struct Brushstroke {
    pub seed: u32,
    pub path: Vec<[f32; 2]>,
    pub width: StrokeWidth,
    pub color: [f32; 3],
    pub alt: [f32; 3],
    pub carry: Option<[f32; 3]>,
    pub brush: Brush,
    pub clip: Option<Arc<Region>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub tool: Tool,
    pub load: f32,
    pub opacity: f32,
    pub pickup: f32,
    pub wet: f32,
    pub tooth: f32,
    pub alt_share: f32,
    pub bend: f32,
    /// How soft the stroke's sides are, in pixels (`brushworks::Stroke::softness`). None: the tool's own.
    pub softness: Option<f32>,
    /// How much of the brush's own relief the paint keeps (`brushworks::Stroke::ridges`), 0 to 1. None: 1, the brush's own.
    pub ridges: Option<f32>,
    /// A knife's ends cut straight, in degrees from square (`brushworks::Stroke::end`). None: the knife's own.
    pub end: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExpandedPass {
    pub name: String,
    pub dry: bool,
    pub strokes: Vec<Brushstroke>,
}

const MAX_STROKES: usize = 200_000;

fn check_number(value: f32, valid: bool, path: &str, requirement: &str) -> Result<(), Error> {
    if !value.is_finite() || !valid {
        return Err(Error::at(path, requirement));
    }
    Ok(())
}

fn check_width(value: f32, path: &str) -> Result<(), Error> {
    check_number(
        value,
        value > 0. && value <= 1200.,
        path,
        "width must be greater than 0 and at most 1200 px",
    )
}

fn check_points(points: &[[f32; 2]], min: usize, path: &str) -> Result<(), Error> {
    if !(min..=4096).contains(&points.len()) {
        return Err(Error::at(path, format!("expected {min} to 4096 points")));
    }
    for (i, p) in points.iter().enumerate() {
        if !p.iter().all(|n| n.is_finite()) {
            return Err(Error::at(
                &format!("{path}[{i}]"),
                "coordinates must be finite",
            ));
        }
    }
    Ok(())
}
