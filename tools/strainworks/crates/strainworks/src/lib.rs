//! How a printed part bends, shrinks and snaps, before it is printed.
//!
//! - [`Part::bend`]: hold a model somewhere, push it somewhere else, and see how far it goes, how hard that is and
//!   whether the plastic can take it.
//! - [`Part::ways`]: the same for each way up it could be printed, the strongest first.
//! - [`Part::warp`]: how far its corners rise once it is off the bed.
//! - [`Clip::check`]: the same for a clip's arm from five sizes, with what it takes to push it in and pull it out.
//! - [`Shrinkage::from_sizes`] and [`Part::scaled`]: from calipers on a test print ([`gauge`]) to a part that comes out
//!   the size it was drawn.
//! - [`Material::measured`]: your own plastic's figures, from two printed [`bars`] and some weights.
//!
//! ```
//! use strainworks::{Clip, Material, Verdict};
//! let clip: Clip = serde_json::from_str(r#"{"length": 15, "thickness": 1.5, "width": 5, "catch": 0.8}"#)?;
//! let snap = clip.check(&Material::named("petg").unwrap())?;
//! assert_eq!(snap.verdict, Verdict::SpringsBack);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
mod bars;
mod bend;
mod breaks;
mod dense;
mod element;
mod fill;
mod gpu;
mod grid;
mod levels;
mod material;
mod parts;
mod region;
mod shrink;
mod snap;
mod solve;
mod strip;
mod voxels;
mod warp;
mod ways;

pub use bars::{BAR, Hung, bars};
pub use bend::{Bent, Case, Doubt, Options, Push, Report, Shape, Stretch, Verdict};
pub use breaks::Breaks;
pub use fill::{Fill, Pattern};
pub use jw_device::{Choice, Ran};
pub use material::{Material, Pair};
pub use parts::Triangle;
pub use region::{Region, direction};
pub use shrink::{GAUGE, Shrinkage, Size, What, factors, gauge};
pub use snap::{Clip, Printed, Snap};
pub use warp::{Corner, Curled, Warped};
pub use ways::Way;

use std::fmt;

/// What is wrong, in a sentence for whoever asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub(crate) fn new(why: impl Into<String>) -> Error {
        Error(why.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// A closed model, in millimetres, lying the way it is printed: its layers are flat in x and y.
pub struct Part {
    triangles: Vec<Triangle>,
}

impl Part {
    /// Read an STL or a 3MF.
    pub fn read(bytes: &[u8]) -> Result<Part, Error> {
        let mesh = meshworks::Mesh::read(bytes).map_err(|e| Error::new(e.to_string()))?;
        let numbers = mesh.positions();
        let corners = numbers.as_chunks::<3>().0.as_chunks::<3>().0;
        Part::new(
            corners
                .iter()
                .map(|t| t.map(|p| p.map(f64::from)))
                .collect(),
        )
    }

    /// From triangles, their corners counterclockwise as seen from outside.
    pub fn new(triangles: Vec<Triangle>) -> Result<Part, Error> {
        if triangles.is_empty() || !triangles.iter().flatten().flatten().all(|c| c.is_finite()) {
            return Err(Error::new(
                "a part needs triangles whose corners are numbers",
            ));
        }
        Ok(Part { triangles })
    }

    pub fn triangles(&self) -> &[Triangle] {
        &self.triangles
    }

    /// The lowest and highest x, y and z.
    pub fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        voxels::bounds(&self.triangles)
    }

    /// Hold it, push it, and see. It is `async` for browsers, which let nothing wait for the GPU; natively,
    /// `pollster::block_on` runs it.
    pub async fn bend(
        &self,
        material: &Material,
        case: &Case,
        options: &Options,
        device: Choice,
    ) -> Result<Bent, Error> {
        bend::bend(&self.triangles, material, case, options, device).await
    }
}
