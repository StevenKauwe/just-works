//! Will this 3D model print, and where won't it?
//!
//! A model (STL or 3MF) is cut into layers as a slicer would, and every layer is compared with the one below it. That
//! tells apart what only looks alike from the angle of its triangles: something that starts in mid-air (an island),
//! something that sticks out too far (an overhang) and something that spans a gap and is held at both ends (a
//! bridge). Walls narrower than a line, and holes and other faults of the surface, are found as well.
//!
//! ```
//! # fn main() -> Result<(), meshworks::Error> {
//! // One triangle of a text STL, which is no closed part.
//! let stl = b"solid a\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 9 0 0\nvertex 0 9 5\nendloop\nendfacet\nendsolid a";
//! let report = meshworks::Mesh::read(stl)?.check(&meshworks::Options::default())?;
//! assert_eq!(report.verdict, meshworks::Verdict::Errors);
//! assert!(!report.mesh.watertight);
//! # Ok(())
//! # }
//! ```
mod layers;
mod mesh;
mod pieces;
mod plane;
mod report;
mod slice;
mod stl;
mod threemf;
mod xml;

pub use jw_device::{Choice, Ran};
pub use mesh::{MAX_SIDE, MAX_TRIANGLES, Mesh};
pub use report::{Bounds, Finding, Kind, MeshFacts, Report, Severity, Verdict};

use serde::{Deserialize, Serialize};
use std::fmt;

/// Why there is no GPU path: a profile of a check has nine tenths of its time in sweeping along outlines and
/// following them round, one short decision after another.
const CPU_WHY: &str = "a check follows outlines, which a GPU is no faster at";

/// Where a check runs: on every core; asking for the GPU is an error.
pub fn device(choice: Choice) -> Result<Ran, String> {
    let threads = rayon::current_num_threads();
    match choice {
        Choice::Gpu => Err(format!("meshworks has no GPU path: {CPU_WHY}")),
        Choice::Cpu => Ok(Ran::cpu(threads, "asked for")),
        Choice::Auto => Ok(Ran::cpu(threads, CPU_WHY)),
    }
}

/// The most findings a report lists; the rest are counted.
pub const MAX_FINDINGS: usize = 1_000;

/// How the part will be printed, in millimetres and degrees. The defaults suit a 0.4 mm nozzle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// The height of every layer but the first.
    pub layer_height: f64,
    pub first_layer: f64,
    /// How wide one line of plastic is.
    pub line_width: f64,
    /// The steepest overhang that prints without support, from vertical: 0 is a wall, 90 a ceiling.
    pub overhang: f64,
    /// The longest gap to bridge.
    pub bridge: f64,
    /// The closest two separate pieces may come without fusing.
    pub gap: f64,
    /// The room on the printer.
    pub bed_width: f64,
    pub bed_depth: f64,
    pub max_height: f64,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            layer_height: 0.2,
            first_layer: 0.2,
            line_width: 0.4,
            overhang: 45.0,
            bridge: 10.0,
            gap: 0.3,
            bed_width: 256.0,
            bed_depth: 256.0,
            max_height: 256.0,
        }
    }
}

impl Options {
    fn check(&self) -> Result<(), Error> {
        for (name, value, low, high) in [
            ("layer height", self.layer_height, 0.01, 10.0),
            ("first layer", self.first_layer, 0.01, 10.0),
            ("line width", self.line_width, 0.05, 20.0),
            ("overhang angle", self.overhang, 0.0, 89.0),
            ("longest bridge", self.bridge, 0.0, 1_000.0),
            ("closest gap", self.gap, 0.0, 10.0),
            ("width of the bed", self.bed_width, 1.0, 10_000.0),
            ("depth of the bed", self.bed_depth, 1.0, 10_000.0),
            ("greatest height", self.max_height, 1.0, 10_000.0),
        ] {
            if !(low..=high).contains(&value) {
                return Err(Error::Option {
                    name,
                    value,
                    low,
                    high,
                });
            }
        }
        Ok(())
    }
}

/// Why a model can't be checked.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Neither an STL nor a 3MF.
    NotAModel,
    /// An STL or a 3MF that is cut short or breaks its own rules, and how.
    Damaged(String),
    /// A 3MF that says it can't be understood without this extension.
    Needs(String),
    /// There are no triangles in it.
    Empty,
    /// More than [`MAX_TRIANGLES`].
    TooManyTriangles(u64),
    /// A corner of this triangle (from 1) is not a finite number.
    NotANumber(usize),
    /// Longer than [`MAX_SIDE`], or absurdly far from the origin; the size in mm.
    TooBig([f64; 3]),
    TooManyLayers,
    TooManyCrossings,
    /// Outlines that cross one another millions of times in one layer.
    TooTangled,
    Option {
        name: &'static str,
        value: f64,
        low: f64,
        high: f64,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotAModel => write!(f, "this is not an STL or a 3MF file"),
            Error::Damaged(why) => write!(f, "this file is damaged: {why}"),
            Error::Needs(what) => write!(
                f,
                "this 3MF needs an extension that is not read here: {what}"
            ),
            Error::Empty => write!(f, "there are no triangles in this file"),
            Error::TooManyTriangles(n) => write!(
                f,
                "{n} triangles are more than the {MAX_TRIANGLES} this can check"
            ),
            Error::NotANumber(t) => write!(f, "triangle {t} has a corner that is not a number"),
            Error::TooBig([x, y, z]) => write!(
                f,
                "the model is {x:.0} × {y:.0} × {z:.0} mm or lies too far from the origin; at most {MAX_SIDE:.0} mm \
                 a side can be checked: are its units right?"
            ),
            Error::TooManyLayers => write!(f, "too many layers: use a larger layer height"),
            Error::TooManyCrossings => write!(
                f,
                "too many triangles in too many layers: use a larger layer height or a simpler model"
            ),
            Error::TooTangled => write!(
                f,
                "too many parts run through one another in one layer: join them into one solid first"
            ),
            Error::Option {
                name,
                value,
                low,
                high,
            } => {
                write!(f, "the {name} is {value}; it must be from {low} to {high}")
            }
        }
    }
}

impl std::error::Error for Error {}

impl Mesh {
    /// Read an STL (binary or ASCII, taken to be in millimetres) or a 3MF (everything it says to print, in its own
    /// units).
    pub fn read(bytes: &[u8]) -> Result<Mesh, Error> {
        match bytes.starts_with(b"PK") {
            true => threemf::read(bytes),
            false => stl::read(bytes),
        }
    }

    /// Check the model as it stands, resting on its lowest point.
    pub fn check(&self, options: &Options) -> Result<Report, Error> {
        options.check()?;
        let (topology, mesh, mut findings) = self.inspect();
        let slicer = slice::Slicer::new(self, &topology, options)?;
        let layers = layers::check(self, &slicer, options)?;
        findings.extend(layers.findings);
        let (pieces, found) = pieces::check(self, &topology, &slicer, options);
        findings.extend(found);
        findings.sort_by(|a, b| {
            a.severity
                .cmp(&b.severity)
                .then(a.kind.cmp(&b.kind))
                .then(b.weight().total_cmp(&a.weight()))
        });
        let verdict = match findings.first().map(|f| f.severity) {
            Some(Severity::Error) => Verdict::Errors,
            Some(Severity::Warning) => Verdict::Warnings,
            _ => Verdict::Good,
        };
        let omitted = findings.len().saturating_sub(MAX_FINDINGS);
        findings.truncate(MAX_FINDINGS);
        findings.iter_mut().for_each(Finding::describe);
        Ok(Report {
            verdict,
            mesh,
            pieces,
            layers: layers.count,
            bed_area: layers.bed_area,
            guessed_layers: layers.guessed,
            findings,
            omitted,
            options: options.clone(),
        })
    }
}
