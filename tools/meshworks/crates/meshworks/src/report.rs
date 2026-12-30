//! What a check says.
use serde::Serialize;

/// A box in the file's own coordinates, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Bounds {
    pub(crate) const EMPTY: Bounds = Bounds {
        min: [f64::INFINITY; 3],
        max: [f64::NEG_INFINITY; 3],
    };
    pub(crate) fn add(&mut self, p: [f64; 3]) {
        for (k, c) in p.into_iter().enumerate() {
            self.min[k] = self.min[k].min(c);
            self.max[k] = self.max[k].max(c);
        }
    }
    pub(crate) fn holds(&self, other: &Bounds) -> bool {
        (0..3).all(|k| self.min[k] <= other.min[k] && other.max[k] <= self.max[k])
    }
    pub(crate) fn near(&self, other: &Bounds, gap: f64) -> bool {
        (0..3).all(|k| self.min[k] <= other.max[k] + gap && other.min[k] <= self.max[k] + gap)
    }
    pub fn size(&self) -> [f64; 3] {
        std::array::from_fn(|k| self.max[k] - self.min[k])
    }
}

/// What a finding is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Bigger than the printer.
    Fit,
    /// The surface is not closed: edges that belong to one triangle only.
    Hole,
    /// Something starts in mid-air: no part of it rests on the layer below.
    Island,
    /// Something sticks out over nothing further than the overhang angle allows.
    Overhang,
    /// Something spans a gap from one side to another.
    Bridge,
    /// Narrower than one line of plastic.
    Thin,
    /// Edges that more than two triangles share.
    NonManifold,
    /// Triangles that face the other way from their neighbours.
    Flipped,
    /// Tall on a small or narrow foot: it may come off the bed.
    Bed,
    /// Two separate pieces so close together that they may fuse.
    Gap,
}

/// How much a finding matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Will go wrong as the file is: change the part, turn it or add supports.
    Error,
    /// May print badly.
    Warning,
    /// Worth knowing, and fine to print.
    Note,
}

/// One thing found, at one place. Findings that go on from layer to layer are one.
#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub kind: Kind,
    pub severity: Severity,
    /// One sentence for a person.
    pub message: String,
    /// Where it is, in the file's own coordinates (mm).
    #[serde(rename = "box")]
    pub bounds: Bounds,
    /// From how far above the bed to how far (mm): the bed is at the model's lowest point.
    pub height: [f64; 2],
    /// Seen from above, how much hangs over nothing (island, overhang, bridge) or is too narrow (thin: the
    /// largest in one layer), in mm². Bed: how much touches the bed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<f64>,
    /// Overhang: how far its farthest point is from anything below it (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach: Option<f64>,
    /// Overhang: the steepest angle from vertical, in degrees.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// Bridge: the longest gap it spans (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<f64>,
    /// Thin: how wide it is where it is narrowest, on average over its layers (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// Gap: how close the two pieces come (mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    /// Fit: by how many degrees to turn it on the bed, counterclockwise, if it fits then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<f64>,
    /// Island: how high above the bed it meets something that stands on the bed (mm); absent if it never does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joins_at: Option<f64>,
    /// Hole, non-manifold: the length of the edges (mm) and how many they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edges: Option<usize>,
    /// Flipped: how many triangles.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triangles: Option<usize>,
    /// Flipped: a whole shell.
    #[serde(skip)]
    pub(crate) inside_out: bool,
}

impl Finding {
    pub(crate) fn new(kind: Kind, severity: Severity, bounds: Bounds, bed: f64) -> Finding {
        Finding {
            kind,
            severity,
            message: String::new(),
            bounds,
            height: [bounds.min[2] - bed, bounds.max[2] - bed],
            area: None,
            reach: None,
            angle: None,
            span: None,
            width: None,
            gap: None,
            turn: None,
            joins_at: None,
            length: None,
            edges: None,
            triangles: None,
            inside_out: false,
        }
    }

    /// How big it is, to put the biggest first.
    pub(crate) fn weight(&self) -> f64 {
        self.area.or(self.length).unwrap_or(0.0)
    }

    pub(crate) fn describe(&mut self) {
        let at = self.height[0];
        let n = |v: Option<f64>| v.unwrap_or(0.0);
        self.message = match self.kind {
            Kind::Fit => match (self.severity, self.turn) {
                (Severity::Error, _) => {
                    let [x, y, z] = self.bounds.size();
                    format!("A piece of {x:.1} × {y:.1} × {z:.1} mm is too big for the printer")
                }
                (_, Some(turn)) => format!("Fits the printer only when turned by {turn:.1}°"),
                _ => "Too big for the printer all at once, though each piece fits by itself".into(),
            },
            Kind::Bed => format!(
                "Stands {:.1} mm tall on {:.1} mm² of the bed: {} without a brim",
                self.height[1],
                n(self.area),
                match self.severity {
                    Severity::Error => "will likely come loose",
                    _ => "may come loose",
                }
            ),
            Kind::Gap => format!(
                "Two separate pieces come within {:.2} mm of each other, {at:.1} mm up: they may fuse",
                n(self.gap)
            ),
            Kind::Hole => format!(
                "The surface is open along {:.1} mm of edges, so what is inside is a guess",
                n(self.length)
            ),
            Kind::Island => match self.joins_at {
                Some(z) => format!(
                    "Starts in mid-air {at:.1} mm up, and meets the rest only at {z:.1} mm: needs support"
                ),
                None => format!(
                    "Starts in mid-air {at:.1} mm up and never meets anything that stands on the bed"
                ),
            },
            Kind::Overhang => format!(
                "Hangs out {:.1} mm over nothing {at:.1} mm up ({:.0}° from vertical)",
                n(self.reach),
                n(self.angle)
            ),
            Kind::Bridge => format!(
                "Spans a gap of {:.1} mm, {at:.1} mm up{}",
                n(self.span),
                match self.severity {
                    Severity::Note => ": short enough to print",
                    _ => ": longer than the longest bridge",
                }
            ),
            Kind::Thin => format!(
                "About {:.2} mm wide, narrower than a line, from {at:.1} to {:.1} mm up{}",
                n(self.width),
                self.height[1],
                match self.severity {
                    Severity::Note => ": a ridge or a tip, which only comes out blunter",
                    _ => "",
                }
            ),
            Kind::NonManifold => format!(
                "More than two triangles meet along {:.1} mm of edges{}",
                n(self.length),
                match self.severity {
                    Severity::Note => ", where the surface touches itself: slicers cope",
                    _ => "",
                }
            ),
            Kind::Flipped if self.inside_out => format!(
                "A closed shell of {} triangles is inside out; it is taken as solid here",
                self.triangles.unwrap_or(0)
            ),
            Kind::Flipped => format!(
                "{} triangles face the other way from their neighbours",
                self.triangles.unwrap_or(0)
            ),
        };
    }
}

/// What the triangles are, before any slicing.
#[derive(Clone, Debug, Serialize)]
pub struct MeshFacts {
    pub triangles: usize,
    /// Different corner positions.
    pub vertices: usize,
    #[serde(rename = "box")]
    pub bounds: Bounds,
    /// Width, depth and height (mm).
    pub size: [f64; 3],
    /// The volume of the shells added up, in mm³: where two overlap it counts twice, and in a model with holes it
    /// means little.
    pub volume: f64,
    /// The surface of the shells added up, in mm².
    pub area: f64,
    /// No open edges: the surface closes around a volume.
    pub watertight: bool,
    /// Edges that an odd number of triangles share.
    pub open_edges: usize,
    /// Edges that more than two triangles share.
    pub non_manifold_edges: usize,
    /// Triangles that face the other way from most of their shell.
    pub flipped_triangles: usize,
    /// Triangles with no area.
    pub degenerate_triangles: usize,
    /// Surfaces that share no edge with each other.
    pub shells: usize,
    /// Shells inside another shell (null with more than 5,000 shells), and those of them that face inwards: closed
    /// hollows.
    pub nested_shells: Option<usize>,
    pub cavities: Option<usize>,
    /// Shells that lie in the open and face inwards.
    pub inside_out_shells: Option<usize>,
}

/// The answer in one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Nothing worse than a note.
    Good,
    /// Warnings, no errors.
    Warnings,
    /// At least one error.
    Errors,
}

/// Everything a check found.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub verdict: Verdict,
    pub mesh: MeshFacts,
    /// Pieces that hold together, whatever they are made of; null when there is too much to compare.
    pub pieces: Option<usize>,
    /// Layers looked at, and what of the model touches the bed (mm²).
    pub layers: usize,
    pub bed_area: f64,
    /// Layers whose outline did not close, so it was closed with straight lines.
    pub guessed_layers: usize,
    /// The worst and biggest first, at most [`crate::MAX_FINDINGS`].
    pub findings: Vec<Finding>,
    /// Findings left out of the list.
    pub omitted: usize,
    /// The options used.
    pub options: crate::Options,
}
