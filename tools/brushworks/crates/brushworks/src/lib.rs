//! BrushWorks: an oil painter. It repaints a film frame from its recorded shapes, or a photo: every shape is
//! covered with bristle strokes that follow its form, each stroke streaked bristle by bristle, picking up the wet
//! paint under it (mixed as pigment) and leaving ridges of thickness that are lit at the end.
//!
//! A film supplies a [`Style`] (which families are its cast, and so on) and its recorded frames
//! ([`brushworks_paint::Film`]); [`run`] paints one frame, [`run_clip`] a stretch, [`paint_frame`] returns pixels.
//! [`run_photo`] / [`run_photo_with`] paint a photograph. [`Painting`] and [`paint_body`] lay strokes directly.
//!
//! Steadiness is the engine's first rule: everything about a stroke comes from the shape it belongs to and its
//! place on that shape (never from list order, the frame, or where the canvas edge falls), and wherever a decision
//! has a threshold (a size, a direction, inside or outside), the two sides are cross-faded, so a shape that changes
//! by a pixel changes the painting by a pixel's worth. The tests at the bottom hold the engine to that.
//!
//! Choose a device with [`use_device`]. [`run`] and [`run_clip`] take a [`Choice`] and report what ran.
//! In a browser await [`paint_frame_async`] to paint on the GPU.

// Per-channel and per-band loops index several arrays with the same counter and mirror the GPU kernel line for
// line (strokes.wgsl); the painting functions take a painter's many knobs as plain arguments on purpose.
#![allow(clippy::needless_range_loop, clippy::too_many_arguments)]
#![forbid(unsafe_code)]

use jw_device::Pick;
mod fast_photo;
mod gpu;
pub use fast_photo::{
    FastPhotoOptions, FastPhotoResolution, paint_photo_image_fast_async, resize_photo_fast,
};
#[cfg(not(target_arch = "wasm32"))]
pub use fast_photo::{
    paint_photo_image_fast, paint_photo_image_fast_at_size, paint_photo_image_steady,
};

use brushworks_paint::prelude::*;
use brushworks_paint::{Item, Kind, Lighting, Role};

use std::sync::atomic::{AtomicBool, Ordering};

/// Mix picked-up paint as pigment (Kubelka-Munk, 38 bands) instead of averaging RGB.
static PIGMENT: AtomicBool = AtomicBool::new(true);
/// Everything in watercolour, with the ported brush (to check it against the original engine).
static WATER: AtomicBool = AtomicBool::new(false);
/// Mixed media: the scenery in watercolour on paper, the cast in oils over it.
static MIXED: AtomicBool = AtomicBool::new(false);
/// Scene lighting and a point of attention (see `Scene`).
static LIGHT: AtomicBool = AtomicBool::new(true);
/// DEPTH v2: assets declare their own depth; the setting maps depths to brush styles. A shape's BAND says which
/// recipe paints it (one authored table below — the style map); nothing else modulates. Distance never greys:
/// the ONLY colour operator is a pull toward the frame's own veil HUE (a sunset distance goes rose and orange,
/// because the veil is). No blur anywhere; fusion is the Kubelka-Munk wet pickup.
static DEPTH: AtomicBool = AtomicBool::new(false);

/// What is special about one film, for the painter. Everything else is the same for every film.
#[derive(Clone, Copy)]
pub struct Style {
    /// The families (boil keys, matched as prefixes) of the film's characters. The painter models these as forms
    /// in light, paints them with smaller brushes and thicker paint, and looks at them. A film says where their
    /// shadows fall with shadow shapes (`Po::shadow_of`). Everything else is scenery.
    pub cast: &'static [&'static str],
    /// Families that are far away or have no substance (the sky, the distance): in mixed media they are watercolour.
    pub airy: &'static [&'static str],
    /// Call-site tags of leaves that can have bite holes, and of the holes (painted as openings in the leaf).
    pub leaf_tags: &'static [&'static str],
    pub hole_tags: &'static [&'static str],
    /// The opt-in depth style map (`OIL_DEPTH`): which distance band a family is in. None: everything is Mid.
    pub bands: Option<fn(&str) -> Band>,
    /// The light the film is seen in, unless a shot says otherwise (`Rec::light`). None: a plain light from the
    /// upper left.
    pub lighting: Option<Lighting>,
    /// The film's palette (0-255 colours): shadows are mixed from it, so they harmonise with everything else. Empty:
    /// shadows are mixed with the ambient light's colour.
    pub palette: &'static [Col],
    /// The colour (0-255) the frame's canvas is primed with. None: the warm toned ground. (Watercolour and mixed
    /// media paint on their paper whatever this says.)
    pub ground: Option<Col>,
    /// Scales the brushes a frame's forms are painted with ([`Dynamics::stroke_scale`]). The default, 1, keeps the
    /// painter's own size. Below 1 the strokes are finer. Above 1 they are broader and looser. A frame's forms
    /// clamp the scale to 0.25–3; the photo painter's finishing passes ([`paint_photo_image`]) clamp
    /// [`Dynamics::stroke_scale`] to 0.25–2. The canvas page's range is 0.7–1.4.
    pub stroke_scale: f32,
}
impl Style {
    pub const DEFAULT: Style = Style {
        cast: &[],
        airy: &["sky", "sun", "far"],
        leaf_tags: &[],
        hole_tags: &[],
        bands: None,
        lighting: None,
        palette: &[],
        ground: None,
        stroke_scale: 1.0,
    };
}
pub use jw_device::{Choice, Ran};

/// The requested device and what we found. Until the first choice frames use the CPU.
static DEVICE: std::sync::Mutex<Option<(Choice, Ran)>> = std::sync::Mutex::new(None);

/// Rayon pool size natively, one thread in a browser Worker.
fn threads() -> usize {
    if cfg!(target_arch = "wasm32") {
        1
    } else {
        rayon::current_num_threads()
    }
}

/// Choose where frames are painted. Auto and GPU reuse an open GPU until lost.
/// Only GPU requires one. In a browser await this in the Worker that paints.
pub async fn use_device(choice: Choice) -> Result<Ran, String> {
    let ran = match gpu::open_ran().filter(|_| choice != Choice::Cpu) {
        Some(ran) => ran,
        None => match choice.pick().await? {
            Pick::Cpu(why) => Ran::cpu(threads(), why),
            Pick::Gpu(adapter) => match gpu::open(adapter).await {
                Ok(ran) => ran,
                Err(e) => Ran::cpu(threads(), choice.fall_back(e)?),
            },
        },
    };
    *DEVICE.lock().unwrap_or_else(|e| e.into_inner()) = Some((choice, ran.clone()));
    Ok(ran)
}
/// What paints frames now, including why the CPU was chosen.
pub fn device() -> Ran {
    DEVICE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or_else(
            || Ran::cpu(threads(), "use_device was not called"),
            |(_, ran)| ran.clone(),
        )
}
/// True when frames are recorded for the GPU.
fn on_gpu() -> bool {
    matches!(device(), Ran::Gpu { .. })
}
/// Move subsequent frames to the CPU unless the caller requires the GPU.
fn gpu_failed(error: &str) -> Result<(), String> {
    let mut d = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    let choice = d.as_ref().map_or(Choice::Cpu, |(c, _)| *c);
    let why = choice.fall_back(error)?;
    *d = Some((choice, Ran::cpu(threads(), why)));
    Ok(())
}

static FILM_STYLE: std::sync::RwLock<Style> = std::sync::RwLock::new(Style::DEFAULT);
fn style() -> Style {
    *FILM_STYLE.read().unwrap_or_else(|e| e.into_inner())
}
/// Set the film's style (the `run` commands do this; call it yourself only to paint frames another way).
pub fn set_style(s: Style) {
    *FILM_STYLE.write().unwrap_or_else(|e| e.into_inner()) = s;
}

/// The five distance bands, nearest to farthest.
#[derive(Clone, Copy, PartialEq)]
pub enum Band {
    Subject,
    Near,
    Mid,
    Far,
    Sky,
}
/// The style map: how each band is brushed. `veil` is the hue pull toward the frame's own early sky (0 = none).
/// `pickup_add` cranks the wet-into-wet fusion, and `ridge` scales the paint's relief.
#[derive(Clone, Copy)]
struct Recipe {
    detail: f32,
    body: f32,
    pickup_add: f32,
    ridge: f32,
    opacity: f32,
    veil: f32,
}
/// One table, authored in one place. MID and NEAR are today's painting exactly (no change); SUBJECT is untouched
/// bristle, ridge and light. SKY and FAR are the distance: few long strokes, thin, fused, no relief, hue-pulled.
const STYLE: [Recipe; 5] = [
    Recipe {
        detail: 0.8,
        body: 1.15,
        pickup_add: 0.0,
        ridge: 1.0,
        opacity: 1.0,
        veil: 0.0,
    }, // SUBJECT
    Recipe {
        detail: 1.25,
        body: 0.7,
        pickup_add: 0.0,
        ridge: 1.0,
        opacity: 1.0,
        veil: 0.0,
    }, // NEAR (today)
    Recipe {
        detail: 1.25,
        body: 0.7,
        pickup_add: 0.0,
        ridge: 1.0,
        opacity: 1.0,
        veil: 0.0,
    }, // MID (today)
    Recipe {
        detail: 1.7,
        body: 0.35,
        pickup_add: 0.5,
        ridge: 0.0,
        opacity: 0.82,
        veil: 0.3,
    }, // FAR
    Recipe {
        detail: 2.4,
        body: 0.1,
        pickup_add: 0.62,
        ridge: 0.0,
        opacity: 0.62,
        veil: 0.32,
    }, // SKY
];
fn band_of(family: &str) -> Band {
    style().bands.map_or(Band::Mid, |f| f(family))
}

fn is_cast(family: &str) -> bool {
    style().cast.iter().any(|c| family.starts_with(c))
}

/// The softness of scenery with nothing said about its distance.
const MID_SOFT: f32 = 0.3;
/// How far back a family sits, as a painter treats it: 0 for the subjects (crisp edges, lively broken colour),
/// rising through the middle distance to 1 for the far distance and the sky (worked wet into wet, edges lost,
/// strokes close in value). From the style's distance bands when it has them, else from its cast and airy families.
fn softness(family: &str) -> f32 {
    if is_cast(family) {
        return 0.0;
    }
    match style().bands.map(|f| f(family)) {
        Some(Band::Subject) => 0.0,
        Some(Band::Near) => 0.15,
        Some(Band::Mid) => MID_SOFT,
        Some(Band::Far) => 0.7,
        Some(Band::Sky) => 1.0,
        None if style().airy.iter().any(|a| family.starts_with(a)) => 1.0,
        None => MID_SOFT,
    }
}

/// How much richer paint looks lit than its own colour, unless a painting says otherwise (`Painting::varnish`).
const VARNISH: f32 = 1.2;
/// How much the canvas weave shows, unless a painting says otherwise (`Painting::weave`).
const WEAVE: f32 = 0.02;
/// Scales the centered grain (RMS 0.524776548336) to the thread lattice (RMS 0.499143357204) over `0..512` on both axes.
const GRAIN_LIGHT: f32 = 0.951;
/// How high the canvas threads stand for a brush skimming them, in paint thickness, at the default weave.
const THREADS: f32 = 0.25;
/// The film's canvas: `Painting::new` and every frame are 1920 x 1080 (`Painting::with_size` makes others).
pub const WI: usize = 1920;
pub const HI: usize = 1080;
/// The smallest brush, in pixels. Nothing in the picture is finer than this.
const SMALLEST: f32 = 7.0;
/// How much of the wet paint under a stroke its brush carries along. What is under a stroke changes from frame to
/// frame as things move, so in a film this is kept modest or the colours flicker.
const STEADY_PICKUP: f32 = 0.18;
/// How far the paint stands up unless a painting says otherwise (`Painting::body`).
const BODY: f32 = 0.4;
/// How thick level paint (`Stroke::ridges` 0) stands for each unit of load: the brush's own mean (its bristles'
/// mean load 0.8 times its mean along the stroke 0.7), so levelling a 40 px stroke keeps its paint.
const LEVEL: f32 = 0.56;
/// How many of a brush's bristles carry its second colour unless a stroke says otherwise.
pub const ALT_SHARE: f32 = 0.22;
/// How far a fully wet touch's sides feather into fully open paint, in brush widths. Each bristle's lift fade
/// widens by `END_MELT` times this distance, mostly forward.
pub const MELT: f32 = 0.35;
/// Widening of a bristle's lift fade in multiples of the local side melt, from the pre-registered U14f/U14g grid.
const END_MELT: f32 = 3.0;
/// Share of that widening before the original lift point, from the pre-registered U14f/U14g grid.
const END_LEAD: f32 = 0.15;
/// Greatest widening as a fraction of the whole stroke length, from the pre-registered U14f/U14g grid of short dabs.
const END_CAP: f32 = 0.33;
/// Expected coverage after dry-brush skip. Entry `i` averages `1 - smooth(0.45, 0.8, (i / 20) * (0.35 + 0.65 * n))`
/// over 16,777,216 unit-zoom noise samples, summed in f64. For each integer `u in -128..128`, `b in -8..56`,
/// `j in 0..4` and `id in 0..256`, `n = noise(u / 10, b + j / 4, id ^ 9)`.
const MEAN_SKIP_COVERAGE: [f32; 21] = [
    1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.9994919, 0.9936706, 0.9748651, 0.9379423,
    0.8815637, 0.8079814, 0.7224567, 0.6322073, 0.5438365, 0.4613862, 0.3867848,
];
/// How much extra pigment a wash leaves along its edge (see `Mask::composite`).
const EDGE_DEPOSIT: f64 = 2.5;

fn h32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}
fn hf(a: u32, b: u32) -> f32 {
    (h32(a.wrapping_mul(0x9E37_79B1) ^ h32(b.wrapping_add(0x85EB_CA6B))) >> 8) as f32 / 16_777_216.0
}

/// The exact procedural variation of the ground, independent of the medium.
fn ground_tone(x: usize, y: usize) -> f32 {
    noise(x as f32 / 140.0, y as f32 / 140.0, 7) * 0.06 - 0.03
}

fn ground_colour(n: f32, paper: bool) -> [f32; 3] {
    if paper {
        [0.955 + n * 0.3, 0.93 + n * 0.3, 0.875 + n * 0.3]
    } else {
        [0.60 + n, 0.50 + n, 0.37 + n]
    }
}

/// A warm toned ground for a canvas of this size, row by row: the pale paper of watercolour and mixed media if `paper`.
fn toned_ground([width, height]: [usize; 2], paper: bool) -> Vec<[f32; 3]> {
    let mut col = vec![[0.0; 3]; width * height];
    for (y, row) in col.chunks_exact_mut(width).enumerate() {
        for (x, c) in row.iter_mut().enumerate() {
            *c = ground_colour(ground_tone(x, y), paper);
        }
    }
    col
}

/// Cache horizontal interpolation along the original noise lattice rows, not a full image. Each band
/// stores the two terms of the original vertical interpolation; the per-pixel arithmetic stays exact.
/// At 1920 x 1080 this is eight bands of 1920 pairs of f32s (120 KiB), shared by both media.
fn film_ground(paper: bool) -> Vec<[f32; 3]> {
    static BANDS: std::sync::OnceLock<Box<[[f32; 2]]>> = std::sync::OnceLock::new();
    let bands = BANDS.get_or_init(|| {
        let cells = (((HI - 1) as f32 / 140.0).floor() as usize) + 1;
        let mut horizontal = Vec::with_capacity((cells + 1) * WI);
        for iy in 0..=cells {
            // At an integer y the original noise value is exactly its interpolated lattice row.
            horizontal.extend((0..WI).map(|x| noise(x as f32 / 140.0, iy as f32, 7)));
        }
        let mut bands = Vec::with_capacity(cells * WI);
        for iy in 0..cells {
            let a = &horizontal[iy * WI..(iy + 1) * WI];
            let b = &horizontal[(iy + 1) * WI..(iy + 2) * WI];
            bands.extend(a.iter().zip(b).map(|(&a, &b)| [a, b - a]));
        }
        bands.into_boxed_slice()
    });
    fn expand<const PAPER: bool>(bands: &[[f32; 2]]) -> Vec<[f32; 3]> {
        let mut col = Vec::with_capacity(WI * HI);
        for y in 0..HI {
            let y = y as f32 / 140.0;
            let iy = y.floor();
            let ty = y - iy;
            let sy = ty * ty * (3.0 - 2.0 * ty);
            let row = &bands[iy as usize * WI..(iy as usize + 1) * WI];
            col.extend(
                row.iter()
                    .map(|&[a, delta]| ground_colour((a + delta * sy) * 0.06 - 0.03, PAPER)),
            );
        }
        col
    }
    if paper {
        expand::<true>(bands)
    } else {
        expand::<false>(bands)
    }
}

/// Smooth noise in [0, 1).
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    noise_d(x, y, seed)[0]
}

/// Smooth noise in [0, 1) (value noise on a unit lattice) and its derivatives along x and y.
fn noise_d(x: f32, y: f32, seed: u32) -> [f32; 3] {
    let (ix, iy) = (x.floor(), y.floor());
    let (tx, ty) = (x - ix, y - iy);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let (dsx, dsy) = (6.0 * tx * (1.0 - tx), 6.0 * ty * (1.0 - ty));
    let g = |dx: i32, dy: i32| {
        hf(
            (ix as i32 + dx) as u32 ^ seed.wrapping_mul(977),
            (iy as i32 + dy) as u32,
        )
    };
    let (g00, g10, g01, g11) = (g(0, 0), g(1, 0), g(0, 1), g(1, 1));
    let a = g00 + (g10 - g00) * sx;
    let b = g01 + (g11 - g01) * sx;
    [
        a + (b - a) * sy,
        ((g10 - g00) + (g11 - g01 - g10 + g00) * sy) * dsx,
        (b - a) * dsy,
    ]
}

/// How high the canvas's grain stands at a canvas position (0 to 1), as a dry brush meets it: fine linen seen from
/// a step back, irregular at every scale (fine tooth, coarser slubs, rougher and smoother patches), with no lattice
/// for the flecks to line up on. Deterministic from the position alone.
fn grain(x: f32, y: f32) -> f32 {
    let fine = noise(x / 1.4, y / 1.4, 0x7A11);
    let mid = noise(x / 3.3, y / 3.3, 0x3EF7);
    let patch = noise(x / 23.0, y / 23.0, 0x51B5);
    let g = (0.55 * fine + 0.45 * mid - 0.5) * (0.7 + 0.6 * patch);
    (0.5 + 1.8 * g).clamp(0.0, 1.0)
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `smooth(a, b, x)` for an `x` that changes by `dx` per pixel: the cross-fade is kept at least 1.5 px wide, so a
/// threshold on a steep field never ends in a hard pixel step.
fn smooth_aa(a: f32, b: f32, x: f32, dx: f32) -> f32 {
    let (c, h) = (0.5 * (a + b), (0.5 * (b - a)).max(0.75 * dx));
    smooth(c - h, c + h, x)
}

/// The canvas as it stood before a leaf was painted (colour, plain picture, thickness), and that leaf's colour:
/// what a bite hole in it shows.
type UnderLeaf = (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<f32>, [f32; 3]);
/// A region `run_photo` found: its area in pixels, mean colour, mean texture and outline.
type PhotoShape = (usize, [f32; 3], f32, Vec<[f32; 2]>);

/// Per-painting controls. Neutral values preserve the upstream stroke plan and pixels.
/// These are local to this canvas; editor jobs and CPU/GPU exports do not share state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dynamics {
    pub stroke_scale: f32,
    pub thickness: f32,
    pub wetness: f32,
    pub pickup: f32,
    pub bristles: f32,
    pub edge_softness: f32,
    pub contour: f32,
}
impl Default for Dynamics {
    fn default() -> Self {
        Self {
            stroke_scale: 1.,
            thickness: 1.,
            wetness: 1.,
            pickup: 1.,
            bristles: 1.,
            edge_softness: 1.,
            contour: 1.,
        }
    }
}
type MixTable = [[[f32; 3]; 9]; 2];
type MixCache = ([[f32; 3]; 3], MixTable);

type PlanningClip = (std::sync::Arc<[f32]>, [i32; 2], [usize; 2]);

pub struct Painting {
    canvas: [usize; 2],
    fast_photo: bool,
    mix_cache: Option<MixCache>,
    pub dynamics: Dynamics,
    pub col: Vec<[f32; 3]>,
    /// The picture in plain colour, shape by shape, with no brushwork. STEADINESS: `Stroke::pickup` takes "what is
    /// under it" from here, not from the painted canvas, whose exact state depends on every stroke before and
    /// would make one stroke's small change spread through all the strokes over it. (Empty on a canvas from
    /// `with_size` until a scene painter paints on it: strokes alone read it as the ground.)
    pub flat: Vec<[f32; 3]>,
    /// Paint thickness.
    pub thick: Vec<f32>,
    /// How much of the plain picture is paint rather than the bare toned ground (0 to 1): a brush can only work
    /// wet paint into its own, never the canvas's ground. (Empty on a canvas from `with_size` until a scene painter
    /// paints on it, as `flat` is.)
    pub wet: Vec<f32>,
    /// The plain picture as it was before the last shape painted over each point: what lies behind it (what an
    /// opening cut in that shape shows).
    behind: Vec<[f32; 3]>,
    /// Strokes laid so far.
    pub strokes: u32,
    /// With a recorder, strokes are planned and written down for the GPU instead of laid (see gpu.rs).
    rec: Option<Box<gpu::Recorder>>,
    planning_clip: Option<PlanningClip>,
    /// The camera's zoom on the picture as a whole (the paint's relief is lit as if seen from that close).
    pub view: f32,
    /// How much richer paint looks lit than its own colour, as varnished paint does: its chroma (its distance from
    /// its own grey) is multiplied by this when it is lit. 1 leaves the colour as it is; 1.2 unless set.
    pub varnish: f32,
    /// How much the canvas weave shows in the light: the height of its threads or grain, as paint thickness (it shows where
    /// the paint is thin, and not at all at 0). 0.02 unless set.
    pub weave: f32,
    /// Light the canvas weave as an irregular grain (the one a dry brush meets) instead of the regular thread lattice.
    /// Off by default: films and photos keep the lattice.
    pub weave_grain: bool,
    /// How far the paint stands up and how strongly its relief is lit: 0.4 unless set (thin paint that only just
    /// shows how it was put on); 1 is heavy impasto.
    pub body: f32,
    /// A canvas from `with_size` whose plain picture (`flat`, `behind`, `wet`) is not made yet: its ground. Strokes
    /// alone never need it; a scene painter makes it (`plain`) before it paints.
    lean: Option<[f32; 3]>,
    /// How much of each pixel the strokes cover, when kept (`keep_coverage`).
    coverage: Option<Box<Coverage>>,
    /// How much of the paint at each pixel is still wet (0 to 1), when kept (`keep_wet`): fresh paint is open;
    /// `dry` sets it.
    open: Option<Vec<f32>>,
    /// Which sweep (its number in `sweeps`) last painted each pixel, or 0 for a whole stroke.
    opened_by: Option<Vec<u32>>,
    /// The thickness of the paint that has set (as it stood at the last `keep_wet` or `dry`): a later stroke never
    /// lays its paint below it. Kept with `open`.
    set: Option<Vec<f32>>,
    /// Sweeps laid since paint began to be kept wet (`keep_wet`), counting from 1: the number `opened_by` holds.
    sweeps: u32,
    /// The `part` ident of the last stroke laid, while paint is kept wet.
    last_ident: Option<u32>,
    /// For the sweep in `opened_by`, `[r, g, b, open, alpha, covered]` holds the colour, openness and layer alpha
    /// (0 without `keep_coverage`) before its first touch, and the greatest coverage its pieces have laid so far.
    before_sweep: Option<Vec<[f32; 6]>>,
    /// Where the canvas sits on a larger one it is a window onto (`with_origin`): its weave is that one's.
    origin: [usize; 2],
}

/// What `layer_rgba` lifts the paint off: the canvas as it stood when coverage began to be kept (one colour if it
/// was all one), and how much of each pixel the strokes laid since cover (0 to 1, composited as their paint is).
struct Coverage {
    ground: Vec<[f32; 3]>,
    a: Vec<f32>,
}

/// The painter's tools. Each job gets the one a painter would reach for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    /// A wide flat: square ends, crisp sides, strong bristle marks. Backgrounds, and (on its chisel edge) cutting
    /// one colour in against another.
    Flat,
    /// A filbert: rounded ends, softer sides. Modelling the forms of the subjects.
    Filbert,
    /// A small round: a few fine hairs, comes to a point, flows. Lines, outlines, small accents.
    Round,
    /// A palette knife: no bristles, a flat slab of thick paint with hard edges that breaks over what is under it.
    /// Highlights.
    Knife,
}

#[derive(Clone, Copy)]
pub struct Stroke {
    pub tool: Tool,
    /// What the brush picked up where the whole stroke landed (pieces of one sweep share it).
    pub picked: Option<[f32; 3]>,
    /// How far along its whole stroke this piece's middle is, in pixels (so the bristles' marks carry on: the piece
    /// measures its own pixels along it from its middle).
    pub along: f32,
    pub c: [f32; 2],
    pub angle: f32,
    pub len: f32,
    pub width: f32,
    pub bend: f32,
    pub col: [f32; 3],
    /// A second colour some bristles carry (broken colour).
    pub alt: [f32; 3],
    /// The share of the bristles that carry `alt` (0 to 1): `ALT_SHARE` leaves faint streaks; about 0.5 is a brush
    /// loaded with two colours, unmixed.
    pub alt_share: f32,
    pub opacity: f32,
    /// How much wet paint the brush picks up from the canvas.
    pub pickup: f32,
    /// How much the brush works into paint that is still wet under it (0 to 1): at each pixel the colour it lays
    /// is mixed, as pigment, with the paint there in proportion to `wet` and how open that paint is. 0 (the default)
    /// lays its own colour over whatever is there. A sweep's later pieces mix with the paint that was there before
    /// the sweep, so its joints do not show. Needs `keep_wet`.
    /// In open paint the sides feather outward by up to `MELT` brush widths at `wet` 1, mixing more with the
    /// paint there toward the edge. Each bristle's lift fade widens by `END_MELT` times the side melt, mostly forward.
    pub wet: f32,
    pub load: f32,
    /// How high above the surface a dry brush skims, in paint thickness (as `thick`): 0 (the default) touches
    /// everything; above 0 it lays paint only where the surface (the paint already there plus the canvas's grain)
    /// stands up to it, softly, so a light drag catches ridges and the weave and skips the hollows, and the paint
    /// below shows through in broken flecks.
    pub tooth: f32,
    /// How soft the stroke's sides are: the width in pixels over which each side fades in, from nothing at the
    /// footprint's edge to full cover inside it. None (the default) is the tool's own margin (about 1-4 px, wider on
    /// a wider brush). The fade lies inside the stroke's width, so a full-value core needs a width of more than twice
    /// it. `Dynamics::edge_softness` scales it as it scales the tool's own.
    pub softness: Option<f32>,
    /// How much of the brush's own relief the paint keeps (0 to 1): 1 (the default) is the brush's bristle ridges,
    /// the lips squeezed out at its sides and the paint thinning towards the lift, all scaled with the brush's width
    /// (clamp(width / 40, 0.3, 1.5)); 0 lays the same paint level, as thick as its load alone (0.56 x load, whatever
    /// the width), so thick paint reads as a smooth raised body. In between, part way.
    pub ridges: f32,
    /// How the stroke's ends are cut: None (the default) is the brush's own landing and lift-off (rounded, slanted at
    /// random, ragged bristle by bristle); `Some(angle)` cuts both ends straight, `angle` radians from square across
    /// the stroke (0 square; the two ends parallel, as a knife held at a slant leaves them) and as soft as the sides.
    /// Made for the knife's slabs; a brush takes it too. Keep it within about 60 degrees: the cut takes
    /// `tan(angle) x width` of the stroke's length.
    pub end: Option<f32>,
    /// Part of a longer stroke: the bristles it shares with the rest, and whether the brush lands / lifts here.
    pub part: Option<(u32, bool, bool)>,
    /// Where this piece sits along the whole stroke it belongs to (0..1 at its two ends); (0, 1) on its own.
    pub span: (f32, f32),
}

impl Default for Painting {
    fn default() -> Self {
        Painting::new()
    }
}

/// An opaque visible-region handle belonging to one recorded painting.
#[derive(Clone, Copy)]
pub struct RecordedClip(u32, [i32; 2], [usize; 2]);

impl Painting {
    /// The planner's flat paint must obey the same visibility as the GPU strokes.
    pub fn use_planning_region(
        &mut self,
        mask: std::sync::Arc<[f32]>,
        origin: [i32; 2],
        size: [usize; 2],
    ) {
        assert!(size[0] > 0 && size[1] > 0 && mask.len() == size[0] * size[1]);
        self.planning_clip = Some((mask, origin, size));
    }
    fn visible_at(&self, x: usize, y: usize) -> bool {
        let Some((mask, origin, size)) = self.planning_clip.as_ref() else {
            return true;
        };
        let (mx, my) = (x as i32 - origin[0], y as i32 - origin[1]);
        if mx < 0 || my < 0 || mx as usize >= size[0] || my as usize >= size[1] {
            return false;
        }
        let (mx, my) = (mx as usize, my as usize);
        mask[my * size[0] + mx] > 0.
    }
    /// Number of queued GPU commands, or None for a CPU painting.
    pub fn recorded_strokes(&self) -> Option<usize> {
        self.rec.as_ref().map(|r| r.cmds.len())
    }
    /// Call after an observer supplies its source canvas and before recording strokes.
    pub fn sync_recorded_ground(&mut self) {
        if let Some(r) = self.rec.as_mut() {
            r.ground.clone_from(&self.col);
        }
    }
    /// Register a binary visibility region, keeping the full planning outline unchanged.
    pub fn record_clip(
        &mut self,
        mask: &[f32],
        origin: [i32; 2],
        size: [usize; 2],
    ) -> Option<RecordedClip> {
        assert!(size[0] > 0 && size[1] > 0 && mask.len() == size[0] * size[1]);
        self.rec.as_mut().map(|r| {
            let (off, origin, size) = r.store_mask(mask, origin, size);
            RecordedClip(off, origin, size)
        })
    }
    /// Restrict the commands added since `start` to their resolved visible region.
    pub fn clip_recorded_since(&mut self, start: usize, clip: RecordedClip) {
        if let Some(r) = self.rec.as_mut() {
            for c in &mut r.cmds[start..] {
                c.clip_off = clip.0;
                c.clip_ox = clip.1[0];
                c.clip_oy = clip.1[1];
                c.clip_w = clip.2[0] as u32;
                c.clip_h = clip.2[1] as u32;
            }
        }
    }
    /// A fresh canvas on the toned ground.
    pub fn new() -> Painting {
        let paper = MIXED.load(Ordering::Relaxed) || WATER.load(Ordering::Relaxed);
        Painting::on_ground(film_ground(paper))
    }

    fn on_ground(col: Vec<[f32; 3]>) -> Painting {
        Painting {
            canvas: [WI, HI],
            fast_photo: false,
            mix_cache: None,
            dynamics: Dynamics::default(),
            flat: col.clone(),
            behind: col.clone(),
            col,
            thick: vec![0.0; WI * HI],
            wet: vec![0.0; WI * HI],
            strokes: 0,
            rec: None,
            planning_clip: None,
            view: 1.0,
            varnish: VARNISH,
            weave: WEAVE,
            weave_grain: false,
            body: BODY,
            lean: None,
            coverage: None,
            open: None,
            opened_by: None,
            set: None,
            sweeps: 0,
            last_ident: None,
            before_sweep: None,
            origin: [0, 0],
        }
    }

    /// A blank canvas of any size, all one `ground` colour (0 to 1, as `col`): a strip, a tile, a sprite, laid
    /// with strokes directly. `stroke`, `lit`, `keep_coverage` and `layer_rgba` work at any size; the scene
    /// painters (`paint_frame`, `paint_body`, `brush_fill` and the rest, the photo painters) frame their shapes on
    /// the film's 1920 x 1080 and want `new()`. Its memory is 16 bytes a pixel (the paint's colour and thickness),
    /// so a canvas the size of what is painted is much quicker to make and light than the film's (2 million pixels,
    /// about 90 MB): the plain picture the scene painters keep beside the paint (`flat`, `wet`, 28 bytes a pixel
    /// more) is made only if one paints on it, and strokes alone read it as the ground.
    pub fn with_size(width: usize, height: usize, ground: [f32; 3]) -> Painting {
        assert!(width > 0 && height > 0, "a canvas needs at least one pixel");
        Painting {
            canvas: [width, height],
            fast_photo: false,
            mix_cache: None,
            dynamics: Dynamics::default(),
            flat: vec![],
            behind: vec![],
            col: vec![ground; width * height],
            thick: vec![0.0; width * height],
            wet: vec![],
            strokes: 0,
            rec: None,
            planning_clip: None,
            view: 1.0,
            varnish: VARNISH,
            weave: WEAVE,
            weave_grain: false,
            body: BODY,
            lean: Some(ground),
            coverage: None,
            open: None,
            opened_by: None,
            set: None,
            sweeps: 0,
            last_ident: None,
            before_sweep: None,
            origin: [0, 0],
        }
    }

    /// The canvas's size in pixels, [width, height].
    pub fn size(&self) -> [usize; 2] {
        self.canvas
    }

    /// Make the plain picture of a canvas from `with_size` (all its ground, none of it wet paint), as it was before
    /// it was made only when needed: the scene painters call this before they paint.
    fn plain(&mut self) {
        if let Some(g) = self.lean.take() {
            let n = self.canvas[0] * self.canvas[1];
            (self.flat, self.behind, self.wet) = (vec![g; n], vec![g; n], vec![0.0; n]);
        }
    }

    /// What the plain picture is at pixel `i` (the ground everywhere, on a canvas from `with_size` that has only had
    /// strokes laid on it).
    fn flat_at(&self) -> impl Fn(usize) -> [f32; 3] + '_ {
        move |i| match self.lean {
            Some(g) => g,
            None => self.flat[i],
        }
    }

    /// This canvas as a window onto a larger one, its top left at `origin` there: the canvas weave the light shows is
    /// the larger canvas's at that place, so a window lights its paint exactly as the whole canvas does there (all
    /// but its outermost two pixels, whose relief is read off the window's edge), given every stroke that reaches
    /// it. Strokes are laid in the window's own pixels: move them by -origin (moved by whole pixels, a stroke lays
    /// the same paint). For painting only the part of a long strip that shows. (Watercolour's paper grain is the
    /// window's own.)
    pub fn with_origin(mut self, origin: [usize; 2]) -> Painting {
        self.origin = origin;
        self
    }

    /// Where the canvas sits on the larger one it is a window onto ([0, 0] if it is not one).
    pub fn origin(&self) -> [usize; 2] {
        self.origin
    }

    /// Keep a coverage channel from here on: how much of each pixel the strokes laid after this call cover, from
    /// 0 (the canvas as it is now) to 1 (their paint), composited as their paint is. `layer_rgba` lifts that paint
    /// off as a layer. Off by default: it costs 4 bytes a pixel (16 if the canvas is not all one colour now) and
    /// changes nothing else; the painting's pixels are the same with it or without. CPU strokes only: a painting
    /// recorded for the GPU does not keep it.
    pub fn keep_coverage(&mut self) {
        let g = self.col[0];
        let ground = if self.col.iter().all(|c| *c == g) {
            vec![g]
        } else {
            self.col.clone()
        };
        self.coverage = Some(Box::new(Coverage {
            ground,
            a: vec![0.0; self.col.len()],
        }));
    }

    /// How much of each pixel the strokes laid since `keep_coverage` cover (0 to 1, row by row), if it is kept.
    pub fn coverage(&self) -> Option<&[f32]> {
        self.coverage.as_ref().map(|c| &c.a[..])
    }

    /// Keep the state of the paint from here on, including which paint is still open and which sweep laid it.
    /// Each piece works into the paint from before its sweep, and overlapping pieces cover a pixel once.
    /// Paint already on the canvas counts as set. Like `keep_coverage`, this changes no pixels by itself
    /// and is kept by CPU strokes only.
    pub fn keep_wet(&mut self) {
        self.open = Some(vec![0.0; self.col.len()]);
        self.opened_by = Some(vec![0; self.col.len()]);
        self.sweeps = 0;
        self.last_ident = None;
        self.before_sweep = Some(vec![[0.0; 6]; self.col.len()]);
        self.set = Some(self.thick.clone());
    }

    /// End the session by setting all open paint kept by `keep_wet`. The next stroke goes onto dry paint.
    pub fn dry(&mut self) {
        if let (Some(open), Some(opened_by)) = (&mut self.open, &mut self.opened_by) {
            open.fill(0.0);
            opened_by.fill(0);
        }
        if let Some(set) = &mut self.set {
            set.copy_from_slice(&self.thick);
        }
        self.last_ident = None;
    }

    /// How much paint at each pixel is still open (0 to 1, row by row), if kept by `keep_wet`.
    pub fn open_paint(&self) -> Option<&[f32]> {
        self.open.as_deref()
    }

    /// The same canvas with its paint layers replaced (for tests).
    #[cfg(test)]
    fn with_layers(col: Vec<[f32; 3]>, flat: Vec<[f32; 3]>, thick: Vec<f32>) -> Painting {
        let wet = vec![1.0; col.len()];
        Painting {
            canvas: [WI, HI],
            fast_photo: false,
            mix_cache: None,
            dynamics: Dynamics::default(),
            behind: flat.clone(),
            col,
            flat,
            thick,
            wet,
            strokes: 0,
            rec: None,
            planning_clip: None,
            view: 1.0,
            varnish: VARNISH,
            weave: WEAVE,
            weave_grain: false,
            body: BODY,
            lean: None,
            coverage: None,
            open: None,
            opened_by: None,
            set: None,
            sweeps: 0,
            last_ident: None,
            before_sweep: None,
            origin: [0, 0],
        }
    }

    /// One stroke. `mask` (with its origin and size) limits it softly to a shape.
    pub fn stroke(&mut self, s: &Stroke, mask: Option<(&[f32], [i32; 2], [usize; 2])>) {
        let [width, height] = self.canvas;
        let adjusted;
        let s = if self.dynamics != Dynamics::default() {
            adjusted = Stroke {
                pickup: s.pickup * self.dynamics.pickup * self.dynamics.wetness,
                load: s.load * self.dynamics.thickness,
                alt: if self.dynamics.bristles == 1. {
                    s.alt
                } else {
                    std::array::from_fn(|k| {
                        (s.col[k] + (s.alt[k] - s.col[k]) * self.dynamics.bristles).clamp(0., 1.)
                    })
                },
                ..*s
            };
            &adjusted
        } else {
            s
        };
        self.strokes += 1;
        let sweep_tag = match (self.open.is_some(), s.part) {
            (true, Some((ident, lands, _))) => {
                if lands || self.last_ident != Some(ident) {
                    self.sweeps = self.sweeps.wrapping_add(1).max(1);
                }
                self.last_ident = Some(ident);
                Some(self.sweeps)
            }
            _ => {
                self.last_ident = None;
                None
            }
        };
        let (id, _lands, _lifts) = match s.part {
            Some((id, a, b)) => (id, a, b),
            None => (self.strokes, true, true),
        };
        let (sn, cs) = s.angle.sin_cos();
        let reach = s.len / 2.0 + s.width;
        let (x0, x1) = (
            ((s.c[0] - reach).floor() as i32).max(0),
            ((s.c[0] + reach).ceil() as i32).min(width as i32 - 1),
        );
        let (y0, y1) = (
            ((s.c[1] - reach).floor() as i32).max(0),
            ((s.c[1] + reach).ceil() as i32).min(height as i32 - 1),
        );
        if x0 > x1 || y0 > y1 {
            return;
        }
        // the paint already there, where the brush lands
        let start = [s.c[0] - cs * s.len * 0.4, s.c[1] - sn * s.len * 0.4];
        // a stroke that lands off the canvas has nothing to pick up (not whatever happens to be at the canvas edge)
        let under = s.picked.unwrap_or_else(|| {
            flat_under_sized(
                self.flat_at(),
                start[0],
                start[1],
                s.width * 0.3,
                self.canvas,
            )
        });
        let premix = if self.fast_photo {
            1.
        } else {
            PREMIX.with(|p| p.get())
        };
        let fade = if self.fast_photo {
            1.
        } else {
            FADE.with(|f| f.get())
        };
        if fade <= 0.0 {
            return;
        }
        let s = &if premix < 1.0 || fade < 1.0 {
            let tint = |c: [f32; 3]| -> [f32; 3] {
                std::array::from_fn(|k| under[k] + (c[k] - under[k]) * premix)
            };
            Stroke {
                col: tint(s.col),
                alt: tint(s.alt),
                load: s.load * (0.35 + 0.65 * premix),
                opacity: s.opacity * fade,
                ..*s
            }
        } else {
            *s
        };
        // what the brush's two colours become with more and more of the picked-up paint worked into them: as
        // pigments (blue into yellow goes green and stays rich), worked out once per stroke
        let pigment = self.fast_photo || PIGMENT.load(Ordering::Relaxed);
        let mut worked = [[[0.0f32; 3]; 9]; 2];
        if pigment {
            let key = [s.col, s.alt, under];
            if let Some((cached_key, table)) = &self.mix_cache
                && *cached_key == key
            {
                worked = *table;
            } else {
                let d = |c: [f32; 3]| [c[0] as f64, c[1] as f64, c[2] as f64];
                let ku = brushworks_kit::spectral::ks(d(under));
                for (w, own) in [s.col, s.alt].into_iter().enumerate() {
                    let ko = brushworks_kit::spectral::ks(d(own));
                    for i in 0..9 {
                        if self.fast_photo && i % 4 != 0 {
                            continue;
                        }
                        let slot = &mut worked[w][i];
                        let f = i as f64 / 8.0 * 0.85;
                        let mixed: [f64; 38] =
                            std::array::from_fn(|b| ko[b] * (1.0 - f) + ku[b] * f);
                        let rgb = brushworks_kit::spectral::colour(&mixed).0;
                        *slot = [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32];
                    }
                }
                if self.fast_photo {
                    for side in &mut worked {
                        for i in [1usize, 2, 3, 5, 6, 7] {
                            let lo = i / 4 * 4;
                            let f = (i - lo) as f32 / 4.;
                            side[i] = std::array::from_fn(|k| {
                                side[lo][k] + (side[lo + 4][k] - side[lo][k]) * f
                            });
                        }
                    }
                }
                self.mix_cache = Some((key, worked));
            }
        }
        let z = if self.fast_photo { 0.5 } else { zoom() };
        let nb = match s.tool {
            Tool::Flat => (s.width / z / 4.5).max(4.0),
            Tool::Filbert => (s.width / z / 5.5).max(3.0),
            Tool::Round => (s.width / z / 3.0).clamp(2.0, 4.0),
            Tool::Knife => 1.0,
        };
        let (marks, lips, edge_soft) = match s.tool {
            // The painting's body scales the relief: 1 is thick impasto, the default is thin paint that only just
            // shows how it was put on
            // (the sides of a big brush are not razor-cut: its outer hairs splay and carry less paint, so its
            // margin softens with its width, and broad strokes overlap as soft-sided bands, never as rectangles)
            Tool::Flat => (0.26 * self.body, 0.6 * self.body, 1.2 + 0.03 * s.width),
            Tool::Filbert => (0.2 * self.body, 0.5 * self.body, 2.2 + 0.03 * s.width),
            // a fine round loaded with paint (a rigger) leaves a line with clean sides: its soft margin shrinks with
            // the line, so a thin line stays a line and two close ones stay two
            Tool::Round => (
                0.07 * self.body,
                0.2 * self.body,
                (0.55 + 0.14 * s.width).min(1.4),
            ),
            Tool::Knife => (0.0, 1.1 * self.body, 0.8),
        };
        let marks = marks * self.dynamics.bristles;
        let edge_soft = s.softness.unwrap_or(edge_soft) * self.dynamics.edge_softness;
        let end_k = s.end.map(f32::tan);
        // the whole stroke's length (a piece of a sweep knows its share of it), and how far in from its ends the
        // bristles touch down and lift off: about a brush width, less on a touch too short to have that much
        let whole_len = (s.len / (s.span.1 - s.span.0).max(1e-3)).max(1.0);
        let end_w = s.width * (whole_len / (5.0 * s.width)).min(1.0);
        // SPEED (no effect on the picture): everything below that is the same for every pixel of the stroke, or
        // for every pixel of one bristle, is worked out once; and each row is only visited across the span where
        // the footprint can be. The footprint is never wider than half_max either side of its (bent) centre line
        // (taper <= 1, the ragged-side noise < 1). Open paint adds up to melt at the sides and the forward
        // share of the extra lift fade at the end. The bounds include a margin for rounding.
        let melt = if s.wet > 0.0 && self.open.is_some() {
            s.wet * MELT * s.width
        } else {
            0.0
        };
        let mut half_max = s.width * 0.53 * (1.0 + 1e-4) + 1e-3;
        let along_start = s.len / 2.0 + 1.0;
        let mut along_end = along_start;
        if melt > 0.0 {
            half_max += melt;
            // Only the last piece can paint past its end. The landing end never moves.
            if s.span.1 >= 1.0 {
                along_end += (1.0 - END_LEAD) * (END_MELT * melt).min(END_CAP * whole_len);
            }
        }
        let (slant_k, slant_c) = ((hf(id, 991) - 0.5) * 1.7, (hf(id, 992) - 0.5) * 0.25);
        let ridge_k = if self.fast_photo {
            STYLE[Band::Mid as usize].ridge
        } else {
            recipe().ridge
        };
        let size_k = (s.width / z / 40.0).clamp(0.3, 1.5);
        let knife_k = if s.tool == Tool::Knife { 1.6 } else { 1.0 };
        // how big the brush is, as a hand holds it (see `round` below)
        let big = smooth(28.0, 80.0, s.width / z);
        let bristle = |b: i32| -> [f32; 5] {
            [
                hf(id, b as u32),
                hf(id ^ 0x55, b as u32),
                hf(id ^ 0xAA, b as u32),
                hf(id ^ 0x3C, b as u32),
                hf(id ^ 0x77, b as u32),
            ]
        };
        let nbi = nb.ceil() as i32 + 2;
        let side_max = half_max + s.bend.abs() * along_end * along_end / s.len + 1.0;
        // the x range (in pixels) where min <= a * dx + c <= max, for dx = x + 0.5 - cx
        let span = |a: f32, c: f32, min: f32, max: f32| -> Option<(i32, i32)> {
            if a.abs() < 1e-6 {
                return if (min..=max).contains(&c) {
                    Some((x0, x1))
                } else {
                    None
                };
            }
            let (p, q) = ((min - c) / a, (max - c) / a);
            let (lo, hi) = (p.min(q) + s.c[0] - 0.5, p.max(q) + s.c[0] - 0.5);
            Some((
                (lo.floor() as i32 - 1).max(x0),
                (hi.ceil() as i32 + 1).min(x1),
            ))
        };
        if let Some(rec) = self.rec.as_mut() {
            // The lift-off melt (U14) is CPU-only and must be mirrored in strokes.wgsl when the GPU learns wet.
            if s.wet != 0.0 || s.tooth != 0.0 || s.alt_share != ALT_SHARE || self.open.is_some() {
                rec.refused.get_or_insert_with(|| {
                    "a stroke uses wet, tooth or alt_share, or the canvas keeps its paint wet (keep_wet), which the GPU does not lay yet: paint this canvas on the CPU".into()
                });
                return;
            }
            // GPU: write the finished stroke down, with the x range it can touch in each band of 16 rows (for
            // binning). Each strip's x range is linear in dy, so over a band its extremes are at the band's first and
            // last rows; the union over those two rows of each strip, intersected, holds every row's span.
            let mut bands: Vec<(u32, i32, i32)> = vec![];
            let mut ty = y0 as usize / gpu::TILE;
            while ty * gpu::TILE <= y1 as usize {
                let (ra, rb) = (
                    (ty * gpu::TILE).max(y0 as usize) as i32,
                    ((ty + 1) * gpu::TILE - 1).min(y1 as usize) as i32,
                );
                let strip = |a: f32, c_of: &dyn Fn(f32) -> f32, m: f32| -> Option<(i32, i32)> {
                    let (da, db) = (ra as f32 + 0.5 - s.c[1], rb as f32 + 0.5 - s.c[1]);
                    match (span(a, c_of(da), -m, m), span(a, c_of(db), -m, m)) {
                        (Some(p), Some(q)) => Some((p.0.min(q.0), p.1.max(q.1))),
                        (Some(p), None) | (None, Some(p)) => Some(p),
                        (None, None) => {
                            // both ends outside: the strip may still cross the band in between only if the sign changes
                            let (ca, cb) = (c_of(da), c_of(db));
                            if a.abs() < 1e-6 && (ca.signum() != cb.signum()) {
                                Some((x0, x1))
                            } else {
                                None
                            }
                        }
                    }
                };
                let u_r = strip(cs, &|dy| dy * sn, along_start);
                let v_r = strip(-sn, &|dy| dy * cs, side_max);
                if let (Some(u), Some(v)) = (u_r, v_r) {
                    let (lo, hi) = (u.0.max(v.0), u.1.min(v.1));
                    if lo <= hi {
                        bands.push((ty as u32, lo, hi));
                    }
                }
                ty += 1;
            }
            let (mask_off, mask_ox, mask_oy, mask_w, mask_h) = match mask {
                Some((m, o, sz)) => {
                    let (off, mo, msz) = rec.mask.expect("a masked stroke on the GPU needs its mask handed over first (Recorder::use_mask)");
                    assert!(
                        mo == o && msz == sz && m.len() == sz[0] * sz[1],
                        "the stroke's mask is not the one handed over"
                    );
                    (off, o[0], o[1], sz[0] as u32, sz[1] as u32)
                }
                None => (0, 0, 0, 0, 0),
            };
            let cmd = gpu::Cmd {
                cx: s.c[0],
                cy: s.c[1],
                sn,
                cs,
                len: s.len,
                width: s.width,
                bend: s.bend,
                along: s.along,
                span0: s.span.0,
                span1: s.span.1,
                opacity: s.opacity,
                pickup: s.pickup,
                load: s.load,
                col: s.col,
                alt: s.alt,
                under,
                nb,
                marks,
                lips,
                edge_soft,
                whole_len,
                end_w,
                slant_k,
                slant_c,
                ridge_k,
                size_k,
                knife_k,
                z,
                half_max,
                id,
                tool: match s.tool {
                    Tool::Flat => 0,
                    Tool::Filbert => 1,
                    Tool::Round => 2,
                    Tool::Knife => 3,
                },
                pigment: pigment as u32,
                mask_off,
                mask_ox,
                mask_oy,
                mask_w,
                mask_h,
                x0,
                x1,
                y0,
                y1,
                end_cut: end_k.is_some() as u32,
                end_k: end_k.unwrap_or(0.0),
                ridges: s.ridges,
                ..Default::default()
            };
            rec.push(cmd, pigment.then_some(&worked), bands);
            return;
        }
        let bristles: Vec<[f32; 5]> = (-1..=nbi).map(bristle).collect();
        let melt_cap = END_CAP * whole_len / END_MELT;
        let forward = if s.span.1 >= 1.0 {
            (1.0 - END_LEAD) * END_MELT
        } else {
            0.0
        };
        let mut wet_paint = self
            .open
            .as_mut()
            .zip(self.opened_by.as_mut())
            .zip(self.before_sweep.as_mut());
        for y in y0..=y1 {
            let dy = y as f32 + 0.5 - s.c[1];
            let Some((ua, ub)) = span(cs, dy * sn, -along_start, along_end) else {
                continue;
            };
            let Some((va, vb)) = span(-sn, dy * cs, -side_max, side_max) else {
                continue;
            };
            for x in ua.max(va)..=ub.min(vb) {
                let dx = x as f32 + 0.5 - s.c[0];
                let u = dx * cs + dy * sn;
                let pos = u / s.len + 0.5;
                let v = -dx * sn + dy * cs - s.bend * (u * u) / s.len;
                if v.abs() > half_max {
                    continue;
                }
                let i = y as usize * width + x as usize;
                let m_px = if melt > 0.0 {
                    // A later piece melts into the paint from before the sweep's first touch here.
                    let ((open, opened_by), before_sweep) = wet_paint
                        .as_ref()
                        .expect("a wet stroke needs Painting::keep_wet first");
                    let openness = if sweep_tag == Some(opened_by[i]) {
                        before_sweep[i][3]
                    } else {
                        open[i]
                    };
                    melt * openness
                } else {
                    0.0
                };
                let e_px = if m_px > 0.0 { m_px.min(melt_cap) } else { 0.0 };
                // pos is local to this piece. Only the last piece may paint beyond its end.
                let pos_max = 1.0 + forward * e_px / s.len;
                if !(0.0..=pos_max).contains(&pos) {
                    continue;
                }
                let m_k = match mask {
                    Some((m, o, sz)) => {
                        let (mx, my) = (x - o[0], y - o[1]);
                        if mx < 0 || my < 0 || mx as usize >= sz[0] || my as usize >= sz[1] {
                            continue;
                        }
                        m[my as usize * sz[0] + mx as usize]
                    }
                    None => 1.0,
                };
                if m_k <= 0.0 {
                    continue;
                }
                // the brush's footprint: a little narrower where it lands and lifts, ragged at the sides
                // position along the whole stroke: pressure, paint and dryness go by it
                let whole = s.span.0 + (s.span.1 - s.span.0) * pos;
                let across = (v / s.width + 0.5) * nb;
                let b = across.floor() as i32;
                let [r1, r2, r3, r4, r5] = if (-1..=nbi).contains(&b) {
                    bristles[(b + 1) as usize]
                } else {
                    bristle(b)
                };
                // The brush meets the canvas at a slant and its bristles touch down and lift off one by one, so a
                // stroke's ends are ragged and oblique, and soft with pressure. (Every bristle used to land within
                // the first 2-6 % of the stroke and the longest ones ran into the hard cut at its end: each stroke
                // began and ended on a straight edge square to its direction. In a sky of level strokes those edges
                // lined up into hard vertical seams all over the film.) No bristle reaches either end of the
                // footprint, so the footprint's own cut never shows.
                // the brush is held at a slant to its path (so its ends are oblique, the same way at both ends) and
                // its loaded edge is rounded (so the middle bristles reach a little further than the outer ones)
                // All of it is measured in brush widths from the stroke's ends (not as a share of its length), so a
                // long line still reaches where it was drawn to and only its last width or so is ragged; a short
                // touch keeps its ends in proportion.
                let t = (across / nb).clamp(0.0, 1.0);
                let q = if m_px > 0.0 { m_px / melt } else { 0.0 };
                let ext = e_px / whole_len;
                let (dry_at, landed, lift_k) = if let Some(k) = end_k {
                    // Cut ends: every bristle lands and lifts on one straight line at `end` from square (k its
                    // tangent), the two ends parallel, each as soft as the sides. The line's far corner sits
                    // 0.06 end_w in from the footprint's end, as the brush's longest tips do.
                    let o = k * (t - 0.5) * s.width;
                    let inset = 0.06 * end_w + 0.5 * k.abs() * s.width;
                    let land_at = (inset + o) / whole_len;
                    let dry_at = 1.0 - (inset - o) / whole_len;
                    let landed = smooth(land_at, land_at + edge_soft / whole_len, whole);
                    let lift_k = 1.0
                        - smooth(
                            dry_at - edge_soft / whole_len - END_LEAD * END_MELT * ext,
                            dry_at + (1.0 - END_LEAD) * END_MELT * ext,
                            whole,
                        );
                    (dry_at, landed, lift_k)
                } else {
                    let slant = (slant_k * (t - 0.5) + slant_c) * end_w;
                    // (a big brush's ends are rounded and feathered, its outer hairs shorter and splayed: they land and
                    // lift well in from the middle ones, so its marks never end in a square slab with hard corners)
                    let round = (0.38 + 0.9 * big) * (2.0 * t - 1.0).powi(2) * end_w;
                    let bristle_end = |r: f32| {
                        1.0 - ((0.30 + 0.85 * (1.0 - r)) * end_w - slant + round).max(0.18 * end_w)
                            / whole_len
                    };
                    // Each bristle's tips blend into its neighbour's across the bristle, so a stroke's ends (and the
                    // breakup that follows them) run continuously across the brush, never in steps at bristle sides.
                    let next = b + 1;
                    let [n1, n2, _, _, n5] = if (-1..=nbi).contains(&next) {
                        bristles[(next + 1) as usize]
                    } else {
                        bristle(next)
                    };
                    let weight = smooth(0.0, 1.0, across - b as f32);
                    let land =
                        |r5: f32| ((0.06 + 0.38 * r5) * end_w + slant + round).max(0.0) / whole_len;
                    let land_at = land(r5) + weight * (land(n5) - land(r5));
                    let dry_at = bristle_end(r1) + weight * (bristle_end(n1) - bristle_end(r1));
                    let landing = 0.25 + 0.35 * (r2 + weight * (n2 - r2));
                    let landed = smooth(land_at, land_at + landing * end_w / whole_len, whole);
                    // Both tips, hence their weighted mean, are at least 0.18 end_w before the cut. The fade and cut
                    // gain the same forward extension, so the 0.12 end_w after dry_at leaves at least 0.06 end_w clear.
                    let lift_k = 1.0
                        - smooth(
                            dry_at - 0.10 * end_w / whole_len - END_LEAD * END_MELT * ext,
                            dry_at + 0.12 * end_w / whole_len + (1.0 - END_LEAD) * END_MELT * ext,
                            whole,
                        );
                    (dry_at, landed, lift_k)
                };
                // SPEED: the coverage below is this product times more factors in [0, 1], so (rounding being
                // monotonic) if this is already too little to lay, the full product is too: skip the rest
                if landed * lift_k * m_k <= 0.004 {
                    continue;
                }
                let arc = (whole * std::f32::consts::PI).sin().max(0.0);
                let taper = match s.tool {
                    Tool::Flat | Tool::Knife => {
                        (0.94 - 0.2 * big) + (0.06 + 0.2 * big) * arc.powf(0.5)
                    }
                    Tool::Filbert => 0.70 + 0.30 * arc.powf(0.5),
                    Tool::Round => 0.35 + 0.65 * arc.powf(0.7),
                };
                let u = u + s.along;
                let half = s.width / 2.0 * taper * (0.94 + 0.12 * noise(u / (9.0 * z), 0.0, id));
                let side = if m_px > 0.0 {
                    if v.abs() > half + m_px {
                        continue;
                    }
                    smooth(-m_px, edge_soft, half - v.abs())
                } else {
                    if v.abs() > half {
                        continue;
                    }
                    smooth(0.0, edge_soft, half - v.abs())
                };
                // One noise field runs across the whole brush (a hole never stops at a bristle's side), drawn out
                // along the stroke. Up to dry_k = 0.45 even its largest skip leaves full coverage. In open paint the
                // gaps gradually fill to the measured mean at this dryness.
                let dry_k = smooth(
                    dry_at - (0.18f32).min(2.5 * s.width / whole_len),
                    dry_at,
                    whole,
                );
                let mut skipf = 1.0;
                if dry_k > 0.45 {
                    let skip = dry_k * (0.35 + 0.65 * noise(u / (10.0 * z), across, id ^ 9));
                    skipf -= smooth(0.45, 0.8, skip);
                    if m_px > 0.0 {
                        let at = dry_k * 20.0;
                        let lo = (at as usize).min(MEAN_SKIP_COVERAGE.len() - 2);
                        let mean = MEAN_SKIP_COVERAGE[lo]
                            + (at - lo as f32)
                                * (MEAN_SKIP_COVERAGE[lo + 1] - MEAN_SKIP_COVERAGE[lo]);
                        skipf += q * (mean - skipf);
                    }
                }
                let mut a = landed * side * skipf * lift_k;
                if s.tool == Tool::Knife {
                    let [n, nu, nv] = noise_d(u / (14.0 * z), v / (2.5 * z), id ^ 77);
                    a *= smooth_aa(
                        0.25,
                        0.45,
                        n + 0.35 * (1.0 - whole),
                        (nu / (14.0 * z)).hypot(nv / (2.5 * z)),
                    );
                }
                a *= m_k;
                if s.tooth > 0.0 {
                    let (xf, yf) = (
                        (x as usize + self.origin[0]) as f32,
                        (y as usize + self.origin[1]) as f32,
                    );
                    let g = grain(xf, yf);
                    let surface = self.thick[i] + THREADS * (self.weave / WEAVE) * g;
                    let jitter = 0.12 * (noise(u / (6.0 * z), across, id ^ 0x5A5A) - 0.5);
                    a *= smooth(s.tooth - 0.12, s.tooth + 0.12, surface + jitter);
                }
                if a <= 0.004 {
                    continue;
                }
                // paint: the brush's colour, streaked bristle by bristle with a second colour and with what it picked up
                let ridge =
                    1.0 - marks + marks * ((across - b as f32) * std::f32::consts::PI).sin();
                // paint squeezed out to the sides of the brush stands up in a lip
                let lip = (-((half - v.abs()) / (0.10 * s.width + z)).powi(2)).exp();
                // Each bristle's colour (its streak, pick-up, tone and wet mix) fades into its neighbour's over the
                // last 2 px of the bristle, so a stroke's colour lanes stay distinct but never meet in a hard step:
                // at a shallow angle a hard step reads as bristle-wide stairs along the stroke's side.
                let [_, n2, n3, n4, _] = if (-1..=nbi).contains(&(b + 1)) {
                    bristles[(b + 2) as usize]
                } else {
                    bristle(b + 1)
                };
                let edge_w = smooth(1.0 - 2.0 * nb / s.width, 1.0, across - b as f32);
                let streak_of =
                    |r3: f32, r4: f32| if r3 < s.alt_share { 0.6 } else { 0.0 } * (0.5 + 0.5 * r4);
                let streak = streak_of(r3, r4) + edge_w * (streak_of(n3, n4) - streak_of(r3, r4));
                let (r2c, r4c) = (r2 + edge_w * (n2 - r2), r4 + edge_w * (n4 - r4));
                let pick =
                    (s.pickup * STEADY_PICKUP * (0.4 + 1.2 * r2c) * (0.5 + whole)).clamp(0.0, 0.85);
                let tone = 1.0 + 0.07 * (r4c - 0.5) + 0.03 * lip;
                let mut c = [0.0f32; 3];
                if pigment {
                    let at = pick / 0.85 * 8.0;
                    let (i0, f) = ((at.floor() as usize).min(7), at - at.floor().min(7.0));
                    for k in 0..3 {
                        let a = worked[0][i0][k] + (worked[0][i0 + 1][k] - worked[0][i0][k]) * f;
                        let b = worked[1][i0][k] + (worked[1][i0 + 1][k] - worked[1][i0][k]) * f;
                        c[k] = ((a + (b - a) * streak) * tone).clamp(0.0, 1.0);
                    }
                } else {
                    for k in 0..3 {
                        let own = s.col[k] + (s.alt[k] - s.col[k]) * streak;
                        c[k] = ((own + (under[k] - own) * pick) * tone).clamp(0.0, 1.0);
                    }
                }
                let mix_from = wet_paint.as_mut().map(|((open, opened_by), before_sweep)| {
                    let [r, g, b] = self.col[i];
                    if let Some(tag) = sweep_tag {
                        if opened_by[i] != tag {
                            let alpha = self.coverage.as_ref().map_or(0.0, |cv| cv.a[i]);
                            before_sweep[i] = [r, g, b, open[i], alpha, 0.0];
                        }
                        let [r, g, b, openness, ..] = before_sweep[i];
                        [r, g, b, openness]
                    } else {
                        [r, g, b, open[i]]
                    }
                });
                if s.wet > 0.0 {
                    let [r, g, b, openness] =
                        mix_from.expect("a wet stroke needs Painting::keep_wet first");
                    let mut m = (s.wet * openness * (0.55 + 0.45 * r2c)).min(0.9);
                    if m_px > 0.0 {
                        let t_side =
                            ((v.abs() - (half - edge_soft)) / (edge_soft + m_px)).clamp(0.0, 1.0);
                        m += (0.9 - m).max(0.0) * t_side;
                    }
                    if m > 0.004 {
                        c = km_mix(c, [r, g, b], m);
                    }
                }
                let cover = a * s.opacity;
                match (sweep_tag, wet_paint.as_mut()) {
                    (Some(tag), Some(((open, opened_by), before_sweep))) => {
                        // Overlapping pieces lay one coat over the paint that was here before this sweep.
                        let [br, bg, bb, base_open, base_alpha, covered] = before_sweep[i];
                        let total = covered.max(cover);
                        for (k, base) in [br, bg, bb].into_iter().enumerate() {
                            self.col[i][k] = base + (c[k] - base) * total;
                        }
                        if let Some(cv) = self.coverage.as_mut() {
                            cv.a[i] = base_alpha + (1.0 - base_alpha) * total;
                        }
                        open[i] = base_open + (1.0 - base_open) * total;
                        before_sweep[i][5] = total;
                        opened_by[i] = tag;
                    }
                    (_, wet_paint) => {
                        for k in 0..3 {
                            self.col[i][k] += (c[k] - self.col[i][k]) * cover;
                        }
                        if let Some(cv) = self.coverage.as_mut() {
                            cv.a[i] += (1.0 - cv.a[i]) * cover;
                        }
                        if let Some(((open, opened_by), _)) = wet_paint {
                            open[i] += (1.0 - open[i]) * cover;
                            opened_by[i] = sweep_tag.unwrap_or(0);
                        }
                    }
                }
                // thickness: most where the loaded brush lands, least where it lifts, in the brush's ridges and lips;
                // `ridges` below 1 levels it towards the same paint laid flat, as thick as its load alone
                let ridged = s.load
                    * ((0.6 + 0.4 * r1) * ridge * (1.0 - 0.6 * whole) + lips * lip)
                    * knife_k
                    * size_k
                    * ridge_k;
                let lay = ridged + (1.0 - s.ridges) * (s.load * LEVEL * knife_k * ridge_k - ridged);
                // The brush leaves ITS thickness in the wet paint (it pushes it about: going over the same place
                // twice in one sweep adds nothing), but never below paint that has set: a thin stroke or a veil on
                // dry impasto goes over it and leaves it standing. A canvas that does not keep its paint wet (no
                // `keep_wet`) has no set paint, as on the GPU.
                let target = self
                    .set
                    .as_ref()
                    .map_or(lay, |set| lay + (set[i] - lay).max(0.0));
                self.thick[i] += (target - self.thick[i]) * cover;
            }
        }
    }

    /// A glaze over a shape: a thin transparent layer of one colour, the paint below seen through it (multiplied by
    /// `tint`), its texture and relief left as they are. `mask` (origin `o`, size `sz`) is how much of it lies on
    /// each pixel (its softness is the glaze's edge); a faint grain runs along `dir` (sin, cos) from `anchor`, as a
    /// soft brush leaves in a glaze. The GPU does the same (`Recorder::glaze_area`).
    fn glaze_area(
        &mut self,
        mask: &[f32],
        o: [i32; 2],
        sz: [usize; 2],
        tint: [f32; 3],
        anchor: [f32; 2],
        dir: [f32; 2],
        id: u32,
    ) {
        self.area(mask, o, sz, tint, anchor, dir, id, Layer::Glaze)
    }

    /// A shadow glazed over an area: the paint at each point taken down by its own shadow colour (`shade_paint`),
    /// so every colour it falls on stays itself, a step darker.
    fn shade_area(
        &mut self,
        mask: &[f32],
        o: [i32; 2],
        sz: [usize; 2],
        glaze: ([f32; 3], f32, f32),
        anchor: [f32; 2],
        dir: [f32; 2],
        id: u32,
    ) {
        self.area(
            mask,
            o,
            sz,
            glaze.0,
            anchor,
            dir,
            id,
            Layer::Shade(glaze.1, glaze.2),
        )
    }

    /// Light falling on what is painted: `mask` is how much of the light reaches each pixel (0 to 1); the paint
    /// there is lifted towards `inner` (near the light) or `outer` (at its reach), by `a` at most. See `light_on`.
    fn light_area(
        &mut self,
        mask: &[f32],
        o: [i32; 2],
        sz: [usize; 2],
        inner: [f32; 3],
        outer: [f32; 3],
        a: f32,
    ) {
        self.area(
            mask,
            o,
            sz,
            inner,
            [0.0; 2],
            [0.0, 1.0],
            0,
            Layer::Light(outer, a),
        )
    }

    fn area(
        &mut self,
        mask: &[f32],
        o: [i32; 2],
        sz: [usize; 2],
        tint: [f32; 3],
        anchor: [f32; 2],
        dir: [f32; 2],
        id: u32,
        layer: Layer,
    ) {
        let z = zoom();
        if let Some(r) = self.rec.as_mut() {
            r.use_mask(mask, o, sz);
            let (mode, mix, step, alt, a) = match layer {
                Layer::Glaze => (0, 0.0, 0.0, [0.0; 3], 0.0),
                Layer::Light(outer, a) => (1, 0.0, 0.0, outer, a),
                Layer::Shade(mix, step) => (2, mix, step, [0.0; 3], 0.0),
            };
            r.glaze_area(tint, anchor, dir, z, id, mode, mix, step, alt, a);
            return;
        }
        let [wi, hi] = self.canvas;
        for my in 0..sz[1] {
            let y = my as i32 + o[1];
            if y < 0 || y >= hi as i32 {
                continue;
            }
            for mx in 0..sz[0] {
                let x = mx as i32 + o[0];
                let m = mask[my * sz[0] + mx];
                if x < 0 || x >= wi as i32 || m <= 0.0 {
                    continue;
                }
                let (gx, gy) = (x as f32 + 0.5 - anchor[0], y as f32 + 0.5 - anchor[1]);
                let (gu, gv) = (gx * dir[1] + gy * dir[0], -gx * dir[0] + gy * dir[1]);
                let th = self.thick[y as usize * wi + x as usize];
                let c = &mut self.col[y as usize * wi + x as usize];
                match layer {
                    Layer::Light(outer, a) => *c = light_on(*c, th, m, tint, outer, a),
                    Layer::Glaze => {
                        let g = m * glaze_grain(gu, gv, z, id);
                        for k in 0..3 {
                            c[k] *= 1.0 - g * (1.0 - tint[k]);
                        }
                    }
                    Layer::Shade(mix, step) => {
                        // (its grain is the paint it falls on: a shadow moving with its caster slides over the
                        // ground's own brushwork and carries no texture of its own along)
                        let g = m * (0.82 + 0.25 * relief(th));
                        let sh = shade_paint(*c, tint, mix, step);
                        for k in 0..3 {
                            c[k] += (sh[k] - c[k]) * g;
                        }
                    }
                }
            }
        }
    }

    /// Light the paint's relief from the upper left and add the canvas weave where it is thin.
    pub fn lit(&self) -> Vec<u8> {
        self.lit_in([0, 0], self.canvas)
    }

    /// The 8-bit RGB of one rectangle of the canvas (`origin` its top left, `size` its width and height in pixels).
    /// Exactly the pixels `lit` has there, row by row, for the price of lighting only that much.
    /// Panics if the rectangle runs off the canvas.
    pub fn lit_in(&self, origin: [usize; 2], size: [usize; 2]) -> Vec<u8> {
        self.check_rectangle(origin, size);
        let mut out = vec![0u8; size[0] * size[1] * 3];
        self.light(|i| Some(self.col[i]), |_| 1.0, &mut out, 3, origin, size);
        out
    }

    fn check_rectangle(&self, origin: [usize; 2], size: [usize; 2]) {
        let [wi, hi] = self.canvas;
        assert!(
            origin[0].saturating_add(size[0]) <= wi && origin[1].saturating_add(size[1]) <= hi,
            "the rectangle runs off the canvas"
        );
    }
    fn lighting(&self, origin: [usize; 2], size: [usize; 2]) -> gpu::Lighting {
        self.check_rectangle(origin, size);
        gpu::Lighting {
            canvas: self.canvas.map(|x| x as u32),
            origin: origin.map(|x| x as u32),
            size: size.map(|x| x as u32),
            offset: self.origin.map(|x| x as u32),
            weave: self.weave,
            body: self.body,
            view: self.view,
            varnish: self.varnish,
            weave_grain: self.weave_grain.into(),
            pad0: 0,
            pad1: 0,
            pad2: 0,
        }
    }

    /// The paint laid since `keep_coverage`, lifted off the canvas as a straight-alpha RGBA layer (8 bits a
    /// channel, row by row, the canvas's size), to go over any background: its colour is the paint's own, unmixed
    /// from the canvas it was laid on, its alpha the coverage, and its relief lit as `lit` lights it. The canvas
    /// weave shows only under paint (in proportion to it), so bare canvas is fully transparent (0, 0, 0, 0); where
    /// the paint covers the canvas completely the colour is exactly `lit`'s. None unless coverage is kept. Glazes,
    /// shades and lights the scene painters lay over bare canvas are not part of the layer.
    pub fn layer_rgba(&self) -> Option<Vec<u8>> {
        self.layer_rgba_in([0, 0], self.canvas)
    }

    /// `layer_rgba` for one rectangle of the canvas (`origin` its top left, `size` its width and height, in pixels):
    /// exactly the pixels the whole layer has there, row by row, for the price of lighting only that much (the light
    /// at a pixel reads the relief a pixel or two round it, wherever the rectangle's edge is). For showing a painting
    /// as it is being painted, a little at a time. None unless coverage is kept; panics if the rectangle runs off the
    /// canvas.
    pub fn layer_rgba_in(&self, origin: [usize; 2], size: [usize; 2]) -> Option<Vec<u8>> {
        let cv = self.coverage.as_ref()?;
        let [wi, hi] = self.canvas;
        assert!(
            origin[0] + size[0] <= wi && origin[1] + size[1] <= hi,
            "the rectangle runs off the canvas"
        );
        let uniform = cv.ground.len() == 1;
        let paint = |i: usize| {
            let (a, c) = (cv.a[i], self.col[i]);
            if a <= 0.0 {
                // bare canvas: nothing to light (it stays 0, 0, 0, 0)
                return None;
            }
            if a >= 1.0 {
                return Some(c);
            }
            // the canvas is the ground mixed with the strokes' paint by their coverage: unmix it
            let g = cv.ground[if uniform { 0 } else { i }];
            Some(std::array::from_fn(|k| {
                (g[k] + (c[k] - g[k]) / a).clamp(0.0, 1.0)
            }))
        };
        let mut out = vec![0u8; size[0] * size[1] * 4];
        if out.is_empty() {
            return Some(out);
        }
        self.light(paint, |i| cv.a[i], &mut out, 4, origin, size);
        for (r, row) in out.chunks_exact_mut(size[0] * 4).enumerate() {
            let at = (origin[1] + r) * wi + origin[0];
            for (px, a) in row
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(&cv.a[at..at + size[0]])
            {
                px[3] = (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
        Some(out)
    }

    /// `lit` for any colours, over one rectangle of the canvas (`origin`, `size`): lights `col(i)` (`i` the pixel's
    /// place on the whole canvas) with the relief of the paint, its canvas weave scaled by `under(i)`, into the first
    /// three channels of each `stride` bytes of `out`, the rectangle row by row (a pixel whose colour is None is left
    /// alone). A pixel is lit the same whatever rectangle it is lit in.
    fn light(
        &self,
        col: impl Fn(usize) -> Option<[f32; 3]> + Sync,
        under: impl Fn(usize) -> f32 + Sync,
        out: &mut [u8],
        stride: usize,
        origin: [usize; 2],
        size: [usize; 2],
    ) {
        let [wi, hi] = self.canvas;
        let ([x0, y0], [x1, y1]) = (origin, [origin[0] + size[0], origin[1] + size[1]]);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let at = |x: usize, y: usize| ((y - y0) * size[0] + x - x0) * stride;
        if WATER.load(Ordering::Relaxed) {
            // watercolour alone has no relief to light: the paper, with the kit's grain
            let mut s: u64 = 5;
            let mut rnd = || {
                s = (s * 16807) % 2_147_483_647;
                s as f32 / 2_147_483_647.0
            };
            for i in 0..(y1 - 1) * wi + x1 {
                // (the grain is drawn for every pixel, so it stays where it is whatever is painted)
                let g = if rnd() < 0.55 {
                    1.0 - rnd() * rnd() * 34.0 / 255.0
                } else {
                    1.0
                };
                let (x, y) = (i % wi, i / wi);
                if x < x0 || x >= x1 || y < y0 {
                    continue;
                }
                let Some(c) = col(i) else {
                    continue;
                };
                for k in 0..3 {
                    out[at(x, y) + k] = ((c[k] * g).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            }
            return;
        }
        let l = {
            let v = [-0.52f32, -0.62, 0.59];
            let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            [v[0] / n, v[1] / n, v[2] / n]
        };
        let hv = {
            let v = [l[0], l[1], l[2] + 1.0];
            let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            [v[0] / n, v[1] / n, v[2] / n]
        };
        // The relief the light reads, a pixel round the rectangle, worked out once per pixel: wet paint settles, so
        // the paint's thickness is softened a little, and the canvas's weave shows through it. Past the canvas's edge
        // the weave runs on and the paint is the edge's.
        let ([hx0, hy0], [hx1, hy1]) = (
            [x0.saturating_sub(1), y0.saturating_sub(1)],
            [x1 + 1, y1 + 1],
        );
        let hw = hx1 - hx0;
        // the thread lattice is a column's sine times a row's
        let lattice = |v: usize| (v as f32 * 1.55).sin();
        let columns: Vec<f32> = if self.weave_grain {
            Vec::new()
        } else {
            (hx0..hx1).map(|x| lattice(x + self.origin[0])).collect()
        };
        let mut relief = vec![0.0f32; hw * (hy1 - hy0)];
        use rayon::prelude::*;
        relief
            .par_chunks_mut(hw)
            .enumerate()
            .for_each(|(row, values)| {
                let y = hy0 + row;
                let yf = (y + self.origin[1]) as f32;
                let across = if self.weave_grain {
                    0.0
                } else {
                    lattice(y + self.origin[1])
                };
                let yc = y.min(hi - 1);
                for (i, (x, value)) in (hx0..hx1).zip(values).enumerate() {
                    let weave = if self.weave_grain {
                        self.weave
                            * GRAIN_LIGHT
                            * (2.0 * grain((x + self.origin[0]) as f32, yf) - 1.0)
                    } else {
                        // fast_photo.rs keeps this thread lattice so photos stay byte-identical.
                        self.weave * (columns[i] * across)
                    };
                    let xc = x.min(wi - 1);
                    let mut acc = 0.0;
                    for dy in -1i32..=1 {
                        for dx in -1i32..=1 {
                            acc += self.thick[(yc as i32 + dy).clamp(0, hi as i32 - 1) as usize
                                * wi
                                + (xc as i32 + dx).clamp(0, wi as i32 - 1) as usize];
                        }
                    }
                    let t = acc / 9.0;
                    *value = t + weave * (1.0 - t).clamp(0.15, 1.0) * under(yc * wi + xc);
                }
            });
        let hgt = |x: usize, y: usize| relief[(y - hy0) * hw + x - hx0];
        out.par_chunks_mut(size[0] * stride)
            .enumerate()
            .for_each(|(row, out)| {
                let y = y0 + row;
                for x in x0..x1 {
                    let Some(c) = col(y * wi + x) else {
                        continue;
                    };
                    let gx =
                        (hgt(x + 1, y) - hgt(x.saturating_sub(1), y)) * 1.9 * self.body * self.view;
                    let gy =
                        (hgt(x, y + 1) - hgt(x, y.saturating_sub(1))) * 1.9 * self.body * self.view;
                    let inv = 1.0 / (gx * gx + gy * gy + 1.0).sqrt();
                    let n = [-gx * inv, -gy * inv, inv];
                    let diff = (n[0] * l[0] + n[1] * l[1] + n[2] * l[2]) / l[2];
                    let spec = (n[0] * hv[0] + n[1] * hv[1] + n[2] * hv[2])
                        .max(0.0)
                        .powf(26.0)
                        - hv[2].powf(26.0);
                    let shade = 0.74 + 0.26 * diff;
                    // a little richer, as varnished paint is
                    let grey = 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
                    for k in 0..3 {
                        let v = (grey + (c[k] - grey) * self.varnish) * shade
                            + spec.max(0.0) * 0.30 * self.body;
                        out[(x - x0) * stride + k] = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    }
                }
            });
    }
}

/// What the painter knows about the scene beyond its shapes: where the light comes from and what is being looked at.
#[derive(Clone, Copy, Debug)]
struct Scene {
    /// The light the frame is seen in.
    l: Light,
    focus: [f32; 2],
    reach: f32,
}
thread_local! {
    /// The camera's zoom on the shape being painted. STEADINESS under a zoom: a shape's brushwork is planned at the
    /// size the shape has in the film's world and then seen through the camera, like a painting being moved
    /// towards. Brush size, bristle count, stroke spacing and every wobble scale together, so nothing re-plans as
    /// the camera moves in.
    static ZOOM: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
    static PREMIX: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
    static FADE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
    /// DEPTH v2: the band of the shape being painted, and the frame's atmospheric veil hue (its own early sky).
    static BAND: std::cell::Cell<Band> = const { std::cell::Cell::new(Band::Mid) };
    static VEIL: std::cell::Cell<[f32; 3]> = const { std::cell::Cell::new([0.5, 0.55, 0.65]) };
    /// How far back the shape being painted sits, as a painter treats it (see `softness`): 0 the focal subject,
    /// 1 the far distance and the sky.
    static SOFT: std::cell::Cell<f32> = const { std::cell::Cell::new(MID_SOFT) };
    /// How the shape being painted is to be treated beyond its size and place (from its role; see `Mode`).
    static MODE: std::cell::Cell<Mode> = const { std::cell::Cell::new(Mode { clean: 0.0, model: 0.0, line: 0.0 }) };
    // one frame is painted start to finish on one thread
    static SCENE: std::cell::Cell<Option<Scene>> = const { std::cell::Cell::new(None) };
    /// The frame's light (also when the scene's modelling is switched off: shadows a film draws still need it).
    static FRAME_LIGHT: std::cell::Cell<Option<Light>> = const { std::cell::Cell::new(None) };
}
/// How much of what is painted now is laid (1 = all of it). A painter's decisions about a shape go by its size,
/// and a size threshold crossed by a shape that grows or shrinks by a pixel would switch the treatment in one frame:
/// so near every such threshold the two treatments are cross-faded, each laid at its share (`Fade`), and a shape
/// arrives or leaves by degrees. Fades nest (they multiply).
struct Fade(f32);
impl Fade {
    fn set(k: f32) -> Fade {
        let prev = FADE.with(|f| f.get());
        FADE.with(|f| f.set(prev * k.clamp(0.0, 1.0)));
        Fade(prev)
    }
}
impl Drop for Fade {
    fn drop(&mut self) {
        FADE.with(|f| f.set(self.0));
    }
}

/// How an area layer lies on the paint (`Painting::area`).
#[derive(Clone, Copy)]
enum Layer {
    /// a transparent colour: the paint multiplied by it
    Glaze,
    /// light falling on it: the paint lifted towards the light's colour near it (`tint`) and towards this outer
    /// colour at its reach, by this much at most (`light_on`)
    Light([f32; 3], f32),
    /// a shadow: the paint taken down by its own shadow colour (`shade_paint` with this mix and step)
    Shade(f32, f32),
}

/// What a shape's role asks of its painting, each by degrees (0 to 1) so that an inferred role can cross-fade:
/// `clean`, paint that picks up nothing and is laid evenly with no band cut in round it (a light, a highlight);
/// `model`, a light source's soft modelling (lightest in its middle, a little greyer and cooler at its rim);
/// `line`, linework drawn as a shape (one pull of a fine brush, whatever its size).
#[derive(Clone, Copy, Default)]
struct Mode {
    clean: f32,
    model: f32,
    line: f32,
}
struct ModeGuard(Mode);
impl ModeGuard {
    fn set(m: Mode) -> ModeGuard {
        ModeGuard(MODE.with(|c| c.replace(m)))
    }
}
impl Drop for ModeGuard {
    fn drop(&mut self) {
        MODE.with(|c| c.set(self.0));
    }
}

/// The film's opacity for the wash being painted (1 = as is). Paint is mixed down with what it lands on by this
/// much before it is laid, as a painter mixes a thin tint on the palette instead of laying a transparent stroke.
struct Premix;
impl Premix {
    fn set(k: f32) -> Premix {
        PREMIX.with(|p| p.set(k.clamp(0.0, 1.0)));
        Premix
    }
}
impl Drop for Premix {
    fn drop(&mut self) {
        PREMIX.with(|p| p.set(1.0));
    }
}
fn trace() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var("OIL_TRACE").is_ok())
}
fn zoom() -> f32 {
    ZOOM.with(|z| z.get()).max(0.05)
}
/// the recipe painting the current shape (Mid when the spike is off — today's painting, unchanged)
fn recipe() -> Recipe {
    let b = if DEPTH.load(Ordering::Relaxed) {
        BAND.with(|d| d.get())
    } else {
        Band::Mid
    };
    STYLE[b as usize]
}
/// distance moves a colour toward the veil HUE and nowhere else: no grey, no desaturation operator — the valley
/// goes rose at sunset because the veil is rose. Chroma may compress as a consequence, never as an act.
fn towards_veil(c: [f32; 3], pull: f32) -> [f32; 3] {
    if pull <= 0.0 {
        return c;
    }
    let veil = VEIL.with(|v| v.get());
    std::array::from_fn(|k| (c[k] + (veil[k] - c[k]) * pull).clamp(0.0, 1.0))
}
/// The frame's light (a plain one outside a frame: a painting laid stroke by stroke, a photo).
fn frame_light() -> Light {
    FRAME_LIGHT
        .with(|f| f.get())
        .unwrap_or_else(|| Light::from(&PLAIN_LIGHT, None, &[]))
}
fn scene() -> Option<Scene> {
    if LIGHT.load(Ordering::Relaxed) {
        SCENE.with(|s| s.get())
    } else {
        None
    }
}
impl Scene {
    fn attention(&self, q: [f32; 2]) -> f32 {
        (-((q[0] - self.focus[0]).hypot(q[1] - self.focus[1]) / self.reach).powi(2)).exp()
    }
    /// Restraint: away from what is looked at, colour is greyed and lights and darks are drawn together, a touch
    /// cooler. Full-strength colour is kept for the centre of interest.
    fn quiet(&self, c: [f32; 3], q: [f32; 2]) -> [f32; 3] {
        let away = 1.0 - self.attention(q);
        let grey = 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        std::array::from_fn(|k| {
            // only a little: the scenery should recede, not go grey
            let v = grey + (c[k] - grey) * (1.0 - 0.10 * away);
            (0.55 + (v - 0.55) * (1.0 - 0.07 * away) + [-0.004, 0.0, 0.008][k] * away)
                .clamp(0.0, 1.0)
        })
    }
    /// The side of a form turned from the light, as a painter models it: `side` runs from -1 (turned to the light)
    /// to +1 (turned away). The form turns into shadow over a soft terminator, is darkest just past it (the core
    /// shadow) and picks up a little reflected light at its far rim; the shadow is the form's own colour mixed down
    /// with the scene's shadow pigment (see `Light::shade`, here from the shape's table `tab`), the lit side a
    /// little lighter and towards the key light's colour. (It used to switch to shadow over a narrow band and grey
    /// and darken the colour itself: a cream belly got a hard-edged grey wedge across it.)
    fn turned(&self, tab: &ShadeTable, c: [f32; 3], side: f32, form: f32) -> [f32; 3] {
        let side = side.clamp(-1.0, 1.0);
        let shadow = smooth(0.0, 0.65, side);
        let core = 0.2 * (-((side - 0.7) / 0.22).powi(2)).exp();
        let reflect = 0.3 * smooth(0.75, 1.0, side);
        let depth = (form * (0.45 * shadow + core - reflect)).clamp(0.0, 1.0);
        let lit = form * smooth(0.0, -0.9, side);
        let d = tab.at(depth);
        let key = self.l.key;
        std::array::from_fn(|k| {
            (d[k] + (c[k] * (1.0 + 0.08 * self.l.strength) * (0.9 + 0.1 * key[k]) - c[k]) * lit)
                .clamp(0.0, 1.0)
        })
    }
}

/// The light a frame is seen in, as the painter works with it (0-1 colours, canvas pixels).
#[derive(Clone, Copy, Debug)]
struct Light {
    /// Towards the key light (unit), or the key light's place.
    dir: [f32; 2],
    at: Option<[f32; 2]>,
    key: [f32; 3],
    strength: f32,
    /// How hazy the air is (how far a light's glow reaches into it).
    haze: f32,
    /// The paint shadows are mixed down with: the palette's colour nearest the ambient light's, among its darks
    /// (or a deep mix of the ambient light's colour).
    pigment: [f32; 3],
    /// The ambient light's colour (0-1): what a frame's cast shadows and the shadow sides of its forms turn towards.
    ambient: [f32; 3],
}
/// A plain light from the upper left (what every frame had before lighting could be declared).
const PLAIN_LIGHT: Lighting = Lighting {
    key_dir: [-0.64, -0.77],
    key_at: None,
    key: [255.0, 246.0, 232.0],
    strength: 0.6,
    ambient: [96.0, 104.0, 140.0],
    haze: 0.3,
};

fn lum3(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

impl Light {
    fn from(l: &Lighting, at: Option<[f32; 2]>, palette: &[Col]) -> Light {
        let c = |v: Col| {
            [
                v[0] as f32 / 255.0,
                v[1] as f32 / 255.0,
                v[2] as f32 / 255.0,
            ]
        };
        let ambient = c(l.ambient);
        let n = (l.key_dir[0].hypot(l.key_dir[1]) as f32).max(1e-6);
        let dark = |p: [f32; 3]| lum3(p) < 0.4;
        let dist = |p: [f32; 3]| {
            // nearness in hue and in value to a deep version of the ambient light
            let g = [ambient[0] * 0.55, ambient[1] * 0.55, ambient[2] * 0.55];
            (0..3).map(|k| (p[k] - g[k]).powi(2)).sum::<f32>()
        };
        let pigment = palette
            .iter()
            .map(|v| c(*v))
            .filter(|p| dark(*p))
            .min_by(|a, b| dist(*a).total_cmp(&dist(*b)))
            .unwrap_or([ambient[0] * 0.55, ambient[1] * 0.55, ambient[2] * 0.55]);
        Light {
            dir: [l.key_dir[0] as f32 / n, l.key_dir[1] as f32 / n],
            at,
            key: c(l.key),
            strength: l.strength.clamp(0.0, 1.0) as f32,
            haze: l.haze.clamp(0.0, 1.0) as f32,
            pigment,
            ambient,
        }
    }
    /// Towards the key light from `q`.
    fn towards(&self, q: [f32; 2]) -> [f32; 2] {
        match self.at {
            Some(a) => {
                let (dx, dy) = (a[0] - q[0], a[1] - q[1]);
                let l = dx.hypot(dy).max(1e-3);
                // (right at the light, any way is towards it: fade to the declared direction there)
                let k = smooth(0.0, 40.0, l);
                let v = [
                    dx / l * k + self.dir[0] * (1.0 - k),
                    dy / l * k + self.dir[1] * (1.0 - k),
                ];
                let n = v[0].hypot(v[1]).max(1e-6);
                [v[0] / n, v[1] / n]
            }
            None => self.dir,
        }
    }
    /// The colour a painter mixes for paint that looks `local` in the light, where the key light does not reach
    /// (`depth` 1, a full cast shadow) or only partly (`depth` below 1, a form turning away). Not the local colour
    /// gone towards black or grey, nor gone to mud: the local colour with a touch of the scene's shadow colour (from
    /// its palette, nearest its ambient light) worked in, taken down a value step that is as deep as the key light
    /// is strong: cool shadows under a warm light, and so on.
    fn shade(&self, local: [f32; 3], depth: f32) -> [f32; 3] {
        let depth = depth.clamp(0.0, 1.0);
        let v = lum3(local);
        if depth <= 0.0 || v <= 1e-4 {
            return local;
        }
        let target = v * (1.0 - depth * self.strength * 0.58);
        // (a little of the shadow colour, as a painter adds a touch of it to the local colour on the palette:
        // mixed as pigment, a blue into an orange goes green, which is not what a shadow on an orange looks like)
        let m: [f32; 3] =
            std::array::from_fn(|k| local[k] + (self.pigment[k] - local[k]) * 0.16 * depth);
        let l = lum3(m).max(1e-4);
        m.map(|x| (x * target / l).clamp(0.0, 1.0))
    }
    /// What a shadow glaze of `depth` does to paint that is there: `(pigment, mix, step)` for `shade_paint`. A cast
    /// shadow is glazed in the ambient light's hue at the shadow pigment's value, so it takes the colour of the light
    /// that fills it: cool under a blue sky, violet at sunset. (When the palette's only dark was grey, the old 0.16
    /// mix used that same grey whatever the ambient.)
    fn glaze_of(&self, depth: f32) -> ([f32; 3], f32, f32) {
        let depth = depth.clamp(0.0, 1.0);
        let k = lum3(self.pigment) / lum3(self.ambient).max(1e-3);
        let tint = self.ambient.map(|a| (a * k).clamp(0.0, 1.0));
        (tint, 0.40 * depth, depth * self.strength * 0.58)
    }
}

/// How much paint stands up at a point, 0 to about 0.8: the BrushWorks' own relief (its ridges, the lips at its
/// strokes' sides), which stays where the strokes are.
fn relief(th: f32) -> f32 {
    let th = th.max(0.0);
    th / (th + 0.12)
}

/// Light falling on paint `c` (thickness `th`) from a light whose reach is `f` here (0 at its edge, 1 at its
/// heart): the paint lifted towards the light, as a painter paints a moon's light on the sky: its own colour mixed
/// lighter, with a little of the light's colour. Not a gradient laid
/// over the picture: the strokes already there take the light, the ridges of their paint more and the hollows
/// between them less, so its texture is theirs, and it does not move. As the light moves, each stroke only grows
/// lighter or darker. (Value steps round the light, tried first, were themselves rings travelling with it.) The
/// paint goes towards `inner` near the light and `outer` at its reach, by `a` at most. (strokes.wgsl has the same.)
fn light_on(c: [f32; 3], th: f32, f: f32, inner: [f32; 3], outer: [f32; 3], a: f32) -> [f32; 3] {
    let tex = relief(th);
    // (the ridges catch it and the hollows between strokes stay darker; strokes nearer the light take a lighter
    // value, broken by their own relief)
    let g = (a * f * (0.45 + 1.1 * tex)).clamp(0.0, 1.0);
    // What a painter mixes for paint in the light: its own colour, lighter, with a little of the light's colour
    // worked in. (The paint used to be taken straight towards the light's colour: an orange sun over a dark green
    // leaf went through grey-brown on the way, and a few glows over it read as mud.)
    let lifted = lift(c, 0.55);
    std::array::from_fn(|i| {
        let light = outer[i] + (inner[i] - outer[i]) * f;
        let target = lifted[i] + (light - lifted[i]) * 0.35;
        c[i] + (target - c[i]) * g
    })
}

/// Paint `c` mixed lighter by `k` (0 to 1 of the way to white in value) without losing its hue: what a painter
/// mixes for the same colour in more light (strokes.wgsl has the same).
fn lift(c: [f32; 3], k: f32) -> [f32; 3] {
    let v = lum3(c);
    let v2 = v + (1.0 - v) * k;
    c.map(|x| (x * v2 / v.max(0.02)).clamp(0.0, 1.0))
}

/// The colour a painter mixes for a material lit from behind (a leaf against the sun, a wing, a petal), `k` of the
/// way (0 to 1): its own colour lighter, richer and warmer, as light passing through it is (a backlit green goes a
/// glowing yellow-green, never towards the light's colour laid on top).
fn backlit(c: [f32; 3], k: f32) -> [f32; 3] {
    let v = lum3(c);
    let v2 = v + (0.88 - v).max(0.0) * 0.6;
    let lit: [f32; 3] =
        std::array::from_fn(|i| (v2 + (c[i] - v) * 1.6 + [0.07, 0.04, -0.07][i]).clamp(0.0, 1.0));
    std::array::from_fn(|i| c[i] + (lit[i] - c[i]) * k.clamp(0.0, 1.0))
}

/// A shadow glazed over paint `c`: a touch (`mix`) of the shadow colour `pig` worked in, and its value taken down by
/// `step` (the same as `Light::shade`, here for whatever paint is at a pixel; strokes.wgsl has the same).
fn shade_paint(c: [f32; 3], pig: [f32; 3], mix: f32, step: f32) -> [f32; 3] {
    let v = lum3(c);
    let m: [f32; 3] = std::array::from_fn(|k| c[k] + (pig[k] - c[k]) * mix);
    let l = lum3(m).max(1e-4);
    m.map(|x| (x * v * (1.0 - step) / l).clamp(0.0, 1.0))
}

/// `Light::shade` for one local colour at nine depths, interpolated (a form's every stroke needs it).
struct ShadeTable([[f32; 3]; 9]);
impl ShadeTable {
    fn new(l: &Light, local: [f32; 3]) -> ShadeTable {
        ShadeTable(std::array::from_fn(|i| l.shade(local, i as f32 / 8.0)))
    }
    fn at(&self, depth: f32) -> [f32; 3] {
        let x = depth.clamp(0.0, 1.0) * 8.0;
        let i = (x.floor() as usize).min(7);
        let f = x - i as f32;
        std::array::from_fn(|k| self.0[i][k] + (self.0[i + 1][k] - self.0[i][k]) * f)
    }
}

/// The light on one shape of a frame, as the frame's painter lit it: what a colour laid on that shape at a point
/// would be (its form turning from the key light, its plane, its light edge and reflected light, its temperature),
/// after the frame's own treatment of a colour there (quieter away from the focus, towards the veil with distance).
/// Handed to an observer with the item it painted (see [`PaintObserver::after_lit`]).
#[derive(Clone, Debug)]
pub struct FormLight {
    scene: Option<Scene>,
    c: [f32; 2],
    small: f32,
    thick: f32,
    z: f32,
    form: f32,
    plane_k: f32,
    form_k: f32,
    plane: Option<(f32, f32, f32, f32, f32)>,
    seed: u32,
    pts: Vec<[f32; 2]>,
    /// The item's centre for attention, the frame's veil colour and the band's pull towards it.
    pre: Option<([f32; 2], [f32; 3], f32)>,
}

impl FormLight {
    /// `col` (0-1) laid on this shape at `q` (canvas pixels), as the frame would paint it there.
    pub fn lit(&self, col: [f32; 3], q: [f32; 2]) -> [f32; 3] {
        let col = if let Some((centre, veil, pull)) = self.pre {
            let c = self.scene.map_or(col, |sc| sc.quiet(col, centre));
            if pull <= 0.0 {
                c
            } else {
                std::array::from_fn(|k| (c[k] + (veil[k] - c[k]) * pull).clamp(0.0, 1.0))
            }
        } else {
            col
        };
        let tab = self
            .scene
            .filter(|_| self.form > 0.0)
            .map(|sc| ShadeTable::new(&sc.l, col));
        self.lit_with(tab.as_ref(), col, q)
    }

    fn lit_with(&self, tab: Option<&ShadeTable>, col: [f32; 3], q: [f32; 2]) -> [f32; 3] {
        let Some(sc) = self.scene else {
            return col;
        };
        let Self {
            c,
            small,
            thick,
            z,
            form,
            plane_k,
            form_k,
            plane,
            seed,
            ref pts,
            ..
        } = *self;
        let lt = sc.l.towards(c);
        let across = ((q[0] - c[0]) * -lt[0] + (q[1] - c[1]) * -lt[1]) / (small * 0.5).max(1.0);
        let mut out = match tab {
            Some(tab) => sc.turned(tab, col, across, form),
            None => col,
        };
        if let Some((a0, a1, top, bottom, skyish)) = plane {
            // Lighter, and warmer in the key light's own colour, towards the light; value and warmth wander at the
            // scale of the plane, not the stroke; a sky lightens towards its horizon. (Pushed towards "warm", a moonlit
            // blue sky went purple: the light's own colour is the direction.)
            let d = (q[0] - c[0]) * lt[0] + (q[1] - c[1]) * lt[1];
            let s = (2.0 * (d - a0) / (a1 - a0).max(1.0) - 1.0).clamp(-1.0, 1.0);
            let ext = (a1 - a0).max(thick);
            let n1 = noise(
                (q[0] - c[0]) / (0.45 * ext),
                (q[1] - c[1]) / (0.45 * ext),
                seed ^ 0x9A4E,
            ) - 0.5;
            let n2 = noise(
                (q[0] - c[0]) / (0.45 * ext),
                (q[1] - c[1]) / (0.45 * ext),
                seed ^ 0x9A4F,
            ) - 0.5;
            let st = sc.l.strength;
            let v = ((q[1] - top) / (bottom - top).max(1.0)).clamp(0.0, 1.0);
            let horizon = skyish * v * v;
            let lit = shifted(
                out,
                1.0 + plane_k * (0.12 * st * s + 0.12 * n1) + 0.15 * plane_k * horizon,
                plane_k * 0.45 * n2,
            );
            let to_key = (0.3 * st * smooth(0.0, 1.0, s) + 0.15 * horizon) * plane_k;
            out = std::array::from_fn(|i| {
                (lit[i] + (lit[i] * (0.8 + 0.4 * sc.l.key[i]) - lit[i]) * to_key).clamp(0.0, 1.0)
            });
        }
        if form_k > 0.0 {
            // A light edge where the contour faces the light, and the light reflected into the shadow side near the
            // contour (from what the form stands on and in): by value and the key's temperature, keeping the local
            // colour. (Mixed with the key's colour, an orange owl went green under moonlight.)
            let rim = 1.0
                - smooth(
                    0.0,
                    0.32,
                    signed_depth(pts, q, thick) / (thick * 0.5).max(1.0),
                );
            let r = (q[0] - c[0]).hypot(q[1] - c[1]).max(1e-3);
            let facing = ((q[0] - c[0]) * lt[0] + (q[1] - c[1]) * lt[1]) / r;
            let edge = form_k * rim * smooth(0.15, 0.85, facing);
            let bounce = form_k * rim * smooth(0.25, 0.9, -facing);
            let key = sc.l.key;
            let lifted = shifted(out, 1.0 + 0.6 * sc.l.strength, 6.0 * (key[0] - key[2]));
            let warm = shifted(out, 1.22, 0.8);
            out = std::array::from_fn(|i| {
                out[i] + (lifted[i] - out[i]) * edge + (warm[i] - out[i]) * 0.7 * bounce
            });
            // And it turns in temperature: its lit side towards the key light's hue, its shadow side towards the
            // ambient light's, each scaled to the paint's own value within the RGB range. Darks keep their colour.
            // (As per-channel factors, a sunset haystack's shadow side went pink and near-black boats electric blue.)
            // A small form, far off or a sliver, is one note of colour: it does not turn (a distant boat's shadow
            // side went violet).
            let v = lum3(out);
            let at_value = |h: [f32; 3]| {
                let k = v / lum3(h).max(1e-3);
                h.map(|x| (x * k).clamp(0.0, 1.0))
            };
            let (key_hue, ambient_hue) = (at_value(sc.l.key), at_value(sc.l.ambient));
            let side = (form_k * across).clamp(-1.0, 1.0);
            let t = 0.45 * smooth(0.12, 0.35, v) * smooth(30.0 * z, 90.0 * z, thick);
            let (lit, shade) = (
                0.5 * t * smooth(0.0, -0.8, side),
                t * smooth(0.0, 0.8, side),
            );
            out = std::array::from_fn(|i| {
                out[i] + (key_hue[i] - out[i]) * lit + (ambient_hue[i] - out[i]) * shade
            });
        }
        out
    }
}

/// The painter's palette. The film's colours are cool and even; a painter would warm them, deepen them and let the
/// strong ones sing: more chroma, a tilt towards warm, darks pulled down a little.
fn palette(c: [f32; 3]) -> [f32; 3] {
    let grey = 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    let chroma = 1.0 + RICH * 0.34;
    let deep = grey.powf(1.0 + RICH * 0.18) / grey.max(1e-4);
    std::array::from_fn(|k| {
        ((grey + (c[k] - grey) * chroma) * deep * (1.0 + RICH * [0.07, 0.015, -0.085][k]))
            .clamp(0.0, 1.0)
    })
}
/// How far the palette is pushed (0 = the film's own colours).
const RICH: f32 = 0.0;

fn rgb01(c: Col) -> [f32; 3] {
    let c = [
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
    ];
    if WATER.load(Ordering::Relaxed) {
        c
    } else {
        palette(c)
    }
}
fn shifted(c: [f32; 3], k: f32, warm: f32) -> [f32; 3] {
    [
        (c[0] * k + warm * 0.04).clamp(0.0, 1.0),
        (c[1] * k).clamp(0.0, 1.0),
        (c[2] * k - warm * 0.04).clamp(0.0, 1.0),
    ]
}

/// A shape's soft coverage over its bounding box, grown a little so strokes may cross its edge.
fn shape_mask(pts: &[[f32; 2]], grow: f32) -> Option<(Vec<f32>, [i32; 2], [usize; 2])> {
    shape_mask_with(pts, grow, None)
}

/// As `shape_mask`, with lost and found edges: `lost(i)` says, for the canvas pixel `i` just outside the shape,
/// how far the shape's edge is lost there (0 found: the strokes stop crisply at the edge; 1 lost: they run on
/// past it, over the grown margin, into the paint of the same value beyond).
fn shape_mask_with(
    pts: &[[f32; 2]],
    grow: f32,
    lost: Option<&dyn Fn(usize) -> f32>,
) -> Option<(Vec<f32>, [i32; 2], [usize; 2])> {
    let (mut m, o, sz) = blurred_cover(pts, grow)?;
    match lost {
        None => {
            for v in &mut m {
                *v = smooth(0.22, 0.5, *v);
            }
        }
        Some(lost) => {
            for y in 0..sz[1] {
                for x in 0..sz[0] {
                    let v = &mut m[y * sz[0] + x];
                    // (inside the shape the blurred coverage is at least one half: only the margin is judged)
                    if *v > 0.0 && *v < 0.5 {
                        let l = lost((y + o[1] as usize) * WI + x + o[0] as usize);
                        *v = smooth(0.44 - 0.3 * l, 0.5, *v);
                    } else {
                        *v = smooth(0.22, 0.5, *v);
                    }
                }
            }
        }
    }
    Some((m, o, sz))
}

/// A shape's coverage over its bounding box (grown by `grow` and a little), blurred twice with a box `grow` wide:
/// one half on its outline, rising inside and falling outside over about `grow`.
fn blurred_cover(pts: &[[f32; 2]], grow: f32) -> Option<(Vec<f32>, [i32; 2], [usize; 2])> {
    let pad = grow.ceil() as i32 + 2;
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    // The box is rasterised and blurred a blur's reach past the canvas edge, then cut back to the canvas. (It used
    // to stop at the canvas edge, and the blurs, averaging only the samples inside the box, took what lay beyond
    // the edge to be the average of what lay inside: a shape cut by the frame swelled into a lobe and a pinched
    // neck along the edge, which slid as the shape moved. Beyond the reach nothing affects the canvas, so a shape
    // thousands of pixels off screen costs no more than before.)
    let r = (grow.max(1.0)) as usize;
    let reach = 2 * r as i32 + 2;
    let o = [
        (lo[0].floor() as i32 - pad).max(-reach),
        (lo[1].floor() as i32 - pad).max(-reach),
    ];
    let e = [
        (hi[0].ceil() as i32 + pad).min(WI as i32 + reach),
        (hi[1].ceil() as i32 + pad).min(HI as i32 + reach),
    ];
    let (co, ce) = (
        [o[0].max(0), o[1].max(0)],
        [e[0].min(WI as i32), e[1].min(HI as i32)],
    );
    if ce[0] <= co[0] || ce[1] <= co[1] {
        return None;
    }
    let sz = [(e[0] - o[0]) as usize, (e[1] - o[1]) as usize];
    let mut m = vec![0.0f32; sz[0] * sz[1]];
    let n = pts.len();
    let mut xs: Vec<f32> = vec![];
    for y in 0..sz[1] {
        let py = (y as i32 + o[1]) as f32 + 0.5;
        xs.clear();
        for i in 0..n {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            if (a[1] > py) != (b[1] > py) {
                xs.push(a[0] + (py - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks(2) {
            if let [a, b] = pair {
                let (xa, xb) = (
                    ((*a - o[0] as f32).round() as i32).clamp(0, sz[0] as i32),
                    ((*b - o[0] as f32).round() as i32).clamp(0, sz[0] as i32),
                );
                for x in xa..xb {
                    m[y * sz[0] + x as usize] = 1.0;
                }
            }
        }
    }
    // soften and grow: two box blurs, then a threshold below one half
    let mut tmp = vec![0.0f32; m.len()];
    for _ in 0..2 {
        for y in 0..sz[1] {
            let row = &m[y * sz[0]..(y + 1) * sz[0]];
            let mut acc = 0.0;
            let mut cnt = 0usize;
            for x in 0..sz[0].min(r) {
                acc += row[x];
                cnt += 1;
            }
            for x in 0..sz[0] {
                if x + r < sz[0] {
                    acc += row[x + r];
                    cnt += 1;
                }
                if x > r {
                    acc -= row[x - r - 1];
                    cnt -= 1;
                }
                tmp[y * sz[0] + x] = acc / cnt.max(1) as f32;
            }
        }
        // (every column's running sum advanced row by row, side by side: the same additions per column, in the
        // same order, as walking each column alone, but along memory instead of across it)
        let mut acc = vec![0.0f32; sz[0]];
        let mut cnt = 0usize;
        for y in 0..sz[1].min(r) {
            for x in 0..sz[0] {
                acc[x] += tmp[y * sz[0] + x];
            }
            cnt += 1;
        }
        for y in 0..sz[1] {
            if y + r < sz[1] {
                for x in 0..sz[0] {
                    acc[x] += tmp[(y + r) * sz[0] + x];
                }
                cnt += 1;
            }
            if y > r {
                for x in 0..sz[0] {
                    acc[x] -= tmp[(y - r - 1) * sz[0] + x];
                }
                cnt -= 1;
            }
            let d = cnt.max(1) as f32;
            for x in 0..sz[0] {
                m[y * sz[0] + x] = acc[x] / d;
            }
        }
    }
    // cut back to the canvas
    let csz = [(ce[0] - co[0]) as usize, (ce[1] - co[1]) as usize];
    let (dx, dy) = ((co[0] - o[0]) as usize, (co[1] - o[1]) as usize);
    let mut out = Vec::with_capacity(csz[0] * csz[1]);
    for y in 0..csz[1] {
        out.extend_from_slice(&m[(y + dy) * sz[0] + dx..(y + dy) * sz[0] + dx + csz[0]]);
    }
    Some((out, co, csz))
}

#[allow(clippy::too_many_arguments)]
/// The strokes a shape is laid with: (slot centre, stroke id, how much of it is laid 0..1). `c` is the shape's
/// centroid, `lo`/`hi` its bounding box clipped to the canvas, `base` the BrushWorks' direction.
/// `long` (1 or more) stretches the lattice along the brushwork, for strokes that many times longer.
fn plan_slots(
    pts: &[[f32; 2]],
    c: [f32; 2],
    lo: [f32; 2],
    hi: [f32; 2],
    width: f32,
    base: f32,
    seed: u32,
    long: f32,
) -> Vec<([f32; 2], u32, f32)> {
    let vis = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let mid = c;
    let (step_u, step_v) = (width * 1.35 * long, width * 0.42);
    let (sn, cs) = base.sin_cos();
    // a stroke reaches up to about 4.3 brush widths (times `long`) from its slot: every slot that could touch the
    // visible part is visited and kept, so none appears or disappears as the canvas edge slides along the shape
    let reach = 4.5 * width * long;
    let rad = (hi[0] - lo[0]).hypot(hi[1] - lo[1]) / 2.0 + reach;
    let (du, dv) = (
        (vis[0] - c[0]) * cs + (vis[1] - c[1]) * sn,
        -(vis[0] - c[0]) * sn + (vis[1] - c[1]) * cs,
    );
    let (cu, cv) = ((du / step_u).round() as i32, (dv / step_v).round() as i32);
    let (nu, nv) = (
        (rad / step_u).ceil() as i32 + 1,
        (rad / step_v).ceil() as i32 + 1,
    );
    // How far inside the shape a slot's centre is decides how much of the stroke is laid, smoothly. (A hard
    // in/out test on the rasterised mask let a stroke whose centre sat on the edge appear and vanish from one
    // frame to the next as the shape or camera moved a fraction of a pixel; with strokes several brush-widths
    // long, that was the "few strokes that flicker while most are perfect".) Strokes are clipped by the mask
    // anyway, so a slot just outside the edge only contributes the part of it that lands inside.
    let (fade_out, fade_in) = (-0.45 * width, 0.15 * width);
    let mut spots: Vec<([f32; 2], u32, f32)> = vec![];
    for iu in cu - nu..=cu + nu {
        for iv in cv - nv..=cv + nv {
            let id = seed.wrapping_mul(31).wrapping_add((iu * 4001 + iv) as u32);
            let (u, v) = (
                (iu as f32 + hf(id, 1) - 0.5) * step_u,
                (iv as f32 + hf(id, 2) - 0.5) * step_v,
            );
            let q = [mid[0] + u * cs - v * sn, mid[1] + u * sn + v * cs];
            if q[0] < lo[0] - reach
                || q[1] < lo[1] - reach
                || q[0] > hi[0] + reach
                || q[1] > hi[1] + reach
            {
                continue;
            }
            let d = signed_depth(pts, q, fade_in);
            if d <= fade_out {
                continue;
            }
            let e = smooth(fade_out, fade_in, d);
            if e <= 0.002 {
                continue;
            }
            spots.push((q, id, e));
        }
    }
    spots
}

/// The nearest distance from `q` to the outline, and the outline's direction there (a line, so modulo pi), blended
/// over the edges that are nearly as close.
fn edge_dir(pts: &[[f32; 2]], q: [f32; 2], width: f32) -> (f32, f32) {
    let mut ds: Vec<(f32, f32)> = Vec::with_capacity(pts.len());
    let mut near = f32::MAX;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let ab = [b[0] - a[0], b[1] - a[1]];
        if ab[0].abs() + ab[1].abs() < 1e-3 {
            continue;
        }
        let t = (((q[0] - a[0]) * ab[0] + (q[1] - a[1]) * ab[1])
            / (ab[0] * ab[0] + ab[1] * ab[1]).max(1e-6))
        .clamp(0.0, 1.0);
        let d = (q[0] - a[0] - ab[0] * t).hypot(q[1] - a[1] - ab[1] * t);
        near = near.min(d);
        ds.push((d, ab[1].atan2(ab[0])));
    }
    let along = {
        let sigma = (0.5 * width).max(1.0);
        let (mut sx, mut sy) = (0.0f32, 0.0f32);
        for (d, th) in &ds {
            let w = (-((d - near) / sigma).powi(2)).exp();
            sx += w * (2.0 * th).cos();
            sy += w * (2.0 * th).sin();
        }
        0.5 * sy.atan2(sx)
    };
    (near, along)
}

/// How far `q` lies inside the polygon (negative outside), in pixels; exact within `cap` of the edge, and `cap`
/// anywhere deeper (the caller only needs the band near the edge).
fn signed_depth(pts: &[[f32; 2]], q: [f32; 2], cap: f32) -> f32 {
    let mut near = f32::MAX;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let ab = [b[0] - a[0], b[1] - a[1]];
        let t = (((q[0] - a[0]) * ab[0] + (q[1] - a[1]) * ab[1])
            / (ab[0] * ab[0] + ab[1] * ab[1]).max(1e-6))
        .clamp(0.0, 1.0);
        near = near.min((q[0] - a[0] - ab[0] * t).hypot(q[1] - a[1] - ab[1] * t));
    }
    if in_poly(pts, q) {
        near.min(cap)
    } else {
        -near
    }
}

/// The plain picture's colour around (x, y), averaged over a little patch of radius `r`: what a brush landing
/// there picks up, and what a translucent stroke is mixed down with. A single pixel would flip between two colours
/// whenever an edge in the plain picture moved across it by a fraction of a pixel, changing the whole stroke's
/// colour from one frame to the next. Off the canvas it is what lies at the canvas's edge nearest the point.
/// (It used to slide to the stroke's own colour there: a translucent stroke starting off the frame was then mixed
/// down with itself, laid at full strength, and a faint band cut by the frame grew a bright white tip, coming and
/// going as the band moved across the edge.)
fn flat_under(flat: &[[f32; 3]], x: f32, y: f32, r: f32) -> [f32; 3] {
    flat_under_sized(|i| flat[i], x, y, r, [WI, HI])
}
/// `flat_under` on a canvas of any size, the plain picture read pixel by pixel.
fn flat_under_sized(
    flat: impl Fn(usize) -> [f32; 3],
    x: f32,
    y: f32,
    r: f32,
    [width, height]: [usize; 2],
) -> [f32; 3] {
    let r = r.clamp(1.0, height as f32 * 0.45);
    let bil = |x: f32, y: f32| -> [f32; 3] {
        let (x, y) = (
            x.clamp(0.0, width as f32 - 1.001),
            y.clamp(0.0, height as f32 - 1.001),
        );
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let (a, b, c, d) = (
            flat(y0 * width + x0),
            flat(y0 * width + x0 + 1),
            flat((y0 + 1) * width + x0),
            flat((y0 + 1) * width + x0 + 1),
        );
        std::array::from_fn(|k| {
            (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy
        })
    };
    // (the patch is moved in onto the canvas as a whole, so it never straddles the edge)
    let (x, y) = (
        x.clamp(r, width as f32 - 1.0 - r),
        y.clamp(r, height as f32 - 1.0 - r),
    );
    let mut sum = [0.0f32; 3];
    for j in -1..=1 {
        for i in -1..=1 {
            let q = bil(x + i as f32 * r, y + j as f32 * r);
            for k in 0..3 {
                sum[k] += q[k] / 9.0;
            }
        }
    }
    sum
}

/// Mix the paint a bristle lays with the open paint it touches, by their absorption and scattering.
fn km_mix(a: [f32; 3], b: [f32; 3], m: f32) -> [f32; 3] {
    let ka = brushworks_kit::spectral::ks(a.map(f64::from));
    let kb = brushworks_kit::spectral::ks(b.map(f64::from));
    let m = f64::from(m);
    let mixed = std::array::from_fn(|band| ka[band] * (1.0 - m) + kb[band] * m);
    brushworks_kit::spectral::colour(&mixed)
        .0
        .map(|v| (v as f32).clamp(0.0, 1.0))
}

/// How much of the plain picture around (x, y) is paint (not the bare ground), over the same patch `flat_under`
/// averages.
fn wet_under(wet: &[f32], x: f32, y: f32, r: f32) -> f32 {
    let r = r.max(1.0);
    let at = |x: f32, y: f32| -> f32 {
        let (x, y) = (x.clamp(0.0, WI as f32 - 1.0), y.clamp(0.0, HI as f32 - 1.0));
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(WI - 1), (y0 + 1).min(HI - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        (wet[y0 * WI + x0] * (1.0 - fx) + wet[y0 * WI + x1] * fx) * (1.0 - fy)
            + (wet[y1 * WI + x0] * (1.0 - fx) + wet[y1 * WI + x1] * fx) * fy
    };
    let mut sum = 0.0;
    for j in -1..=1 {
        for i in -1..=1 {
            sum += at(x + i as f32 * r, y + j as f32 * r) / 9.0;
        }
    }
    sum
}

/// Two paints mixed as pigments (Kubelka-Munk): `f` of `b` worked into `a`.
fn pigment_mix(a: [f32; 3], b: [f32; 3], f: f32) -> [f32; 3] {
    if f <= 0.0 {
        return a;
    }
    let d = |c: [f32; 3]| [c[0] as f64, c[1] as f64, c[2] as f64];
    let (ka, kb) = (
        brushworks_kit::spectral::ks(d(a)),
        brushworks_kit::spectral::ks(d(b)),
    );
    let f = f.min(1.0) as f64;
    let mixed: [f64; 38] = std::array::from_fn(|i| ka[i] * (1.0 - f) + kb[i] * f);
    let rgb = brushworks_kit::spectral::colour(&mixed).0;
    [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32]
}

/// How different two paints look, as a painter judging an edge does: mostly by value, partly by hue.
fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    let hue = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    (lum(a) - lum(b)).abs() + 0.35 * hue
}

/// A shape's breadth, as a painter sizing a brush judges it: the widest part of it, the largest circle that fits
/// inside (found on a grid over its box and refined), never less than its mean breadth (its area over half its
/// outline's length, a strip's width), never more than its bounding box's short side. A thin twig lying on the
/// slant is thin; a crescent is as broad as its belly, not its hair-thin horns.
fn thickness(pts: &[[f32; 2]]) -> f32 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    let (mut area, mut perim) = (0.0f32, 0.0f32);
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        for k in 0..2 {
            lo[k] = lo[k].min(a[k]);
            hi[k] = hi[k].max(a[k]);
        }
        area += a[0] * b[1] - b[0] * a[1];
        perim += (b[0] - a[0]).hypot(b[1] - a[1]);
    }
    let small = (hi[0] - lo[0]).min(hi[1] - lo[1]);
    let mean = area.abs() / perim.max(1e-3);
    // (the grid hangs on the shape's own box, so a shape that only moves keeps exactly its breadth)
    const G: usize = 12;
    let mut best = (0.0f32, [0.0f32; 2]);
    for j in 0..G {
        for i in 0..G {
            let q = [
                lo[0] + (i as f32 + 0.5) / G as f32 * (hi[0] - lo[0]),
                lo[1] + (j as f32 + 0.5) / G as f32 * (hi[1] - lo[1]),
            ];
            let d = signed_depth(pts, q, f32::MAX);
            if d > best.0 {
                best = (d, q);
            }
        }
    }
    if best.0 > 0.0 {
        let mut step = [
            (hi[0] - lo[0]) / G as f32 * 0.5,
            (hi[1] - lo[1]) / G as f32 * 0.5,
        ];
        for _ in 0..8 {
            let from = best;
            for (dx, dy) in [
                (1.0f32, 0.0f32),
                (-1.0, 0.0),
                (0.0, 1.0),
                (0.0, -1.0),
                (0.7, 0.7),
                (-0.7, 0.7),
                (0.7, -0.7),
                (-0.7, -0.7),
            ] {
                let q = [from.1[0] + dx * step[0], from.1[1] + dy * step[1]];
                let d = signed_depth(pts, q, f32::MAX);
                if d > best.0 {
                    best = (d, q);
                }
            }
            step = [step[0] * 0.5, step[1] * 0.5];
        }
    }
    small.min(mean.max(2.0 * best.0))
}

/// Whether a shape covers the whole canvas (a full-frame overlay): the canvas's corners are inside it and none of
/// its outline runs through the canvas.
fn covers_canvas(pts: &[[f32; 2]]) -> bool {
    let (w, h) = (WI as f32, HI as f32);
    let corners = [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]];
    if pts.len() < 3 || !corners.iter().all(|&q| in_poly(pts, q)) {
        return false;
    }
    (0..pts.len()).all(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        (0..=16).all(|k| {
            let t = k as f32 / 16.0;
            let q = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            q[0] <= 0.5 || q[1] <= 0.5 || q[0] >= w - 0.5 || q[1] >= h - 0.5
        })
    })
}

/// A full-frame veil of colour `c` at strength `k` over the painting as it stands. The paint's relief sinks under
/// it in proportion, so at full strength the frame is the colour alone.
fn glaze(p: &mut Painting, c: [f32; 3], k: f32) {
    let k = k.clamp(0.0, 1.0);
    if k <= 0.0 {
        return;
    }
    if let Some(r) = p.rec.as_mut() {
        // GPU: the canvas is glazed there, in order with the strokes; the plain picture stays here
        r.glaze(c, k);
        for i in 0..WI * HI {
            if !p.visible_at(i % WI, i / WI) {
                continue;
            }
            for q in 0..3 {
                p.flat[i][q] += (c[q] - p.flat[i][q]) * k;
            }
            p.wet[i] += (p.dynamics.wetness - p.wet[i]) * k;
        }
        return;
    }
    for i in 0..WI * HI {
        if !p.visible_at(i % WI, i / WI) {
            continue;
        }
        for q in 0..3 {
            p.col[i][q] += (c[q] - p.col[i][q]) * k;
            p.flat[i][q] += (c[q] - p.flat[i][q]) * k;
        }
        p.wet[i] += (p.dynamics.wetness - p.wet[i]) * k;
        p.thick[i] *= 1.0 - k;
    }
}

pub fn paint_body(
    p: &mut Painting,
    pts: &[[f32; 2]],
    col: [f32; 3],
    alt: [f32; 3],
    opacity: f32,
    seed: u32,
    detail: f32,
    body: f32,
    tool: Tool,
) {
    p.plain();
    paint_form(p, pts, col, alt, opacity, seed, detail, body, tool, 0.0)
}

/// `form`: how much the shape is modelled by the scene's light (0 = a flat plane, 1 = a rounded form).
#[allow(clippy::too_many_arguments)]
fn paint_form(
    p: &mut Painting,
    pts: &[[f32; 2]],
    col: [f32; 3],
    alt: [f32; 3],
    opacity: f32,
    seed: u32,
    detail: f32,
    body: f32,
    tool: Tool,
    form: f32,
) {
    paint_form_band(
        p, pts, col, alt, opacity, seed, detail, body, tool, form, 0.0, true, false,
    );
}
/// As `paint_form`, with `pickup_add` for the wet-into-wet fusion (the KM mix does the merging) and `contour` to cut
/// in the edge. With `layered`, a frame's shape is blocked in first with a lean, broad layer of its own colour.
/// Its strokes turn along it only near its edge, by depth into the shape. Without it the strokes turn as before,
/// by brush widths (the detailed photo painter and openings).
fn paint_form_band(
    p: &mut Painting,
    pts: &[[f32; 2]],
    col: [f32; 3],
    alt: [f32; 3],
    opacity: f32,
    seed: u32,
    detail: f32,
    body: f32,
    tool: Tool,
    form: f32,
    pickup_add: f32,
    contour: bool,
    layered: bool,
) -> Option<FormLight> {
    let n = pts.len() as f32;
    let c = [
        pts.iter().map(|q| q[0]).sum::<f32>() / n,
        pts.iter().map(|q| q[1]).sum::<f32>() / n,
    ];
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
    for q in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
        let (dx, dy) = (q[0] - c[0], q[1] - c[1]);
        sxx += dx * dx;
        sxy += dx * dy;
        syy += dy * dy;
    }
    // STEADINESS: everything about how a shape is painted comes from the shape itself, never from where it happens
    // to be on the canvas or what is under it this frame. Its brush is chosen from its own size (whole, even if
    // part is off the canvas), and in steps, so a shape that swells a little keeps the same brush.
    let small = (hi[0] - lo[0]).min(hi[1] - lo[1]);
    let z = zoom();
    // The brush goes by how broad the shape really is, not its bounding box: a thin twig lying on the slant is
    // painted with a thin brush, not one as wide as its box. (With the box, a 3 px diagonal twig got a 37 px brush
    // spilling 10 px either side, and close twigs, straps and whiskers ran together into one smear.)
    let thick = thickness(pts);
    // how far the shape is a line rather than an area (by degrees: a shape thinning through it changes by degrees)
    let mode = MODE.with(|m| m.get());
    let thin_k = (1.0 - smooth(1.2 * SMALLEST * z, 2.5 * SMALLEST * z, thick)).max(mode.line);
    // The brush follows the shape's size continuously. (It used to snap to steps of 1.22x: a shape that swelled
    // across a step boundary, or a blinking eye, re-planned every stroke in it in one frame, which read as a pop.)
    // Keep the explicit stroke-size control effective even when a broad shape reaches the automatic brush cap.
    let width = (thick / z * 0.30 * detail).clamp(5.0, 110.0)
        * z
        * p.dynamics.stroke_scale.clamp(0.25, 3.0);
    // How far back the shape sits (see `softness`). A shape that stands out strongly from the paint it is laid on
    // (a moon in the night sky, a light window in a dark wall) is an accent however far away it is, and is painted
    // as crisply and as lively as a subject.
    let far = SOFT.with(|s| s.get());
    let soft = {
        let s = far;
        let r = (thick * 0.3).max(2.0 * z);
        let behind = flat_under(&p.flat, c[0], c[1], r);
        s * (1.0 - smooth(0.16, 0.36, contrast(col, behind)) * wet_under(&p.wet, c[0], c[1], r))
    };
    lo = [lo[0].max(-80.0), lo[1].max(-80.0)];
    hi = [hi[0].min(WI as f32 + 80.0), hi[1].min(HI as f32 + 80.0)];
    if hi[0] <= lo[0] || hi[1] <= lo[1] {
        return None;
    }
    // strokes follow a long shape's length; a round one takes the painter's diagonal
    let axis = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    let stretch = {
        let t = ((sxx - syy) * (sxx - syy) + 4.0 * sxy * sxy).sqrt();
        ((sxx + syy + t) / (sxx + syy - t).max(1e-3)).sqrt()
    };
    // a round shape takes the painter's diagonal, a long one its own length; in between, part way (no sudden flip
    // as a shape stretches)
    let base = {
        let diag = -0.6 + 1.2 * (hf(seed, 77) - 0.5);
        let mut to = axis - diag;
        while to > std::f32::consts::FRAC_PI_2 {
            to -= std::f32::consts::PI;
        }
        while to < -std::f32::consts::FRAC_PI_2 {
            to += std::f32::consts::PI;
        }
        // Continuous. (It used to snap to steps of 7.5 degrees; a shape whose axis wobbled across a step boundary
        // turned AND re-laid its whole lattice in one frame: the flicker on wings, eyes and beaks.) A turn of a
        // fraction of a degree per frame is the shape's own motion, which the brushwork should follow.
        diag + to * smooth(1.35, 2.1, stretch)
    };
    // A long thin shape is one pull of the brush along its length, not a row of short dabs: its strokes (and the
    // lattice they hang on) stretch with how long and thin it is.
    // Only a straight one: a curved strap is followed by shorter strokes turning with its edge (one long straight
    // stroke would cut across the curve and leave it half bare). A straight strip's breadth across its axis is
    // its true breadth; a curved one's is much more.
    let straight = {
        let t = ((sxx - syy) * (sxx - syy) + 4.0 * sxy * sxy).sqrt();
        let across = 2.0 * ((sxx + syy - t) / 2.0 / n).max(0.0).sqrt();
        smooth(0.45, 0.8, thick / across.max(1e-3))
    };
    let long = 1.0 + thin_k * straight * smooth(2.5, 6.0, stretch) * (stretch / 3.0).min(5.0);
    // The strokes may cross the shape's edge only a little: enough that it is not cut with scissors, never a soft
    // halo of its colour around it (they used to reach a fifth of a brush out, up to 25 px, an airbrushed glow
    // round every big shape), and nothing beyond a thin shape's own breadth.
    // Where the edge is found the strokes stop at it; where it is lost they run on into the neighbouring paint
    // (the margin is judged pixel by pixel against the plain picture, see `shape_mask_with`), further in the
    // distance. (They used to reach a fifth of a brush out everywhere, up to 25 px: an airbrushed glow of its colour
    // round every big shape, however strongly it stood out.)
    let grow = width * (0.22 + 0.12 * soft) * (1.0 - thin_k) + (1.5 - 0.8 * thin_k) * z;
    let (flat, wet) = (&p.flat, &p.wet);
    let (lo_c, hi_c) = (0.05 + 0.06 * soft, 0.22 + 0.1 * soft);
    // (and a light far off in the dark, a moon or a lamp, spreads a little of its light round it: halation)
    let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    // A frame's big flat plane loses its edge in stretches (a slow noise along it, hung on the shape) where it meets
    // paint close to it in value; between contrasting values the edge stays found. Only in the margin the strokes may
    // run over: nothing changes in the paint inside the shape. (Done as wet pickup inside the shape, a gold
    // reflection picked up the sea round it and went green; without the contrast, a navy sea bulged up into a yellow
    // sky along its horizon.)
    let lose = if layered {
        (1.0 - smooth(0.3, 0.5, form))
            * (1.0 - thin_k)
            * smooth(40.0 * z, 120.0 * z, thick)
            * (1.0 - mode.clean)
            * (1.0 - mode.model)
    } else {
        0.0
    };
    let lost = |i: usize| {
        let glow = 0.7 * far * smooth(0.2, 0.45, lum(col) - lum(flat[i]));
        let base_loss =
            ((1.0 - smooth(lo_c, hi_c, contrast(col, flat[i]))) * (0.5 + 0.5 * wet[i])).max(glow);
        if lose > 0.0 {
            let (x, y) = ((i % WI) as f32, (i / WI) as f32);
            let n = noise(
                (x - c[0]) / (2.5 * width),
                (y - c[1]) / (2.5 * width),
                seed ^ 0x105E,
            );
            base_loss.max(
                smooth(0.55, 0.8, n)
                    * 0.7
                    * lose
                    * (1.0 - smooth(0.25, 0.5, contrast(col, flat[i]))),
            )
        } else {
            base_loss
        }
    };
    let (mask, o, sz) = shape_mask_with(pts, grow.max(1.0), Some(&lost))?;
    // the grid of strokes hangs on the shape's own centre, so it travels with the shape (and a big shape half off
    // the canvas keeps its strokes where they were)
    // A slot's identity is its lattice index (iu, iv) counted from the shape's own centroid, so it never depends
    // on which slots are visited. Only the visiting WINDOW follows the visible part of the shape (a big shape
    // half off the canvas, an iris wedge or a whip streak reaching 4000 px out, has its centroid far away; a
    // window centred on the centroid with the clipped radius missed the visible part entirely).
    let mut spots = plan_slots(pts, c, lo, hi, width, base, seed, long);
    spots.sort_by_key(|(_, id, _)| h32(*id));
    // A light is covered completely (dark showing through a gap reads as a hole in luminous paint). The block-in
    // does this for a frame. Without it a second lattice crosses the first, by degrees of how clean the paint is.
    if !layered && mode.clean > 0.001 {
        let mut more = plan_slots(pts, c, lo, hi, width, base + 0.9, seed ^ 0x5EED_0001, long);
        more.sort_by_key(|(_, id, _)| h32(*id));
        spots.extend(more.into_iter().map(|(q, id, e)| (q, id, e * mode.clean)));
    }
    if trace() {
        eprintln!(
            "  FORM seed={seed:08x} n={} width={width:.3} base={base:.4} c=({:.2},{:.2}) thick={thick:.1} long={long:.2} soft={soft:.2}",
            spots.len(),
            c[0],
            c[1]
        );
        for (q, id, e) in &spots {
            eprintln!("    SPOT {id:08x} ({:.1},{:.1}) e={e:.4}", q[0], q[1]);
        }
    }
    if let Some(r) = p.rec.as_mut() {
        r.use_mask(&mask, o, sz);
    }
    // the colours of the form turning from the light, mixed once for the whole shape
    let shade_tab = scene()
        .filter(|_| form > 0.0)
        .map(|sc| ShadeTable::new(&sc.l, col));
    // A frame's flat plane turns in the light, and a frame's modelled form has a light edge and reflected light (see
    // `lit_at`). By degrees of how far the shape is a form, and never for a light.
    let plane_k = if layered {
        1.5 * (1.0 - smooth(0.3, 0.7, form)) * (1.0 - mode.model)
    } else {
        0.0
    };
    let form_k = if layered {
        smooth(0.5, 0.9, form) * (1.0 - mode.model)
    } else {
        0.0
    };
    // The plane's extent along the light, its box, and how far it is a sky (wide and high in the picture: it changes
    // by degrees as the camera moves, never in a step). From the whole outline, not the clamped box.
    let plane = scene().filter(|_| plane_k > 0.0).map(|sc| {
        let lt = sc.l.towards(c);
        let (mut a0, mut a1) = (f32::MAX, f32::MIN);
        let (mut b0, mut b1) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in pts {
            let d = (p[0] - c[0]) * lt[0] + (p[1] - c[1]) * lt[1];
            a0 = a0.min(d);
            a1 = a1.max(d);
            for k in 0..2 {
                b0[k] = b0[k].min(p[k]);
                b1[k] = b1[k].max(p[k]);
            }
        }
        let skyish = smooth(0.45, 0.7, (b1[0] - b0[0]) / WI as f32)
            * (1.0 - smooth(0.35, 0.55, c[1] / HI as f32));
        (a0, a1, b0[1], b1[1], skyish)
    });
    let light = FormLight {
        scene: scene(),
        c,
        small,
        thick,
        z,
        form,
        plane_k,
        form_k,
        plane,
        seed,
        pts: pts.to_vec(),
        pre: None,
    };
    let lit_at = |q| light.lit_with(shade_tab.as_ref(), col, q);
    // Block in first, lean (the photo painter's order, and a painter's): a broad flat laid thinly over the whole
    // shape in its own colour where it is (in its light), so the body strokes over it never leave the ground
    // showing between them. Its lattice hangs on the shape like the body's, so it travels with the shape.
    if layered {
        let bw = width * 1.7;
        let mut under = plan_slots(pts, c, lo, hi, bw, base, seed ^ 0xB10C_0001, 1.0);
        under.sort_by_key(|(_, id, _)| h32(*id));
        for (q, id, e) in under {
            let lit = lit_at(q);
            p.stroke(
                &Stroke {
                    c: q,
                    angle: base + (hf(id, 3) - 0.5) * 0.2,
                    len: bw * (3.0 + 1.5 * hf(id, 5)),
                    width: bw * (0.85 + 0.3 * hf(id, 6)),
                    bend: 0.06,
                    col: lit,
                    alt: shifted(lit, 0.96, -0.2),
                    alt_share: ALT_SHARE,
                    tooth: 0.0,
                    softness: None,
                    ridges: 1.0,
                    end: None,
                    wet: 0.0,
                    opacity: opacity * 0.95 * e,
                    pickup: 0.08,
                    load: 0.3,
                    part: Some((h32(id) >> 2, true, true)),
                    span: (0.0, 1.0),
                    tool: Tool::Flat,
                    picked: Some(flat_under(&p.flat, q[0], q[1], bw * 0.3)),
                    along: 0.0,
                },
                Some((&mask, o, sz)),
            );
        }
    }
    for (q, id, edge_k) in spots {
        // Brushwork within a plane is deliberate: one direction, drifting slowly. Near where the colour ends it
        // turns to run ALONG that edge, so two colours meet with their strokes side by side, never with one
        // hatched across and chopped off.
        let drift = (noise(
            (q[0] - c[0]) / (420.0 * z),
            (q[1] - c[1]) / (420.0 * z),
            seed,
        ) - 0.5)
            * 0.5
            + (hf(id, 3) - 0.5) * 0.10;
        // The edge's direction is a blend of the nearest edges' directions (as lines: doubled angles), weighted by
        // how nearly as close each is. Taking only THE nearest edge flipped a stroke's direction outright where two
        // edges were equally close (a corner, or the two sides of a narrow trunk): as the shape or camera moved a
        // fraction of a pixel, a long stroke swung several degrees in one frame.
        let (near, along) = edge_dir(pts, q, width);
        // the edge has no "forwards": take whichever way round is closer to the plane's direction
        let mut turn_to = along - (base + drift);
        while turn_to > std::f32::consts::FRAC_PI_2 {
            turn_to -= std::f32::consts::PI;
        }
        while turn_to < -std::f32::consts::FRAC_PI_2 {
            turn_to += std::f32::consts::PI;
        }
        // A form being modelled is brushed round its edges; a flat plane of scenery is blocked in calmly in one
        // direction and only turns right at its edge. (The turn used to reach 1.6 brush widths in, up to 180 px:
        // every stroke of a big flat shape swung towards some edge and they crossed in a hatch all over it.)
        // (outside a frame a light's strokes follow its round edge too)
        let calm = (1.0 - form.clamp(0.0, 1.0)) * (1.0 - mode.model);
        let pull = (-(near / (width * (1.6 - 1.0 * calm))).powi(2)).exp();
        // A frame's strokes turn along the shape only near its edge, by how deep they sit in it (on a round form
        // they used to cross at large angles even well inside it).
        let rim = if layered {
            let depth = signed_depth(pts, q, thick) / (thick * 0.5).max(1.0);
            1.0 - smooth(0.08, 0.25 + 0.3 * (1.0 - calm), depth)
        } else {
            pull
        };
        // A light's strokes (a moon) keep one calm direction over it, and the mask keeps it round: long straight
        // strokes turning along a circle are chords, a patchwork of blocks. By degrees of how far it is a light.
        let swirl = if layered {
            drift * (1.0 - 0.6 * mode.model) + turn_to * rim * (1.0 - mode.model)
        } else {
            drift + turn_to * rim
        };
        // Broken colour, the way a painter remixes as they go: value and warmth drift slowly across the area, and
        // each stroke differs a little from its neighbour. Lively on a subject, close in value in the distance (a
        // random jump from every stroke to the next made skies and big shapes a patchwork of dabs).
        let lively = 1.0 - soft;
        let field = |s: u32| {
            noise(
                (q[0] - c[0]) / (2.8 * width),
                (q[1] - c[1]) / (2.8 * width),
                seed ^ s,
            ) - 0.5
        };
        // (Gently: a stroke is a long, broad, straight-sided mark, so a stroke-to-stroke jump in temperature reads as
        // a rectangle of another colour. The jumps used to be up to 0.06 in red and blue each way, which turned a
        // dull purple plane into a quilt of brown and blue blocks.) A light source's paint is clean and even.
        let even = 1.0 - 0.75 * mode.clean;
        // A frame breaks its colour more boldly, as Monet's water and skies do: 2.5 times as much, the warmth less in
        // the darks (a red-blue swing on navy is a mauve patch).
        let (broken, broken_warm) = if layered {
            (2.5, 2.5 * smooth(0.04, 0.35, lum3(col)))
        } else {
            (1.0, 1.0)
        };
        let k = 1.0
            + (0.07 * field(0xB0) + 0.05 * (hf(id, 4) - 0.5) * (0.3 + 0.7 * lively))
                * even
                * broken;
        let warm = (0.8 * field(0xB1) + 0.5 * (hf(id, 8) - 0.5) * (0.25 + 0.75 * lively))
            * even
            * broken_warm;
        // which side of the form this stroke is on
        let lit_col = lit_at(q);
        // Wet into wet. Near its edge a stroke works in the wet paint it meets there: where the two colours are
        // close in value the edge is lost in the blend, where they contrast it stays found; in the distance more is
        // blended, so backgrounds fuse. Deep inside a shape the brush carries its own fresh paint: it no longer
        // drags the colour of whatever lies behind the shape through it (an ochre shape on a blue sky came out
        // streaked green), and a thin shape, a rigger's line, takes nothing from its neighbours at all.
        let edge_wet = (-(near / (width * 1.1)).powi(2)).exp() * (1.0 - thin_k);
        let (mut own, mut own_alt) = (shifted(lit_col, k, warm), shifted(alt, 1.0, 0.0));
        if mode.model > 0.0 {
            // a light is lightest and warmest in its middle and turns a little greyer and cooler towards its rim
            // (a moon's limb), softly, with no edge cut in round it
            let rho = ((q[0] - c[0]).hypot(q[1] - c[1]) / (small * 0.5).max(1.0)).min(1.2);
            let limb = shifted(col, 1.0 - 0.07 * rho * rho, -0.6 * rho * rho);
            own = std::array::from_fn(|i| own[i] + (limb[i] - own[i]) * mode.model);
            own_alt = std::array::from_fn(|i| {
                own_alt[i] + (shifted(limb, 1.04, 0.2)[i] - own_alt[i]) * mode.model
            });
        }
        // what the brush works into is the paint where it lays, at its middle (a stroke laid inwards from just
        // outside a shape used to load up at its start with whatever lay beyond the edge, often the bare ground)
        let picked = flat_under(&p.flat, q[0], q[1], width * 0.3);
        let mut lost = 0.0;
        if edge_wet > 0.01 {
            let r = width * 0.5;
            let wet = wet_under(&p.wet, q[0], q[1], r);
            let under = flat_under(&p.flat, q[0], q[1], r);
            lost = 1.0 - smooth(0.05 + 0.06 * soft, 0.22 + 0.1 * soft, contrast(col, under));
            let blend = (edge_wet
                * wet
                * lost
                * (0.14 + 0.3 * soft)
                * (1.0 - mode.clean)
                * p.dynamics.pickup
                * p.dynamics.wetness)
                .min(0.85);
            if blend > 0.004 {
                own = pigment_mix(own, under, blend);
                own_alt = pigment_mix(own_alt, under, blend);
            }
        }
        // (a modelled form's strokes are shorter, so they follow its turning)
        let shorter = if layered {
            1.0 - 0.45 * smooth(0.3, 0.8, form)
        } else {
            1.0
        };
        p.stroke(
            &Stroke {
                c: q,
                angle: base + swirl,
                // (a little longer than the paint it lays: its bristles land and lift a way in from its ends)
                // (a big brush's rounded ends cover less: its strokes run a little longer to overlap as much)
                len: width
                    * (3.6 + 3.6 * hf(id, 5))
                    * (1.0 - 0.35 * rim)
                    * shorter
                    * long
                    * (1.0 + 0.3 * smooth(28.0, 80.0, width / z)),
                width: width * (0.75 + 0.5 * hf(id, 6)),
                // strokes are arcs from the wrist: mostly bowed the same way, never ruler-straight
                bend: (0.12 + (hf(id, 7) - 0.5) * 0.2) / long,
                col: own,
                alt: own_alt,
                alt_share: ALT_SHARE,
                tooth: 0.0,
                softness: None,
                ridges: 1.0,
                end: None,
                wet: 0.0,
                opacity: opacity * (0.86 + 0.12 * hf(id, 9)) * edge_k,
                // (a found edge is cut in cleanly; where it is lost the brush drags the neighbour in; deep inside it
                // carries its own paint. A light's paint is kept clean: the moon used to drag the night sky up through
                // it in dark streaks)
                pickup: ((0.22 + 0.3 * hf(id, 10))
                    * (0.3 + 0.7 * edge_wet * (0.3 + 0.7 * lost))
                    * (1.0 - 0.85 * thin_k)
                    * (1.0 - mode.clean)
                    + pickup_add)
                    .min(0.85),
                // (a light's paint is laid smooth and thin: its strokes leave no hard ridges to catch the light)
                load: (0.6 + 0.4 * hf(id, 11)) * body * (1.0 - 0.5 * mode.model),
                // the stroke's bristles belong to its place on its shape, not to how many strokes came before it
                part: Some((h32(id) >> 2, true, true)),
                span: (0.0, 1.0),
                tool,
                picked: Some(picked),
                along: 0.0,
            },
            Some((&mask, o, sz)),
        );
    }
    // the shape now stands in the plain picture, for whatever is painted over it later (a translucent wash as the
    // tint it was mixed to, not as its full colour)
    let premix = PREMIX.with(|p| p.get());
    for y in 0..sz[1] {
        for x in 0..sz[0] {
            if mask[y * sz[0] + x] >= 0.5 {
                let (px, py) = (x as i32 + o[0], y as i32 + o[1]);
                if px >= 0
                    && py >= 0
                    && (px as usize) < WI
                    && (py as usize) < HI
                    && p.visible_at(px as usize, py as usize)
                {
                    let j = py as usize * WI + px as usize;
                    p.behind[j] = p.flat[j];
                    let f = &mut p.flat[j];
                    *f = std::array::from_fn(|k| f[k] + (col[k] - f[k]) * premix);
                    p.wet[j] += (p.dynamics.wetness - p.wet[j]) * premix;
                }
            }
        }
    }
    // Where `paint_form` cuts in the edge, the band comes in by degrees with the shape's true breadth (a thin
    // shape has no room for a band along each side). A frame's body strokes meet the edge on their own.
    let contour_k = smooth(SMALLEST * 3.5 * z, SMALLEST * 4.5 * z, thick);
    // (a translucent wash, a veil of light or colour, has no band cut in round it: a painter glazes or scumbles it
    // and leaves its edge soft. Its cut-in sweeps, a flat's ribbed marks along each side, were laid over the shape's
    // own tint in the plain picture, so they came out twice as strong: a ladder of bright dashes down every edge.)
    let contour_k = contour_k * (1.0 - mode.clean) * smooth(0.55, 0.9, PREMIX.with(|p| p.get()));
    if contour_k > 0.001 && contour {
        let _contour = Fade::set(contour_k);
        // lost and found: a modelled subject keeps much of its cut-in edge everywhere; scenery only where it
        // meets a contrasting value, and less the further back it is
        let keep = 0.6 * smooth(0.5, 1.0, form);
        paint_contour(
            p,
            pts,
            col,
            alt,
            (width * 0.45).clamp(SMALLEST * z, 26.0 * z),
            seed ^ 0xC0,
            opacity,
            body,
            keep,
            soft,
        );
    }
    Some(light)
}

/// How strongly an edge of a shape of colour `col` is stated at `q` (0 lost, 1 found), going by the contrast
/// between the shape and what is just outside it there (the plain picture `reach` px to either side of the edge;
/// one side is the shape itself). `keep` is the least it is stated where the two meet in the same value; the
/// further back (`soft`), the more contrast an edge needs to be found.
fn found_edge(
    p: &Painting,
    col: [f32; 3],
    q: [f32; 2],
    t: [f32; 2],
    reach: f32,
    keep: f32,
    soft: f32,
) -> f32 {
    let nrm = [-t[1], t[0]];
    let r = (reach * 0.4).max(1.0);
    let a = flat_under(&p.flat, q[0] + nrm[0] * reach, q[1] + nrm[1] * reach, r);
    let b = flat_under(&p.flat, q[0] - nrm[0] * reach, q[1] - nrm[1] * reach, r);
    let d = contrast(col, a).max(contrast(col, b));
    keep + (1.0 - keep) * smooth(0.06 + 0.08 * soft, 0.24 + 0.12 * soft, d)
}

/// How the hand moves along a path (see `hand_paths`).
#[derive(Clone, Copy)]
struct Hand {
    /// The least length of path one load of paint lasts (px, seen through the camera); otherwise 15.5 widths.
    reach: f32,
    /// How far the hand wanders either side of the line (a share of the brush's width, at most 14 px of it), and
    /// the least length over which it wanders (px): a slow drift of the arm, not a tremble.
    wander: f32,
    wave: f32,
}
/// Cutting in and outlining a shape: a load per short sweep, the hand drifting about half a brush either side.
const HAND_OUTLINE: Hand = Hand {
    reach: 0.0,
    wander: 0.5,
    wave: 0.0,
};
/// A drawn line, with a rigger: long hairs that hold enough paint for one long confident pull, a hand that drifts
/// only slowly and a little. (A 4 px line used to take a fresh load and a fresh taper every 60 px and wobble a px
/// or two every 30 px, so a long line read as a string of beads and close parallel lines kept touching.)
const HAND_LINE: Hand = Hand {
    reach: 260.0,
    wander: 0.22,
    wave: 90.0,
};

/// How a hand takes a brush along an outline. Not side by side with a ruler:
/// * the brush lifts at a sharp corner and starts again;
/// * between corners it moves in one smooth curve through the points;
/// * one sweep turns through only so much (about 130 degrees) and lasts only one load of paint, then the
///   painter starts again, overlapping the end of the last stroke;
/// * the hand pulls (left to right, top to bottom) rather than pushes;
/// * it runs a little past where it meant to stop, and wanders a little either side of the line.
///
/// Returns each stroke's path (closely spaced points), the share of it to lay (1 = all), and its stable identity.
fn hand_paths(
    pts: &[[f32; 2]],
    closed: bool,
    width: f32,
    offset: f32,
    seed: u32,
    hand: Hand,
) -> Vec<(Vec<[f32; 2]>, f32, u32)> {
    let n = pts.len();
    if n < 2 {
        return vec![];
    }
    let at = |i: i64| -> [f32; 2] {
        if closed {
            pts[i.rem_euclid(n as i64) as usize]
        } else {
            pts[i.clamp(0, n as i64 - 1) as usize]
        }
    };
    let turn_at = |i: i64| -> f32 {
        let (a, b, c) = (at(i - 1), at(i), at(i + 1));
        let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
        (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1])
    };
    // pieces between sharp corners
    let corners: Vec<usize> = (0..n)
        .filter(|&i| (closed || (i > 0 && i + 1 < n)) && turn_at(i as i64).abs() > 0.95)
        .collect();
    let mut pieces: Vec<(i64, i64)> = vec![];
    if closed {
        if corners.is_empty() {
            let start = (hf(seed, 1) * n as f32) as i64;
            pieces.push((start, start + n as i64));
        } else {
            for (k, &c) in corners.iter().enumerate() {
                let next = corners[(k + 1) % corners.len()] as i64;
                pieces.push((
                    c as i64,
                    if next > c as i64 {
                        next
                    } else {
                        next + n as i64
                    },
                ));
            }
        }
    } else {
        let mut from = 0i64;
        for &c in &corners {
            pieces.push((from, c as i64));
            from = c as i64;
        }
        pieces.push((from, n as i64 - 1));
    }
    let side = if closed {
        (0..n)
            .map(|i| pts[i][0] * pts[(i + 1) % n][1] - pts[(i + 1) % n][0] * pts[i][1])
            .sum::<f32>()
            .signum()
    } else {
        0.0
    };
    let step = (width * 0.3).clamp(1.5, 6.0 * zoom().max(1.0));
    let mut out = vec![];
    for (pi, (a, b)) in pieces.into_iter().enumerate() {
        if b <= a {
            continue;
        }
        // one smooth curve through the piece's points (Catmull-Rom), sampled closely
        let mut curve: Vec<[f32; 2]> = vec![];
        for i in a..b {
            let (p0, p1, p2, p3) = (
                at(if i == a && !corners.is_empty() {
                    i
                } else {
                    i - 1
                }),
                at(i),
                at(i + 1),
                at(if i + 1 == b && !corners.is_empty() {
                    i + 1
                } else {
                    i + 2
                }),
            );
            let l = (p2[0] - p1[0]).hypot(p2[1] - p1[1]);
            let k = (l / step).ceil().max(1.0) as usize;
            for j in 0..k {
                let (u, u2, u3) = (
                    j as f32 / k as f32,
                    (j as f32 / k as f32).powi(2),
                    (j as f32 / k as f32).powi(3),
                );
                curve.push(std::array::from_fn(|d| {
                    0.5 * (2.0 * p1[d]
                        + (p2[d] - p0[d]) * u
                        + (2.0 * p0[d] - 5.0 * p1[d] + 4.0 * p2[d] - p3[d]) * u2
                        + (3.0 * p1[d] - p0[d] - 3.0 * p2[d] + p3[d]) * u3)
                }));
            }
        }
        curve.push(at(b));
        // move it inside the shape (cutting in) and let the hand wander
        let m = curve.len();
        let mut walked = 0.0f32;
        let moved: Vec<[f32; 2]> = (0..m)
            .map(|i| {
                let (p, q) = (curve[i.saturating_sub(1)], curve[(i + 1).min(m - 1)]);
                let l = (q[0] - p[0]).hypot(q[1] - p[1]).max(1e-3);
                if i > 0 {
                    walked += (curve[i][0] - curve[i - 1][0]).hypot(curve[i][1] - curve[i - 1][1]);
                }
                let wave = (width * 8.0).max(hand.wave * zoom());
                let wander = (noise(walked / wave, pi as f32 * 9.1, seed) - 0.5)
                    * hand.wander
                    * width.min(14.0 * zoom());
                let nrm = [-(q[1] - p[1]) / l, (q[0] - p[0]) / l];
                let off = offset * side + wander;
                [curve[i][0] + nrm[0] * off, curve[i][1] + nrm[1] * off]
            })
            .collect();
        // Cut into sweeps: so much turning, so much paint. Each point along the piece has a cost (its length in
        // reaches plus its turning in 130-degree turns), and the sweeps end where the running cost passes a
        // fixed series of marks drawn from the seed. The cuts therefore slide with the shape as it flexes, and a
        // sweep is only ever added or lost at the END of a piece, starting from nothing (it is faded in by how far
        // the piece reaches past its mark). (The sweeps used to be cut greedily, "until this much length or this
        // much turn": a shape that flexed a little re-cut every sweep after the change, and since each sweep was
        // seeded by its place in the list, re-seeded them all; the outline of a breathing owl flickered.)
        let unit = (15.5 * width).max(hand.reach * zoom());
        let mut cost = vec![0.0f32; m];
        let mut arc = vec![0.0f32; m];
        for q in 1..m {
            let d = (moved[q][0] - moved[q - 1][0]).hypot(moved[q][1] - moved[q - 1][1]);
            arc[q] = arc[q - 1] + d;
            let turn = if q >= 2 {
                let (e, f) = (
                    [
                        curve[q - 1][0] - curve[q - 2][0],
                        curve[q - 1][1] - curve[q - 2][1],
                    ],
                    [curve[q][0] - curve[q - 1][0], curve[q][1] - curve[q - 1][1]],
                );
                (e[0] * f[1] - e[1] * f[0])
                    .atan2(e[0] * f[0] + e[1] * f[1])
                    .abs()
            } else {
                0.0
            };
            cost[q] = cost[q - 1] + d / unit + turn / 2.3;
        }
        let total = cost[m - 1];
        // the point at running cost c, and the point `back` pixels of path before it
        let at_cost = |c: f32| -> (usize, [f32; 2], f32) {
            let q = cost.partition_point(|&v| v < c).clamp(1, m - 1);
            let f = ((c - cost[q - 1]) / (cost[q] - cost[q - 1]).max(1e-9)).clamp(0.0, 1.0);
            (
                q,
                std::array::from_fn(|k| moved[q - 1][k] + (moved[q][k] - moved[q - 1][k]) * f),
                arc[q - 1] + (arc[q] - arc[q - 1]) * f,
            )
        };
        let at_arc = |a: f32| -> (usize, [f32; 2]) {
            let q = arc.partition_point(|&v| v < a).clamp(1, m - 1);
            let f = ((a - arc[q - 1]) / (arc[q] - arc[q - 1]).max(1e-9)).clamp(0.0, 1.0);
            (
                q,
                std::array::from_fn(|k| moved[q - 1][k] + (moved[q][k] - moved[q - 1][k]) * f),
            )
        };
        let piece_seed = seed ^ (pi as u32).wrapping_mul(131);
        let (mut c0, mut sweep) = (0.0f32, 0u32);
        while c0 < total && sweep < 4096 {
            let c1 = c0 + 0.71 + 0.58 * hf(piece_seed, sweep + 5);
            // a sweep that has only just come into being (the piece reaching past its mark by a hair) is laid by degrees
            let born = if sweep == 0 {
                1.0
            } else {
                smooth(0.0, 0.15, total - c0)
            };
            let (_, _, a0) = at_cost(c0);
            // the next sweep starts a little back, over the end of the last one
            let (qs, ps) = at_arc((a0 - if sweep == 0 { 0.0 } else { width * 0.9 }).max(0.0));
            let (qe, pe, _) = at_cost(c1.min(total));
            let mut path: Vec<[f32; 2]> = vec![ps];
            path.extend_from_slice(&moved[qs..qe]);
            path.push(pe);
            path.dedup_by(|a, b| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 1e-3);
            if path.len() >= 2 && born > 0.001 {
                // run on a little past the end, as a hand does
                let (e, f) = (path[path.len() - 2], path[path.len() - 1]);
                let l = (f[0] - e[0]).hypot(f[1] - e[1]).max(1e-3);
                let over = width * (0.25 + 0.5 * hf(seed, sweep * 7 + pi as u32));
                path.push([
                    f[0] + (f[0] - e[0]) / l * over,
                    f[1] + (f[1] - e[1]) / l * over,
                ]);
                // Pull, don't push. Which way a sweep runs is one of two, so near the line between them both are
                // laid, each by its share, instead of the whole sweep turning round in one frame.
                let (s0, s1) = (path[0], path[path.len() - 1]);
                let chord = (s1[0] - s0[0]).hypot(s1[1] - s0[1]).max(1e-3);
                let fwd = smooth(
                    -0.2,
                    0.2,
                    ((s1[0] - s0[0]) * 0.75 + (s1[1] - s0[1])) / (1.25 * chord),
                );
                // a sweep's identity is its piece and its place on that piece, never its place in the list
                let ident = h32(piece_seed ^ sweep.wrapping_mul(0x9E37_79B9));
                if fwd > 0.001 {
                    out.push((path.clone(), born * fwd, ident));
                }
                if fwd < 0.999 {
                    let mut back = path;
                    back.reverse();
                    out.push((back, born * (1.0 - fwd), ident ^ 0x5bd1_e995));
                }
            }
            c0 = c1;
            sweep += 1;
        }
    }
    out
}

/// One straight piece of a path, from point `i` to point `i + 1`, as a sweep lays it: its ends, its length and how
/// far along the path it starts.
#[derive(Clone, Copy)]
struct Piece {
    i: usize,
    a: [f32; 2],
    b: [f32; 2],
    l: f32,
    walked: f32,
}

/// A path's whole length and the pieces a sweep lays along it, in order (a piece shorter than 0.05 px is not laid,
/// and takes no length).
fn pieces(path: &[[f32; 2]]) -> (f32, impl Iterator<Item = Piece> + '_) {
    let total: f32 = path
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .sum();
    let mut walked = 0.0;
    let laid = path.windows(2).enumerate().filter_map(move |(i, w)| {
        let (a, b) = (w[0], w[1]);
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        if l < 0.05 {
            return None;
        }
        let piece = Piece { i, a, b, l, walked };
        walked += l;
        Some(piece)
    });
    (total, laid)
}

/// A broad nib held at one angle, as a flat brush's chisel or a calligrapher's pen is: drawn across its edge it
/// makes its full width, drawn along it only its edge, so one sweep runs thin along some directions and wide along
/// others.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Nib {
    /// How wide the nib is, in pixels.
    pub width: f32,
    /// The angle it is held at, in radians (as `Stroke::angle`: 0 along +x, y down).
    pub angle: f32,
    /// The thinnest mark it makes (drawn along its own edge), as a share of its width: 0 to 1.
    pub edge: f32,
}

impl Nib {
    /// How wide a mark the nib makes drawn at angle `dir` (radians): `width * |sin(dir - angle)|`, never less than
    /// `width * edge`.
    pub fn mark(&self, dir: f32) -> f32 {
        self.width * (dir - self.angle).sin().abs().max(self.edge)
    }
}

/// How wide a sweep lays each piece of its path.
#[derive(Clone, Copy)]
pub enum Width<'a> {
    /// The same width all the way.
    Even(f32),
    /// A width at each point of the path (one per point): each piece is as wide as the mean of its two ends.
    Points(&'a [f32]),
    /// A broad nib: each piece as wide as the mark the nib makes in the piece's direction (`Nib::mark`).
    Nib(Nib),
    /// Any other, piece by piece: the width of the piece from point `i` to point `i + 1`, drawn at angle `dir`
    /// (radians). A nib whose pressure comes and goes: `Width::By(&|i, dir| nib.mark(dir) * press[i])`.
    By(&'a dyn Fn(usize, f32) -> f32),
}

/// What the brush has picked up, which its paint is worked with as it goes (`Stroke::picked`).
#[derive(Clone, Copy)]
pub enum Picked<'a> {
    /// What is under each piece where it lands, read from the canvas's plain picture (`Painting::flat`), as a
    /// stroke on its own does (`Stroke::picked` None).
    Under,
    /// One colour all the way.
    Same([f32; 3]),
    /// A colour by how far along the whole stroke each piece's middle is (0 to 1): a brush that carries more of a
    /// neighbour's wet paint the further it goes, say.
    Along(&'a dyn Fn(f32) -> [f32; 3]),
}

/// One sweep of the brush along a path, for `sweep_path`: what a `Stroke` says, said once for all of it.
#[derive(Clone, Copy)]
pub struct Sweep<'a> {
    pub tool: Tool,
    pub width: Width<'a>,
    pub col: [f32; 3],
    /// A second colour some bristles carry (broken colour).
    pub alt: [f32; 3],
    /// The share of the bristles that carry `alt` (0 to 1): `ALT_SHARE` leaves faint streaks; about 0.5 is a brush
    /// loaded with two colours, unmixed.
    pub alt_share: f32,
    pub picked: Picked<'a>,
    pub opacity: f32,
    /// How much wet paint the brush picks up from the canvas.
    pub pickup: f32,
    /// How much the brush works into paint that is still wet under it (0 to 1): at each pixel the colour it lays
    /// is mixed, as pigment, with the paint there in proportion to `wet` and how open that paint is. 0 (the default)
    /// lays its own colour over whatever is there. A sweep's later pieces mix with the paint that was there before
    /// the sweep, so its joints do not show. Needs `keep_wet`.
    /// In open paint the sides feather outward by up to `MELT` brush widths at `wet` 1, mixing more with the
    /// paint there toward the edge. Each bristle's lift fade widens by `END_MELT` times the side melt, mostly forward.
    pub wet: f32,
    pub load: f32,
    /// How high above the surface a dry brush skims, in paint thickness (as `thick`): 0 (the default) touches
    /// everything; above 0 it lays paint only where the surface (the paint already there plus the canvas's grain)
    /// stands up to it, softly, so a light drag catches ridges and the weave and skips the hollows, and the paint
    /// below shows through in broken flecks.
    pub tooth: f32,
    /// How soft the stroke's sides are, in pixels (`Stroke::softness`). None (the default): the tool's own.
    pub softness: Option<f32>,
    /// How much of the brush's own relief the paint on each piece keeps (0 to 1): 1 (the default) is the brush's bristle ridges,
    /// the lips squeezed out at its sides and the paint thinning towards the lift, all scaled with the brush's width
    /// (clamp(width / 40, 0.3, 1.5)); 0 lays the same paint level, as thick as its load alone (0.56 x load, whatever
    /// the width), so thick paint reads as a smooth raised body. In between, part way.
    pub ridges: f32,
    /// How the ends are cut, in radians from square (`Stroke::end`). None (the default): the brush's own.
    pub end: Option<f32>,
    pub bend: f32,
    /// The sweep's bristles: its pieces share them, so their marks run on unbroken from one piece to the next.
    /// Two sweeps laid side by side want different ones.
    pub ident: u32,
    /// Which stretch of the whole stroke the path is, 0 to 1 along it. The whole, (0, 1), lands at the path's
    /// start and lifts at its end; a stroke laid as several paths gives each its own stretch (with one `ident` and
    /// each its `along`), so it lands once, at the start of the first, and lifts once, at the end of the last.
    pub span: (f32, f32),
    /// How far along the whole stroke the path starts, in pixels (0 for the whole).
    pub along: f32,
}

impl<'a> Sweep<'a> {
    /// A whole stroke of `tool` in `col`, `width` wide, with bristles `ident`: opaque, a clean brush (no broken
    /// colour, nothing picked up), a load of 1, no bend. Set the rest with `Sweep { load: 1.4, ..Sweep::new(..) }`.
    pub fn new(tool: Tool, width: Width<'a>, col: [f32; 3], ident: u32) -> Sweep<'a> {
        Sweep {
            tool,
            width,
            col,
            alt: col,
            alt_share: ALT_SHARE,
            picked: Picked::Same(col),
            opacity: 1.0,
            pickup: 0.0,
            wet: 0.0,
            load: 1.0,
            tooth: 0.0,
            softness: None,
            ridges: 1.0,
            end: None,
            bend: 0.0,
            ident,
            span: (0.0, 1.0),
            along: 0.0,
        }
    }
}

/// One sweep of the brush along `path` (canvas pixels), as the strokes to lay, in order, with `Painting::stroke`: a
/// piece from each point to the next (none for one shorter than 0.05 px), all sharing the sweep's bristles and each
/// knowing where along the whole stroke it is. So the brush lands once, at the start, its bristles touching down
/// one by one; its paint thins and runs dry the further it goes; it lifts once, at the end; and the bristles' marks
/// run unbroken through the joins. Sample the path finer where it turns and coarser where it runs straight: a join
/// is where two pieces overlap a little (each runs on 0.06 of its width past either end), and a piece is straight.
/// The pieces depend only on the path and the sweep. With `tooth` or `wet`, the paint they lay also depends on
/// the surface they touch.
pub fn sweep_path(path: &[[f32; 2]], s: &Sweep) -> Vec<Stroke> {
    let (total, laid) = pieces(path);
    let laid: Vec<Piece> = laid.collect();
    let (s0, k) = (s.span.0, s.span.1 - s.span.0);
    let last = laid.len().saturating_sub(1);
    laid.iter()
        .enumerate()
        .map(|(j, &Piece { i, a, b, l, walked })| {
            let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
            let width = match s.width {
                Width::Even(w) => w,
                Width::Points(w) => (w[i] + w[i + 1]) * 0.5,
                Width::Nib(nib) => nib.mark(angle),
                Width::By(f) => f(i, angle),
            };
            let mid = walked + l / 2.0;
            Stroke {
                tool: s.tool,
                picked: match s.picked {
                    Picked::Under => None,
                    Picked::Same(c) => Some(c),
                    Picked::Along(f) => Some(f(s0 + k * (mid / total))),
                },
                along: s.along + mid,
                c: [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
                angle,
                len: l + width * 0.12,
                width,
                bend: s.bend,
                col: s.col,
                alt: s.alt,
                alt_share: s.alt_share,
                opacity: s.opacity,
                pickup: s.pickup,
                wet: s.wet,
                load: s.load,
                tooth: s.tooth,
                softness: s.softness,
                ridges: s.ridges,
                end: s.end,
                part: Some((
                    s.ident,
                    j == 0 && s.span.0 <= 0.0,
                    j == last && s.span.1 >= 1.0,
                )),
                span: (s0 + k * (walked / total), s0 + k * ((walked + l) / total)),
            }
        })
        .collect()
}

/// How strongly a sweep lays each piece of its path: given the canvas, the piece's middle and its direction.
type SweepWeight<'a> = dyn Fn(&Painting, [f32; 2], [f32; 2]) -> f32 + 'a;

/// One sweep of the brush along a path: the same bristles all the way, pressure and paint by how far along it is.
#[allow(clippy::too_many_arguments)]
fn sweep(
    p: &mut Painting,
    tool: Tool,
    path: &[[f32; 2]],
    width: f32,
    col: [f32; 3],
    alt: [f32; 3],
    opacity: f32,
    pickup: f32,
    load: f32,
    seed: u32,
    weight: &SweepWeight<'_>,
) {
    let (total, laid) = pieces(path);
    if total < 1.0 {
        return;
    }
    let ident = 0x4000_0000 | (h32(seed) >> 2);
    if trace() {
        eprintln!(
            "  SWEEP {ident:08x} n={} len={total:.1} from=({:.1},{:.1}) to=({:.1},{:.1}) w={width:.2}",
            path.len(),
            path[0][0],
            path[0][1],
            path[path.len() - 1][0],
            path[path.len() - 1][1]
        );
    }
    let picked = flat_under_sized(p.flat_at(), path[0][0], path[0][1], width * 0.3, p.canvas);
    for Piece { i, a, b, l, walked } in laid {
        let state = weight(
            p,
            [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
            [(b[0] - a[0]) / l, (b[1] - a[1]) / l],
        );
        if state > 0.04 {
            p.stroke(
                &Stroke {
                    c: [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
                    angle: (b[1] - a[1]).atan2(b[0] - a[0]),
                    len: l + width * 0.12,
                    width: width * (0.6 + 0.4 * state),
                    bend: 0.0,
                    col,
                    alt,
                    alt_share: ALT_SHARE,
                    tooth: 0.0,
                    softness: None,
                    ridges: 1.0,
                    end: None,
                    wet: 0.0,
                    opacity: opacity * state,
                    pickup,
                    load,
                    part: Some((ident, i == 0, i + 2 == path.len())),
                    span: (walked / total, (walked + l) / total),
                    tool,
                    picked: Some(picked),
                    along: walked + l / 2.0,
                },
                None,
            );
        }
    }
}

/// Cutting in: where a colour ends, the brush is drawn along the edge, just inside it.
#[allow(clippy::too_many_arguments)]
fn paint_contour(
    p: &mut Painting,
    pts: &[[f32; 2]],
    col: [f32; 3],
    alt: [f32; 3],
    width: f32,
    seed: u32,
    opacity: f32,
    body: f32,
    keep: f32,
    soft: f32,
) {
    if p.dynamics.contour <= 0. {
        return;
    }
    let opacity = (opacity * p.dynamics.contour).min(1.);
    for (path, share, ident) in hand_paths(pts, true, width, width * 0.42, seed, HAND_OUTLINE) {
        let id = seed ^ ident;
        sweep(
            p,
            Tool::Flat,
            &path,
            width,
            shifted(col, 0.95 + 0.10 * hf(id, 2), (hf(id, 3) - 0.5) * 0.8),
            alt,
            opacity * 0.88 * share,
            0.34,
            0.85 * body,
            id,
            &|p, q, t| found_edge(p, col, q, t, width * 1.5, keep, soft),
        );
    }
}

/// How much of a glaze a soft brush leaves at a point (`u` along its strokes, `v` across): never quite even, a
/// little more where the strokes overlapped and less where the brush ran thin. (The GPU has the same, strokes.wgsl.)
fn glaze_grain(u: f32, v: f32, z: f32, id: u32) -> f32 {
    0.74 + 0.16 * noise(u / (90.0 * z), v / (28.0 * z), id ^ 5)
        + 0.1 * noise(u / (16.0 * z), v / (3.4 * z), id)
}

/// The long axis of a set of points, as an angle (for the grain of a glaze).
fn axis_of(pts: &[[f32; 2]]) -> f32 {
    let n = pts.len().max(1) as f32;
    let c = [
        pts.iter().map(|q| q[0]).sum::<f32>() / n,
        pts.iter().map(|q| q[1]).sum::<f32>() / n,
    ];
    let (mut sxx, mut sxy, mut syy) = (0.0f32, 0.0f32, 0.0f32);
    for q in pts {
        let (dx, dy) = (q[0] - c[0], q[1] - c[1]);
        sxx += dx * dx;
        sxy += dx * dy;
        syy += dy * dy;
    }
    0.5 * (2.0 * sxy).atan2(sxx - syy)
}

/// A cast shadow, the way a painter indicates one: not a patch of dark paint, but a glaze over what it falls on.
/// `pts` is where it falls; `caster` (if known) what casts it. Its colour is derived from what it falls on and the
/// scene's light: at every point the paint it falls on is taken down by its own shadow colour (`shade_paint`: the
/// ambient light's hue worked in, see `Light::glaze_of`, and a value step as deep as the light is strong, `depth` 1
/// for a full shadow), so each colour under it stays itself, darker and in the colour of the light that fills it. (One glaze colour averaged over everything
/// under it turned a cream belly blue where the shadow also covered the sky.) Its edge is crisp where it leaves the caster and softens with distance
/// from it (the penumbra); `soft` (0 to 1) softens it all over (a form shadow's edges are lost).
fn paint_cast_shadow(
    p: &mut Painting,
    pts: &[[f32; 2]],
    caster: Option<&[[f32; 2]]>,
    depth: f32,
    soft: f32,
    id: u32,
) {
    let fade = FADE.with(|f| f.get()) * PREMIX.with(|p| p.get());
    if fade <= 0.002 || pts.len() < 3 {
        return;
    }
    let light = frame_light();
    let z = zoom();
    let thick = thickness(pts);
    // the widest the penumbra gets
    // (it widens with how far the shadow reaches from what casts it, as a real penumbra does)
    let ext = {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for q in pts {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        (hi[0] - lo[0]).max(hi[1] - lo[1])
    };
    // (but never so wide that a narrow shadow dissolves: a painter keeps it readable)
    let pen = (((thick * 0.2 + ext * 0.05).min(90.0 * z) + 3.0 * z) * (0.4 + 0.6 * soft.max(0.6)))
        .min(thick * 0.3 + 2.0 * z);
    let Some((mut m, o, sz)) = blurred_cover(pts, pen) else {
        return;
    };
    let reach = caster.map_or(1.0, |c| (thickness(c) * 1.2).max(30.0 * z));
    // how far each point is from what casts it, measured on a coarse grid and interpolated (it changes slowly)
    const G: usize = 4;
    let (gw, gh) = (sz[0] / G + 2, sz[1] / G + 2);
    let far: Vec<f32> = match caster {
        Some(c) => (0..gw * gh)
            .map(|i| {
                let q = [
                    ((i % gw) * G) as f32 + o[0] as f32 + 0.5,
                    ((i / gw) * G) as f32 + o[1] as f32 + 0.5,
                ];
                (-signed_depth(c, q, 0.0)).max(0.0)
            })
            .collect(),
        None => vec![],
    };
    for my in 0..sz[1] {
        for mx in 0..sz[0] {
            let v = &mut m[my * sz[0] + mx];
            if *v <= 0.0 {
                continue;
            }
            // how soft the edge is here: crisp next to what casts it, softer the further it falls from it
            let s = match caster {
                Some(_) if *v < 0.98 => {
                    let (gx, gy) = (mx / G, my / G);
                    let (fx, fy) = ((mx % G) as f32 / G as f32, (my % G) as f32 / G as f32);
                    let at = |x: usize, y: usize| far[y * gw + x];
                    let d = (at(gx, gy) * (1.0 - fx) + at(gx + 1, gy) * fx) * (1.0 - fy)
                        + (at(gx, gy + 1) * (1.0 - fx) + at(gx + 1, gy + 1) * fx) * fy;
                    (soft + (1.0 - soft) * smooth(0.0, reach, d)).clamp(0.0, 1.0)
                }
                Some(_) => soft,
                None => soft.max(0.5),
            };
            let w = 0.03 + 0.45 * s;
            *v = smooth(0.5 - w, 0.5 + w, *v);
        }
    }
    for v in &mut m {
        *v *= fade;
    }
    let glaze = light.glaze_of(depth);
    let (sn, cs) = (axis_of(pts) + std::f32::consts::FRAC_PI_2).sin_cos();
    let n = pts.len() as f32;
    let centre = [
        pts.iter().map(|q| q[0]).sum::<f32>() / n,
        pts.iter().map(|q| q[1]).sum::<f32>() / n,
    ];
    p.shade_area(&m, o, sz, glaze, centre, [sn, cs], h32(id ^ 0x51AD));
    // the plain picture: the shadow now lies on it, for whatever is painted over it later
    for my in 0..sz[1] {
        for mx in 0..sz[0] {
            let (x, y) = (mx as i32 + o[0], my as i32 + o[1]);
            let g = m[my * sz[0] + mx];
            if g > 0.0
                && x >= 0
                && y >= 0
                && x < WI as i32
                && y < HI as i32
                && p.visible_at(x as usize, y as usize)
            {
                let f = &mut p.flat[y as usize * WI + x as usize];
                let sh = shade_paint(*f, glaze.0, glaze.1, glaze.2);
                for k in 0..3 {
                    f[k] += (sh[k] - f[k]) * g;
                }
            }
        }
    }
}

/// A transparent wash of colour `col` at strength `k` over what is painted (a tint, a stain, a translucent shade):
/// a glaze, the paint below seen through it, its edges soft.
fn paint_glaze(p: &mut Painting, pts: &[[f32; 2]], col: [f32; 3], k: f32, id: u32) {
    let fade = FADE.with(|f| f.get());
    let k = (k * fade).clamp(0.0, 1.0);
    if k <= 0.002 || pts.len() < 3 {
        return;
    }
    let z = zoom();
    let thick = thickness(pts);
    let Some((mut m, o, sz)) = blurred_cover(pts, (thick * 0.08).min(8.0 * z) + 1.5 * z) else {
        return;
    };
    for v in &mut m {
        *v = smooth(0.3, 0.6, *v);
    }
    // a thin layer of a colour lets through what its pigment does not absorb
    let tint: [f32; 3] = std::array::from_fn(|c| 1.0 - k * (1.0 - col[c]));
    let (sn, cs) = (axis_of(pts)).sin_cos();
    let n = pts.len() as f32;
    let centre = [
        pts.iter().map(|q| q[0]).sum::<f32>() / n,
        pts.iter().map(|q| q[1]).sum::<f32>() / n,
    ];
    p.glaze_area(&m, o, sz, tint, centre, [sn, cs], h32(id ^ 0x61A2));
    for my in 0..sz[1] {
        for mx in 0..sz[0] {
            let (x, y) = (mx as i32 + o[0], my as i32 + o[1]);
            let g = m[my * sz[0] + mx];
            if g > 0.0
                && x >= 0
                && y >= 0
                && x < WI as i32
                && y < HI as i32
                && p.visible_at(x as usize, y as usize)
            {
                let f = &mut p.flat[y as usize * WI + x as usize];
                for c in 0..3 {
                    f[c] *= 1.0 - g * (1.0 - tint[c]);
                }
            }
        }
    }
}

/// What casts a drawn shadow: the film's named caster (the biggest shape of that family), or, if it names none, the
/// cast's shape nearest to it; none if there is neither.
fn caster_of(items: &[Item], shadow: &Item, cam: Option<Cam>) -> Option<Vec<[f32; 2]>> {
    let centre = |pts: &[[f32; 2]]| {
        let n = pts.len().max(1) as f32;
        [
            pts.iter().map(|q| q[0]).sum::<f32>() / n,
            pts.iter().map(|q| q[1]).sum::<f32>() / n,
        ]
    };
    let (sp, _) = screen(shadow, cam);
    let sc = centre(&sp);
    let shapes = items.iter().filter(|it| {
        matches!(it.kind, Kind::Shape { wash: Some(_), .. })
            && !matches!(it.role, Role::Shadow | Role::FormShadow)
    });
    match shadow.caster {
        Some(f) => shapes
            .filter(|it| it.family.starts_with(f))
            .map(|it| screen(it, cam).0)
            .max_by(|a, b| {
                thickness(a)
                    .total_cmp(&thickness(b))
                    .then(a.len().cmp(&b.len()))
            }),
        None => shapes
            .filter(|it| is_cast(&it.family))
            .map(|it| screen(it, cam).0)
            .min_by(|a, b| {
                let (ca, cb) = (centre(a), centre(b));
                ((ca[0] - sc[0]).hypot(ca[1] - sc[1]))
                    .total_cmp(&(cb[0] - sc[0]).hypot(cb[1] - sc[1]))
            }),
    }
}

/// The paint for a translucent material of colour `c`, with `behind` behind it, `light` (0 to 1) passing through it
/// and scattered by `diffuse` (0 clear .. 1 frosted). A painter mixes it, never overlays it: lit from behind, the
/// material's own colour goes lighter, richer and warmer (`backlit`); frosted, it is a light, softened version of
/// what is behind it, with a little of the material's own colour, laid on opaquely and scumbled.
fn translucent_paint(c: [f32; 3], behind: [f32; 3], light: f32, diffuse: f32) -> [f32; 3] {
    let (light, diffuse) = (light.clamp(0.0, 1.0), diffuse.clamp(0.0, 1.0));
    let lit = backlit(c, light);
    let frosted = pigment_mix(lift(behind, 0.35 + 0.25 * light), c, 0.25);
    std::array::from_fn(|i| lit[i] + (frosted[i] - lit[i]) * diffuse)
}

/// An opening (a bite in a leaf) through which `through` is seen, with `light` (0 to 1) coming through it, painted
/// as a painter does: not by erasing what it is cut in, but by painting what is seen there with that far layer's
/// own paint (lighter, and a touch of the light's colour, where light comes through), calm and clean as a far
/// plane is; its cut rim stated as the light dictates (dark against a dim view, the near surface's own backlit
/// colour where light comes through); and, where strong light comes through, a little of the near surface's own
/// backlit colour spilling round it.
fn paint_opening(
    p: &mut Painting,
    pts: &[[f32; 2]],
    through: [f32; 3],
    light: f32,
    rim: Option<([f32; 3], f32)>,
    id: u32,
) {
    let light = light.clamp(0.0, 1.0);
    let n = pts.len().max(1) as f32;
    let centre = [
        pts.iter().map(|q| q[0]).sum::<f32>() / n,
        pts.iter().map(|q| q[1]).sum::<f32>() / n,
    ];
    let thick = thickness(pts);
    let rad = pts
        .iter()
        .map(|q| (q[0] - centre[0]).hypot(q[1] - centre[1]))
        .fold(0.0f32, f32::max);
    // what the opening is cut in (the plain picture there before it), for its rim and the spill
    let near = flat_under(&p.flat, centre[0], centre[1], (rad * 0.7).max(1.0));
    let key = frame_light().key;
    let lifted = lift(through, 0.35 * light);
    let seen: [f32; 3] = std::array::from_fn(|i| lifted[i] + (key[i] - lifted[i]) * 0.2 * light);
    {
        let _mode = ModeGuard::set(Mode {
            clean: 1.0,
            model: 0.0,
            line: 0.0,
        });
        let _soft = SOFT.with(|s| s.replace(0.7));
        paint_form_band(
            p,
            pts,
            seen,
            shifted(seen, 1.04, 0.15),
            0.97,
            id,
            1.0,
            0.35,
            Tool::Filbert,
            0.0,
            0.0,
            false,
            false,
        );
        SOFT.with(|s| s.set(_soft));
    }
    if let Some((ink, w)) = rim {
        let dark: [f32; 3] = std::array::from_fn(|i| ink[i] * 0.55 + near[i] * 0.3);
        let lit = backlit(near, 1.0);
        let rc: [f32; 3] = std::array::from_fn(|i| dark[i] + (lit[i] - dark[i]) * light);
        paint_line(p, pts, true, rc, w, id ^ 0x1234, 1.0, None);
    }
    if light > 0.02 && thick > 4.0 * zoom() {
        // the light through it lights the near surface round it: the surface's own colour, backlit
        paint_glow(p, centre, rad * 2.2, backlit(near, 1.0), 0.3 * light);
    }
}

/// A glow round a light (`Rec::glows`), as a painter makes one: light paint scumbled thinly over the dark round
/// it, in short strokes that follow the circle, more of it near the light and less and less further out, so the
/// dark shows through broken at the rim. (The film draws its glows as additive light; the painter ignored them,
/// so a moon had no light round it at all.) Rings and strokes are fixed in number and scale with the glow, so a
/// glow that grows or shrinks keeps its strokes; each stroke is its paint let down with what it lands on.
fn paint_glow(p: &mut Painting, centre: [f32; 2], radius: f32, col: [f32; 3], a: f32) {
    let z = zoom();
    // (never more than a painter would lift the paint: light is a value and colour shift in it, not a sheet over it)
    let a = (a * FADE.with(|f| f.get()) * smooth(6.0 * z, 14.0 * z, radius)).min(0.6);
    if a <= 0.002 {
        return;
    }
    let r = radius.max(1.0);
    let o = [
        (centre[0] - r).floor() as i32 - 1,
        (centre[1] - r).floor() as i32 - 1,
    ];
    let e = [
        (centre[0] + r).ceil() as i32 + 1,
        (centre[1] + r).ceil() as i32 + 1,
    ];
    let (o, e) = (
        [o[0].max(0), o[1].max(0)],
        [e[0].min(WI as i32), e[1].min(HI as i32)],
    );
    if e[0] <= o[0] || e[1] <= o[1] {
        return;
    }
    let sz = [(e[0] - o[0]) as usize, (e[1] - o[1]) as usize];
    let mut m = vec![0.0f32; sz[0] * sz[1]];
    for y in 0..sz[1] {
        for x in 0..sz[0] {
            let t = ((x as i32 + o[0]) as f32 + 0.5 - centre[0])
                .hypot((y as i32 + o[1]) as f32 + 0.5 - centre[1])
                / r;
            if t < 1.0 {
                // light scattered by the air falls off quickly away from its source
                m[y * sz[0] + x] = (1.0 - t).powf(1.8);
            }
        }
    }
    // near the light the paint goes to its own colour; further out to the light's colour mixed (as pigment) with
    // the paint the light falls on there, as a painter mixes the halo from the sky's colour and the moon's
    let sky = flat_under(&p.flat, centre[0], centre[1], r * 0.3);
    let outer = pigment_mix(col, sky, 0.5);
    p.light_area(&m, o, sz, col, outer, a);
}

/// A drawn line or an outline. `lit`: for a closed outline, how strongly to paint the sides that face the light
/// (the far sides are always painted). `against`: for the outline of a shape, the shape's colour and how much of
/// the outline to keep where the shape meets its surroundings in the same value (lost and found; see `found_edge`).
fn paint_line(
    p: &mut Painting,
    pts: &[[f32; 2]],
    closed: bool,
    col: [f32; 3],
    width: f32,
    seed: u32,
    lit: f32,
    against: Option<([f32; 3], f32)>,
) {
    paint_line_with(p, pts, closed, col, width, seed, lit, 0.55, 0.93, against)
}

/// `load` 0 = ink (no body), `opacity` below 1 lets what is under it show.
#[allow(clippy::too_many_arguments)]
fn paint_line_with(
    p: &mut Painting,
    pts: &[[f32; 2]],
    closed: bool,
    col: [f32; 3],
    width: f32,
    seed: u32,
    lit: f32,
    load: f32,
    opacity: f32,
    against: Option<([f32; 3], f32)>,
) {
    let width = width.max(2.5);
    let side = if closed {
        let n = pts.len();
        (0..n)
            .map(|i| pts[i][0] * pts[(i + 1) % n][1] - pts[(i + 1) % n][0] * pts[i][1])
            .sum::<f32>()
            .signum()
    } else {
        0.0
    };
    // A fine line is one colour, loaded: a few hairs carrying a second, lighter paint broke a 3 px line into
    // stripes that read as grey. Broader lines keep their streaks.
    let fine = smooth(SMALLEST * zoom(), 2.5 * SMALLEST * zoom(), width);
    let streak = [0, 1, 2].map(|k| {
        shifted(col, 1.15, 0.3)[k] + (shifted(col, 1.4, 0.6)[k] - shifted(col, 1.15, 0.3)[k]) * fine
    });
    // an open line is drawn with a rigger, in long pulls, and takes almost nothing from what it crosses
    let (hand, pickup) = if closed {
        (HAND_OUTLINE, 0.16 * load / 0.55)
    } else {
        (HAND_LINE, 0.05 * load / 0.55)
    };
    for (path, share, ident) in hand_paths(pts, closed, width, 0.0, seed, hand) {
        let id = seed ^ ident.rotate_left(7);
        let path = &path;
        // the sweep may have been turned round to be pulled: which side is out depends on its direction
        let flip = if closed && path.len() > 2 {
            let (a, b) = (path[0], path[1]);
            let n = pts.len() as f32;
            let c = [
                pts.iter().map(|q| q[0]).sum::<f32>() / n,
                pts.iter().map(|q| q[1]).sum::<f32>() / n,
            ];
            let left = [-(b[1] - a[1]), b[0] - a[0]];
            if left[0] * (c[0] - a[0]) + left[1] * (c[1] - a[1]) > 0.0 {
                -1.0
            } else {
                1.0
            }
        } else {
            side
        };
        // lost and found: an edge is stated on the side away from the light and only hinted on the side towards
        // it, and only where the shape stands out from what it meets
        let weight = |p: &Painting, q: [f32; 2], t: [f32; 2]| -> f32 {
            if !closed {
                return 1.0;
            }
            let out = [-t[1] * flip, t[0] * flip];
            let w =
                lit + (1.0 - lit) * smooth(0.3, 0.6, (out[0] * 0.64 + out[1] * 0.77) * 0.5 + 0.5);
            match against {
                Some((shape, keep)) => {
                    w * found_edge(
                        p,
                        shape,
                        q,
                        t,
                        width * 1.5 + 3.0 * zoom(),
                        keep,
                        SOFT.with(|s| s.get()),
                    )
                }
                None => w,
            }
        };
        sweep(
            p,
            Tool::Round,
            path,
            width,
            shifted(col, 0.95 + 0.2 * hf(id, 4), 0.2),
            streak,
            opacity * share,
            pickup,
            load,
            id,
            &weight,
        );
    }
}

/// `oil <t> <out.png> [seed] [flags]`: one frame. Flags: "plain", "nolight", "nopigment", "mixed", "water".
/// Choose the device before painting and report any fallback.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(film: &Film, style: Style, choice: Choice, args: &[String]) -> Result<(), String> {
    set_style(style);
    let ran = pollster::block_on(use_device(choice))?;
    eprintln!("device: {ran}");
    let t: f64 = args
        .first()
        .and_then(|v| v.parse().ok())
        .ok_or("oil <t> <out.png> [seed]")?;
    let out = args.get(1).ok_or("oil <t> <out.png> [seed]")?;
    let seed: u32 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
    let flags = args.get(3).map(String::as_str).unwrap_or("");
    // all on unless asked otherwise: "plain" (neither), "nolight", "nopigment"
    LIGHT.store(
        !(flags.contains("plain") || flags.contains("nolight")),
        Ordering::Relaxed,
    );
    PIGMENT.store(
        !(flags.contains("plain") || flags.contains("nopigment")),
        Ordering::Relaxed,
    );
    MIXED.store(flags.contains("mixed"), Ordering::Relaxed);
    WATER.store(flags.contains("water"), Ordering::Relaxed);
    let px = painting_lit(film, t, seed, [0, 0], [WI, HI])?;
    if device() != ran {
        eprintln!("device: {}", device());
    }
    image::RgbImage::from_raw(WI as u32, HI as u32, px)
        .ok_or("image")?
        .save(out)
        .map_err(|e| e.to_string())
}

/// `oilclip <t0> <t1> <dir> [N]`: frames f00000.png… of a stretch of the film. Every shape's strokes are
/// seeded by what the shape IS (its name in the film), not by when it is drawn, so its brushwork travels with
/// it from frame to frame. **N = 0 (constant seed) is the house look**: stable painted
/// surfaces, no per-second repaint jumps (the owner rejected the jumps; verified 2026-10-18 — calm scenes
/// hold to ≈1.5 8-bit levels frame-to-frame). N > 0 reseeds the whole picture every N frames, which reads
/// as a once-per-N-frames repaint jump — do not use it for this film.
/// Choose the device before painting and report any fallback.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_clip(film: &Film, style: Style, choice: Choice, args: &[String]) -> Result<(), String> {
    set_style(style);
    let ran = pollster::block_on(use_device(choice))?;
    eprintln!("device: {ran}");
    use rayon::prelude::*;
    let num = |i: usize| args.get(i).and_then(|v| v.parse::<f64>().ok());
    let (t0, t1) = (
        num(0).ok_or("oilclip <t0> <t1> <dir> [N]")?,
        num(1).ok_or("oilclip <t0> <t1> <dir> [N]")?,
    );
    let dir = args.get(2).ok_or("oilclip <t0> <t1> <dir> [N]")?;
    let every = num(3).unwrap_or(0.0) as u32;
    MIXED.store(
        args.get(4).is_some_and(|f| f.contains("mixed")),
        Ordering::Relaxed,
    );
    WATER.store(
        args.get(4).is_some_and(|f| f.contains("water")),
        Ordering::Relaxed,
    );
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let n = ((t1 - t0) * 24.0).round() as u32;
    let t_start = std::time::Instant::now();
    (0..n).into_par_iter().try_for_each(|i| {
        let abs = ((t0 * 24.0).round() as u32) + i;
        let px = painting_lit(
            film,
            abs as f64 / 24.0,
            clip_seed(abs, every),
            [0, 0],
            [WI, HI],
        )?;
        let t0 = std::time::Instant::now();
        let r = image::RgbImage::from_raw(WI as u32, HI as u32, px)
            .ok_or("image")?
            .save(format!("{dir}/f{i:05}.png"))
            .map_err(|e| e.to_string());
        if timing() {
            eprintln!("TIMING png {:.3} s", t0.elapsed().as_secs_f64());
        }
        r
    })?;
    if device() != ran {
        eprintln!("device: {}", device());
    }
    eprintln!("{n} frames in {:.1} s", t_start.elapsed().as_secs_f64());
    Ok(())
}

/// The seed a clip frame is painted with: one for the whole clip (N = 0, the house look: brushwork holds and only
/// moves with what it paints), or a fresh painting every N frames (a deliberate boil, at 24/N repaints a second).
#[cfg(not(target_arch = "wasm32"))]
fn clip_seed(abs_frame: u32, every: u32) -> u32 {
    abs_frame.checked_div(every).map_or(1, |q| 1 + q)
}

/// One frame, painted and lit, as 8-bit RGB (WIDTH x HEIGHT).
/// Painted on the device [`use_device`] chose (the CPU until it is called). Under `auto` a frame
/// the GPU can't paint is painted on the CPU, and frames stay there ([`device`] says why). Under `gpu` that panics.
pub fn paint_frame(film: &Film, t: f64, seed: u32) -> Vec<u8> {
    paint_frame_in(film, t, seed, [0, 0], [WIDTH, HEIGHT])
}

/// Paint one frame and light only the given rectangle, for a page that shows only part of the frame.
/// Its 8-bit RGB is exactly that rectangle of [`paint_frame`], row by row (see [`Painting::lit_in`]).
pub fn paint_frame_in(
    film: &Film,
    t: f64,
    seed: u32,
    origin: [usize; 2],
    size: [usize; 2],
) -> Vec<u8> {
    // (no clock unless asked for: there is none on wasm32-unknown-unknown)
    let t0 = timing().then(std::time::Instant::now);
    let px =
        painting_lit(film, t, seed, origin, size).unwrap_or_else(|e| panic!("oil painter: {e}"));
    if let Some(t0) = t0 {
        eprintln!(
            "TIMING frame {:.3} s painted and lit ({} x {})",
            t0.elapsed().as_secs_f64(),
            size[0],
            size[1]
        );
    }
    px
}

/// [`paint_frame_in`], shown as it is painted: `reveal(k, rgb)` gets the rectangle, lit, as it stands after the
/// k-th of `steps` even steps through the frame's shapes (k = 1 .. steps - 1; their order is the painter's, back to
/// front). Paint laid by the observer in `begin` or `after` is included in the step ending there. With no observer
/// the finished rectangle is exactly `paint_frame_in`'s.
/// An error if the GPU could not paint the frame. Under `auto` frames are painted on the CPU
/// from then on, so paint it again with a fresh observer.
pub fn paint_frame_revealed(
    film: &Film,
    t: f64,
    seed: u32,
    origin: [usize; 2],
    size: [usize; 2],
    steps: usize,
    observer: Option<&mut dyn PaintObserver>,
    reveal: &mut dyn FnMut(usize, &[u8]),
) -> Result<Vec<u8>, String> {
    let record = on_gpu() && cfg!(not(target_arch = "wasm32"));
    let mut frame = FrameReveal::new(origin, size, steps, observer, reveal);
    let p = frame.plan(film, t, seed, record);
    #[cfg(not(target_arch = "wasm32"))]
    let mut p = p;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(r) = p.rec.take() {
        for (i, count) in frame.command_counts.into_iter().enumerate() {
            let rgb = recorded_lit(&mut p, &r.first(count), origin, size).or_else(reveal_failed)?;
            reveal(i + 1, &rgb);
        }
        return recorded_lit(&mut p, &r, origin, size).or_else(reveal_failed);
    }
    Ok(p.lit_in(origin, size))
}

/// One frame's paint colour before the relief is lit (linear 0-1 RGB, WIDTH x HEIGHT): for tests of steadiness.
pub fn paint_frame_colour(film: &Film, t: f64, seed: u32) -> Vec<[f32; 3]> {
    painting(film, t, seed)
        .unwrap_or_else(|e| panic!("oil painter: {e}"))
        .col
}

/// The canvas size every frame is painted at.
pub const WIDTH: usize = WI;
pub const HEIGHT: usize = HI;

/// A GPU failure while revealing: under `auto` later frames go to the CPU; this one is an error.
fn reveal_failed(e: String) -> Result<Vec<u8>, String> {
    gpu_failed(&e)?;
    Err(e)
}

/// One frame of the film, painted and lit over `origin`/`size` (exactly `Painting::lit_in`'s pixels on the CPU; on
/// the GPU the strokes and the light go in one submission and only the lit pixels come back).
fn painting_lit(
    film: &Film,
    t: f64,
    seed: u32,
    origin: [usize; 2],
    size: [usize; 2],
) -> Result<Vec<u8>, String> {
    #[cfg(not(target_arch = "wasm32"))]
    if on_gpu() {
        let mut p = plan_frame(film, t, seed, true);
        if let Some(r) = p.rec.take() {
            match recorded_lit(&mut p, &r, origin, size) {
                Ok(rgb) => return Ok(rgb),
                Err(e) => gpu_failed(&e)?,
            }
        } else {
            return Ok(p.lit_in(origin, size));
        }
    }
    Ok(plan_frame(film, t, seed, false).lit_in(origin, size))
}

/// `recorded_lit_async`, blocking until the GPU is done (native only).
#[cfg(not(target_arch = "wasm32"))]
fn recorded_lit(
    p: &mut Painting,
    r: &gpu::Recorder,
    origin: [usize; 2],
    size: [usize; 2],
) -> Result<Vec<u8>, String> {
    pollster::block_on(recorded_lit_async(p, r, origin, size))
}

/// The recorded strokes laid on the GPU and lit there over `origin`/`size`; watercolour is lit on the CPU (its paper
/// grain is one sequential random stream).
async fn recorded_lit_async(
    p: &mut Painting,
    r: &gpu::Recorder,
    origin: [usize; 2],
    size: [usize; 2],
) -> Result<Vec<u8>, String> {
    if WATER.load(Ordering::Relaxed) {
        (p.col, p.thick) = gpu::render_async(r).await?;
        Ok(p.lit_in(origin, size))
    } else {
        gpu::render_lit_async(r, &p.lighting(origin, size)).await
    }
}

/// One frame of the film, painted (before the relief is lit).
fn painting(film: &Film, t: f64, seed: u32) -> Result<Painting, String> {
    #[cfg(not(target_arch = "wasm32"))]
    if on_gpu() {
        let mut p = plan_frame(film, t, seed, true);
        match finish(&mut p) {
            Ok(()) => return Ok(p),
            Err(e) => gpu_failed(&e)?,
        }
    }
    let mut p = plan_frame(film, t, seed, false);
    finish(&mut p)?;
    Ok(p)
}

/// Await the GPU in a browser. Only a required GPU can return an error.
pub async fn paint_frame_async(film: &Film, t: f64, seed: u32) -> Result<Vec<u8>, String> {
    paint_frame_async_in(film, t, seed, [0, 0], [WIDTH, HEIGHT]).await
}

/// [`paint_frame_async`] with only one rectangle lit, for a page that shows only part of the frame.
/// Its 8-bit RGB is exactly that rectangle of the whole frame, row by row (see [`Painting::lit_in`]).
pub async fn paint_frame_async_in(
    film: &Film,
    t: f64,
    seed: u32,
    origin: [usize; 2],
    size: [usize; 2],
) -> Result<Vec<u8>, String> {
    let mut p = plan_frame(film, t, seed, on_gpu());
    if let Some(r) = p.rec.take() {
        match recorded_lit_async(&mut p, &r, origin, size).await {
            Ok(result) => return Ok(result),
            Err(e) => {
                gpu_failed(&e)?;
                p = plan_frame(film, t, seed, false);
            }
        }
    }
    Ok(p.lit_in(origin, size))
}

/// [`paint_frame_revealed`] with the GPU renders awaited, as in [`paint_frame_async_in`].
/// An error if the GPU could not paint the frame. Under `auto` frames are painted on the CPU
/// from then on, so paint it again with a fresh observer.
pub async fn paint_frame_async_revealed(
    film: &Film,
    t: f64,
    seed: u32,
    origin: [usize; 2],
    size: [usize; 2],
    steps: usize,
    observer: Option<&mut dyn PaintObserver>,
    reveal: &mut dyn FnMut(usize, &[u8]),
) -> Result<Vec<u8>, String> {
    let mut frame = FrameReveal::new(origin, size, steps, observer, reveal);
    let mut p = frame.plan(film, t, seed, on_gpu());
    if let Some(r) = p.rec.take() {
        for (i, count) in frame.command_counts.into_iter().enumerate() {
            let rgb = recorded_lit_async(&mut p, &r.first(count), origin, size)
                .await
                .or_else(reveal_failed)?;
            reveal(i + 1, &rgb);
        }
        return recorded_lit_async(&mut p, &r, origin, size)
            .await
            .or_else(reveal_failed);
    }
    Ok(p.lit_in(origin, size))
}

struct FrameReveal<'observer, 'reveal> {
    items: usize,
    painted: usize,
    origin: [usize; 2],
    size: [usize; 2],
    steps: usize,
    next: usize,
    inner: Option<&'observer mut dyn PaintObserver>,
    reveal: &'reveal mut dyn FnMut(usize, &[u8]),
    /// GPU command count at each step, in reveal order.
    command_counts: Vec<usize>,
}

impl<'observer, 'reveal> FrameReveal<'observer, 'reveal> {
    fn new(
        origin: [usize; 2],
        size: [usize; 2],
        steps: usize,
        inner: Option<&'observer mut dyn PaintObserver>,
        reveal: &'reveal mut dyn FnMut(usize, &[u8]),
    ) -> Self {
        Self {
            items: 0,
            painted: 0,
            origin,
            size,
            steps,
            next: 1,
            inner,
            reveal,
            command_counts: Vec::new(),
        }
    }

    fn plan(&mut self, film: &Film, t: f64, seed: u32, record: bool) -> Painting {
        plan_frame_observed(film, t, seed, record, |items| {
            self.items = items;
            Some(self)
        })
    }

    fn show_steps(&mut self, p: &Painting) {
        while self.next < self.steps {
            // Round k * n / steps, including ties up, without overflowing usize.
            let end = (self.next as u128 * self.items as u128 + (self.steps / 2) as u128)
                / self.steps as u128;
            if end != self.painted as u128 {
                break;
            }
            if let Some(count) = p.recorded_strokes() {
                self.command_counts.push(count);
            } else {
                (self.reveal)(self.next, &p.lit_in(self.origin, self.size));
            }
            self.next += 1;
        }
    }
}

impl PaintObserver for FrameReveal<'_, '_> {
    fn begin(&mut self, p: &mut Painting) {
        if let Some(inner) = &mut self.inner {
            inner.begin(p);
        }
        // A short or empty frame can have steps ending before the first shape.
        self.show_steps(p);
    }
    fn prepare(&mut self, p: &mut Painting, item: &Item) {
        if let Some(inner) = &mut self.inner {
            inner.prepare(p, item);
        }
    }
    fn before(&mut self, p: &Painting, item: &Item) {
        if let Some(inner) = &mut self.inner {
            inner.before(p, item);
        }
    }
    fn after(&mut self, p: &mut Painting, item: &Item) {
        if let Some(inner) = &mut self.inner {
            inner.after(p, item);
        }
        self.painted += 1;
        self.show_steps(p);
    }
    fn after_lit(&mut self, p: &mut Painting, item: &Item, light: Option<&FormLight>) {
        if let Some(inner) = &mut self.inner {
            inner.after_lit(p, item, light);
        }
        self.painted += 1;
        self.show_steps(p);
    }
}

/// Plan and paint a frame's strokes; with `record`, the strokes are written down for the GPU instead of laid
/// (`finish` lays them).
/// An editor can preserve per-pixel surface ownership around each semantic item.
/// The ordinary painter is unchanged when no observer is supplied.
pub trait PaintObserver {
    fn begin(&mut self, _p: &mut Painting) {}
    fn prepare(&mut self, p: &mut Painting, item: &Item) {
        self.before(p, item);
    }
    fn before(&mut self, p: &Painting, item: &Item);
    fn after(&mut self, p: &mut Painting, item: &Item);
    /// As `after`, with the light the item was painted in: its [`FormLight`] when the frame painted it as a shape,
    /// None for what it did not (a glow, a line, a small accent). By default, `after`.
    fn after_lit(&mut self, p: &mut Painting, item: &Item, light: Option<&FormLight>) {
        let _ = light;
        self.after(p, item);
    }
}
pub fn paint_frame_observed(
    film: &Film,
    t: f64,
    seed: u32,
    observer: &mut dyn PaintObserver,
) -> Vec<u8> {
    plan_frame_observed(film, t, seed, false, |_| Some(observer)).lit()
}
/// The observed oil pass with batched GPU strokes. Observers must attach visibility
/// to recorded commands instead of restoring pixels. Unsupported media return an error.
pub async fn paint_frame_observed_gpu(
    film: &Film,
    t: f64,
    seed: u32,
    observer: &mut dyn PaintObserver,
) -> Result<Vec<u8>, String> {
    let mut p = plan_frame_observed(film, t, seed, true, |_| Some(observer));
    let r = p
        .rec
        .take()
        .ok_or("This paint style cannot be recorded for the GPU")?;
    let size = p.canvas;
    recorded_lit_async(&mut p, &r, [0, 0], size).await
}
fn plan_frame(film: &Film, t: f64, seed: u32, record: bool) -> Painting {
    plan_frame_observed(film, t, seed, record, |_| None)
}
fn plan_frame_observed<'a>(
    film: &Film,
    t: f64,
    seed: u32,
    record: bool,
    observe: impl FnOnce(usize) -> Option<&'a mut dyn PaintObserver>,
) -> Painting {
    DEPTH.store(std::env::var("OIL_DEPTH").is_ok(), Ordering::Relaxed);
    let rec = film.record(film.shot_at(t), t);
    // test hook: OIL_ZOOM multiplies the camera's zoom (to check that brushwork scales with it and is not re-planned)
    let cam = rec.cam.map(|mut c| {
        c.zoom *= std::env::var("OIL_ZOOM")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(1.0);
        c
    });
    // a film may prime its canvas with a colour of its own (the canvas page: its linen)
    let mut p = if let Some(g) = style()
        .ground
        .filter(|_| !WATER.load(Ordering::Relaxed) && !MIXED.load(Ordering::Relaxed))
    {
        Painting::on_ground(vec![rgb01(g); WI * HI])
    } else {
        Painting::new()
    };
    p.dynamics.stroke_scale = style().stroke_scale;
    // GPU: everything is planned here as usual, and the strokes are laid on the GPU at the end. (Watercolour,
    // mixed media and bite holes paint the canvas directly here, so those frames stay on the CPU.)
    if record
        && !WATER.load(Ordering::Relaxed)
        && !MIXED.load(Ordering::Relaxed)
        && style().leaf_tags.is_empty()
    {
        p.rec = Some(Box::new(gpu::Recorder::new(p.col.clone())));
    }
    p.view = cam.map_or(1.0, |c| c.zoom as f32).clamp(0.25, 6.0);
    // the light the frame is seen in: the shot's own, else the film's, else a plain light from the upper left (a
    // light's place, drawn in the camera's world, is seen through the camera like any shape)
    let light = {
        let world = |p: [f64; 2]| cam.map_or(p, |c| c.to_screen(p[0], p[1]));
        let (l, at) = match rec.lighting {
            Some((l, on_screen)) => (l, l.key_at.map(|p| if on_screen { p } else { world(p) })),
            None => {
                let l = style().lighting.unwrap_or(PLAIN_LIGHT);
                (l, l.key_at.map(world))
            }
        };
        Light::from(&l, at.map(|p| [p[0] as f32, p[1] as f32]), style().palette)
    };
    FRAME_LIGHT.with(|f| f.set(Some(light)));
    // what is being looked at: the film's subjects (its outlined, smaller shapes), as one group
    if LIGHT.load(Ordering::Relaxed) {
        let (mut sum, mut wsum) = ([0.0f32; 2], 0.0f32);
        for it in &rec.items {
            if let (Kind::Shape { wash: Some(_), .. }, true) = (&it.kind, is_cast(&it.family)) {
                let (pts, _) = screen(it, cam);
                let n = pts.len() as f32;
                let m = [
                    pts.iter().map(|q| q[0]).sum::<f32>() / n,
                    pts.iter().map(|q| q[1]).sum::<f32>() / n,
                ];
                let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
                for q in &pts {
                    for k in 0..2 {
                        lo[k] = lo[k].min(q[k]);
                        hi[k] = hi[k].max(q[k]);
                    }
                }
                let ext = (hi[0] - lo[0]).max(hi[1] - lo[1]);
                if ext < 900.0 && m[0] > 0.0 && m[1] > 0.0 && m[0] < WI as f32 && m[1] < HI as f32 {
                    let w = (hi[0] - lo[0]) * (hi[1] - lo[1]);
                    sum = [sum[0] + m[0] * w, sum[1] + m[1] * w];
                    wsum += w;
                }
            }
        }
        let focus = if wsum > 0.0 {
            [sum[0] / wsum, sum[1] / wsum]
        } else {
            [WI as f32 / 2.0, HI as f32 / 2.0]
        };
        SCENE.with(|s| {
            s.set(Some(Scene {
                l: light,
                focus,
                reach: 0.34 * WI as f32 * p.view,
            }))
        });
    }
    // the canvas as it stood before the last leaf was painted, and that leaf's colour (see the bite holes below)
    let bare = p.flat.clone();
    let mut under_leaf: Option<UnderLeaf> = None;
    let (mut holes_end, mut holes_painted) = (0usize, false);
    // DEPTH v2: the atmospheric veil is this frame's own early sky (what everything far sits inside)
    if DEPTH.load(Ordering::Relaxed) {
        let (mut sum, mut n) = ([0.0f32; 3], 0usize);
        for it in rec.items.iter().take(12) {
            if let Kind::Shape {
                wash: Some((c, _)), ..
            } = it.kind
            {
                let q = rgb01(c);
                sum = [sum[0] + q[0], sum[1] + q[1], sum[2] + q[2]];
                n += 1;
            }
        }
        if n > 0 {
            VEIL.with(|v| v.set([sum[0] / n as f32, sum[1] / n as f32, sum[2] / n as f32]));
        }
    }
    let total = rec.items.len().max(1) as f32;
    let progress = PROGRESS.with(|p| p.get());
    let n_items = rec.items.len().max(1) as f32;
    let frame_items: &[Item] = &rec.items;
    let mut observer = observe(rec.items.len());
    if let Some(o) = observer.as_deref_mut() {
        o.begin(&mut p);
    }
    let mut previous: Option<&Item> = None;
    let mut light = None;
    for (i, it) in rec.items.iter().enumerate() {
        if let Some(o) = observer.as_deref_mut() {
            if let Some(item) = previous {
                o.after_lit(&mut p, item, light.as_ref());
            }
            o.prepare(&mut p, it);
        }
        previous = Some(it);
        light = None;
        if let Some(f) = progress {
            f(i as f32 / n_items);
        }
        let (pts, zoom) = screen(it, cam);
        ZOOM.with(|z| z.set(zoom));
        let _ = total;
        // the asset declares its depth; the style map does the rest
        BAND.with(|b| b.set(band_of(&it.family)));
        SOFT.with(|s| s.set(softness(&it.family)));
        // A fade or a flash (fx::flash, world::fade, the whip-pan's cover) is the film's own transition, not a
        // thing in the picture: a sheet of colour over the whole frame at the film's opacity. It is glazed over
        // the painting as it stands, exactly as strong as the film asks, so a fade really fades. (Painted as
        // strokes at 0.97 it hid the whole frame until the very last frame of the fade and then vanished at once
        // — the film's opening fade-in was a hard cut; painted as strokes at the film's opacity, its 1,400
        // translucent strokes smeared streaks over everything.) An iris is a shape and is painted as one.
        if let (
            true,
            Kind::Shape {
                wash: Some((c, op)),
                fill: None,
                ..
            },
        ) = (
            it.screen && !it.family.starts_with("iris") && covers_canvas(&pts),
            &it.kind,
        ) {
            glaze(&mut p, rgb01(*c), *op as f32);
            continue;
        }
        let tag = it
            .id
            .rsplit('.')
            .next()
            .and_then(|s| s.split('#').next())
            .unwrap_or("");
        if let (
            true,
            Kind::Shape {
                wash: Some((c, _)), ..
            },
        ) = (style().leaf_tags.contains(&tag), &it.kind)
        {
            under_leaf = Some((p.col.clone(), p.flat.clone(), p.thick.clone(), rgb01(*c)));
        }
        let is_hole = style().hole_tags.contains(&tag);
        // A bite hole is an opening, not a patch of paint. The film draws it as a shape in the colour of whatever is
        // behind the leaf; the painter instead leaves the leaf's paint off there, so what was painted before the
        // leaf shows through, at its own level, with the leaf's shadow falling into it and its cut edge around it.
        // A leaf's holes are opened together, so that holes run into one another as one opening.
        if let (true, true, Some((col0, flat0, thick0, leaf))) =
            (is_hole, i >= holes_end, &under_leaf)
        {
            holes_end = i;
            let mut gap = vec![0.0f32; WI * HI];
            let mut reach = 0.0f32;
            while let Some(h) = rec.items.get(holes_end).filter(|h| h.id.contains("hole")) {
                holes_end += 1;
                let (hp, hz) = screen(h, cam);
                let Some((m, o, sz)) = shape_mask(&hp, 1.0) else {
                    continue;
                };
                if sz[0].max(sz[1]) < (9.0 * hz) as usize + 6 {
                    continue;
                }
                // the cut edge is stated on the leaf first; opening the holes takes away what of it falls in one
                if let Kind::Shape {
                    ink: Some((ic, w)), ..
                } = h.kind
                {
                    let ic = rgb01(ic);
                    let edge = [
                        ic[0] * 0.55 + leaf[0] * 0.3,
                        ic[1] * 0.55 + leaf[1] * 0.3,
                        ic[2] * 0.55 + leaf[2] * 0.3,
                    ];
                    let name = h
                        .family
                        .bytes()
                        .chain(h.id.bytes())
                        .fold(2166136261u32, |a, b| (a ^ b as u32).wrapping_mul(16777619));
                    ZOOM.with(|z| z.set(hz));
                    paint_line(
                        &mut p,
                        &hp,
                        true,
                        edge,
                        (w as f32 * hz * 2.2).max(SMALLEST * hz * 0.8),
                        seed.wrapping_mul(7919) ^ name ^ 0x1234,
                        0.1,
                        None,
                    );
                }
                for y in 0..sz[1] {
                    for x in 0..sz[0] {
                        let j = (y + o[1] as usize) * WI + x + o[0] as usize;
                        gap[j] = gap[j].max(m[y * sz[0] + x]);
                    }
                }
                reach = reach.max((sz[0].min(sz[1]) as f32 * 0.14).min(12.0 * hz));
            }
            ZOOM.with(|z| z.set(zoom));
            let light = scene().map_or([-0.64, -0.77], |sc| sc.l.dir);
            let at = |x: f32, y: f32| -> f32 {
                let (gx, gy) = (x.round() as i32, y.round() as i32);
                if gx < 0 || gy < 0 || gx >= WI as i32 || gy >= HI as i32 {
                    1.0
                } else {
                    gap[gy as usize * WI + gx as usize]
                }
            };
            let (mut open, mut empty) = (0u32, 0u32);
            for j in 0..WI * HI {
                open += (gap[j] > 0.5) as u32;
                empty += (gap[j] > 0.5 && flat0[j] == bare[j]) as u32;
            }
            // nothing was painted behind this leaf: the hole's own colour is all there is to see through it
            holes_painted = empty * 2 > open;
            for j in 0..WI * HI {
                let k = gap[j];
                if k <= 0.0 {
                    continue;
                }
                // the leaf stands off the ground: towards the light, its edge shades what is seen through
                let (xf, yf) = ((j % WI) as f32, (j / WI) as f32);
                let sh = if holes_painted {
                    0.0
                } else {
                    0.5 * (1.0
                        - 0.5
                            * (at(xf + light[0] * reach, yf + light[1] * reach)
                                + at(xf + light[0] * reach * 0.5, yf + light[1] * reach * 0.5)))
                };
                let cool = [1.0 - sh, 1.0 - sh * 0.9, 1.0 - sh * 0.66];
                for q in 0..3 {
                    p.col[j][q] += (col0[j][q] * cool[q] - p.col[j][q]) * k;
                    p.flat[j][q] += (flat0[j][q] - p.flat[j][q]) * k;
                }
                p.thick[j] += (thick0[j] - p.thick[j]) * k;
            }
        }
        if is_hole && under_leaf.is_some() && !holes_painted {
            continue;
        }
        // specks too small to be a brush mark
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for q in &pts {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        // (a speck arrives and leaves by degrees as it crosses the size of a brush mark, never in one frame)
        let speck = smooth(7.0 * zoom, 11.0 * zoom, (hi[0] - lo[0]).max(hi[1] - lo[1]));
        if speck <= 0.002 {
            continue;
        }
        let _speck = Fade::set(speck);
        let _ = i;
        let name = it
            .family
            .bytes()
            .chain(it.id.bytes())
            .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
        let id = seed.wrapping_mul(7919) ^ name;
        if trace() {
            eprintln!(
                "ITEM {i} {} {} id={id:08x} kind={} lo=({:.1},{:.1}) hi=({:.1},{:.1}) z={zoom:.4}",
                it.family,
                it.id,
                match &it.kind {
                    Kind::Shape {
                        wash, fill, ink, ..
                    } => format!(
                        "S w={:?} f={:?} i={:?}",
                        wash.map(|w| w.1),
                        fill.map(|w| w.1),
                        ink.map(|w| w.1)
                    ),
                    Kind::Line { width, .. } => format!("L {width:.2}"),
                    _ => "G".into(),
                },
                lo[0],
                lo[1],
                hi[0],
                hi[1]
            );
        }
        let (ext_max, ext_min) = (
            (hi[0] - lo[0]).max(hi[1] - lo[1]),
            (hi[0] - lo[0]).min(hi[1] - lo[1]),
        );
        // decisions about a shape go by its size in the film's world, not by how big the camera makes it just now
        let small_brush = SMALLEST * zoom;
        // Mixed media, sparingly: watercolour only for what is far away or has no substance (the sky, the distance,
        // and the film's own soft, unoutlined watercolour shapes). Everything with body is in oil.
        let airy = style().airy.iter().any(|f| it.family.starts_with(f))
            || matches!(
                it.kind,
                Kind::Shape {
                    wash: None,
                    ink: None,
                    ..
                }
            );
        if WATER.load(Ordering::Relaxed)
            || (MIXED.load(Ordering::Relaxed) && !is_cast(&it.family) && airy)
        {
            // scenery: watercolour on the paper. The flat colour is one even wash; the film's watercolour layer is a
            // second, cloudier one over it; lines and outlines are ink.
            let n0 = pts.len() as f32;
            let centre = [
                pts.iter().map(|q| q[0]).sum::<f32>() / n0,
                pts.iter().map(|q| q[1]).sum::<f32>() / n0,
            ];
            let quiet = |c: [f32; 3]| scene().map_or(c, |sc| sc.quiet(c, centre));
            match it.kind {
                Kind::Shape {
                    wash, fill, ink, ..
                } => {
                    if let Some((c, op)) = wash {
                        brush_wash(&mut p, &pts, quiet(rgb01(c)), op as f32);
                        if let Some((m, o, sz)) = shape_mask(&pts, 1.0) {
                            for y in 0..sz[1] {
                                for x in 0..sz[0] {
                                    let (px, py) = (x as i32 + o[0], y as i32 + o[1]);
                                    if m[y * sz[0] + x] >= 0.5
                                        && px >= 0
                                        && py >= 0
                                        && (px as usize) < WI
                                        && (py as usize) < HI
                                    {
                                        p.flat[py as usize * WI + px as usize] = quiet(rgb01(c));
                                        p.wet[py as usize * WI + px as usize] = 1.0;
                                    }
                                }
                            }
                        }
                    }
                    if let Some((c, op)) = fill {
                        brush_fill(
                            &mut p,
                            &pts,
                            quiet(rgb01(c)),
                            op as f32,
                            it.wc[0] as f32,
                            it.wc[1] as f32,
                            it.wc[2] as f32,
                            id ^ 0x77,
                        );
                    }
                    if let Some((c, w)) = ink {
                        brush_stroke(&mut p, &pts, true, rgb01(c), w as f32 * zoom, id ^ 0x1234);
                    }
                }
                Kind::Line { col, width, .. } => brush_stroke(
                    &mut p,
                    &pts,
                    false,
                    rgb01(col),
                    width as f32 * zoom,
                    id ^ 0x4321,
                ),
                Kind::Glow { .. } => {}
            }
            continue;
        }
        match it.kind {
            Kind::Shape {
                wash, fill, ink, ..
            } => {
                let Some((c, op)) = wash.or(fill) else {
                    if let Some((c, w)) = ink {
                        paint_line(
                            &mut p,
                            &pts,
                            true,
                            rgb01(c),
                            w as f32 * zoom * 1.5,
                            id ^ 0x1234,
                            0.5,
                            None,
                        );
                    }
                    continue;
                };
                let mut c = rgb01(c);
                let n0 = pts.len() as f32;
                let centre = [
                    pts.iter().map(|q| q[0]).sum::<f32>() / n0,
                    pts.iter().map(|q| q[1]).sum::<f32>() / n0,
                ];
                if let Some(sc) = scene() {
                    c = sc.quiet(c, centre);
                }
                // DEPTH v2: the band's recipe paints it — hue pulled toward the veil, the brush the recipe gives,
                // the paint as thick as the recipe says, fused as wet as the recipe wants. Subject bands fall
                // through with today's numbers exactly.
                let rec = recipe();
                c = towards_veil(c, rec.veil);
                // the watercolour layer becomes broken colour: some bristles carry it
                let alt = match (wash, fill) {
                    (Some(_), Some((f, _))) => {
                        scene().map_or(rgb01(f), |sc| sc.quiet(rgb01(f), centre))
                    }
                    _ => shifted(c, 1.12, 0.5),
                };
                // Oil paint is opaque: a wash is laid at the reference's 0.97 however faint the film drew it. A
                // translucent wash (an eye's shade at 35 %, a sheen on the water, a star twinkling, the sun going
                // down) is instead MIXED on the palette: each stroke's paint is the wash colour let down with what
                // it lands on, by the film's opacity (see PREMIX in Painting::stroke). Laying the strokes
                // themselves at low opacity (glm's change) glazed thin streaks of every stroke over whatever was
                // there, which read as smeared, dirty paint. Only right at the bottom does a wash fade out, so it
                // leaves no pop when it is gone. (Full-frame fades and flashes never get here: they are glazed
                // over the finished picture, above.)
                let op = op as f32;
                if wash.is_some() && op < 0.004 {
                    continue;
                }
                let opacity = if wash.is_some() {
                    0.97 * smooth(0.0, 0.12, op)
                } else {
                    (op * 1.1).clamp(0.3, 0.9)
                };
                // A shape too thin for an outline down each side (a strap, a twig drawn as a shape) has no room for
                // two dark lines and its colour between: it is painted as one line of its own colour gone a little
                // towards the outline's. (Its outline, at least 4 px a side, used to swallow a 5 px shape whole and
                // run close ones together.)
                let thick = thickness(&pts);
                let ink_w = ink.map(|(_, w)| (w as f32 * zoom * 1.5).max(small_brush * 0.6));
                let room = ink_w.map_or(1.0, |iw| smooth(1.5 * iw, 3.0 * iw, thick));
                if let (Some((ic, _)), true) = (ink, room < 1.0) {
                    let ic = rgb01(ic);
                    let edge = [
                        ic[0] * 0.55 + c[0] * 0.3,
                        ic[1] * 0.55 + c[1] * 0.3,
                        ic[2] * 0.55 + c[2] * 0.3,
                    ];
                    c = std::array::from_fn(|k| c[k] + (edge[k] - c[k]) * 0.35 * (1.0 - room));
                }
                // What the shape is decides how it is painted (see `brushworks_paint::Role`). A shadow or a glaze is
                // not paint laid over what is there but a glaze through which it shows.
                match it.role {
                    Role::Shadow | Role::FormShadow => {
                        let caster = (it.role == Role::Shadow)
                            .then(|| caster_of(frame_items, it, cam))
                            .flatten();
                        // (the film's opacity says how present the shadow is, not how dark: it arrives by degrees)
                        let _present = Fade::set((op / 0.3).min(1.0));
                        let (depth, soft) = if it.role == Role::Shadow {
                            (1.0, 0.15)
                        } else {
                            (0.7, 1.0)
                        };
                        paint_cast_shadow(&mut p, &pts, caster.as_deref(), depth, soft, id);
                        continue;
                    }
                    Role::Glaze => {
                        paint_glaze(&mut p, &pts, c, op.min(1.0), id);
                        continue;
                    }
                    Role::Opening => {
                        let _present = Fade::set(smooth(0.0, 0.12, op));
                        // what is seen through it: what the film says, else what was painted behind the thing it is cut
                        // in, there
                        let through = it.optics.behind.map(rgb01).unwrap_or_else(|| {
                            flat_under(
                                &p.behind,
                                centre[0],
                                centre[1],
                                (thickness(&pts) * 0.25).max(1.0),
                            )
                        });
                        let rim = ink.map(|(ic, _)| (rgb01(ic), ink_w.unwrap_or(small_brush)));
                        paint_opening(&mut p, &pts, through, it.optics.light as f32, rim, id);
                        continue;
                    }
                    Role::Translucent => {
                        // painted on, in paint mixed for what the eye sees through it (see `translucent_paint`)
                        // (what is behind it is whatever is painted there before it)
                        let behind = it.optics.behind.map(rgb01).unwrap_or_else(|| {
                            flat_under(&p.flat, centre[0], centre[1], (thick * 0.3).max(2.0))
                        });
                        c = translucent_paint(
                            c,
                            behind,
                            it.optics.light as f32,
                            it.optics.diffuse as f32,
                        );
                        // (frosted: softened, its edges lost into what is behind)
                        SOFT.with(|s| s.set(s.get().max(it.optics.diffuse as f32)));
                    }
                    _ => {}
                }
                let behind_r = (thick * 0.3).max(2.0 * zoom);
                let behind = flat_under(&p.flat, centre[0], centre[1], behind_r);
                let behind_wet = wet_under(&p.wet, centre[0], centre[1], behind_r);
                // Unlabelled, a translucent wash darker than what it lies on is a glaze (an eye's shade, a stain),
                // by degrees of how translucent and how much darker it is.
                let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
                let glaze_k = if it.role == Role::Auto && wash.is_some() && fill.is_none() {
                    smooth(0.85, 0.7, op) * smooth(0.02, 0.08, lum(behind) - lum(c)) * behind_wet
                } else {
                    0.0
                };
                if glaze_k > 0.001 {
                    let _g = Fade::set(glaze_k);
                    paint_glaze(&mut p, &pts, c, op.min(1.0), id);
                }
                if glaze_k > 0.999 {
                    continue;
                }
                let _paint = Fade::set(1.0 - glaze_k);
                // A light source (labelled, or a pale shape on dark paint, which reads as one: a moon, a lit window)
                // is clean, luminous paint, softly modelled, with no band cut in round it. A highlight is clean,
                // loaded paint.
                let light_k = match it.role {
                    Role::Light => 1.0,
                    Role::Auto if !is_cast(&it.family) => {
                        smooth(0.76, 0.84, lum(c)) * smooth(0.3, 0.18, lum(behind)) * behind_wet
                    }
                    _ => 0.0,
                };
                // (an accent is a clean touch too, as the vocabulary says: an eye white picks up no green from the shell)
                let clean = if matches!(it.role, Role::Highlight | Role::Accent) {
                    1.0
                } else {
                    light_k
                };
                // a light lights the air and the paint round it: a glow as far as the haze carries it, and a
                // brighter aureole close in (painted onto what is already there, before the light itself)
                if light_k > 0.001 {
                    let rad = pts
                        .iter()
                        .map(|q| (q[0] - centre[0]).hypot(q[1] - centre[1]))
                        .fold(0.0f32, f32::max);
                    let haze = frame_light().haze;
                    // (a light smaller than a brush mark, a star, gets no halo of its own: the film's glows say which
                    // of them shine; it arrives by degrees with the light's size)
                    let _k = Fade::set(
                        light_k
                            * smooth(0.0, 0.12, op)
                            * smooth(SMALLEST * zoom, 3.0 * SMALLEST * zoom, rad),
                    );
                    // (it reaches as far again in the air as the light is big, and some way onto what is near it)
                    paint_glow(
                        &mut p,
                        centre,
                        rad * (1.6 + 5.0 * haze) + 180.0 * haze * zoom,
                        c,
                        0.28 + 0.35 * haze,
                    );
                    paint_glow(&mut p, centre, rad * 1.35, c, 0.35);
                }
                let _mode = ModeGuard::set(Mode {
                    clean,
                    model: light_k,
                    line: if it.role == Role::Line { 1.0 } else { 0.0 },
                });
                // the role says how far back it sits, where the film's bands do not
                match it.role {
                    Role::Sky | Role::Haze => SOFT.with(|s| s.set(1.0)),
                    Role::Background => SOFT.with(|s| s.set(s.get().max(0.45))),
                    Role::Accent | Role::Light | Role::Highlight => SOFT.with(|s| s.set(0.0)),
                    _ => SOFT.with(|s| s.set(s.get() * (1.0 - light_k))),
                }
                let _premix = Premix::set(if wash.is_some() { op.min(1.0) } else { 1.0 });
                let n = pts.len() as f32;
                let mid = [
                    pts.iter().map(|q| q[0]).sum::<f32>() / n,
                    pts.iter().map(|q| q[1]).sum::<f32>() / n,
                ];
                // Small things get their own treatments (below); near the size where a thing stops being small, the
                // small and the full treatment are cross-faded, so a shape that shrinks or grows by a pixel (a moon
                // rising, an eye blinking) changes by degrees, not in one frame. Likewise how much a small thing is an
                // accent, and whether a light accent is a knife touch, go by degrees of contrast.
                let small_k = 1.0 - smooth(small_brush * 3.0, small_brush * 4.0, ext_max);
                // an accent is a small thing the film itself outlines, or one much lighter or darker than mid-tone
                let accent_k = if ink.is_some() {
                    1.0
                } else {
                    smooth(0.26, 0.34, (lum(c) - 0.5).abs())
                };
                let knife_k = if ink.is_some() {
                    0.0
                } else {
                    smooth(0.77, 0.83, lum(c))
                };
                if small_k < 0.999 {
                    let _big = Fade::set(1.0 - small_k);
                    // 2. Big brushes and thin paint for what is behind; smaller brushes and thicker paint for the
                    //    subjects (here: the outlined, smaller shapes).
                    let subject = is_cast(&it.family);
                    let (detail, body) = if subject { (0.8, 1.15) } else { (1.25, 0.7) };
                    let (detail, body) = match scene() {
                        // brush and paint by attention as well: small and thick where the eye is, broad and thin elsewhere
                        Some(sc) => {
                            let a = sc.attention(centre);
                            (detail * (1.25 - 0.35 * a), body * (0.75 + 0.4 * a))
                        }
                        None => (detail, body),
                    };
                    // DEPTH v2 (opt-in, OIL_DEPTH): the band's recipe replaces the subject/scenery numbers. Without it the
                    // reference painting stands untouched. (recipe() is the MID row when DEPTH is off, which used to scale
                    // every SUBJECT to the background's broad brush and thin paint: detail x1.56, body x0.61.)
                    let (detail, body, opacity) = if DEPTH.load(Ordering::Relaxed) {
                        (
                            detail * rec.detail / if subject { 0.8 } else { 1.25 },
                            body * rec.body / if subject { 1.15 } else { 0.7 },
                            opacity * rec.opacity,
                        )
                    } else {
                        (detail, body, opacity)
                    };
                    let alt = towards_veil(alt, rec.veil);
                    light = paint_form_band(
                        &mut p,
                        &pts,
                        c,
                        alt,
                        opacity,
                        id,
                        detail,
                        body,
                        if subject { Tool::Filbert } else { Tool::Flat },
                        // (a plane of scenery is lit nearly evenly: only a hint of turning)
                        if subject {
                            1.0
                        } else {
                            0.15 * (1.0 - smooth(800.0, 1000.0, ext_max / zoom))
                        },
                        rec.pickup_add,
                        // (no band cut in round the edge, and blocked in first: see `paint_form_band`)
                        false,
                        true,
                    );
                    if let Some(light) = &mut light {
                        light.pre = Some((centre, VEIL.with(|v| v.get()), rec.veil));
                    }
                    if let Some((ic, w)) = ink {
                        // 3. An outline is an edge, not a wire: the shape's own colour gone dark, stated on the shadow
                        //    side and lost towards the light. Subjects keep more of it than backgrounds.
                        let ic = rgb01(ic);
                        let edge = [
                            ic[0] * 0.55 + c[0] * 0.3,
                            ic[1] * 0.55 + c[1] * 0.3,
                            ic[2] * 0.55 + c[2] * 0.3,
                        ];
                        //    Scenery keeps its outline only where it stands out from what it meets.
                        let _room = Fade::set(room);
                        let keep = if subject { 0.6 } else { 0.0 };
                        let _ = w;
                        paint_line(
                            &mut p,
                            &pts,
                            true,
                            edge,
                            ink_w.unwrap_or(small_brush),
                            id ^ 0x1234,
                            if subject { 0.35 } else { 0.1 },
                            Some((c, keep)),
                        );
                    }
                }
                if small_k > 0.001 && accent_k > 0.001 {
                    let _small = Fade::set(small_k * accent_k);
                    // 5. The exception: a small thing that contrasts strongly with what it sits on is an accent (an
                    //    eye, a pupil, a glint). Accents are where the eye goes, so they are painted crisply, within
                    //    their shape, with the smallest brush and little picked-up colour.
                    if knife_k > 0.001 {
                        // a light accent with no outline is a highlight: one small round touch of thick paint, as
                        // a painter dots in a star or a glint with the tip of a loaded round. (It was a palette
                        // knife's slab, which a small light read as: a square.) Faint, it is the paint let down
                        // with what is there, so it fades in by degrees.
                        let _knife = Fade::set(knife_k);
                        let w = (ext_min * 1.15).max(small_brush * 0.7);
                        p.stroke(
                            &Stroke {
                                c: mid,
                                angle: -0.5,
                                len: (ext_max * 1.15).max(w * 1.1),
                                width: w,
                                bend: 0.0,
                                col: c,
                                alt: c,
                                alt_share: ALT_SHARE,
                                tooth: 0.0,
                                softness: None,
                                ridges: 1.0,
                                end: None,
                                wet: 0.0,
                                opacity: 0.98,
                                pickup: 0.0,
                                load: 1.3,
                                part: Some((h32(id ^ 0x9E37) >> 2, true, true)),
                                span: (0.0, 1.0),
                                tool: Tool::Round,
                                picked: None,
                                along: 0.0,
                            },
                            None,
                        );
                    }
                    if knife_k < 0.999 {
                        let _round = Fade::set(1.0 - knife_k);
                        paint_body(&mut p, &pts, c, c, 0.98, id, 0.8, 1.2, Tool::Round);
                        if let Some((ic, w)) = ink {
                            paint_line(
                                &mut p,
                                &pts,
                                true,
                                rgb01(ic),
                                (w as f32 * zoom * 1.3).max(small_brush * 0.45),
                                id ^ 0x1234,
                                0.85,
                                None,
                            );
                        }
                    }
                }
                if small_k > 0.001 && accent_k < 0.999 {
                    let _quiet = Fade::set(small_k * (1.0 - accent_k));
                    // 1. Nothing is smaller than the smallest brush. A small thing that sits quietly in its
                    //    surroundings is ONE touch of thick paint, placed along its length, with no outline.
                    let (mut far, mut ang) = (0.0f32, 0.0f32);
                    for q in &pts {
                        let d = (q[0] - mid[0]).hypot(q[1] - mid[1]);
                        if d > far {
                            (far, ang) = (d, (q[1] - mid[1]).atan2(q[0] - mid[0]));
                        }
                    }
                    p.stroke(
                        &Stroke {
                            c: mid,
                            angle: if ext_max > ext_min * 1.4 { ang } else { -0.6 },
                            len: (ext_max * 1.25).max(small_brush * 1.6),
                            width: (ext_min * 1.1).max(small_brush),
                            bend: (hf(id, 3) - 0.5) * 0.4,
                            col: c,
                            alt,
                            alt_share: ALT_SHARE,
                            tooth: 0.0,
                            softness: None,
                            ridges: 1.0,
                            end: None,
                            wet: 0.0,
                            opacity: 0.97,
                            pickup: 0.06,
                            load: 1.25,
                            part: Some((h32(id ^ 0x9E37) >> 2, true, true)),
                            span: (0.0, 1.0),
                            tool: Tool::Filbert,
                            picked: None,
                            along: 0.0,
                        },
                        None,
                    );
                }
            }
            Kind::Line { col, width, .. } => {
                // 4. A line is one confident flick of a small brush, or it is left out: nothing finer than the
                //    smallest brush, nothing shorter than a flick.
                let len: f32 = pts
                    .windows(2)
                    .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
                    .sum();
                let w = width as f32 * zoom * 1.5;
                // (by degrees near both limits: a line that grows past a flick arrives gradually)
                let flick = smooth(small_brush * 1.6, small_brush * 2.4, len)
                    * (1.0
                        - (1.0 - smooth(small_brush * 0.3, small_brush * 0.4, w))
                            * (1.0 - smooth(small_brush * 3.6, small_brush * 4.4, len)));
                if flick <= 0.002 {
                    continue;
                }
                let _flick = Fade::set(flick);
                // (a rigger draws finer than the smallest brush paints an area)
                paint_line(
                    &mut p,
                    &pts,
                    false,
                    rgb01(col),
                    w.max(small_brush * 0.42),
                    id ^ 0x4321,
                    1.0,
                    None,
                );
            }
            Kind::Glow { col, a } => {
                let r = (pts[1][0] - pts[0][0]).hypot(pts[1][1] - pts[0][1]);
                paint_glow(&mut p, pts[0], r, rgb01(col), a as f32);
            }
        }
    }
    if let (Some(o), Some(item)) = (observer, previous) {
        o.after_lit(&mut p, item, light.as_ref());
    }
    if std::env::var("OIL_DBG").is_ok() {
        eprintln!(
            "t {t:.3} zoom {:.3} strokes {}",
            cam.map_or(1.0, |c| c.zoom),
            p.strokes
        );
    }
    p
}

thread_local! {
    static PROGRESS: std::cell::Cell<Option<fn(f32)>> = const { std::cell::Cell::new(None) };
}
/// Have `paint_frame` on this thread call `f` with how far through the frame's shapes it is (0 to 1), before each
/// shape: for a progress bar. It doesn't change the painting.
pub fn set_progress(f: Option<fn(f32)>) {
    PROGRESS.with(|p| p.set(f));
}

/// `OIL_TIMING=1` prints where each frame's time goes.
fn timing() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var("OIL_TIMING").is_ok())
}

/// Lay whatever strokes a painting has written down for the GPU (no-op on the CPU backend).
fn finish(p: &mut Painting) -> Result<(), String> {
    if let Some(r) = p.rec.take() {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let t0 = timing().then(std::time::Instant::now);
            let (col, thick) = gpu::render(&r)?;
            if let Some(t0) = t0 {
                eprintln!(
                    "TIMING gpu {:.3} s ({} strokes, {:.0} MB of masks)",
                    t0.elapsed().as_secs_f64(),
                    r.cmds.len(),
                    r.masks.len() as f64 * 4e-6
                );
            }
            p.col = col;
            p.thick = thick;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = r;
            unreachable!(
                "strokes recorded for the GPU are laid by `paint_frame_async` in a browser"
            );
        }
    }
    Ok(())
}

fn screen(it: &Item, cam: Option<Cam>) -> (Vec<[f32; 2]>, f32) {
    match (it.screen, cam) {
        (false, Some(c)) => (
            it.pts
                .iter()
                .map(|p| c.to_screen(p[0], p[1]))
                .map(|q| [q[0] as f32, q[1] as f32])
                .collect(),
            c.zoom as f32,
        ),
        _ => (
            it.pts.iter().map(|p| [p[0] as f32, p[1] as f32]).collect(),
            1.0,
        ),
    }
}

// ---------------------------------------------------------------- painting from a picture

fn box_blur(src: &[[f32; 3]], r: usize) -> Vec<[f32; 3]> {
    let r = r.max(1) as i32;
    let mut a = src.to_vec();
    let mut b = vec![[0.0f32; 3]; src.len()];
    for _ in 0..2 {
        for y in 0..HI {
            let mut acc = [0.0f32; 3];
            let mut n = 0.0;
            for x in -r..WI as i32 {
                if x + r < WI as i32 {
                    let v = a[y * WI + (x + r) as usize];
                    for k in 0..3 {
                        acc[k] += v[k];
                    }
                    n += 1.0;
                }
                if x - r > 0 {
                    let v = a[y * WI + (x - r - 1) as usize];
                    for k in 0..3 {
                        acc[k] -= v[k];
                    }
                    n -= 1.0;
                }
                if x >= 0 {
                    b[y * WI + x as usize] = [acc[0] / n, acc[1] / n, acc[2] / n];
                }
            }
        }
        for x in 0..WI {
            let mut acc = [0.0f32; 3];
            let mut n = 0.0;
            for y in -r..HI as i32 {
                if y + r < HI as i32 {
                    let v = b[(y + r) as usize * WI + x];
                    for k in 0..3 {
                        acc[k] += v[k];
                    }
                    n += 1.0;
                }
                if y - r > 0 {
                    let v = b[(y - r - 1) as usize * WI + x];
                    for k in 0..3 {
                        acc[k] -= v[k];
                    }
                    n -= 1.0;
                }
                if y >= 0 {
                    a[y as usize * WI + x] = [acc[0] / n, acc[1] / n, acc[2] / n];
                }
            }
        }
    }
    a
}

/// `oilphoto <in> <out.png> [fx fy reach]`: paints a photograph, with its switches read from the environment
/// (`OIL_NOCTURNE`, `OIL_ATTENTION`, `OIL_KEY`, `OIL_GROUND`; see [`PhotoOptions`]).
pub fn run_photo(args: &[String]) -> Result<(), String> {
    run_photo_with(args, &PhotoOptions::from_env())
}

/// The DEEP-SEA TEST switches of [`run_photo_with`] (each one is explained where it is used). [`PhotoOptions::from_env`]
/// reads them from `OIL_NOCTURNE`, `OIL_ATTENTION`, `OIL_KEY` and `OIL_GROUND`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhotoOptions {
    /// `OIL_NOCTURNE=g`
    pub nocturne: Option<f32>,
    /// `OIL_ATTENTION=off` sets this to false
    pub attention: bool,
    /// `OIL_KEY` (default 0.56)
    pub key: f32,
    /// `OIL_GROUND=subject`
    pub ground_subject: bool,
}
impl Default for PhotoOptions {
    fn default() -> Self {
        PhotoOptions {
            nocturne: None,
            attention: true,
            key: 0.56,
            ground_subject: false,
        }
    }
}
impl PhotoOptions {
    pub fn from_env() -> Self {
        PhotoOptions {
            nocturne: std::env::var("OIL_NOCTURNE")
                .ok()
                .and_then(|v| v.parse::<f32>().ok()),
            attention: !std::env::var("OIL_ATTENTION").is_ok_and(|v| v == "off"),
            key: std::env::var("OIL_KEY")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(0.56),
            ground_subject: std::env::var("OIL_GROUND").is_ok_and(|v| v == "subject"),
        }
    }
}

/// [`run_photo`] with its switches given rather than read from the environment.
pub fn run_photo_with(args: &[String], opts: &PhotoOptions) -> Result<(), String> {
    let (input, out) = (
        args.first().ok_or("oilphoto <in> <out.png>")?,
        args.get(1).ok_or("oilphoto <in> <out.png>")?,
    );
    let img = image::open(input).map_err(|e| e.to_string())?.to_rgb8();
    let arg = |i: usize, d: f32| args.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
    paint_photo_image(
        img,
        opts,
        [arg(2, 0.5), arg(3, 0.4), arg(4, 0.34)],
        Dynamics::default(),
        0,
        &mut |_, _, _| {},
    )?
    .save(out)
    .map_err(|e| e.to_string())
}
/// The complete photo painter without temporary image files. With attention off
/// the input geometry is preserved; editors can restore their own alpha/depth.
pub fn paint_photo_image(
    img: image::RgbImage,
    opts: &PhotoOptions,
    focus_input: [f32; 3],
    dynamics: Dynamics,
    seed: u32,
    progress: &mut dyn FnMut(&str, usize, usize),
) -> Result<image::RgbImage, String> {
    if img.width() == 0 || img.height() == 0 {
        return Err("Empty photo".into());
    }
    progress("Preparing photo", 0, 0);
    // the canvas is landscape: a portrait picture is painted on its side and turned back afterwards
    let turned = img.height() > img.width();
    let img = if turned {
        image::imageops::rotate270(&img)
    } else {
        img
    };
    let scale = (HI as f32 / img.height() as f32).min(WI as f32 / img.width() as f32);
    let (rw, rh) = (
        ((img.width() as f32 * scale) as usize).max(1),
        ((img.height() as f32 * scale) as usize).max(1),
    );
    let small = image::imageops::resize(
        &img,
        rw as u32,
        rh as u32,
        image::imageops::FilterType::Triangle,
    );
    let (ox, oy) = ((WI - rw) / 2, (HI - rh) / 2);
    let mut p = Painting::new();
    p.dynamics = dynamics;
    let mut subject = p.col.clone();
    for y in 0..rh {
        for x in 0..rw {
            let c = small.get_pixel(x as u32, y as u32).0;
            subject[(y + oy) * WI + x + ox] = [
                c[0] as f32 / 255.0,
                c[1] as f32 / 255.0,
                c[2] as f32 / 255.0,
            ];
        }
    }
    // DEEP-SEA TEST: `OIL_NOCTURNE=g` paints a night picture as a painter does. Their eye adapts to the
    // dark and sees its structure (so here the subject is seen lifted by 1/g, and every judgement of shape, edge and
    // colour is made on that), then they transpose the whole value scale down when mixing (the canvas is mapped
    // back by g just before it is lit), so streaks and warm shifts stay in proportion to the darks they sit in.
    let nocturne = opts.nocturne;
    if let Some(g) = nocturne {
        for c in subject.iter_mut() {
            for v in c.iter_mut() {
                *v = v.max(0.0).powf(1.0 / g);
            }
        }
    }
    // ---- see it as a person does, not as a lens does. A camera gives every part of the scene the same attention
    // through a wide lens. A person looks AT something: that thing is large and clear, and the rest of the room is
    // a few quiet planes. `focus` is where the painter looks (x, y and reach, as fractions of the upright picture).
    let [fu, fv, fr] = focus_input;
    let focus = if turned {
        [
            ox as f32 + fv * rw as f32,
            oy as f32 + (1.0 - fu) * rh as f32,
        ]
    } else {
        [ox as f32 + fu * rw as f32, oy as f32 + fv * rh as f32]
    };
    let reach_px = fr * rw.max(rh) as f32;
    // DEEP-SEA TEST: `OIL_ATTENTION=off` paints every part of the picture as if it were looked at: no
    // magnification around the focus, no quieting away from it, small brushes allowed everywhere. For a subject
    // that must keep its exact drawn shape (a game sprite painted on its own).
    let attend = opts.attention;
    let attention = |q: [f32; 2]| {
        if attend {
            (-(((q[0] - focus[0]).hypot(q[1] - focus[1])) / (1.2 * reach_px)).powi(2)).exp()
        } else {
            1.0
        }
    };
    // DEEP-SEA TEST: `OIL_KEY` is the value the unattended room relaxes towards (default 0.56, a daylight
    // middle grey). A nocturne's middle value is near black: there the quiet parts must sink, not lift to grey.
    let key = opts.key;
    {
        // what is looked at is seen larger than the lens drew it; the room around it gives way
        let lens = subject.clone();
        let at = |x: f32, y: f32| -> [f32; 3] {
            let (x, y) = (
                x.clamp(ox as f32, (ox + rw) as f32 - 1.001),
                y.clamp(oy as f32, (oy + rh) as f32 - 1.001),
            );
            let (x0, y0) = (x.floor() as usize, y.floor() as usize);
            let (tx, ty) = (x - x0 as f32, y - y0 as f32);
            std::array::from_fn(|k| {
                let a = lens[y0 * WI + x0][k]
                    + (lens[y0 * WI + x0 + 1][k] - lens[y0 * WI + x0][k]) * tx;
                let b = lens[(y0 + 1) * WI + x0][k]
                    + (lens[(y0 + 1) * WI + x0 + 1][k] - lens[(y0 + 1) * WI + x0][k]) * tx;
                a + (b - a) * ty
            })
        };
        for y in oy..oy + rh {
            for x in ox..ox + rw {
                let d = [x as f32 - focus[0], y as f32 - focus[1]];
                let near = (-(d[0].hypot(d[1]) / reach_px).powi(2) * 1.1).exp();
                let g = if attend { 1.0 - 0.26 * near } else { 1.0 }; // DEEP-SEA TEST: see OIL_ATTENTION
                let mut c = at(focus[0] + d[0] * g, focus[1] + d[1] * g);
                // away from it: colour quieter, lights and darks drawn together, a little cooler and lighter
                let away = 1.0 - attention([x as f32, y as f32]);
                let grey = 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
                for (k, v) in c.iter_mut().enumerate() {
                    let quiet = grey + (*v - grey) * (1.0 - 0.38 * away);
                    *v = key + (quiet - key) * (1.0 - 0.30 * away) + [-0.012, 0.0, 0.02][k] * away;
                }
                subject[y * WI + x] = c;
            }
        }
    }
    let dist = |a: [f32; 3], b: [f32; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    let inside = |q: [f32; 2]| {
        q[0] >= ox as f32 && q[1] >= oy as f32 && q[0] < (ox + rw) as f32 && q[1] < (oy + rh) as f32
    };
    let px = |q: [f32; 2]| {
        (q[1].clamp(0.0, HI as f32 - 1.0) as usize) * WI + q[0].clamp(0.0, WI as f32 - 1.0) as usize
    };
    #[cfg(not(target_arch = "wasm32"))]
    let t0 = std::time::Instant::now();
    // DEEP-SEA TEST: `OIL_GROUND=subject` tones the ground with a broad wash of the subject's own colours
    // (an imprimatura laid in to suit the picture) instead of the default warm mid ochre, so a dark picture's
    // skipped bristles show dark ground, not bright brown.
    if opts.ground_subject {
        let wash = box_blur(&subject, 48);
        p.col.copy_from_slice(&wash);
        p.flat.copy_from_slice(&wash);
        p.wet.fill(1.0);
    }
    // ---- block the whole canvas in with the big flat, squinting
    {
        let seen = box_blur(&subject, 26);
        let w = 70.0f32;
        let mut spots: Vec<([f32; 2], u32)> = vec![];
        for gy in 0..(rh as f32 / (w * 0.5)) as u32 + 1 {
            for gx in 0..(rw as f32 / (w * 0.5)) as u32 + 1 {
                let id = (0x7700_0000 | gy << 12 | gx) ^ seed;
                let q = [
                    ox as f32 + (gx as f32 + hf(id, 1)) * w * 0.5,
                    oy as f32 + (gy as f32 + hf(id, 2)) * w * 0.5,
                ];
                if inside(q) {
                    spots.push((q, id));
                }
            }
        }
        spots.sort_by_key(|(_, id)| h32(*id));
        let total = spots.len();
        for (index, (q, id)) in spots.into_iter().enumerate() {
            progress("Photo block-in", index, total);
            let a = -0.6 + (noise(q[0] / 420.0, q[1] / 420.0, 5) - 0.5) * 0.7;
            let d = [a.cos(), a.sin()];
            let path: Vec<[f32; 2]> = (0..7)
                .map(|i| {
                    [
                        q[0] + d[0] * w * 0.45 * (i as f32 - 3.0),
                        q[1] + d[1] * w * 0.45 * (i as f32 - 3.0),
                    ]
                })
                .collect();
            let c = seen[px(q)];
            sweep(
                &mut p,
                Tool::Flat,
                &path,
                w * (0.85 + 0.3 * hf(id, 4)),
                c,
                shifted(c, 1.06, 0.4),
                0.97,
                0.2,
                0.5,
                id,
                &|_, _, _| 1.0,
            );
        }
    }
    // ---- structure first. A cellular automaton finds the picture's regions: seeds are scattered (thickly where
    // the picture is busy, thinly where it is calm), and on every step each cell may be taken over by a neighbour's
    // region if that region's colour suits it better than its own does. Regions that end up alike are joined.
    let calm = box_blur(&subject, 2);
    let entropy: Vec<f32> = {
        let mean = box_blur(&calm, 6);
        let sq: Vec<[f32; 3]> = calm
            .iter()
            .map(|c| [c[0] * c[0], c[1] * c[1], c[2] * c[2]])
            .collect();
        let msq = box_blur(&sq, 6);
        (0..WI * HI)
            .map(|i| {
                (0..3)
                    .map(|k| (msq[i][k] - mean[i][k] * mean[i][k]).max(0.0))
                    .sum::<f32>()
                    .sqrt()
            })
            .collect()
    };
    let mut label = vec![0u32; WI * HI];
    let mut strength = vec![0.0f32; WI * HI];
    let mut seed_col: Vec<[f32; 3]> = vec![[0.0; 3]];
    for gy in 0..(rh / 12) as u32 + 1 {
        for gx in 0..(rw / 12) as u32 + 1 {
            let q = [
                ox as f32 + (gx as f32 + hf(gx ^ seed, gy * 7 + 1)) * 12.0,
                oy as f32 + (gy as f32 + hf(gx ^ seed, gy * 7 + 2)) * 12.0,
            ];
            if !inside(q) {
                continue;
            }
            let busy = (entropy[px(q)] / 0.09).clamp(0.0, 1.0) * attention(q);
            let coarse = gx % 5 == 2 && gy % 5 == 2;
            if coarse || hf(gx, gy * 7 + 3) < busy * busy {
                label[px(q)] = seed_col.len() as u32;
                strength[px(q)] = 1.0;
                seed_col.push(calm[px(q)]);
            }
        }
    }
    {
        #[cfg(not(target_arch = "wasm32"))]
        use rayon::prelude::*;
        // Evaluate a sparse frontier against an immutable generation, then
        // apply all changes together. This is the same synchronous automaton;
        // settled pixels require neither a scan nor a full-canvas copy.
        let mut active: Vec<usize> = Vec::new();
        let mut queued = vec![false; WI * HI];
        for round in 0..2 {
            active.clear();
            active.extend((oy..oy + rh).flat_map(|y| (ox..ox + rw).map(move |x| y * WI + x)));
            let reach = if round == 0 { 0.30 } else { 3.0 };
            for iteration in 0..400 {
                progress("Photo structure", round * 400 + iteration, 800);
                #[cfg(not(target_arch = "wasm32"))]
                let candidates = active.par_iter();
                #[cfg(target_arch = "wasm32")]
                let candidates = active.iter();
                let changes: Vec<_> = candidates
                    .filter_map(|&i| {
                        let (x, y) = (i % WI, i / WI);
                        let me = calm[i];
                        let (mut best, mut who) = (strength[i], label[i]);
                        for (dx, dy) in [
                            (-1i32, 0i32),
                            (1, 0),
                            (0, -1),
                            (0, 1),
                            (-1, -1),
                            (1, -1),
                            (-1, 1),
                            (1, 1),
                        ] {
                            let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                            if xx < ox as i32
                                || yy < oy as i32
                                || xx >= (ox + rw) as i32
                                || yy >= (oy + rh) as i32
                            {
                                continue;
                            }
                            let j = yy as usize * WI + xx as usize;
                            let l = label[j];
                            if l == 0 || l == who {
                                continue;
                            }
                            let suits = (1.0 - dist(me, seed_col[l as usize]) / reach).max(0.0);
                            let force = strength[j]
                                * suits
                                * if dx != 0 && dy != 0 { 0.978 } else { 0.985 };
                            if force > best + 1e-4 {
                                (best, who) = (force, l);
                            }
                        }
                        (who != label[i]).then_some((i, who, best))
                    })
                    .collect();
                if changes.is_empty() {
                    break;
                }
                for &i in &active {
                    queued[i] = false;
                }
                active.clear();
                for (i, who, best) in changes {
                    label[i] = who;
                    strength[i] = best;
                    let (x, y) = (i % WI, i / WI);
                    for yy in y.saturating_sub(1).max(oy)..=(y + 1).min(oy + rh - 1) {
                        for xx in x.saturating_sub(1).max(ox)..=(x + 1).min(ox + rw - 1) {
                            let j = yy * WI + xx;
                            if !queued[j] {
                                queued[j] = true;
                                active.push(j);
                            }
                        }
                    }
                }
            }
            for &i in &active {
                queued[i] = false;
            }
        }
    }

    // join neighbours that are alike (more readily where the picture is calm): big quiet planes become one shape
    let nl = seed_col.len();
    let (mut sum, mut cnt, mut ent) = (vec![[0.0f64; 3]; nl], vec![0.0f64; nl], vec![0.0f64; nl]);
    let mut looked = vec![0.0f64; nl];
    for y in oy..oy + rh {
        for x in ox..ox + rw {
            let (i, l) = (y * WI + x, label[y * WI + x] as usize);
            for k in 0..3 {
                sum[l][k] += subject[i][k] as f64;
            }
            cnt[l] += 1.0;
            ent[l] += entropy[i] as f64;
            looked[l] += attention([x as f32, y as f32]) as f64;
        }
    }
    let mut pairs: std::collections::HashSet<(u32, u32)> = Default::default();
    for y in oy..oy + rh - 1 {
        for x in ox..ox + rw - 1 {
            let a = label[y * WI + x];
            for b in [label[y * WI + x + 1], label[(y + 1) * WI + x]] {
                if a != b {
                    pairs.insert((a.min(b), a.max(b)));
                }
            }
        }
    }
    let mut parent: Vec<u32> = (0..nl as u32).collect();
    fn root(p: &mut [u32], mut i: u32) -> u32 {
        while p[i as usize] != i {
            p[i as usize] = p[p[i as usize] as usize];
            i = p[i as usize];
        }
        i
    }
    let mean_of = |sum: &[[f64; 3]], cnt: &[f64], l: usize| -> [f32; 3] {
        [
            (sum[l][0] / cnt[l].max(1.0)) as f32,
            (sum[l][1] / cnt[l].max(1.0)) as f32,
            (sum[l][2] / cnt[l].max(1.0)) as f32,
        ]
    };
    let mut order: Vec<(f32, u32, u32)> = pairs
        .iter()
        .map(|&(a, b)| {
            (
                dist(
                    mean_of(&sum, &cnt, a as usize),
                    mean_of(&sum, &cnt, b as usize),
                ),
                a,
                b,
            )
        })
        .collect();
    // HashSet traversal is randomized. Equal color distances need stable ties
    // or identical photos can merge regions in a different order on each run.
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    for (_, a, b) in order {
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        if ra == rb {
            continue;
        }
        let busy = (((ent[ra as usize] + ent[rb as usize])
            / (cnt[ra as usize] + cnt[rb as usize]).max(1.0)) as f32
            / 0.09)
            .clamp(0.0, 1.0);
        let away = 1.0
            - ((looked[ra as usize] + looked[rb as usize])
                / (cnt[ra as usize] + cnt[rb as usize]).max(1.0)) as f32;
        if dist(
            mean_of(&sum, &cnt, ra as usize),
            mean_of(&sum, &cnt, rb as usize),
        ) < 0.10 - 0.055 * busy + 0.11 * away
        {
            parent[rb as usize] = ra;
            for k in 0..3 {
                sum[ra as usize][k] += sum[rb as usize][k];
            }
            cnt[ra as usize] += cnt[rb as usize];
            ent[ra as usize] += ent[rb as usize];
            looked[ra as usize] += looked[rb as usize];
        }
    }
    for y in oy..oy + rh {
        for x in ox..ox + rw {
            label[y * WI + x] = root(&mut parent, label[y * WI + x]) + 1;
        }
    }
    // ---- regions to shapes: each connected patch of one region, its outline traced and straightened a little
    let mut comp = vec![0u32; WI * HI];
    let mut shapes: Vec<PhotoShape> = vec![];
    let mut stack: Vec<usize> = vec![];
    for y0 in oy..oy + rh {
        progress("Tracing photo shapes", y0 - oy, rh);
        for x0 in ox..ox + rw {
            if comp[y0 * WI + x0] != 0 {
                continue;
            }
            let (id, l) = (shapes.len() as u32 + 1, label[y0 * WI + x0]);
            let (mut area, mut col, mut en) = (0usize, [0.0f64; 3], 0.0f64);
            comp[y0 * WI + x0] = id;
            stack.push(y0 * WI + x0);
            while let Some(i) = stack.pop() {
                area += 1;
                en += entropy[i] as f64;
                for k in 0..3 {
                    col[k] += subject[i][k] as f64;
                }
                let (x, y) = (i % WI, i / WI);
                for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                    let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                    if xx < ox as i32
                        || yy < oy as i32
                        || xx >= (ox + rw) as i32
                        || yy >= (oy + rh) as i32
                    {
                        continue;
                    }
                    let j = yy as usize * WI + xx as usize;
                    if comp[j] == 0 && label[j] == l {
                        comp[j] = id;
                        stack.push(j);
                    }
                }
            }
            // walk the outline (the first cell found is the top-left one), keeping the patch on the right hand
            let is = |x: i32, y: i32| {
                x >= 0
                    && y >= 0
                    && (x as usize) < WI
                    && (y as usize) < HI
                    && comp[y as usize * WI + x as usize] == id
            };
            let dirs = [
                (1i32, 0i32),
                (1, 1),
                (0, 1),
                (-1, 1),
                (-1, 0),
                (-1, -1),
                (0, -1),
                (1, -1),
            ];
            let (mut cx, mut cy, mut d) = (x0 as i32, y0 as i32, 0usize);
            let mut outline: Vec<[f32; 2]> = vec![];
            for _ in 0..(8 * area + 64).min(400_000) {
                outline.push([cx as f32 + 0.5, cy as f32 + 0.5]);
                let mut moved = false;
                for k in 0..8 {
                    let nd = (d + 6 + k) % 8;
                    if is(cx + dirs[nd].0, cy + dirs[nd].1) {
                        (cx, cy, d, moved) = (cx + dirs[nd].0, cy + dirs[nd].1, nd, true);
                        break;
                    }
                }
                if !moved || (cx == x0 as i32 && cy == y0 as i32 && outline.len() > 2) {
                    break;
                }
            }
            // keep every point that stands more than 1.5 px off the line between the kept ones either side
            let mut kept = vec![false; outline.len()];
            if outline.len() >= 3 {
                let mut todo = vec![(0usize, outline.len() - 1)];
                kept[0] = true;
                let last = outline.len() - 1;
                kept[last] = true;
                while let Some((a, b)) = todo.pop() {
                    let (pa, pb) = (outline[a], outline[b]);
                    let l = (pb[0] - pa[0]).hypot(pb[1] - pa[1]).max(1e-3);
                    let (mut far, mut at) = (0.0f32, a);
                    for i in a + 1..b {
                        let dd = if l < 1.0 {
                            (outline[i][0] - pa[0]).hypot(outline[i][1] - pa[1])
                        } else {
                            ((pb[0] - pa[0]) * (outline[i][1] - pa[1])
                                - (pb[1] - pa[1]) * (outline[i][0] - pa[0]))
                                .abs()
                                / l
                        };
                        if dd > far {
                            (far, at) = (dd, i);
                        }
                    }
                    if far > 1.5 {
                        kept[at] = true;
                        todo.push((a, at));
                        todo.push((at, b));
                    }
                }
            }
            let poly: Vec<[f32; 2]> = outline
                .iter()
                .zip(&kept)
                .filter(|(_, k)| **k)
                .map(|(q, _)| *q)
                .collect();
            let a = area as f64;
            shapes.push((
                area,
                [
                    (col[0] / a) as f32,
                    (col[1] / a) as f32,
                    (col[2] / a) as f32,
                ],
                (en / a) as f32,
                poly,
            ));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!(
        "structure: {} regions from {} seeds, {:.1} s",
        shapes.len(),
        nl - 1,
        t0.elapsed().as_secs_f64()
    );
    // ---- paint the shapes as the film's shapes are painted: biggest first, each with the tool for its job
    shapes.sort_by_key(|s| std::cmp::Reverse(s.0));
    for (k, (area, c, en, poly)) in shapes.iter().enumerate() {
        progress("Painting photo shapes", k, shapes.len());
        if poly.len() < 3 {
            continue;
        }
        // how much the painter is looking at this shape: at its middle
        let n = poly.len() as f32;
        let a = attention([
            poly.iter().map(|q| q[0]).sum::<f32>() / n,
            poly.iter().map(|q| q[1]).sum::<f32>() / n,
        ]);
        // away from the subject, small things are simply not painted: the block-in stands for them
        if (*area as f32) < 40.0 + 1400.0 * (1.0 - a).powi(2) {
            continue;
        }
        let quiet = (*en < 0.035 && *area > 9000) || a < 0.4;
        let alt = shifted(*c, 1.1, 0.5);
        paint_body(
            &mut p,
            poly,
            *c,
            alt,
            0.97,
            0x5000 + k as u32,
            1.7 - 0.95 * a,
            0.5 + 0.65 * a,
            if quiet { Tool::Flat } else { Tool::Filbert },
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!(
        "shapes painted: {} strokes, {:.1} s",
        p.strokes,
        t0.elapsed().as_secs_f64()
    );
    // ---- then look again, and touch in with the small brushes only where it is still wrong
    for (layer, (w, tool, wrong, load)) in [
        (13.0f32, Tool::Filbert, 0.11f32, 0.9f32),
        (SMALLEST, Tool::Round, 0.10, 1.0),
    ]
    .into_iter()
    .enumerate()
    {
        // Photo's finishing passes must obey the same stroke-size control as
        // its shape pass. Previously these stayed coarse at every setting.
        let w = w * dynamics.stroke_scale.clamp(0.25, 2.0);
        let layer = layer + 2;
        // squint: see the subject no more finely than this brush can paint it
        let seen = box_blur(&subject, (w * 0.38) as usize);
        let grad = |q: [f32; 2]| -> [f32; 2] {
            let d = (w * 0.3).max(1.5);
            [
                lum(seen[px([q[0] + d, q[1]])]) - lum(seen[px([q[0] - d, q[1]])]),
                lum(seen[px([q[0], q[1] + d])]) - lum(seen[px([q[0], q[1] - d])]),
            ]
        };
        let step = w * 0.55;
        let mut spots: Vec<([f32; 2], u32)> = vec![];
        for gy in 0..(rh as f32 / step) as u32 + 1 {
            for gx in 0..(rw as f32 / step) as u32 + 1 {
                let id = ((layer as u32) << 24 | gy << 12 | gx) ^ seed;
                let q = [
                    ox as f32 + (gx as f32 + hf(id, 1)) * step,
                    oy as f32 + (gy as f32 + hf(id, 2)) * step,
                ];
                if !inside(q) {
                    continue;
                }
                // is the canvas still wrong here, as far as this brush can tell?
                let mut err = 0.0;
                for (dx, dy) in [(0.0, 0.0), (0.4, 0.0), (-0.4, 0.0), (0.0, 0.4), (0.0, -0.4)] {
                    let s = [q[0] + dx * step, q[1] + dy * step];
                    err += dist(p.col[px(s)], seen[px(s)]) / 5.0;
                }
                if attention(q) > [0.0, 0.0, 0.42, 0.6][layer.min(3)] && err > wrong {
                    spots.push((q, id));
                }
            }
        }
        spots.sort_by_key(|(_, id)| h32(*id));
        let total = spots.len();
        for (index, (q, id)) in spots.into_iter().enumerate() {
            progress("Photo finishing strokes", index, total);
            let c = seen[px(q)];
            // along the edge, not across it; where there is no edge, the painter's own diagonal
            let mut dir = {
                let g = grad(q);
                if g[0].hypot(g[1]) > 0.006 {
                    let l = g[0].hypot(g[1]);
                    [-g[1] / l, g[0] / l]
                } else {
                    let a = -0.6 + (noise(q[0] / 380.0, q[1] / 380.0, 5) - 0.5) * 0.9;
                    [a.cos(), a.sin()]
                }
            };
            // pull, don't push
            if dir[0] * 0.75 + dir[1] < 0.0 {
                dir = [-dir[0], -dir[1]];
            }
            let mut path = vec![[q[0] - dir[0] * w * 0.6, q[1] - dir[1] * w * 0.6], q];
            let (seg, most) = (w * 0.45, (7.0 + 9.0 * hf(id, 3)) as usize);
            let mut at = q;
            for i in 0..most {
                let next = [at[0] + dir[0] * seg, at[1] + dir[1] * seg];
                // the stroke ends where its colour stops being right for what is under it
                if !inside(next)
                    || (i >= 2
                        && dist(seen[px(next)], c)
                            > dist(seen[px(next)], p.col[px(next)]).max(0.06))
                {
                    break;
                }
                path.push(next);
                at = next;
                let g = grad(at);
                let l = g[0].hypot(g[1]);
                if l > 0.006 {
                    let mut d = [-g[1] / l, g[0] / l];
                    if d[0] * dir[0] + d[1] * dir[1] < 0.0 {
                        d = [-d[0], -d[1]];
                    }
                    // a wrist turns smoothly
                    let nd = [dir[0] * 0.55 + d[0] * 0.45, dir[1] * 0.55 + d[1] * 0.45];
                    let nl = nd[0].hypot(nd[1]).max(1e-3);
                    dir = [nd[0] / nl, nd[1] / nl];
                }
            }
            let width = w * (0.8 + 0.35 * hf(id, 4));
            sweep(
                &mut p,
                tool,
                &path,
                width,
                c,
                shifted(c, 1.1, 0.5),
                0.96,
                0.12 + 0.14 * hf(id, 5),
                load,
                id,
                &|_, _, _| 1.0,
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        eprintln!(
            "brush {w:>4.0}: {} strokes so far, {:.1} s",
            p.strokes,
            t0.elapsed().as_secs_f64()
        );
    }
    // DEEP-SEA TEST: the nocturne's values transposed down (see `OIL_NOCTURNE` above)
    if let Some(g) = nocturne {
        for c in p.col.iter_mut() {
            for v in c.iter_mut() {
                *v = v.max(0.0).powf(g);
            }
        }
    }
    let lit = p.lit();
    let mut crop = vec![0u8; rw * rh * 3];
    for y in 0..rh {
        crop[y * rw * 3..(y + 1) * rw * 3]
            .copy_from_slice(&lit[((y + oy) * WI + ox) * 3..((y + oy) * WI + ox + rw) * 3]);
    }
    let done = image::RgbImage::from_raw(rw as u32, rh as u32, crop).ok_or("image")?;
    let done = if turned {
        image::imageops::rotate90(&done)
    } else {
        done
    };
    progress("Photo complete", 1, 1);
    Ok(done)
}

/// `oilmix <out.png>`: the same wet-into-wet strokes painted twice. Top: picked-up paint averaged as RGB. Bottom:
/// mixed as pigment. Each column is a wet field of one colour with a second colour dragged through it.
pub fn run_mix(args: &[String]) -> Result<(), String> {
    let out = args.first().ok_or("oilmix <out.png>")?;
    let pairs: [([f32; 3], [f32; 3]); 5] = [
        ([0.96, 0.82, 0.16], [0.10, 0.25, 0.70]),
        ([0.10, 0.25, 0.70], [0.97, 0.96, 0.92]),
        ([0.86, 0.16, 0.14], [0.96, 0.82, 0.16]),
        ([0.16, 0.50, 0.30], [0.80, 0.20, 0.45]),
        ([0.92, 0.50, 0.12], [0.12, 0.45, 0.60]),
    ];
    let mut p = Painting::new();
    for row in 0..2 {
        PIGMENT.store(row == 1, Ordering::Relaxed);
        let (y0, h) = (40.0 + row as f32 * 520.0, 480.0);
        for (k, (field, drag)) in pairs.iter().enumerate() {
            let (x0, w) = (40.0 + k as f32 * 376.0, 336.0);
            let rect = [[x0, y0], [x0 + w, y0], [x0 + w, y0 + h], [x0, y0 + h]];
            paint_body(
                &mut p,
                &rect,
                *field,
                *field,
                0.98,
                100 + k as u32,
                1.0,
                1.0,
                Tool::Flat,
            );
            // the second colour dragged through, the brush picking up more of the field as it goes
            for j in 0..5 {
                let y = y0 + 60.0 + j as f32 * 88.0;
                let path: Vec<[f32; 2]> = (0..40)
                    .map(|i| {
                        [
                            x0 + 26.0 + i as f32 * (w - 52.0) / 39.0,
                            y + 14.0 * ((i as f32) * 0.22 + j as f32).sin(),
                        ]
                    })
                    .collect();
                sweep(
                    &mut p,
                    Tool::Filbert,
                    &path,
                    46.0,
                    *drag,
                    *drag,
                    0.97,
                    0.25 + 0.2 * j as f32,
                    1.0,
                    900 + (k * 10 + j) as u32,
                    &|_, _, _| 1.0,
                );
            }
        }
    }
    image::RgbImage::from_raw(WI as u32, HI as u32, p.lit())
        .ok_or("image")?
        .save(out)
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- the watercolour brush (after p5.brush)
//
// A port of p5.brush's fill, step for step: the shape is copied about ninety times as thin layers, each copy grown
// outwards a little differently (a new point in the middle of every side, pushed out by a random share of the side's
// length), two of every three cut short by a chord, plus a sparse copy through a few of its points and a darker cut
// copy; every copy gets a faint outline; four times along the way several hundred faint circles are lifted back out
// and what has built up is laid onto the picture as pigment, with a little more wherever its density changes
// sharply (tide lines).

struct Roll(u64);
impl Roll {
    fn new(seed: u32) -> Roll {
        let mut r = Roll((seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..4 {
            r.unit();
        }
        r
    }
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / 16_777_216.0
    }
    fn rr(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
    fn gauss(&mut self, mean: f32, sd: f32) -> f32 {
        let (u, v) = (self.unit().max(1e-7), self.unit());
        mean + sd * (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos()
    }
}

fn in_poly(v: &[[f32; 2]], p: [f32; 2]) -> bool {
    let mut inside = false;
    for i in 0..v.len() {
        let (a, b) = (v[i], v[(i + 1) % v.len()]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

#[derive(Clone)]
struct FillPoly {
    v: Vec<[f32; 2]>,
    /// How strongly each side grows.
    m: Vec<f32>,
    /// Whether a quarter turn of each side points out of the shape.
    dir: Vec<bool>,
    mid: [f32; 2],
    size: [f32; 2],
}

impl FillPoly {
    fn trim(&self, f: f32, r: &mut Roll) -> (Vec<[f32; 2]>, Vec<f32>, Vec<bool>) {
        let n = self.v.len();
        if !(0.0..1.0).contains(&f) || n <= 8 {
            return (self.v.clone(), self.m.clone(), self.dir.clone());
        }
        let cut = ((1.0 - f) * n as f32) as usize;
        let s = n / 2 - cut / 2;
        let (a, b) = (self.v[(s + n - 1) % n], self.v[(s + cut) % n]);
        let (ev, len) = ([b[0] - a[0], b[1] - a[1]], (b[0] - a[0]).hypot(b[1] - a[1]));
        let at = if s >= 2 {
            r.rr(0.0, s as f32 - 1.0) as usize
        } else if s + cut < n - 1 {
            s + cut
        } else {
            0
        };
        let spacing = (self.v[(at + 1) % n][0] - self.v[at][0])
            .hypot(self.v[(at + 1) % n][1] - self.v[at][1])
            .max(1.0);
        let add = ((len / spacing * 0.05).ceil() as usize).max(2);
        let (mut v, mut m, mut d) = (
            self.v[..s].to_vec(),
            self.m[..s].to_vec(),
            self.dir[..s].to_vec(),
        );
        let jitter = len * 0.06;
        for k in 0..add {
            let t = (k + 1) as f32 / (add + 1) as f32;
            v.push([
                a[0] + ev[0] * t + r.rr(-jitter, jitter),
                a[1] + ev[1] * t + r.rr(-jitter, jitter),
            ]);
            m.push(r.rr(0.3, 0.5));
            d.push(self.dir[s % self.dir.len()]);
        }
        v.extend_from_slice(&self.v[(s + cut).min(n)..]);
        m.extend_from_slice(&self.m[(s + cut).min(n)..]);
        d.extend_from_slice(&self.dir[(s + cut).min(n)..]);
        (v, m, d)
    }

    /// `f` below 1 trims first; 999 and 997 are the library's two texturing passes (a strong even push, then a mild one).
    fn grow(&self, f: f32, bleed: f32, cap: usize, r: &mut Roll) -> FillPoly {
        let (tv, tm, td) = self.trim(f, r);
        let n = tv.len();
        let mut push = if f == 999.0 { r.rr(0.6, 0.8) } else { bleed };
        let pre = if n * 2 > cap {
            (n * 2).div_ceil(cap)
        } else {
            1
        };
        if pre >= 2 && pre % 2 == 0 {
            return FillPoly {
                v: tv,
                m: tm,
                dir: td,
                mid: self.mid,
                size: self.size,
            };
        }
        let (mut v, mut m, mut d) = (
            Vec::with_capacity(n * 2),
            Vec::with_capacity(n * 2),
            Vec::with_capacity(n * 2),
        );
        for i in 0..n {
            let (a, b) = (tv[i], tv[(i + 1) % n]);
            if f < 997.0 {
                push = tm[i];
            }
            v.push(a);
            m.push(tm[i]);
            d.push(td[i]);
            let side = [b[0] - a[0], b[1] - a[1]];
            if push < 0.05 {
                v.push([a[0] + side[0] / 2.0, a[1] + side[1] / 2.0]);
                m.push(tm[i]);
                d.push(td[i]);
                continue;
            }
            let ang = (if td[i] { -90.0f32 } else { 90.0 } + r.rr(-1.0, 1.0) * 5.0).to_radians();
            let (s, c) = ang.sin_cos();
            let out = [c * side[0] + s * side[1], c * side[1] - s * side[0]];
            let far = r.gauss(0.5, 0.2) * r.rr(0.65, 1.35) * push;
            v.push([
                a[0] + side[0] / 2.0 + out[0] * far,
                a[1] + side[1] / 2.0 + out[1] * far,
            ]);
            m.push(tm[i] + r.gauss(0.0, 0.02));
            d.push(td[i]);
        }
        if v.len() > cap {
            let step = v.len().div_ceil(cap);
            v = v.into_iter().step_by(step).collect();
            m = m.into_iter().step_by(step).collect();
            d = d.into_iter().step_by(step).collect();
        }
        FillPoly {
            v,
            m,
            dir: d,
            mid: self.mid,
            size: self.size,
        }
    }

    fn scatter(&self, ratio: f32, shape: &[[f32; 2]], r: &mut Roll) -> FillPoly {
        let n = self.v.len();
        let keep = ((n as f32 * ratio) as usize).max(3);
        let step = n as f32 / keep as f32;
        let (mut v, mut m, mut d) = (vec![], vec![], vec![]);
        for i in 0..keep {
            let j = ((i as f32 * step + r.rr(0.0, step * 0.8)) as usize) % n;
            let mut q = self.v[j];
            if !in_poly(shape, q) {
                let k = r.rr(0.3, 0.6);
                q = [
                    self.mid[0] + (q[0] - self.mid[0]) * k,
                    self.mid[1] + (q[1] - self.mid[1]) * r.rr(0.3, 0.6),
                ];
            }
            v.push(q);
            m.push(self.m[j]);
            d.push(!self.dir[j]);
        }
        FillPoly {
            v,
            m,
            dir: d,
            mid: self.mid,
            size: self.size,
        }
    }

    fn flipped(mut self) -> FillPoly {
        for d in &mut self.dir {
            *d = !*d;
        }
        self
    }
}

/// What has been painted since the last composite: alpha over the fill's part of the canvas.
struct Mask {
    o: [i32; 2],
    w: usize,
    h: usize,
    a: Vec<f32>,
    /// A stroke's own coverage (so its joints are not laid twice), valid where `stamp` is the current stroke.
    cov: Vec<f32>,
    stamp: Vec<u32>,
    stroke: u32,
    row: Vec<f32>,
}

impl Mask {
    fn new(lo: [f32; 2], hi: [f32; 2]) -> Option<Mask> {
        let o = [(lo[0].floor() as i32).max(0), (lo[1].floor() as i32).max(0)];
        let e = [
            (hi[0].ceil() as i32).min(WI as i32),
            (hi[1].ceil() as i32).min(HI as i32),
        ];
        if e[0] <= o[0] || e[1] <= o[1] {
            return None;
        }
        let (w, h) = ((e[0] - o[0]) as usize, (e[1] - o[1]) as usize);
        Some(Mask {
            o,
            w,
            h,
            a: vec![0.0; w * h],
            cov: vec![0.0; w * h],
            stamp: vec![0; w * h],
            stroke: 0,
            row: vec![0.0; w],
        })
    }

    /// A filled polygon (non-zero winding, four sample rows per pixel), laid over what is there.
    fn fill(&mut self, v: &[[f32; 2]], alpha: f32) {
        let n = v.len();
        if n < 3 || alpha <= 0.0 {
            return;
        }
        let (mut y0, mut y1) = (f32::MAX, f32::MIN);
        for q in v {
            y0 = y0.min(q[1]);
            y1 = y1.max(q[1]);
        }
        let (ya, yb) = (
            ((y0 - self.o[1] as f32).floor() as i32).max(0),
            ((y1 - self.o[1] as f32).ceil() as i32).min(self.h as i32),
        );
        let mut xs: Vec<(f32, i32)> = vec![];
        for y in ya..yb {
            self.row.fill(0.0);
            let mut any = false;
            for sub in 0..4 {
                let py = (y + self.o[1]) as f32 + (sub as f32 + 0.5) / 4.0;
                xs.clear();
                for i in 0..n {
                    let (a, b) = (v[i], v[(i + 1) % n]);
                    if (a[1] > py) != (b[1] > py) {
                        xs.push((
                            a[0] + (py - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) - self.o[0] as f32,
                            if b[1] > a[1] { 1 } else { -1 },
                        ));
                    }
                }
                if xs.len() < 2 {
                    continue;
                }
                xs.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut wind = 0;
                for k in 0..xs.len() - 1 {
                    wind += xs[k].1;
                    if wind == 0 {
                        continue;
                    }
                    let (xa, xb) = (xs[k].0.max(0.0), xs[k + 1].0.min(self.w as f32));
                    if xb <= xa {
                        continue;
                    }
                    any = true;
                    let (ia, ib) = (xa.floor() as usize, (xb.ceil() as usize).min(self.w));
                    for x in ia..ib {
                        let c = (xb.min(x as f32 + 1.0) - xa.max(x as f32)).max(0.0);
                        self.row[x] += 0.25 * c;
                    }
                }
            }
            if any {
                let base = y as usize * self.w;
                for x in 0..self.w {
                    let c = self.row[x];
                    if c > 0.0 {
                        let a = &mut self.a[base + x];
                        *a += (1.0 - *a) * alpha * c.min(1.0);
                    }
                }
            }
        }
    }

    /// The polygon's outline as one stroke with round ends.
    fn outline(&mut self, v: &[[f32; 2]], width: f32, alpha: f32) {
        if width < 0.3 || alpha <= 0.0 {
            return;
        }
        self.stroke += 1;
        let half = width / 2.0;
        let n = v.len();
        for i in 0..n {
            let (a, b) = (
                [v[i][0] - self.o[0] as f32, v[i][1] - self.o[1] as f32],
                [
                    v[(i + 1) % n][0] - self.o[0] as f32,
                    v[(i + 1) % n][1] - self.o[1] as f32,
                ],
            );
            let (x0, x1) = (
                ((a[0].min(b[0]) - half - 1.0).floor() as i32).max(0),
                ((a[0].max(b[0]) + half + 1.0).ceil() as i32).min(self.w as i32),
            );
            let (y0, y1) = (
                ((a[1].min(b[1]) - half - 1.0).floor() as i32).max(0),
                ((a[1].max(b[1]) + half + 1.0).ceil() as i32).min(self.h as i32),
            );
            let ab = [b[0] - a[0], b[1] - a[1]];
            let l2 = (ab[0] * ab[0] + ab[1] * ab[1]).max(1e-6);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = [x as f32 + 0.5 - a[0], y as f32 + 0.5 - a[1]];
                    let t = ((p[0] * ab[0] + p[1] * ab[1]) / l2).clamp(0.0, 1.0);
                    let c =
                        (half + 0.5 - (p[0] - ab[0] * t).hypot(p[1] - ab[1] * t)).clamp(0.0, 1.0);
                    if c <= 0.0 {
                        continue;
                    }
                    let i = y as usize * self.w + x as usize;
                    let before = if self.stamp[i] == self.stroke {
                        self.cov[i]
                    } else {
                        0.0
                    };
                    if c > before {
                        self.stamp[i] = self.stroke;
                        self.cov[i] = c;
                        self.a[i] += (1.0 - self.a[i]) * alpha * (c - before);
                    }
                }
            }
        }
    }

    fn lift(&mut self, c: [f32; 2], radius: f32, amount: f32) {
        let (cx, cy) = (c[0] - self.o[0] as f32, c[1] - self.o[1] as f32);
        let (x0, x1) = (
            ((cx - radius - 1.0).floor() as i32).max(0),
            ((cx + radius + 1.0).ceil() as i32).min(self.w as i32),
        );
        let (y0, y1) = (
            ((cy - radius - 1.0).floor() as i32).max(0),
            ((cy + radius + 1.0).ceil() as i32).min(self.h as i32),
        );
        for y in y0..y1 {
            for x in x0..x1 {
                let cov = (radius + 0.5 - (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy))
                    .clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.a[y as usize * self.w + x as usize] *= 1.0 - amount * cov;
                }
            }
        }
    }

    fn stamp(&mut self, c: [f32; 2], radius: f32, alpha: f32) {
        let (cx, cy) = (c[0] - self.o[0] as f32, c[1] - self.o[1] as f32);
        let (x0, x1) = (
            ((cx - radius - 1.0).floor() as i32).max(0),
            ((cx + radius + 1.0).ceil() as i32).min(self.w as i32),
        );
        let (y0, y1) = (
            ((cy - radius - 1.0).floor() as i32).max(0),
            ((cy + radius + 1.0).ceil() as i32).min(self.h as i32),
        );
        for y in y0..y1 {
            for x in x0..x1 {
                let cov = (radius + 0.5 - (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy))
                    .clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = &mut self.a[y as usize * self.w + x as usize];
                    *a += (1.0 - *a) * alpha * cov;
                }
            }
        }
    }

    /// As `composite`, for brush strokes: no tide lines, and where the tips have piled up the pigment goes darker.
    fn composite_stroke(&mut self, p: &mut Painting, pigment: [f32; 3]) {
        let ks_of =
            |c: [f32; 3]| brushworks_kit::spectral::ks([c[0] as f64, c[1] as f64, c[2] as f64]);
        // the pigment at each strength of piling-up, worked out once
        let table: Vec<([f64; 38], f64)> = (0..=8)
            .map(|i| {
                let black = 0.5 * 0.3 * i as f32 / 8.0;
                let c = pigment.map(|v| (v * (1.0 - black) - 0.5 * black).max(0.0));
                let k = ks_of(c);
                let l = brushworks_kit::spectral::colour(&k).1;
                (k, l)
            })
            .collect();
        for y in 0..self.h {
            for x in 0..self.w {
                let m = self.a[y * self.w + x];
                if m <= 0.003 {
                    continue;
                }
                let i = (y + self.o[1] as usize) * WI + x + self.o[0] as usize;
                let (kp, lp) = &table[(((m - 0.7).max(0.0) / 0.3 * 8.0).round() as usize).min(8)];
                let bg = p.col[i];
                let kb = ks_of(bg);
                let lb = brushworks_kit::spectral::colour(&kb).1;
                let t = m.min(1.0) as f64;
                let (c1, c2) = ((1.0 - t) * (1.0 - t) * lb, t * t * lp);
                let total = (c1 + c2).max(1e-9);
                let mixed: [f64; 38] = std::array::from_fn(|b| (kb[b] * c1 + kp[b] * c2) / total);
                let rgb = brushworks_kit::spectral::colour(&mixed).0;
                p.col[i] = [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32];
            }
        }
        self.a.fill(0.0);
    }

    /// Lay what has built up onto the picture as pigment, and start again. Kubelka-Munk over 38 bands, each paint's
    /// share going with the square of its strength and with its luminance (as the library mixes), so thin dark
    /// paint on a light ground barely shows and colours mix as paints do.
    fn composite(&mut self, p: &mut Painting, pigment: [f32; 3]) {
        use rayon::prelude::*;
        // A careful brush slows where one colour meets another and leaves a little more pigment there. Not in
        // p5.brush: `EDGE_DEPOSIT` is how much more (0 = the library's own faint tide line only).
        let deposit = std::env::var("OIL_EDGE")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(EDGE_DEPOSIT);
        let kp =
            brushworks_kit::spectral::ks([pigment[0] as f64, pigment[1] as f64, pigment[2] as f64]);
        let lp = brushworks_kit::spectral::colour(&kp).1;
        let (w, h, o) = (self.w, self.h, self.o);
        let a = &self.a;
        let at = |x: i32, y: i32| {
            a[(y.clamp(0, h as i32 - 1) as usize) * w + x.clamp(0, w as i32 - 1) as usize]
        };
        let rows: Vec<(usize, Vec<[f32; 3]>)> = (0..h)
            .into_par_iter()
            .filter_map(|y| {
                let base = (y + o[1] as usize) * WI + o[0] as usize;
                let mut out: Vec<[f32; 3]> = vec![];
                let mut touched = false;
                for x in 0..w {
                    let m = a[y * w + x];
                    let bg = p.col[base + x];
                    if m <= 0.0005 {
                        out.push(bg);
                        continue;
                    }
                    let mut tide = 0.0;
                    let mut rim = 0.0f32;
                    // how close this is to the wash's own edge: strongest right at it, gone a dozen pixels in
                    if deposit > 0.0 {
                        let mut out_near = 0.0f32;
                        for (k, reach) in [3i32, 6, 10, 14].into_iter().enumerate() {
                            let mut least = 1.0f32;
                            for (dx, dy) in [
                                (1, 0),
                                (-1, 0),
                                (0, 1),
                                (0, -1),
                                (1, 1),
                                (-1, 1),
                                (1, -1),
                                (-1, -1),
                            ] {
                                least = least.min(
                                    at(x as i32 + dx * reach, y as i32 + dy * reach) / m.max(1e-3),
                                );
                            }
                            out_near = out_near
                                .max((1.0 - least).clamp(0.0, 1.0) * [1.0, 0.7, 0.4, 0.2][k]);
                        }
                        rim = out_near;
                    }
                    for j in [-2i32, 0, 2] {
                        for i in [-2i32, 0, 2] {
                            let (xx, yy) = (x as i32 + i, y as i32 + j);
                            let g = [
                                (at(xx + 1, yy) - at(xx - 1, yy)) * 7.5,
                                (at(xx, yy + 1) - at(xx, yy - 1)) * 7.5,
                            ];
                            tide += smooth(0.05, 0.35, g[0].hypot(g[1]));
                        }
                    }
                    let t = ((m + tide / 9.0 * 0.1).clamp(0.0, 1.0)) as f64;
                    let kb =
                        brushworks_kit::spectral::ks([bg[0] as f64, bg[1] as f64, bg[2] as f64]);
                    let lb = brushworks_kit::spectral::colour(&kb).1;
                    let (c1, c2) = ((1.0 - t) * (1.0 - t) * lb, t * t * lp);
                    let total = (c1 + c2).max(1e-9);
                    // more pigment in the same place: its absorption goes up in proportion
                    let more = 1.0 + deposit * (rim * m) as f64;
                    let mixed: [f64; 38] =
                        std::array::from_fn(|b| (kb[b] * c1 + kp[b] * c2 * more) / total);
                    let rgb = brushworks_kit::spectral::colour(&mixed).0;
                    out.push([rgb[0] as f32, rgb[1] as f32, rgb[2] as f32]);
                    touched = true;
                }
                touched.then_some((y, out))
            })
            .collect();
        for (y, out) in rows {
            let base = (y + o[1] as usize) * WI + o[0] as usize;
            p.col[base..base + w].copy_from_slice(&out);
        }
        self.a.fill(0.0);
    }
}

/// p5.brush's `fill`. `opacity` 0..1; the kit's usual bleed 0.1, texture 0.4, border 0.35.
#[allow(clippy::too_many_arguments)]
pub fn brush_fill(
    p: &mut Painting,
    pts: &[[f32; 2]],
    col: [f32; 3],
    opacity: f32,
    bleed: f32,
    tex: f32,
    border: f32,
    seed: u32,
) {
    p.plain();
    let n = pts.len();
    if n < 3 {
        return;
    }
    let mut r = Roll::new(seed);
    // the library starts the outline at a random point; the first stretch of it hardly grows
    let roll = r.rr(0.0, 75.0);
    let fluid = (n as f32
        * 0.25
        * if roll < 5.0 {
            1.0
        } else if roll < 15.0 {
            2.0
        } else {
            3.0
        }) as usize;
    let m: Vec<f32> = (0..n)
        .map(|i| if i > fluid { 1.0 } else { 0.3 } * r.rr(0.85, 1.4) * bleed)
        .collect();
    let shift = (r.unit() * n as f32) as usize % n;
    let v: Vec<[f32; 2]> = (0..n).map(|i| pts[(i + shift) % n]).collect();
    let centre = {
        let (mut area, mut cx, mut cy) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..n {
            let (a, b) = (v[i], v[(i + 1) % n]);
            let cr = a[0] * b[1] - b[0] * a[1];
            area += cr;
            cx += (a[0] + b[0]) * cr;
            cy += (a[1] + b[1]) * cr;
        }
        if n < 8 || area.abs() < 1e-3 {
            [
                v.iter().map(|q| q[0]).sum::<f32>() / n as f32,
                v.iter().map(|q| q[1]).sum::<f32>() / n as f32,
            ]
        } else {
            [cx / (3.0 * area), cy / (3.0 * area)]
        }
    };
    let size = [
        v.iter()
            .map(|q| (q[0] - centre[0]).abs())
            .fold(0.0, f32::max),
        v.iter()
            .map(|q| (q[1] - centre[1]).abs())
            .fold(0.0, f32::max),
    ];
    let dir: Vec<bool> = (0..n)
        .map(|i| {
            let (a, b) = (v[i], v[(i + 1) % n]);
            let l = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-3);
            !in_poly(
                &v,
                [
                    (a[0] + b[0]) / 2.0 - (b[1] - a[1]) / l * 0.75,
                    (a[1] + b[1]) / 2.0 + (b[0] - a[0]) / l * 0.75,
                ],
            )
        })
        .collect();
    let mid = [
        centre[0] + r.rr(-0.6, 0.6) * size[0],
        centre[1] + r.rr(-0.6, 0.6) * size[1],
    ];
    let first = FillPoly {
        v,
        m,
        dir,
        mid,
        size,
    };
    let big = size[0].max(size[1]);
    let reach = big * bleed * 1.8 + big / 25.0 + 4.0;
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for q in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(q[k] - reach);
            hi[k] = hi[k].max(q[k] + reach);
        }
    }
    let Some(mut mask) = Mask::new(lo, hi) else {
        return;
    };
    let texture = tex * 3.0;
    let layer_alpha = 2.0 * opacity * (1.0 + tex / 2.0) / 100.0;
    let cap = (2024.0 * (2.0 * bleed).max(0.2)) as usize;
    let darker = r.rr(0.15, 0.7);
    let mut pol = first.grow(1.0, bleed, cap, &mut r);
    let sparse = first
        .scatter(0.1, pts, &mut r)
        .grow(1.0, bleed, cap, &mut r)
        .scatter(0.75, pts, &mut r)
        .flipped();
    let mut pols: Vec<FillPoly> = vec![];
    for i in 0..20 {
        if i % 4 == 0 {
            pol = pol.grow(1.0, bleed, cap, &mut r);
        }
        if i % 2 == 0 {
            pols = [1.0, 0.7, 0.4]
                .iter()
                .map(|f| pol.grow(f - 0.0125 * i as f32, bleed, cap, &mut r))
                .collect();
        }
        let width =
            (big / 25.0 + (big / 30.0 - big / 25.0) * (i as f32 / 24.0).clamp(0.0, 1.0)) * border;
        let lay = |shape: FillPoly, alpha: f32, mask: &mut Mask| {
            mask.fill(&shape.v, alpha);
            mask.outline(&shape.v, width, border * 0.01);
        };
        for q in &pols {
            lay(
                q.grow(999.0, bleed, cap, &mut r)
                    .grow(997.0, bleed, cap, &mut r),
                layer_alpha,
                &mut mask,
            );
        }
        lay(
            sparse
                .grow(999.0, bleed, cap, &mut r)
                .flipped()
                .grow(997.0, bleed, cap, &mut r),
            layer_alpha * texture,
            &mut mask,
        );
        if i % 2 == 0 {
            lay(
                pol.grow(darker, bleed, cap, &mut r)
                    .grow(999.0, bleed, cap, &mut r),
                layer_alpha * 2.0,
                &mut mask,
            );
        }
        if i % 8 == 0 || i == 19 {
            if texture > 0.0 {
                let count = (r.rr(80.0, 110.0) * (2.0 + 1.5 * texture * 3.0)) as usize;
                let least = size[0].min(size[1]) * 1.3;
                let amount = (5.0 - 0.3) * texture * 3.0 / 255.0;
                for k in 0..count {
                    let c = [
                        mid[0] + r.gauss(0.0, size[0] / 1.3),
                        mid[1] + r.gauss(0.0, size[1] / 1.3),
                    ];
                    let d = r.rr(0.03 * least, 0.45 * least);
                    if k % 5 != 0 {
                        mask.lift(c, d / 2.0, amount.min(1.0));
                    }
                }
            }
            mask.composite(p, col);
        }
    }
}

/// p5.brush's `wash`: the shape as one flat layer of pigment.
pub fn brush_wash(p: &mut Painting, pts: &[[f32; 2]], col: [f32; 3], opacity: f32) {
    p.plain();
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for q in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(q[k] - 2.0);
            hi[k] = hi[k].max(q[k] + 2.0);
        }
    }
    let Some(mut mask) = Mask::new(lo, hi) else {
        return;
    };
    mask.fill(pts, opacity.clamp(0.0, 1.0));
    mask.composite(p, col);
}

/// p5.brush's default stroke, as the kit's 'ink' brush uses it: round tips stamped every twenty-fifth of the
/// brush's width along the line, each a little off it (more when the pressure is light), their size going with
/// the square of the pressure, which runs from 1.15 at the start of the stroke to 0.75 at its end. `width` is the
/// stroke's width at pressure 1.
pub fn brush_stroke(
    p: &mut Painting,
    pts: &[[f32; 2]],
    closed: bool,
    col: [f32; 3],
    width: f32,
    seed: u32,
) {
    p.plain();
    let n = pts.len();
    if n < 2 || width <= 0.0 {
        return;
    }
    let reach = width * 1.1 + 3.0;
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for q in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(q[k] - reach);
            hi[k] = hi[k].max(q[k] + reach);
        }
    }
    let Some(mut mask) = Mask::new(lo, hi) else {
        return;
    };
    let mut r = Roll::new(seed);
    let segs = if closed { n } else { n - 1 };
    let total: f32 = (0..segs)
        .map(|i| (pts[(i + 1) % n][0] - pts[i][0]).hypot(pts[(i + 1) % n][1] - pts[i][1]))
        .sum();
    if total < 0.5 {
        return;
    }
    let (scatter, sharp, noise_k) = (0.25 / 5.0 * width, 0.8, 0.015);
    let alpha = (235.0 / 255.0) * (1.0 + r.gauss(0.0, noise_k));
    // the whole stroke's pressure sits a little higher or lower, and its ramp a little steeper or shallower
    let (lift, tilt) = (r.rr(-0.04, 0.04), r.rr(0.9, 1.1));
    let step = (width * 0.04).max(0.35);
    let mut walked = 0.0f32;
    let mut carry = 0.0f32;
    for i in 0..segs {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let l = (b[0] - a[0]).hypot(b[1] - a[1]);
        if l < 1e-3 {
            continue;
        }
        let (dx, dy) = ((b[0] - a[0]) / l, (b[1] - a[1]) / l);
        let mut at = carry;
        while at < l {
            let t = (walked + at) / total;
            let pressure =
                (0.95 + (1.15 - 0.95) * tilt + ((0.75 - 1.15) * tilt) * t + lift).max(0.2);
            let vib = scatter * (sharp + (1.0 - sharp) * r.gauss(0.0, 1.0) / pressure);
            let (perp, along) = (vib * r.rr(-1.0, 1.0), 0.3 * vib * r.rr(-1.0, 1.0));
            let c = [
                a[0] + dx * (at + along) - dy * perp,
                a[1] + dy * (at + along) + dx * perp,
            ];
            let d = pressure * pressure * width * r.rr(0.85, 1.15);
            mask.stamp(
                c,
                d / 2.0,
                (pressure.max(0.9) * alpha * r.rr(0.75, 1.1)).min(1.0),
            );
            at += step;
        }
        carry = at - l;
        walked += l;
    }
    mask.composite_stroke(p, col);
}

#[cfg(test)]
mod tests {
    //! Steadiness and wash regressions. The quick ones paint single shapes on a bare canvas; the ones marked
    //! `ignore` paint whole film frames and want a release build:
    //!   cargo test --release -- --include-ignored
    use super::*;

    /// `OIL_TEST_BACKEND=gpu` runs the tests on the GPU backend: the test canvas writes its
    /// strokes down and `done` lays them on the GPU before anything is measured.
    /// The film's style is global, and tests run side by side: a test that paints with a style holds it for as long
    /// as it paints (another test switching the cast half way through one test's frames moves the painter's focus
    /// and recolours the whole picture between two of its frames). The backend is global too, and goes with it: each
    /// test starts on the CPU and one that paints on the GPU says so after this (a test that switched to the GPU
    /// used to leave it on for every test after it, so in a full `OIL_TEST_BACKEND=gpu` run a test of the CPU's own
    /// fingerprints painted its frame on the GPU).
    pub(super) fn styled(s: Style) -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_style(s);
        pollster::block_on(use_device(Choice::Cpu)).unwrap();
        guard
    }

    fn test_gpu() -> bool {
        std::env::var("OIL_TEST_BACKEND").is_ok_and(|v| v == "gpu")
    }
    /// Require a GPU for tests that request one.
    fn gpu_on() {
        pollster::block_on(use_device(Choice::Gpu)).expect("a GPU for this test");
    }
    /// Open a real GPU where available.
    fn gpu_here() -> bool {
        match pollster::block_on(use_device(Choice::Gpu)) {
            Ok(_) => true,
            Err(e) => {
                eprintln!("no GPU here ({e})");
                false
            }
        }
    }

    #[test]
    fn use_device_cpu_paints_on_the_cpu() {
        let _style = styled(Style::DEFAULT);
        assert_eq!(device(), Ran::cpu(threads(), "asked for"));
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );
        assert!(paint_frame(&film, 0., 1) == plan_frame(&film, 0., 1, false).lit());
    }
    #[test]
    fn a_failed_gpu_hands_frames_to_the_cpu_under_auto() {
        let _style = styled(Style::DEFAULT);
        if !gpu_here() {
            return;
        }
        assert!(matches!(
            pollster::block_on(use_device(Choice::Auto)),
            Ok(Ran::Gpu { .. })
        ));
        gpu_failed("test").unwrap();
        assert_eq!(device(), Ran::cpu(threads(), "the GPU failed: test"));
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );
        let frame = paint_frame(&film, 0., 1);
        pollster::block_on(use_device(Choice::Cpu)).unwrap();
        assert!(frame == paint_frame(&film, 0., 1));
        assert!(matches!(
            pollster::block_on(use_device(Choice::Gpu)),
            Ok(Ran::Gpu { .. })
        ));
        assert_eq!(gpu_failed("test").unwrap_err(), "the GPU failed: test");
    }
    fn bare() -> Painting {
        ZOOM.with(|z| z.set(1.0));
        let mut p = Painting::new();
        if test_gpu() {
            gpu_on();
            p.rec = Some(Box::new(gpu::Recorder::new(p.col.clone())));
        }
        p
    }
    fn done(mut p: Painting) -> Painting {
        finish(&mut p).unwrap();
        p
    }

    fn dusk(r: &mut Rec, _t: f64, _lt: f64) {
        r.boil("sky");
        r.paint(
            "sky",
            &rect_pts(-40.0, -40.0, 2000.0, 700.0),
            wash(rgb(0x22325F)).no_ink(),
        );
        r.boil("hill");
        r.paint(
            "hill",
            &[
                [-40.0, 760.0],
                [600.0, 640.0],
                [1300.0, 720.0],
                [1960.0, 650.0],
                [1960.0, 1120.0],
                [-40.0, 1120.0],
            ],
            wash(rgb(0x3E4A6E)).no_ink(),
        );
        r.boil("moon");
        r.paint(
            "moon",
            &ell_pts(1480.0, 300.0, 130.0, 130.0, 32, 0.0),
            wash(rgb(0xF2EEDC)).no_ink(),
        );
        r.boil("owl");
        r.paint(
            "owl",
            &ell_pts(760.0, 520.0, 120.0, 150.0, 28, 0.0),
            wash(rgb(0xB5652F)),
        );
        r.paint(
            "owl",
            &ell_pts(760.0, 560.0, 72.0, 100.0, 24, 0.0),
            wash(rgb(0xE8D2A8)).no_ink(),
        );
    }

    #[test]
    fn a_noop_observer_preserves_the_whole_painting() {
        struct Noop {
            count: usize,
        }
        impl PaintObserver for Noop {
            fn before(&mut self, _p: &Painting, _item: &Item) {
                self.count += 1;
            }
            fn after(&mut self, _p: &mut Painting, _item: &Item) {}
        }
        let _style = styled(Style {
            cast: &["owl"],
            ..Style::DEFAULT
        });
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );
        let expected = plan_frame(&film, 0.0, 1, false).lit();
        let mut observer = Noop { count: 0 };
        assert_eq!(paint_frame_observed(&film, 0.0, 1, &mut observer), expected);
        assert!(observer.count >= 5);
    }

    #[test]
    fn a_frame_lit_in_a_rectangle_is_that_rectangle_of_the_frame() {
        let _style = styled(Style {
            cast: &["owl"],
            ..Style::DEFAULT
        });
        if test_gpu() {
            gpu_on();
        }
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );
        let whole = paint_frame(&film, 0.0, 1);
        for ([x, y], [w, h]) in [
            ([0, 0], [1024, 576]),
            ([0, 0], [768, 432]),
            ([700, 300], [500, 400]),
        ] {
            let region = paint_frame_in(&film, 0.0, 1, [x, y], [w, h]);
            assert_eq!(region.len(), w * h * 3);
            for (r, row) in region.chunks_exact(w * 3).enumerate() {
                let at = ((y + r) * WIDTH + x) * 3;
                assert!(
                    row == &whole[at..at + w * 3],
                    "rectangle at ({x}, {y}) differs from the frame on row {r}"
                );
            }
        }
    }

    #[test]
    fn a_frame_revealed_ends_as_the_frame_and_shows_only_what_is_painted() {
        let _style = styled(Style {
            cast: &["owl"],
            ..Style::DEFAULT
        });
        if test_gpu() {
            gpu_on();
        }
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );
        let (origin, size) = ([0, 0], [1920, 1080]);
        let mut shown = Vec::new();
        let frame = paint_frame_revealed(&film, 0.0, 1, origin, size, 4, None, &mut |k, rgb| {
            assert_eq!(k, shown.len() + 1);
            assert_eq!(rgb.len(), size[0] * size[1] * 3);
            shown.push(rgb.to_vec());
        })
        .unwrap();
        assert_eq!(shown.len(), 3);
        assert!(
            frame == paint_frame_in(&film, 0.0, 1, origin, size),
            "revealing a frame changed the finished painting"
        );
        let owl = (520 * size[0] + 760) * 3;
        assert_ne!(&shown[0][owl..owl + 3], &frame[owl..owl + 3]);
        // The moon is item three of five, so it first appears at the halfway step (2.5 rounds up).
        let moon = (300 * size[0] + 1480) * 3;
        assert_ne!(&shown[0][moon..moon + 3], &shown[1][moon..moon + 3]);
        assert_eq!(&shown[1][moon..moon + 3], &frame[moon..moon + 3]);
        shown.push(frame);
        assert!(
            shown.windows(2).all(|pair| pair[0] != pair[1]),
            "successive steps of dusk must differ"
        );

        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut seen = 0;
            let frame = pollster::block_on(paint_frame_async_revealed(
                &film,
                0.0,
                1,
                origin,
                size,
                4,
                None,
                &mut |k, rgb| {
                    assert_eq!(k, seen + 1);
                    assert!(rgb == shown[seen], "async step {k} differs");
                    seen += 1;
                },
            ))
            .unwrap();
            assert_eq!(seen, 3);
            assert!(
                frame
                    == pollster::block_on(paint_frame_async_in(&film, 0.0, 1, origin, size))
                        .unwrap()
            );
        }
    }

    #[test]
    fn a_reveal_step_includes_the_stroke_laid_after_its_shape() {
        struct OnOwl(Option<Stroke>);
        impl PaintObserver for OnOwl {
            fn before(&mut self, _p: &Painting, _item: &Item) {}
            fn after(&mut self, p: &mut Painting, item: &Item) {
                if item.family == "owl"
                    && let Some(stroke) = self.0.take()
                {
                    p.stroke(&stroke, None);
                }
            }
        }

        let _style = styled(Style {
            cast: &["owl"],
            ..Style::DEFAULT
        });
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );
        let sweep = Sweep::new(Tool::Flat, Width::Even(36.0), [0.1, 0.85, 0.2], 75);
        let stroke = sweep_path(&[[685.0, 432.0], [835.0, 432.0]], &sweep)[0];
        let middle = (432 * WI + 760) * 3;
        let size = [WI, HI];
        let mut plain = Vec::new();
        paint_frame_revealed(&film, 0.0, 1, [0, 0], size, 4, None, &mut |_, rgb| {
            plain.push(rgb[middle..middle + 3].to_vec())
        })
        .unwrap();
        let mut shown = Vec::new();
        let cpu = paint_frame_revealed(
            &film,
            0.0,
            1,
            [0, 0],
            size,
            4,
            Some(&mut OnOwl(Some(stroke))),
            &mut |_, rgb| shown.push(rgb[middle..middle + 3].to_vec()),
        )
        .unwrap();
        // The first owl shape is item four of five, where the third step ends.
        assert_eq!(shown[..2], plain[..2]);
        assert_ne!(shown[2], plain[2]);
        assert!(cpu == paint_frame_observed(&film, 0.0, 1, &mut OnOwl(Some(stroke))));

        #[cfg(not(target_arch = "wasm32"))]
        if test_gpu() {
            gpu_on();
            let gpu = pollster::block_on(paint_frame_async_revealed(
                &film,
                0.0,
                1,
                [0, 0],
                size,
                4,
                Some(&mut OnOwl(Some(stroke))),
                &mut |k, rgb| {
                    if k == 3 {
                        assert!(
                            rgb[middle..middle + 3]
                                .iter()
                                .zip(&plain[2])
                                .any(|(a, b)| a.abs_diff(*b) > 5)
                        );
                    }
                },
            ))
            .unwrap();
            assert_eq!(gpu.len(), cpu.len());
            let differences = cpu.iter().zip(&gpu).map(|(a, b)| a.abs_diff(*b));
            let diff = differences.clone().filter(|&d| d > 0).count();
            let big = differences.filter(|&d| d > 5).count();
            assert!(
                diff * 10_000 <= cpu.len() && big * 100_000 <= cpu.len(),
                "{diff} values differ, {big} by more than 5 levels"
            );
        }
    }

    #[test]
    fn the_gpu_lights_what_the_cpu_lights() {
        let _style = styled(Style {
            cast: &["owl"],
            ..Style::DEFAULT
        });
        if !gpu_here() {
            return;
        }
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );

        let mut p = plan_frame(&film, 0.0, 1, false);
        let mut r = gpu::Recorder::new(p.col.clone());
        r.initial_thick = Some(p.thick.clone());
        // Measured on an M2 Max (Metal): at most 6.2e-5 of the 8-bit values differ (the edge rectangle with the
        // thread lattice, 14 of 226,800; the whole canvas 311 and 43 of 6,220,800), and never by more than 1 level
        // (the GPU's own sin, pow and division). Bars: 4 times that fraction, and 1 level more. Every case is
        // reported before asserting.
        const MAX_FRACTION: f64 = 2.5e-4;
        let max_delta: u8 = 2;
        let mut within = true;
        for (name, origin, size, offset) in [
            ("whole", [0, 0], p.canvas, [0, 0]),
            ("inside", [301, 203], [640, 360], [0, 0]),
            ("edge", [1500, 900], [420, 180], [0, 0]),
            ("offset", [301, 203], [640, 360], [37, 59]),
        ] {
            p.origin = offset;
            for grain in [true, false] {
                p.weave_grain = grain;
                let cpu = p.lit_in(origin, size);
                let gpu = pollster::block_on(gpu::render_lit_async(&r, &p.lighting(origin, size)))
                    .unwrap();
                let total = cpu.len();
                assert_eq!(gpu.len(), total);
                let deltas = cpu.iter().zip(gpu).map(|(a, b)| a.abs_diff(b));
                let differing = deltas.clone().filter(|&d| d != 0).count();
                let max = deltas.max().unwrap();
                eprintln!(
                    "measured light {name} grain={grain}: {differing} of {total} values differ, largest {max}"
                );
                within &= differing as f64 <= MAX_FRACTION * total as f64 && max <= max_delta;
            }
        }
        assert!(within);
    }

    #[test]
    fn the_gpu_lights_a_whole_frame_within_tolerance() {
        let _style = styled(Style {
            cast: &["owl"],
            ..Style::DEFAULT
        });
        if !gpu_here() {
            return;
        }
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );

        let gpu = paint_frame_in(&film, 0.0, 1, [0, 0], [WI, HI]);
        pollster::block_on(use_device(Choice::Cpu)).unwrap();
        let cpu = paint_frame_in(&film, 0.0, 1, [0, 0], [WI, HI]);
        assert_eq!(gpu.len(), cpu.len());
        let (mut diff, mut big, mut max) = (0usize, 0usize, 0u8);
        for (a, b) in cpu.iter().zip(&gpu) {
            let d = a.abs_diff(*b);
            diff += (d > 0) as usize;
            big += (d > 5) as usize;
            max = max.max(d);
        }
        eprintln!(
            "GPU vs CPU: {diff} of {} values differ, {big} by more than 5 levels, largest {max}",
            cpu.len()
        );
        assert!(
            diff * 10_000 <= cpu.len() && big * 100_000 <= cpu.len(),
            "{diff} values differ, {big} by more than 5 levels"
        );
    }

    #[test]
    fn a_reused_canvas_starts_clean() {
        let _style = styled(Style {
            cast: &["owl"],
            ..Style::DEFAULT
        });
        if !gpu_here() {
            return;
        }
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );

        let p = plan_frame(&film, 0.0, 1, true);
        let light = p.lighting([0, 0], [128, 128]);
        let mut r = gpu::Recorder::new(vec![[0.8; 3]; WI * HI]);
        r.initial_thick = Some((0..WI * HI).map(|i| (i % 7) as f32 / 7.0).collect());
        pollster::block_on(gpu::render_lit_async(&r, &light)).unwrap();
        r.ground.fill([0.3; 3]);
        r.initial_thick = None;
        let clean = pollster::block_on(gpu::render_lit_async(&r, &light)).unwrap();
        assert_eq!(
            clean,
            pollster::block_on(gpu::render_lit_async(&r, &light)).unwrap()
        );
        r.initial_thick = Some(vec![0.0; WI * HI]);
        assert_eq!(
            clean,
            pollster::block_on(gpu::render_lit_async(&r, &light)).unwrap()
        );
    }

    #[test]
    fn the_gpu_paints_what_the_cpu_paints() {
        // A whole frame laid on the GPU agrees with the CPU's to the engine's GPU
        // tolerance (README, "CPU and GPU"): the GPU's own sin, exp and division move a handful of values by a few
        // levels, and very rarely a pixel right at a threshold falls the other way. At most 0.01 % of the 8-bit
        // values may differ at all, and at most 0.001 % by more than 5. (The canvas page's webcheck --compare holds
        // the browser's WebGPU to the same.)
        let _style = styled(Style {
            cast: &["owl"],
            ..Style::DEFAULT
        });
        if !gpu_here() {
            return;
        }
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );

        let cpu = plan_frame(&film, 0.0, 1, false).lit();
        let mut gpu = plan_frame(&film, 0.0, 1, true);
        assert!(gpu.rec.is_some(), "the frame was not recorded for the GPU");
        finish(&mut gpu).unwrap();
        let gpu = gpu.lit();
        let (mut diff, mut big, mut max) = (0usize, 0usize, 0u8);
        for (a, b) in cpu.iter().zip(&gpu) {
            let d = a.abs_diff(*b);
            diff += (d > 0) as usize;
            big += (d > 5) as usize;
            max = max.max(d);
        }
        eprintln!(
            "GPU vs CPU: {diff} of {} values differ, {big} by more than 5 levels, largest {max}",
            cpu.len()
        );
        assert!(
            diff * 10_000 <= cpu.len() && big * 100_000 <= cpu.len(),
            "{diff} values differ, {big} by more than 5 levels"
        );
    }
    fn band(z: f32, dy: f32) -> Vec<[f32; 2]> {
        // the sky band of the frame that flickered (sky.b#1 at t = 19.125 s): very wide, its top edge on screen,
        // seen through a camera zooming slowly about the frame's centre
        let raw = [
            [-960.0, 194.0 + dy],
            [2840.0, 194.0 + dy],
            [2840.0, 1990.0],
            [-960.0, 1990.0],
        ];
        raw.iter()
            .map(|q| [960.0 + (q[0] - 960.0) * z, 540.0 + (q[1] - 540.0) * z])
            .collect()
    }
    /// The largest change of any 24 x 24 block's mean colour between two paintings, within rows y0..y1. A stroke
    /// that pops in or out moves a block by several percent; brushwork that only travels with its shape does not.
    fn block_peak(a: &Painting, b: &Painting, y0: usize, y1: usize) -> f32 {
        let mut peak = 0.0f32;
        for by in (y0..y1 - 23).step_by(24) {
            for bx in (0..WI - 23).step_by(24) {
                let mut d = [0.0f32; 3];
                for y in by..by + 24 {
                    for x in bx..bx + 24 {
                        for k in 0..3 {
                            d[k] += a.col[y * WI + x][k] - b.col[y * WI + x][k];
                        }
                    }
                }
                peak = peak.max(d.iter().map(|v| (v / 576.0).abs()).fold(0.0, f32::max));
            }
        }
        peak
    }

    #[test]
    fn a_slow_zoom_moves_no_stroke_in_or_out_at_an_edge() {
        let _style = styled(Style::DEFAULT);
        // Frames 458 -> 459 of the film: the camera zoomed 1.0218 -> 1.0220 and one whole sky stroke (about 600 px
        // long) appeared at the band's edge, because its slot centre crossed the rasterised mask's 0.5 line.
        let (z0, z1) = (1.0218f32, 1.0220f32);
        let col = [0.55, 0.35, 0.6];
        let mut worst = 0.0f32;
        // a few sub-pixel phases, so the test does not hinge on one lucky alignment
        for (k, dy) in [0.0f32, 0.37, 0.71, 1.13].iter().enumerate() {
            let paint = |z: f32| {
                let mut p = bare();
                ZOOM.with(|zz| zz.set(z));
                paint_body(
                    &mut p,
                    &band(z, *dy),
                    col,
                    col,
                    0.97,
                    0x8504_0000 ^ k as u32,
                    1.25,
                    0.7,
                    Tool::Flat,
                );
                done(p)
            };
            let (a, b) = (paint(z0), paint(z1));
            worst = worst.max(block_peak(&a, &b, 120, 420));
        }
        assert!(
            worst < 0.02,
            "a 0.02 % zoom changed a 24 px block of the band's edge by {:.1} %",
            worst * 100.0
        );
    }

    #[test]
    fn stroke_slots_fade_in_and_out_at_an_edge_never_pop() {
        // The root cause, at the level of the stroke plan: slide the band's top edge down 120 px in 0.05 px steps
        // (the size of one frame's camera creep) and follow every stroke id. A stroke may only arrive, leave or
        // change its weight a little per step. With the old hard mask test, a slot's weight went 0 -> 1 at once.
        let width = 112.4f32;
        let base = -1.1781f32;
        // a stroke reaches under 4 brush widths from its slot: only those that can reach the canvas count
        let core = |q: [f32; 2]| {
            q[0] > -4.0 * width
                && q[1] > -4.0 * width
                && q[0] < WI as f32 + 4.0 * width
                && q[1] < HI as f32 + 4.0 * width
        };
        let mut prev: std::collections::HashMap<u32, (f32, [f32; 2])> = Default::default();
        let mut worst = (0.0f32, 0u32, 0.0f32);
        for k in 0..2400 {
            let dy = k as f32 * 0.05;
            let pts = band(1.0, dy);
            let c = [940.0, (194.0 + dy + 1990.0) / 2.0];
            let lo = [-80.0f32, 194.0 + dy];
            let hi = [WI as f32 + 80.0, HI as f32 + 80.0];
            let now: std::collections::HashMap<u32, (f32, [f32; 2])> =
                plan_slots(&pts, c, lo, hi, width, base, 0x8504_0000, 1.0)
                    .into_iter()
                    .map(|(q, id, e)| (id, (e, q)))
                    .collect();
            if k > 0 {
                for (id, (e, q)) in &now {
                    let d = match prev.get(id) {
                        Some((e0, _)) => (e - e0).abs(),
                        None if core(*q) => *e,
                        None => 0.0,
                    };
                    if d > worst.0 {
                        worst = (d, *id, dy);
                    }
                }
                for (id, (e, q)) in &prev {
                    if !now.contains_key(id) && core(*q) && *e > worst.0 {
                        worst = (*e, *id, dy);
                    }
                }
            }
            prev = now;
        }
        assert!(
            worst.0 < 0.02,
            "stroke {:08x} jumped by {:.2} of its weight at dy = {:.2}",
            worst.1,
            worst.0,
            worst.2
        );
    }

    #[test]
    fn a_strokes_edge_direction_never_flips_between_two_equally_near_edges() {
        // A narrow trunk whose two sides lean differently (frames 472 -> 473: one long bark stroke swung as the
        // nearest side changed from left to right). Sliding the shape sideways must turn the direction smoothly.
        let mut worst = 0.0f32;
        let mut last: Option<f32> = None;
        for k in 0..400 {
            let dx = k as f32 * 0.05;
            let pts = vec![
                [300.0 + dx, 100.0],
                [420.0 + dx, 100.0],
                [440.0 + dx, 1000.0],
                [290.0 + dx, 1000.0],
            ];
            let (_, a) = edge_dir(&pts, [365.0 + 10.0, 550.0], 110.0);
            if let Some(b) = last {
                let mut d = (a - b).abs() % std::f32::consts::PI;
                d = d.min(std::f32::consts::PI - d);
                worst = worst.max(d);
            }
            last = Some(a);
        }
        assert!(
            worst < 0.01,
            "the edge direction jumped {:.3} rad for a 0.05 px move",
            worst
        );
    }

    /// How strongly the picture has straight seams running at right angles to level brushwork. A seam is many
    /// rows stepping in colour at the SAME column: for every run of `run` rows, each column's median horizontal step
    /// is compared with the mean of its neighbours 4-16 px either side; the score is the largest excess, against
    /// the region's mean step. Ragged, oblique stroke ends spread their steps over many columns and score low; a
    /// stroke that starts or stops on a straight edge square to its direction makes one column stand out.
    fn seam_score(p: &Painting, x0: usize, x1: usize, y0: usize, y1: usize, run: usize) -> f32 {
        let l = |x: usize, y: usize| {
            let c = p.col[y * WI + x];
            0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
        };
        let (w, h) = (x1 - x0, y1 - y0);
        let g: Vec<f32> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (y, x)))
            .map(|(y, x)| (l(x0 + x + 1, y0 + y) - l(x0 + x, y0 + y)).abs())
            .collect();
        let mean = g.iter().sum::<f32>() / g.len() as f32;
        let mut worst = 0.0f32;
        for ys in (0..h - run).step_by(run / 3) {
            // the median over the run: a seam steps in most of its rows, a speck or a glint in one or two
            let col: Vec<f32> = (0..w)
                .map(|x| {
                    let mut v: Vec<f32> = (ys..ys + run).map(|y| g[y * w + x]).collect();
                    v.sort_by(|a, b| a.total_cmp(b));
                    v[run / 2]
                })
                .collect();
            for x in 16..w - 16 {
                let side = (4..=16).map(|d| col[x - d] + col[x + d]).sum::<f32>() / 26.0;
                worst = worst.max(col[x] - side);
            }
        }
        worst / mean.max(1e-6)
    }

    #[test]
    fn level_strokes_end_raggedly_not_on_a_vertical_seam() {
        let _style = styled(Style::DEFAULT);
        // The owner's screenshot (the flight shot, t = 71.5 s): a night sky of level flat-brush strokes, cut all
        // over by hard vertical edges where strokes started and stopped square to their direction. Lay level
        // strokes on a flat ground and look, at each end, for one column where most rows step at once.
        let mut worst = 0.0f32;
        for k in 0..8u32 {
            let mut p = bare();
            for c in p.col.iter_mut().chain(p.flat.iter_mut()) {
                *c = [0.10, 0.12, 0.30];
            }
            if let Some(r) = p.rec.as_mut() {
                r.ground = p.col.clone();
            }
            let (len, width) = (520.0f32, 110.0f32);
            p.stroke(
                &Stroke {
                    c: [960.0, 540.0],
                    angle: 0.0,
                    len,
                    width,
                    bend: 0.0,
                    col: [0.25, 0.35, 0.75],
                    alt: [0.3, 0.4, 0.8],
                    alt_share: ALT_SHARE,
                    tooth: 0.0,
                    softness: None,
                    ridges: 1.0,
                    end: None,
                    wet: 0.0,
                    opacity: 0.97,
                    pickup: 0.0,
                    load: 1.0,
                    part: Some((h32(0x5EA0 + k) >> 2, true, true)),
                    span: (0.0, 1.0),
                    tool: Tool::Flat,
                    picked: None,
                    along: 0.0,
                },
                None,
            );
            let p = done(p);
            let (x0, x1) = (960 - (len / 2.0) as usize, 960 + (len / 2.0) as usize);
            let (y0, y1) = (540 - 36, 540 + 36);
            let start = seam_score(&p, x0 - 40, x0 + 140, y0, y1, 60);
            let end = seam_score(&p, x1 - 280, x1 + 20, y0, y1, 60);
            if std::env::var("SEAM_PNG").is_ok() {
                eprintln!("stroke {k}: start {start:.2} end {end:.2}");
            }
            worst = worst.max(start).max(end);
        }
        assert!(
            worst < 6.0,
            "a stroke end makes a straight vertical seam ({:.1}x the mean step)",
            worst
        );
    }

    #[test]
    fn an_outline_that_flexes_keeps_its_sweeps() {
        // Frames 587 -> 588 -> 589: the owl's head outline went from 9 sweeps to 10 and back as it breathed, and
        // since sweeps were seeded by their place in the list every later sweep was re-seeded. Flex an outline in
        // tiny steps: every sweep keeps its identity, and its share may only change a little per step.
        ZOOM.with(|z| z.set(1.0));
        let shape = |sy: f32| -> Vec<[f32; 2]> {
            (0..40)
                .map(|i| {
                    let a = i as f32 / 40.0 * std::f32::consts::TAU;
                    [
                        960.0 + 160.0 * a.cos() * (1.0 + 0.08 * (3.0 * a).sin()),
                        540.0 + 130.0 * sy * a.sin(),
                    ]
                })
                .collect()
        };
        let mut prev: std::collections::HashMap<u32, f32> = Default::default();
        let mut worst = (0.0f32, 0usize);
        for k in 0..600 {
            let sy = 1.0 + k as f32 * 0.0005;
            let now: std::collections::HashMap<u32, f32> =
                hand_paths(&shape(sy), true, 9.0, 0.0, 0xC0FFEE, HAND_OUTLINE)
                    .into_iter()
                    .map(|(_, w, id)| (id, w))
                    .collect();
            if k > 0 {
                for (id, w) in &now {
                    let d = (w - prev.get(id).copied().unwrap_or(0.0)).abs();
                    if d > worst.0 {
                        worst = (d, k);
                    }
                }
                for (id, w) in &prev {
                    if !now.contains_key(id) && *w > worst.0 {
                        worst = (*w, k);
                    }
                }
            }
            prev = now;
        }
        assert!(
            worst.0 < 0.1,
            "a sweep's share jumped by {:.2} at step {}",
            worst.0,
            worst.1
        );
    }

    /// A one-shot film: a night sky with one pale disc whose radius grows with t, from a speck to a moon.
    fn disc(r: &mut Rec, t: f64, _lt: f64) {
        r.boil("sky");
        r.paint(
            "sky",
            &rect_pts(-100.0, -100.0, 2120.0, 1280.0),
            wash(rgb(0x14204A)).no_ink(),
        );
        r.boil("moon");
        let rad = 3.0 + 37.0 * t;
        r.paint(
            "moon",
            &ell_pts(960.0, 540.0, rad, rad, 28, 0.0),
            wash(rgb(0xF2EEDC)).no_ink(),
        );
    }

    #[test]
    fn a_small_shape_growing_through_every_size_threshold_never_pops() {
        // The owl film's moon (frames 2829-2832) turned into a knife-touch slab for two frames, because a small
        // light shape is painted as a highlight below one size and as a body above it. The same kind of switch
        // sat at the size of a speck and at the size that gets a cut-in edge. Grow a disc from 6 px to 80 px
        // across in small steps: the painting may change only as much as the growth does, never in one jump.
        let film = Film::new(
            "disc",
            1.0,
            vec![Shot::new(0.0, "disc", disc)],
            "/nonexistent/disc/film",
        );
        let _style = styled(Style::DEFAULT);
        if test_gpu() {
            gpu_on();
        }
        let n = 90;
        // per step, the mean absolute change of every pixel around the disc: growth only changes a thin ring at
        // its edge, a change of treatment repaints its inside
        let frames: Vec<Vec<[f32; 3]>> = (0..=n)
            .map(|i| painting(&film, i as f64 / n as f64, 1).unwrap().col)
            .collect();
        let steps: Vec<f32> = frames
            .windows(2)
            .map(|w| {
                let mut sum = 0.0f32;
                for y in 480..600 {
                    for x in 900..1020 {
                        let (a, b) = (w[0][y * WI + x], w[1][y * WI + x]);
                        sum += (0..3).map(|k| (a[k] - b[k]).abs()).sum::<f32>() / 3.0;
                    }
                }
                sum / (120.0 * 120.0)
            })
            .collect();
        if std::env::var("DISC_STEPS").is_ok() {
            eprintln!(
                "{:?}",
                steps
                    .iter()
                    .map(|s| (s * 1e4).round() as i32)
                    .collect::<Vec<_>>()
            );
        }
        // the growth's own steps get bigger with the disc, so each step is held to the steps around it
        let mut worst = (0.0f32, 0usize);
        for i in 3..steps.len() - 3 {
            let around = (steps[i - 3]
                + steps[i - 2]
                + steps[i - 1]
                + steps[i + 1]
                + steps[i + 2]
                + steps[i + 3])
                / 6.0;
            let r = steps[i] / (around + 0.0005);
            if r > worst.0 {
                worst = (r, i);
            }
        }
        assert!(
            worst.0 < 2.5,
            "radius {:.1} px: one step changed the disc {:.1}x as much as the steps around it",
            3.0 + 37.0 * worst.1 as f32 / n as f32,
            worst.0
        );
    }

    /// A one-shot film: a dusk sky and one long strap (outlined, as films draw them) whose breadth grows with t,
    /// from a line 3 px across to an area 60 px across.
    fn strap(r: &mut Rec, t: f64, _lt: f64) {
        r.boil("sky");
        r.paint(
            "sky",
            &rect_pts(-100.0, -100.0, 2120.0, 1280.0),
            wash(rgb(0x2C3A6A)).no_ink(),
        );
        r.boil("strap");
        let w = 3.0 + 57.0 * t;
        let (a, b) = ([700.0, 300.0], [1250.0, 800.0]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = f64::hypot(dx, dy);
        let n = [-dy / l * w / 2.0, dx / l * w / 2.0];
        r.paint(
            "strap",
            &[
                [a[0] + n[0], a[1] + n[1]],
                [b[0] + n[0], b[1] + n[1]],
                [b[0] - n[0], b[1] - n[1]],
                [a[0] - n[0], a[1] - n[1]],
            ],
            wash(rgb(0xC9A27A)),
        );
    }

    #[test]
    fn a_strap_widening_from_a_line_to_an_area_never_pops() {
        // A thin shape is painted as one pull of a fine brush with no room for an outline down each side; a broad
        // one as an area with its outline and its cut-in edge. Widen a slanted strap through all of that in small
        // steps: the painting may change only as much as the widening does, never in one jump.
        let film = Film::new(
            "strap",
            1.0,
            vec![Shot::new(0.0, "strap", strap)],
            "/nonexistent/strap/film",
        );
        let _style = styled(Style::DEFAULT);
        if test_gpu() {
            gpu_on();
        }
        let n = 90;
        let frames: Vec<Vec<[f32; 3]>> = (0..=n)
            .map(|i| painting(&film, i as f64 / n as f64, 1).unwrap().col)
            .collect();
        let steps: Vec<f32> = frames
            .windows(2)
            .map(|w| {
                let mut sum = 0.0f32;
                for y in (300..800).step_by(2) {
                    for x in (650..1300).step_by(2) {
                        let (a, b) = (w[0][y * WI + x], w[1][y * WI + x]);
                        sum += (0..3).map(|k| (a[k] - b[k]).abs()).sum::<f32>() / 3.0;
                    }
                }
                sum / (250.0 * 325.0)
            })
            .collect();
        let mut worst = (0.0f32, 0usize);
        for i in 3..steps.len() - 3 {
            let around = (steps[i - 3]
                + steps[i - 2]
                + steps[i - 1]
                + steps[i + 1]
                + steps[i + 2]
                + steps[i + 3])
                / 6.0;
            let r = steps[i] / (around + 0.0005);
            if r > worst.0 {
                worst = (r, i);
            }
        }
        assert!(
            worst.0 < 2.5,
            "breadth {:.1} px: one step changed the strap {:.1}x as much as the steps around it",
            3.0 + 57.0 * worst.1 as f32 / n as f32,
            worst.0
        );
    }

    fn strips(r: &mut Rec, _t: f64, _lt: f64) {
        r.boil("sky");
        r.paint(
            "sky",
            &rect_pts(-100.0, -100.0, 2120.0, 1280.0),
            wash(rgb(0x2C3A6A)).no_ink(),
        );
        r.boil("strips");
        for i in 0..6 {
            let x = 700.0 + i as f64 * 14.0;
            r.paint(
                "strip",
                &[
                    [x, 300.0],
                    [x + 6.0, 300.0],
                    [x + 306.0, 800.0],
                    [x + 300.0, 800.0],
                ],
                wash(rgb(0xC9A27A)),
            );
        }
    }

    #[test]
    fn close_thin_strips_stay_apart() {
        // Twigs, straps and whiskers drawn as thin shapes a few px apart ran together into one smear: each got a
        // brush as wide as its slanted bounding box, spilling far past its sides, and an outline down each side as
        // wide as itself. The gap between two such strips must stay the colour of what is behind them.
        let film = Film::new(
            "strips",
            1.0,
            vec![Shot::new(0.0, "strips", strips)],
            "/nonexistent/strips/film",
        );
        let _style = styled(Style::DEFAULT);
        if test_gpu() {
            gpu_on();
        }
        let p = painting(&film, 0.0, 1).unwrap();
        let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        let sky = lum(rgb01(rgb(0x2C3A6A)));
        let (mut gap, mut core, mut n) = (0.0f32, 0.0f32, 0.0f32);
        for y in (400..700).step_by(5) {
            let t = (y as f32 - 300.0) / 500.0;
            for i in 0..5 {
                // the middle of a strip, and the middle of the gap after it
                let x = 700.0 + i as f32 * 14.0 + 300.0 * t;
                core += lum(p.col[y * WI + (x + 3.0) as usize]);
                gap += lum(p.col[y * WI + (x + 10.0) as usize]);
                n += 1.0;
            }
        }
        let (gap, core) = (gap / n, core / n);
        assert!(
            core - sky > 0.15,
            "the strips themselves should be painted ({core:.3} against the sky's {sky:.3})"
        );
        assert!(
            (gap - sky).abs() < 0.35 * (core - sky),
            "the gaps filled in: {gap:.3}, sky {sky:.3}, strips {core:.3}"
        );
    }

    /// A one-shot film under moonlight: a cloth in bands of colour, a post standing on it, and the post's shadow
    /// across the bands (drawn as films draw shadows, a dark translucent shape), at `t` of its full strength; and a
    /// moon with its glow, whose glow grows with `t`.
    fn shadowed(r: &mut Rec, t: f64, _lt: f64) {
        r.light(Lighting::MOONLIGHT.from_dir([0.75, -0.66]));
        r.boil("ground");
        r.paint(
            "ground",
            &rect_pts(-60.0, -60.0, 2040.0, 1200.0),
            wash(rgb(0x5A6E4A)).no_ink(),
        );
        r.boil("cloth");
        for (i, c) in [0xD9663A, 0xE8B866, 0x3E6E9E, 0xF2EEDC].iter().enumerate() {
            r.paint(
                "band",
                &rect_pts(300.0 + i as f64 * 150.0, 200.0, 150.0, 700.0),
                wash(rgb(*c)).no_ink(),
            );
        }
        r.boil("post");
        r.paint(
            "post",
            &[
                [1000.0, 160.0],
                [1060.0, 160.0],
                [1070.0, 760.0],
                [990.0, 760.0],
            ],
            wash(rgb(0x6B4A3A)),
        );
        r.boil("post.shadow");
        r.paint(
            "shadow",
            &[
                [1000.0, 760.0],
                [1070.0, 760.0],
                [420.0, 880.0],
                [300.0, 860.0],
            ],
            wash(rgb(0x1D1A1F)).op(255.0 * t).no_ink().shadow_of("post"),
        );
        r.boil("sky");
        r.paint(
            "sky",
            &rect_pts(1300.0, -60.0, 700.0, 1200.0),
            wash(rgb(0x14204A)).no_ink(),
        );
        r.glows(
            "moon.glow",
            &[(1650.0, 400.0, 40.0 + 300.0 * t, rgb(0xBFD0FF), 0.4)],
        );
        r.boil("moon");
        r.paint(
            "moon",
            &ell_pts(1650.0, 400.0, 90.0, 90.0, 32, 0.0),
            wash(rgb(0xF5F0DC)).no_ink().role(Role::Light),
        );
    }

    #[test]
    fn a_shadow_is_a_glaze_that_keeps_what_it_falls_on() {
        // The owl's "very deep shadows": a shadow was painted as opaque dark paint (half of whatever was under it),
        // a near-black patch whatever it fell on. A shadow is a glaze: each band it crosses stays its own colour,
        // darker by a step, and the bands stay as different from each other as they were.
        let film = Film::new(
            "shadowed",
            1.0,
            vec![Shot::new(0.0, "s", shadowed)],
            "/nonexistent/shadowed/film",
        );
        let _style = styled(Style {
            cast: &["post"],
            ..Style::DEFAULT
        });
        if test_gpu() {
            gpu_on();
        }
        let lit = painting(&film, 0.0, 1).unwrap();
        let shaded = painting(&film, 1.0, 1).unwrap();
        // along the middle of the shadow
        let mean = |p: &Painting, x0: usize| {
            let yc = (760.0 + (1035.0 - (x0 as f32 + 10.0)) * 110.0 / 675.0) as usize;
            let mut m = [0.0f32; 3];
            for y in yc - 5..yc + 5 {
                for x in x0..x0 + 20 {
                    for k in 0..3 {
                        m[k] += p.col[y * WI + x][k] / 200.0;
                    }
                }
            }
            m
        };
        let mut lums = vec![];
        for i in 0..4 {
            let x0 = 365 + i * 150;
            let (a, b) = (mean(&lit, x0), mean(&shaded, x0));
            let (la, lb) = (lum3(a), lum3(b));
            assert!(
                lb < la * 0.9 && lb > la * 0.35,
                "band {i}: in shadow {lb:.3}, in light {la:.3}: a shadow is a step down, not black"
            );
            // its hue survives: the strongest channel in the light is still the strongest in shadow
            let top = |c: [f32; 3]| (0..3).max_by(|&p, &q| c[p].total_cmp(&c[q])).unwrap();
            assert!(
                la - lum3([a[0].min(a[1]).min(a[2]); 3]) < 0.05 || top(a) == top(b),
                "band {i}: its colour turned from {a:?} to {b:?}"
            );
            lums.push(lb);
        }
        let spread = lums.iter().cloned().fold(0.0f32, f32::max)
            - lums.iter().cloned().fold(1.0f32, f32::min);
        assert!(spread > 0.15, "the bands ran together in shadow ({lums:?})");
    }

    #[test]
    fn a_shadow_fading_in_and_a_glow_growing_never_pop() {
        use rayon::prelude::*;
        let film = Film::new(
            "shadowed",
            1.0,
            vec![Shot::new(0.0, "s", shadowed)],
            "/nonexistent/shadowed/film",
        );
        let _style = styled(Style {
            cast: &["post"],
            ..Style::DEFAULT
        });
        if test_gpu() {
            gpu_on();
        }
        let n = 40;
        // Side by side, as `run_clip` paints a film's frames: one after another they took 40 seconds.
        let frames: Vec<Vec<[f32; 3]>> = (0..=n)
            .into_par_iter()
            .map(|i| painting(&film, i as f64 / n as f64, 1).unwrap().col)
            .collect();
        for (x0, x1, y0, y1, what) in [
            (280, 1080, 740, 900, "shadow"),
            (1300, 1920, 60, 740, "glow"),
        ] {
            let steps: Vec<f32> = frames
                .windows(2)
                .map(|w| {
                    let mut sum = 0.0f32;
                    for y in (y0..y1).step_by(2) {
                        for x in (x0..x1).step_by(2) {
                            sum += (0..3)
                                .map(|k| (w[0][y * WI + x][k] - w[1][y * WI + x][k]).abs())
                                .sum::<f32>();
                        }
                    }
                    sum / ((y1 - y0) * (x1 - x0)) as f32
                })
                .collect();
            if std::env::var("STEPS").is_ok() {
                eprintln!(
                    "{what}: {:?}",
                    steps
                        .iter()
                        .map(|s| (s * 1e4).round() as i32)
                        .collect::<Vec<_>>()
                );
            }
            for i in 2..steps.len() - 2 {
                let around = (steps[i - 2] + steps[i - 1] + steps[i + 1] + steps[i + 2]) / 4.0;
                assert!(
                    steps[i] < 2.5 * around + 0.002,
                    "the {what}: step {i} changed it {:.1}x as much as the steps around it",
                    steps[i] / around.max(1e-6)
                );
            }
        }
    }

    /// A one-shot film: a still night sky in bands, and a light gliding across it from left to right as `t` runs
    /// from 0.1 to 1 (no light before 0.1).
    fn gliding(r: &mut Rec, t: f64, _lt: f64) {
        for i in 0..5 {
            let c = [
                0x14 as f64 + i as f64 * 7.0,
                0x20 as f64 + i as f64 * 8.0,
                0x4A as f64 + i as f64 * 10.0,
            ];
            r.boil(format!("sky{i}"));
            r.paint(
                "band",
                &rect_pts(-60.0, -60.0 + i as f64 * 240.0, 2040.0, 300.0),
                wash(c).no_ink(),
            );
        }
        if t >= 0.1 {
            r.glows(
                "lamp.glow",
                &[(500.0 + 600.0 * t, 450.0, 520.0, rgb(0xFFE0A8), 0.55)],
            );
        }
    }

    #[test]
    fn a_light_gliding_over_a_still_sky_moves_no_texture() {
        // The owner's moonrise: the moon's glow was a texture of its own, anchored on the moon, so as the moon rose
        // the same pattern slid up over the sky ("a filter sliding"). Light falls on what is there: as it moves,
        // the strokes it falls on only grow lighter or darker, and no texture goes with it. Measured on the light's
        // own mark (the painting with the light over the painting without it), band-passed to keep its texture:
        // two positions of the light must agree with each other where they are, not where the light has moved to.
        let film = Film::new(
            "gliding",
            1.0,
            vec![Shot::new(0.0, "g", gliding)],
            "/nonexistent/gliding/film",
        );
        let _style = styled(Style::DEFAULT);
        if test_gpu() {
            gpu_on();
        }
        let base = painting(&film, 0.0, 1).unwrap().col;
        let (ta, tb) = (0.45f64, 0.65f64);
        let shift = (600.0 * (tb - ta)).round() as usize;
        let mark = |t: f64| -> Vec<f32> {
            let c = painting(&film, t, 1).unwrap().col;
            c.iter()
                .zip(&base)
                .map(|(a, b)| ((lum3(*a) + 0.01) / (lum3(*b) + 0.01)).ln())
                .collect()
        };
        let (ma, mb) = (mark(ta), mark(tb));
        // the band-pass: a small box mean less a large one, over the region both lights reach
        let (x0, x1, y0, y1) = (760usize, 1000usize, 300usize, 600usize);
        let boxm = |m: &[f32], x: usize, y: usize, r: usize| -> f32 {
            let mut s = 0.0;
            for yy in y - r..=y + r {
                for xx in x - r..=x + r {
                    s += m[yy * WI + xx];
                }
            }
            s / ((2 * r + 1) * (2 * r + 1)) as f32
        };
        let bp = |m: &[f32], dx: usize| -> Vec<f32> {
            let mut v = vec![];
            for y in (y0..y1).step_by(6) {
                for x in (x0 + dx..x1 + dx).step_by(6) {
                    v.push(boxm(m, x, y, 4) - boxm(m, x, y, 30));
                }
            }
            v
        };
        let corr = |a: &[f32], b: &[f32]| -> f32 {
            let n = a.len() as f32;
            let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
            let (mut sab, mut saa, mut sbb) = (0.0f32, 0.0f32, 0.0f32);
            for (x, y) in a.iter().zip(b) {
                sab += (x - ma) * (y - mb);
                saa += (x - ma).powi(2);
                sbb += (y - mb).powi(2);
            }
            sab / (saa * sbb).sqrt().max(1e-12)
        };
        let a_here = bp(&ma, 0);
        let (still, moved) = (corr(&a_here, &bp(&mb, 0)), corr(&a_here, &bp(&mb, shift)));
        if std::env::var("GLIDE").is_ok() {
            eprintln!(
                "texture of the light's mark: in place {still:.3}, travelled with the light {moved:.3}"
            );
        }
        assert!(
            still > 0.6 && still > moved + 0.3,
            "the light's texture travels with it: in place {still:.3}, moved {moved:.3}"
        );
    }

    #[test]
    fn a_shape_cut_by_the_frame_is_the_same_shape_cut_off() {
        // The owl film's moon at the top-left corner (about 0:57): cut by the frame it swelled into a lobe with a
        // pinched neck along the edge, sliding as the moon moved, because the shape's coverage was blurred only up
        // to the canvas edge and what lay beyond was taken to be the average of what lay inside. Slide a disc
        // across the left and top edges and the corner: its mask must be the same disc's mask, cut off.
        let disc = |cx: f32, cy: f32| -> Vec<[f32; 2]> {
            (0..48)
                .map(|i| {
                    let a = i as f32 / 48.0 * std::f32::consts::TAU;
                    [cx + 120.0 * a.cos(), cy + 120.0 * a.sin()]
                })
                .collect()
        };
        let grow = 18.0;
        let (rx, ry) = (900.0f32, 500.0f32);
        let (rm, ro, rsz) = shape_mask(&disc(rx, ry), grow).unwrap();
        let mut worst = (0.0f32, 0usize, [0.0f32; 2]);
        for k in 0..=24 {
            let s = -110.0 + k as f32 * 10.0;
            for c in [[s, 400.0], [700.0, s], [s, s]] {
                let (m, o, sz) = shape_mask(&disc(c[0], c[1]), grow).unwrap();
                let (dx, dy) = ((rx - c[0]).round() as i32, (ry - c[1]).round() as i32);
                let (mut flipped, mut big) = (0usize, 0.0f32);
                for y in 0..sz[1] {
                    for x in 0..sz[0] {
                        let (px, py) = (x as i32 + o[0], y as i32 + o[1]);
                        let (qx, qy) = (px + dx - ro[0], py + dy - ro[1]);
                        let want = if qx >= 0
                            && qy >= 0
                            && (qx as usize) < rsz[0]
                            && (qy as usize) < rsz[1]
                        {
                            rm[qy as usize * rsz[0] + qx as usize]
                        } else {
                            0.0
                        };
                        let got = m[y * sz[0] + x];
                        big = big.max((got - want).abs());
                        flipped += ((got >= 0.5) != (want >= 0.5)) as usize;
                    }
                }
                if big > worst.0 {
                    worst = (big, flipped, c);
                }
            }
        }
        assert!(
            worst.0 < 0.01 && worst.1 == 0,
            "a disc at ({:.0}, {:.0}) cut by the frame is not the same disc cut off: its cover is out by {:.2}, {} pixels on the wrong side of its outline",
            worst.2[0],
            worst.2[1],
            worst.0,
            worst.1
        );
    }

    #[test]
    fn same_shape_same_place_paints_identically() {
        let _style = styled(Style::DEFAULT);
        let pts: Vec<[f32; 2]> = (0..24)
            .map(|i| {
                let a = i as f32 / 24.0 * std::f32::consts::TAU;
                [900.0 + 210.0 * a.cos(), 520.0 + 150.0 * a.sin()]
            })
            .collect();
        let paint = || {
            let mut p = bare();
            paint_form(
                &mut p,
                &pts,
                [0.8, 0.45, 0.2],
                [0.9, 0.7, 0.4],
                0.97,
                0xBEEF,
                0.8,
                1.15,
                Tool::Filbert,
                1.0,
            );
            done(p)
        };
        let (a, b) = (paint(), paint());
        assert!(
            a.col == b.col && a.thick == b.thick,
            "painting the same frame twice must give the same picture"
        );
    }

    #[test]
    fn a_shape_that_swells_a_little_keeps_its_brushwork() {
        let _style = styled(Style::DEFAULT);
        // The brush used to snap to steps of 1.22x and the stroke direction to steps of 7.5 degrees: a shape
        // crossing a step boundary re-planned every stroke at once. Swelling by 0.5 % must change little.
        let shape = |s: f32, turn: f32| -> Vec<[f32; 2]> {
            (0..20)
                .map(|i| {
                    let a = i as f32 / 20.0 * std::f32::consts::TAU;
                    let (x, y) = (60.0 * s * a.cos(), 25.0 * s * a.sin());
                    let (sn, cs) = turn.sin_cos();
                    [960.0 + x * cs - y * sn, 540.0 + x * sn + y * cs]
                })
                .collect()
        };
        let mut worst = 0.0f32;
        for k in 0..12 {
            // sweep sizes and turns across where the old steps sat
            let (s, turn) = (0.9 + k as f32 * 0.07, -1.2 + k as f32 * 0.21);
            let paint = |s: f32, turn: f32| {
                let mut p = bare();
                paint_form(
                    &mut p,
                    &shape(s, turn),
                    [0.8, 0.45, 0.2],
                    [0.9, 0.7, 0.4],
                    0.97,
                    0xFACE,
                    0.8,
                    1.15,
                    Tool::Filbert,
                    0.0,
                );
                done(p)
            };
            worst = worst.max(block_peak(
                &paint(s, turn),
                &paint(s * 1.005, turn + 0.002),
                420,
                660,
            ));
        }
        assert!(
            worst < 0.06,
            "0.5 % of swelling changed a block by {:.1} %",
            worst * 100.0
        );
    }

    #[test]
    fn a_moving_shape_carries_its_brushwork() {
        const DX: usize = 24;
        const DY: usize = 12;
        fn moving(r: &mut Rec, t: f64, _lt: f64) {
            r.boil("subject");
            let mut pts = ell_pts(
                900.0 + DX as f64 * t,
                520.0 + DY as f64 * t,
                220.0,
                160.0,
                16,
                0.0,
            );
            for q in &mut pts {
                *q = q.map(f64::round);
            }
            r.paint("subject", &pts, wash(rgb(0xB5652F)));
        }
        let _style = styled(Style {
            cast: &["subject"],
            ..Style::DEFAULT
        });
        if test_gpu() {
            gpu_on();
        }
        let film = Film::new(
            "moving",
            2.0,
            vec![Shot::new(0.0, "moving", moving)],
            "/nonexistent/moving/film",
        );
        let a = paint_frame_colour(&film, 0.0, 1);
        let b = paint_frame_colour(&film, 1.0, 1);
        // Follow each pixel well inside the shape, where the same strokes should still lie over the block-in.
        // With both lattices on the shape the largest channel difference is 0.0016 (mean 0.00008). Anchoring just
        // the block-in to the canvas raises it to 0.031 (mean 0.00026).
        let (mut largest, mut sum, mut channels) = (0.0f32, 0.0f64, 0u32);
        for y in -160..=160 {
            for x in -220..=220 {
                if (x as f32 / (0.7 * 220.0)).powi(2) + (y as f32 / (0.7 * 160.0)).powi(2) >= 1.0 {
                    continue;
                }
                let i = (520 + y) as usize * WI + (900 + x) as usize;
                let j = i + DY * WI + DX;
                for k in 0..3 {
                    let d = (a[i][k] - b[j][k]).abs();
                    largest = largest.max(d);
                    sum += f64::from(d);
                    channels += 1;
                }
            }
        }
        let mean = sum / f64::from(channels);
        eprintln!("translated shape: largest channel difference {largest:.8}, mean {mean:.8}");
        assert!(
            largest < 0.005,
            "moving the shape changed an interior channel by {largest:.8} (mean {mean:.8})"
        );
    }

    #[test]
    fn a_plane_is_lighter_towards_the_light() {
        fn plane(r: &mut Rec, _t: f64, _lt: f64) {
            r.boil("plane");
            r.paint(
                "plane",
                &rect_pts(360.0, 600.0, 1200.0, 400.0),
                wash(rgb(0x4A7A3A)),
            );
        }
        let film = Film::new(
            "plane",
            1.0,
            vec![Shot::new(0.0, "plane", plane)],
            "/nonexistent/plane/film",
        );
        let gradient = |dir| {
            let _style = styled(Style {
                lighting: Some(PLAIN_LIGHT.from_dir(dir)),
                ..Style::DEFAULT
            });
            if test_gpu() {
                gpu_on();
            }
            let colour = paint_frame_colour(&film, 0.0, 1);
            // Split the rectangle into thirds after insetting all four sides by 60 px.
            let mut sum = 0.0;
            for y in 660..940 {
                let row = &colour[y * WI..(y + 1) * WI];
                for (&left, &right) in row[420..780].iter().zip(&row[1140..1500]) {
                    sum += f64::from(lum3(left)) - f64::from(lum3(right));
                }
            }
            sum / (280.0 * 360.0)
        };
        let g = gradient([-1.0, 0.0]) - gradient([1.0, 0.0]);
        // On the Mac CPU, G is 0.098779053828 with the plane turning in the light and 0.000000000000 with plane_k at zero.
        assert!(
            g > 0.049389526914,
            "the plane is not lighter towards the light: moving the light across it shifted its left-minus-right luminance by only {g:.12}"
        );
    }

    #[test]
    fn a_form_catches_reflected_light_at_its_shadow_side() {
        fn subject(r: &mut Rec, _t: f64, _lt: f64) {
            r.boil("subject");
            r.paint(
                "subject",
                &ell_pts(960.0, 540.0, 260.0, 200.0, 32, 0.0),
                wash(rgb(0xB5652F)),
            );
        }
        let _style = styled(Style {
            cast: &["subject"],
            lighting: Some(PLAIN_LIGHT.from_dir([-1.0, 0.0])),
            ..Style::DEFAULT
        });
        if test_gpu() {
            gpu_on();
        }
        let film = Film::new(
            "subject",
            1.0,
            vec![Shot::new(0.0, "subject", subject)],
            "/nonexistent/subject/film",
        );
        let colour = paint_frame_colour(&film, 0.0, 1);
        let mut sum = 0.0;
        for y in 500..=580 {
            let row = &colour[y * WI..(y + 1) * WI];
            for (&rim, &inner) in row[1194..=1206].iter().zip(&row[1094..=1106]) {
                sum += f64::from(lum3(rim)) - f64::from(lum3(inner));
            }
        }
        let r = sum / (81.0 * 13.0);
        // On the Mac CPU, R is 0.048616310895 with reflected light and 0.020893707291 with form_k at zero (2.33x: the
        // form's turning already lifts its far rim a little); the threshold is halfway.
        assert!(
            r > 0.034755009093,
            "the shadow side catches too little reflected light at its contour: rim minus interior {r:.12}"
        );
    }

    #[test]
    fn a_cast_shadow_takes_the_ambient_lights_hue() {
        fn shadow(r: &mut Rec, _t: f64, _lt: f64) {
            r.boil("ground");
            r.paint(
                "ground",
                &rect_pts(0.0, 0.0, WI as f64, HI as f64),
                wash(rgb(0xF2EEDC)),
            );
            r.boil("shadow");
            r.paint(
                "shadow",
                &ell_pts(960.0, 700.0, 300.0, 90.0, 32, 0.0),
                wash(rgb(0x1D1A1F)).role(Role::Shadow),
            );
        }
        let film = Film::new(
            "shadow",
            1.0,
            vec![Shot::new(0.0, "shadow", shadow)],
            "/nonexistent/shadow/film",
        );
        let mean = |ambient| {
            let light = Lighting {
                key_dir: [-1.0, 0.0],
                key_at: None,
                key: [255.0, 244.0, 222.0],
                strength: 0.75,
                ambient,
                haze: 0.2,
            };
            let _style = styled(Style {
                palette: &[[40.0, 40.0, 40.0], [200.0, 200.0, 200.0]],
                lighting: Some(light),
                ..Style::DEFAULT
            });
            if test_gpu() {
                gpu_on();
            }
            let colour = paint_frame_colour(&film, 0.0, 1);
            let (mut sum, mut count) = (0.0, 0u32);
            for y in -50..=50 {
                for x in -220..=220 {
                    if (f64::from(x) / 220.0).powi(2) + (f64::from(y) / 50.0).powi(2) <= 1.0 {
                        let c = colour[(700 + y) as usize * WI + (960 + x) as usize];
                        sum += f64::from(c[2]) - f64::from(c[0]);
                        count += 1;
                    }
                }
            }
            sum / f64::from(count)
        };
        let d = mean([60.0, 90.0, 255.0]) - mean([255.0, 140.0, 60.0]);
        // On the Mac CPU, D was 0.170301283273652 with the ambient glaze and 0 with the old palette glaze.
        assert!(
            d > 0.085150641636826,
            "changing the ambient shifted the cast shadow's mean blue minus red by only {d:.15}"
        );
    }

    #[test]
    fn a_form_turns_from_the_key_to_the_ambient() {
        fn subject(r: &mut Rec, _t: f64, _lt: f64) {
            r.boil("subject");
            r.paint(
                "subject",
                &ell_pts(960.0, 540.0, 260.0, 200.0, 32, 0.0),
                wash(rgb(0xC8A040)),
            );
        }
        let film = Film::new(
            "subject",
            1.0,
            vec![Shot::new(0.0, "subject", subject)],
            "/nonexistent/subject/film",
        );
        let mean = |ambient| {
            let light = Lighting {
                key_dir: [-1.0, 0.0],
                key_at: None,
                key: [255.0, 244.0, 222.0],
                strength: 0.75,
                ambient,
                haze: 0.2,
            };
            let _style = styled(Style {
                cast: &["subject"],
                palette: &[[40.0, 40.0, 40.0], [200.0, 200.0, 200.0]],
                lighting: Some(light),
                ..Style::DEFAULT
            });
            if test_gpu() {
                gpu_on();
            }
            let colour = paint_frame_colour(&film, 0.0, 1);
            let mut sum = 0.0;
            for y in 500..=580 {
                for c in &colour[y * WI + 1100..=y * WI + 1180] {
                    sum += f64::from(c[2]) - f64::from(c[0]);
                }
            }
            sum / (81.0 * 81.0)
        };
        let d = mean([60.0, 90.0, 255.0]) - mean([255.0, 140.0, 60.0]);
        // On the Mac CPU, D was 0.434045991684456 with the temperature turn and 0 without it.
        assert!(
            d > 0.217022995842228,
            "changing the ambient shifted the ochre form's mean blue minus red in shadow by only {d:.15}"
        );
    }

    #[test]
    fn a_dark_form_keeps_its_colour_in_shadow() {
        fn subject<const COLOUR: u32>(r: &mut Rec, _t: f64, _lt: f64) {
            r.boil("subject");
            r.paint(
                "subject",
                &ell_pts(960.0, 540.0, 260.0, 200.0, 32, 0.0),
                wash(rgb(COLOUR)),
            );
        }
        for shot in [
            Shot::new(0.0, "near-black", subject::<0x1D1A1F>),
            Shot::new(0.0, "navy-grey", subject::<0x252E3B>),
        ] {
            let film = Film::new("subject", 1.0, vec![shot], "/nonexistent/subject/film");
            let mean = |ambient| {
                let light = Lighting {
                    key_dir: [-1.0, 0.0],
                    key_at: None,
                    key: [255.0, 244.0, 222.0],
                    strength: 0.75,
                    ambient,
                    haze: 0.2,
                };
                let _style = styled(Style {
                    cast: &["subject"],
                    palette: &[[40.0, 40.0, 40.0], [200.0, 200.0, 200.0]],
                    lighting: Some(light),
                    ..Style::DEFAULT
                });
                if test_gpu() {
                    gpu_on();
                }
                let colour = paint_frame_colour(&film, 0.0, 1);
                let mut sum = 0.0;
                for y in 500..=580 {
                    for c in &colour[y * WI + 1100..=y * WI + 1180] {
                        sum += f64::from(c[2]) - f64::from(c[0]);
                    }
                }
                sum / (81.0 * 81.0)
            };
            let d = mean([60.0, 90.0, 255.0]) - mean([255.0, 140.0, 60.0]);
            // On the Mac CPU, near-black and navy-grey gave |D| of 0 and 0.016775470665907 with the guard,
            // and 0.106356114763446 and 0.171782732912679 at t = 0.45. The bound is halfway between the closest pair.
            assert!(
                d.abs() < 0.0615657927146765,
                "changing the ambient shifted the {} form's mean blue minus red in shadow by {d:.15}",
                shot.name
            );
        }
    }

    #[test]
    fn a_small_form_keeps_its_colour_in_shadow() {
        fn boat(r: &mut Rec, _t: f64, _lt: f64) {
            r.boil("subject");
            r.paint(
                "subject",
                &ell_pts(960.0, 540.0, 60.0, 12.0, 32, 0.0),
                wash(rgb(0x4C5664)),
            );
        }
        let film = Film::new(
            "boat",
            1.0,
            vec![Shot::new(0.0, "boat", boat)],
            "/nonexistent/boat/film",
        );
        let mean = |ambient| {
            let light = Lighting {
                key_dir: [-1.0, 0.0],
                key_at: None,
                key: [255.0, 244.0, 222.0],
                strength: 0.75,
                ambient,
                haze: 0.2,
            };
            let _style = styled(Style {
                cast: &["subject"],
                palette: &[[40.0, 40.0, 40.0], [200.0, 200.0, 200.0]],
                lighting: Some(light),
                ..Style::DEFAULT
            });
            if test_gpu() {
                gpu_on();
            }
            let colour = paint_frame_colour(&film, 0.0, 1);
            let mut sum = 0.0;
            for y in 536..=544 {
                for c in &colour[y * WI + 975..=y * WI + 1005] {
                    sum += f64::from(c[2]) - f64::from(c[0]);
                }
            }
            sum / (9.0 * 31.0)
        };
        let d = mean([60.0, 90.0, 255.0]) - mean([255.0, 140.0, 60.0]);
        // A far boat, 24 px high. On the Mac CPU, |D| was 0 with the size gate and 0.357748279327987 without it.
        assert!(
            d.abs() < 0.178874139663994,
            "changing the ambient shifted a small form's mean blue minus red in shadow by {d:.15}"
        );
    }

    #[test]
    fn a_frame_breaks_its_colour_from_stroke_to_stroke() {
        fn plane(r: &mut Rec, _t: f64, _lt: f64) {
            r.boil("plane");
            r.paint(
                "plane",
                &rect_pts(360.0, 600.0, 1200.0, 400.0),
                wash(rgb(0x6F7E91)),
            );
        }
        let film = Film::new(
            "plane",
            1.0,
            vec![Shot::new(0.0, "plane", plane)],
            "/nonexistent/plane/film",
        );
        let light = Lighting {
            key_dir: [-1.0, 0.0],
            key_at: None,
            key: [255.0, 244.0, 222.0],
            strength: 0.75,
            ambient: [60.0, 90.0, 255.0],
            haze: 0.2,
        };
        let _style = styled(Style {
            palette: &[[40.0, 40.0, 40.0], [200.0, 200.0, 200.0]],
            lighting: Some(light),
            ..Style::DEFAULT
        });
        if test_gpu() {
            gpu_on();
        }
        let colour = paint_frame_colour(&film, 0.0, 1);
        let (mut sum, mut sum_sq, mut count) = (0.0, 0.0, 0u32);
        for y in (660..940).step_by(2) {
            for x in (420..1500).step_by(2) {
                let c = colour[y * WI + x];
                let rb = f64::from(c[0]) - f64::from(c[2]);
                sum += rb;
                sum_sq += rb * rb;
                count += 1;
            }
        }
        let n = f64::from(count);
        let s = (sum_sq / n - (sum / n).powi(2)).sqrt();
        // On the Mac CPU, S was 0.031980279251079 with broken colour and 0.017771836789631 with both multipliers at 1.
        assert!(
            s > 0.024876058020355,
            "the plane's red minus blue varied too little across its strokes, with standard deviation {s:.15}"
        );
    }

    #[test]
    fn a_shape_reaching_far_off_canvas_is_still_painted_where_it_shows() {
        let _style = styled(Style::DEFAULT);
        // An iris wedge / whip streak: its centroid is thousands of pixels off screen, its visible part is not.
        let pts = vec![
            [300.0, 200.0],
            [700.0, 260.0],
            [4300.0, 2000.0],
            [-3000.0, 3800.0],
        ];
        let mut p = bare();
        let col = [0.1, 0.08, 0.2];
        paint_body(&mut p, &pts, col, col, 0.97, 0x1215, 1.25, 0.7, Tool::Flat);
        let p = done(p);
        let (mut inside, mut dark) = (0, 0);
        for y in (300..1080).step_by(7) {
            for x in (200..900).step_by(7) {
                if in_poly(&pts, [x as f32, y as f32])
                    && signed_depth(&pts, [x as f32, y as f32], 60.0) >= 60.0
                {
                    inside += 1;
                    let c = p.col[y * WI + x];
                    dark += (c[0] + c[1] + c[2] < 0.9) as u32;
                }
            }
        }
        assert!(
            inside > 100 && dark as f32 > 0.9 * inside as f32,
            "only {dark} of {inside} samples inside the visible part were painted"
        );
    }

    #[test]
    fn a_fade_fades_and_leaves_without_a_pop() {
        let _style = styled(Style::DEFAULT);
        // fx::flash / world::fade: the film's own transition, glazed at exactly the film's strength
        let base = {
            let mut p = bare();
            let col = [0.8, 0.5, 0.3];
            paint_body(
                &mut p,
                &[
                    [400.0, 300.0],
                    [1500.0, 300.0],
                    [1500.0, 800.0],
                    [400.0, 800.0],
                ],
                col,
                col,
                0.97,
                7,
                1.25,
                0.7,
                Tool::Flat,
            );
            done(p)
        };
        let night = [0.05, 0.07, 0.2];
        let frame = |k: f32| {
            let mut p =
                Painting::with_layers(base.col.clone(), base.flat.clone(), base.thick.clone());
            glaze(&mut p, night, k);
            done(p)
        };
        let j = 540 * WI + 960;
        for k in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
            let c = frame(k).col[j];
            for q in 0..3 {
                let want = base.col[j][q] + (night[q] - base.col[j][q]) * k;
                assert!(
                    (c[q] - want).abs() < 1e-4,
                    "at strength {k} the fade should be exactly that strong"
                );
            }
        }
        // the last frame of a fade-out (k just above the recorder's 0.01 cut) is all but invisible
        assert!(block_peak(&frame(0.011), &frame(0.0), 0, HI) < 0.012);
        // and the overlay is recognised as one
        assert!(covers_canvas(&[
            [-60.0, -60.0],
            [1980.0, -60.0],
            [1980.0, 1140.0],
            [-60.0, 1140.0]
        ]));
        // fx::flash draws its rectangle with the kit's rect_pts: eight points, the midpoints included
        let flash = rect_pts(-60.0, -60.0, 1920.0 + 120.0, 1080.0 + 120.0)
            .iter()
            .map(|q| [q[0] as f32, q[1] as f32])
            .collect::<Vec<_>>();
        assert!(covers_canvas(&flash));
        assert!(!covers_canvas(&[
            [0.0, 0.0],
            [1000.0, 0.0],
            [1000.0, 1080.0],
            [0.0, 1080.0]
        ]));
    }

    #[test]
    fn a_translucent_wash_is_mixed_down_not_glazed_in_streaks() {
        let _style = styled(Style::DEFAULT);
        // an eye's shade at 90/255: the paint is the shade let down with what it lands on, laid opaquely
        let under = [0.85, 0.7, 0.2];
        let shade = [0.4, 0.25, 0.05];
        let sq = [
            [800.0, 400.0],
            [1100.0, 400.0],
            [1100.0, 700.0],
            [800.0, 700.0],
        ];
        let paint = |op: f32| {
            let mut p = bare();
            paint_body(&mut p, &sq, under, under, 0.97, 11, 1.25, 0.7, Tool::Flat);
            let mut p = done(p);
            let before = p.col.clone();
            {
                let _m = Premix::set(op);
                paint_body(
                    &mut p,
                    &sq,
                    shade,
                    shade,
                    0.97 * smooth(0.0, 0.12, op),
                    12,
                    1.25,
                    0.7,
                    Tool::Flat,
                );
            }
            (before, p)
        };
        let (_, p) = paint(90.0 / 255.0);
        let mean = |p: &Painting| {
            let mut m = [0.0f32; 3];
            for y in 480..620 {
                for x in 880..1020 {
                    for k in 0..3 {
                        m[k] += p.col[y * WI + x][k] / (140.0 * 140.0);
                    }
                }
            }
            m
        };
        let m = mean(&p);
        let want: [f32; 3] =
            std::array::from_fn(|k| under[k] + (shade[k] - under[k]) * (90.0 / 255.0));
        for k in 0..3 {
            assert!(
                (m[k] - want[k]).abs() < 0.08,
                "channel {k}: {:.3} vs the mixed tint {:.3}",
                m[k],
                want[k]
            );
        }
        // as the film's opacity runs out the wash disappears smoothly
        // (just above the 0.004 below which a wash is left out: its last frame must be next to nothing)
        let (before, faint) = paint(0.005);
        let base = Painting::with_layers(before, faint.flat.clone(), faint.thick.clone());
        let pk = block_peak(&faint, &base, 360, 720);
        assert!(pk < 0.01, "a 1 % wash moved a block by {:.2} %", pk * 100.0);
        assert_eq!(
            PREMIX.with(|p| p.get()),
            1.0,
            "the tint must not leak into the next shape"
        );
    }

    #[test]
    fn the_boil_repaints_at_its_rate_and_only_then() {
        let _style = styled(Style::DEFAULT);
        // N = 0: one painting for the whole clip
        assert!((0..500).all(|f| clip_seed(f, 0) == 1));
        // N = 6: a fresh painting exactly every 6 frames (4 a second), held in between
        for f in 0..120u32 {
            assert_eq!(
                clip_seed(f, 6) != clip_seed(f + 1, 6),
                (f + 1) % 6 == 0,
                "frame {f}"
            );
        }
        // and a fresh seed really is a fresh painting, while the same seed is the same one
        let pts = [
            [700.0, 400.0],
            [1200.0, 380.0],
            [1250.0, 700.0],
            [680.0, 720.0],
        ];
        let paint = |seed: u32| {
            let mut p = bare();
            paint_body(
                &mut p,
                &pts,
                [0.3, 0.5, 0.7],
                [0.4, 0.6, 0.8],
                0.97,
                seed.wrapping_mul(7919) ^ 0x51,
                1.25,
                0.7,
                Tool::Flat,
            );
            done(p)
        };
        let (a, a2, b) = (
            paint(clip_seed(5, 6)),
            paint(clip_seed(4, 6)),
            paint(clip_seed(6, 6)),
        );
        assert_eq!(block_peak(&a, &a2, 360, 720), 0.0);
        assert!(
            block_peak(&a, &b, 360, 720) > 0.02,
            "a boil step must visibly repaint"
        );
    }

    /// FNV-1a over bytes: a fixed fingerprint of a picture, the same on every machine.
    fn fingerprint(bytes: impl IntoIterator<Item = u8>) -> u64 {
        bytes.into_iter().fold(0xCBF2_9CE4_8422_2325, |h, b| {
            (h ^ b as u64).wrapping_mul(0x0100_0000_01B3)
        })
    }
    /// A few strokes of every tool laid straight on the canvas: one sweep in pieces, a bent filbert, a round that
    /// picks up what is under it, a knife.
    fn sample_strokes(dx: f32, dy: f32) -> Vec<Stroke> {
        let base = Stroke {
            tool: Tool::Flat,
            picked: None,
            along: 0.0,
            c: [0.0; 2],
            angle: 0.0,
            len: 60.0,
            width: 26.0,
            bend: 0.0,
            col: [0.84, 0.33, 0.18],
            alt: [0.94, 0.66, 0.23],
            alt_share: ALT_SHARE,
            tooth: 0.0,
            softness: None,
            ridges: 1.0,
            end: None,
            wet: 0.0,
            opacity: 1.0,
            pickup: 1.0,
            load: 1.0,
            part: None,
            span: (0.0, 1.0),
        };
        let mut out: Vec<Stroke> = (0..6)
            .map(|i| Stroke {
                c: [dx + 60.0 + 50.0 * i as f32, dy + 60.0 + 4.0 * i as f32],
                angle: 0.08,
                along: 50.0 * i as f32,
                part: Some((0x51A7, i == 0, i == 5)),
                span: (i as f32 / 6.0, (i + 1) as f32 / 6.0),
                picked: Some([0.6, 0.5, 0.37]),
                ..base
            })
            .collect();
        out.push(Stroke {
            tool: Tool::Filbert,
            c: [dx + 200.0, dy + 120.0],
            angle: 1.1,
            len: 140.0,
            width: 30.0,
            bend: 0.2,
            col: [0.18, 0.49, 0.53],
            pickup: 1.6,
            ..base
        });
        out.push(Stroke {
            tool: Tool::Round,
            c: [dx + 150.0, dy + 90.0],
            angle: -0.4,
            len: 120.0,
            width: 9.0,
            col: [0.95, 0.85, 0.6],
            opacity: 0.8,
            ..base
        });
        out.push(Stroke {
            tool: Tool::Knife,
            c: [dx + 260.0, dy + 70.0],
            angle: 0.3,
            len: 70.0,
            width: 24.0,
            col: [0.97, 0.95, 0.9],
            load: 1.6,
            ..base
        });
        out
    }

    #[test]
    fn the_ground_cache_keeps_every_old_pixel_for_both_media() {
        // Independent, original per-pixel formula. Compare the float bits before lighting, not just 8-bit output.
        fn original(x: usize, y: usize, paper: bool) -> [u32; 3] {
            let n = noise(x as f32 / 140.0, y as f32 / 140.0, 7) * 0.06 - 0.03;
            let col = if paper {
                [0.955 + n * 0.3, 0.93 + n * 0.3, 0.875 + n * 0.3]
            } else {
                [0.60 + n, 0.50 + n, 0.37 + n]
            };
            col.map(f32::to_bits)
        }
        // Switching paper on and off must not reuse the first medium's colours. Mutation must not affect the cache.
        for paper in [false, true, false] {
            let mut film = film_ground(paper);
            assert_eq!(film.len(), WI * HI);
            for (i, pixel) in film.iter().enumerate() {
                assert_eq!(pixel.map(f32::to_bits), original(i % WI, i / WI, paper));
            }
            film[0] = [0.; 3];
            assert_eq!(
                film_ground(paper)[0].map(f32::to_bits),
                original(0, 0, paper)
            );
        }
        // The photo path still calculates a fresh ground of its own size before caching its RGB.
        for [w, h] in [[480, 270], [960, 540], [1280, 720], [1920, 1080]] {
            let ground = toned_ground([w, h], false);
            for (i, pixel) in ground.iter().enumerate() {
                assert_eq!(pixel.map(f32::to_bits), original(i % w, i / w, false));
            }
        }
    }

    #[test]
    fn a_new_canvas_paints_as_it_always_has() {
        // `Painting::new` stays 1920 x 1080 on its toned ground. The ground, lit, keeps its 0.5.0 fingerprint. The
        // strokes and the dusk frame have new ones since their broken paint breaks up continuously (paintings-C11)
        // and their colour lanes fade into each other (paintings-C11b); the dusk frame's shapes are also blocked in
        // without their cut-in band, and its owl throws no automatic shadow. macOS on Apple silicon rounds a few float
        // functions differently, so it has its own values, taken on an M2 Max (macOS 27.2) and the same before and
        // after the GPU took over lighting GPU frames (PR 22) and the CPU light began to tabulate its relief. The
        // others are Linux x86_64 values, taken by just-works CI on ubuntu-24.04 (the dusk value was stale in the old
        // repository: its last commit gave this one on two Linux machines).
        let (ground, painted) = {
            let _style = styled(Style::DEFAULT);
            ZOOM.with(|z| z.set(1.0));
            let mut p = Painting::new();
            assert_eq!(p.size(), [WI, HI]);
            assert_eq!(p.col.len(), WI * HI);
            let ground = fingerprint(p.lit());
            for s in sample_strokes(700.0, 400.0) {
                p.stroke(&s, None);
            }
            (ground, fingerprint(p.lit()))
        };
        let frame = {
            let _style = styled(Style {
                cast: &["owl"],
                ..Style::DEFAULT
            });
            let film = Film::new(
                "dusk",
                1.0,
                vec![Shot::new(0.0, "dusk", dusk)],
                "/nonexistent/dusk/film",
            );
            fingerprint(paint_frame(&film, 0.0, 1))
        };
        let expected = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            (
                0x7BB4_07AF_B705_71B2,
                0x95D9_8C34_829D_0433,
                0xFD7E_064E_C391_8BF8,
            )
        } else {
            (
                0x0632_F2CE_CEEE_F729,
                0x46D9_3330_0F20_6534,
                0xC616_5384_0406_FC7D,
            )
        };
        assert_eq!((ground, painted, frame), expected);
    }

    #[test]
    fn a_primed_canvas_shows_its_ground_where_nothing_is_painted() {
        fn owl(r: &mut Rec, _t: f64, _lt: f64) {
            r.boil("owl");
            r.paint(
                "owl",
                &ell_pts(960.0, 540.0, 120.0, 90.0, 24, 0.0),
                wash(rgb(0xB5652F)),
            );
        }
        let ground = rgb(0xd8cfc0);
        let _style = styled(Style {
            cast: &["owl"],
            ground: Some(ground),
            ..Style::DEFAULT
        });
        let film = Film::new(
            "owl",
            1.0,
            vec![Shot::new(0.0, "owl", owl)],
            "/nonexistent/owl/film",
        );
        let colour = paint_frame_colour(&film, 0.0, 1);
        assert_eq!(colour[100 * WI + 100], rgb01(ground));
        assert_ne!(colour[540 * WI + 960], rgb01(ground));
    }

    #[test]
    fn a_primed_canvas_is_the_toned_canvas_painted_over() {
        let _style = styled(Style::DEFAULT);
        let ground = rgb01(rgb(0xd8cfc0));
        let primed = Painting::on_ground(vec![ground; WI * HI]);
        let mut painted = Painting::new();
        for v in [&mut painted.col, &mut painted.flat, &mut painted.behind] {
            v.fill(ground);
        }
        assert!(primed.col == painted.col);
        assert!(primed.flat == painted.flat);
        assert!(primed.behind == painted.behind);
        assert!(primed.thick == painted.thick);
        assert!(primed.wet == painted.wet);
        assert_eq!(
            (primed.canvas, primed.view, primed.varnish, primed.weave),
            (painted.canvas, painted.view, painted.varnish, painted.weave)
        );
    }

    #[test]
    fn a_frame_is_painted_with_the_style_stroke_scale() {
        let film = Film::new(
            "dusk",
            1.0,
            vec![Shot::new(0.0, "dusk", dusk)],
            "/nonexistent/dusk/film",
        );
        let form_strokes = |style| {
            let _style = styled(style);
            let rec = plan_frame(&film, 0.0, 1, true).rec.unwrap();
            // In dusk, the form strokes carry a shape mask. The owl's outline is unmasked and the moon's glow has its own commands.
            let widths = rec
                .cmds
                .iter()
                .filter(|cmd| cmd.kind == 0 && cmd.mask_w > 0)
                .map(|cmd| cmd.width);
            let count = widths.clone().count();
            (count, widths.sum::<f32>() / count as f32)
        };
        let (default_count, default_mean) = form_strokes(Style::DEFAULT);
        let (broad_count, broad_mean) = form_strokes(Style {
            stroke_scale: 1.4,
            ..Style::DEFAULT
        });
        let ratio = broad_mean / default_mean;
        assert!(
            ratio > 1.3 && ratio < 1.5,
            "mean form stroke width ratio {ratio:.3} at scale 1.4 (expected between 1.3 and 1.5)"
        );
        assert!(
            broad_count < default_count,
            "expected fewer form strokes at scale 1.4, got {broad_count} against {default_count} at 1.0"
        );
    }

    const CREAM: [f32; 3] = [1.0, 252.0 / 255.0, 247.0 / 255.0];

    #[test]
    fn a_bigger_body_stands_the_same_strokes_up_further() {
        let _style = styled(Style::DEFAULT);
        let grey = [0.45; 3];
        let paint = |body| {
            let mut p = Painting::with_size(200, 88, grey);
            p.body = body;
            p.weave = 0.0;
            for (tool, y) in [(Tool::Flat, 24.0), (Tool::Knife, 64.0)] {
                let sweep = Sweep::new(tool, Width::Even(28.0), grey, 17);
                for s in sweep_path(&[[6.0, y], [194.0, y]], &sweep) {
                    p.stroke(&s, None);
                }
            }
            p
        };
        let deviation = |p: &Painting| {
            let lit = p.lit();
            let painted = lit
                .as_chunks::<3>()
                .0
                .iter()
                .zip(&p.thick)
                .filter(|(_, h)| **h > 0.0);
            let luminance: Vec<_> = painted.map(|(rgb, _)| lum3(rgb.map(f32::from))).collect();
            let n = luminance.len() as f32;
            let mean = luminance.iter().sum::<f32>() / n;
            (luminance.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt()
        };
        let (thin, mut impasto) = (paint(0.4), paint(1.0));
        assert!(impasto.thick.iter().sum::<f32>() > thin.thick.iter().sum::<f32>());
        let strong = deviation(&impasto);
        assert!(strong > deviation(&thin));
        // Light exactly the same relief again to check the effect of body on the light itself.
        impasto.body = 0.4;
        assert!(strong > deviation(&impasto));
    }

    #[test]
    fn alt_share_spreads_the_second_colour_over_more_bristles() {
        let _style = styled(Style::DEFAULT);
        let (blue, orange) = ([0.08, 0.22, 0.82], [0.95, 0.46, 0.08]);
        let orange_pixels = |alt_share| {
            let mut p = Painting::with_size(300, 128, blue);
            let sweep = Sweep {
                alt: orange,
                alt_share,
                ..Sweep::new(Tool::Flat, Width::Even(104.0), blue, 0x51A7)
            };
            for s in sweep_path(&[[4.0, 64.0], [296.0, 64.0]], &sweep) {
                p.stroke(&s, None);
            }
            let distance =
                |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>();
            p.col
                .iter()
                .filter(|&&c| distance(c, orange) < distance(c, blue))
                .count()
        };
        let [none, streaked, loaded] = [0.0, 0.22, 0.6].map(orange_pixels);
        assert_eq!(none, 0);
        assert!(
            none < streaked && streaked < loaded,
            "orange pixels at each share: {none}, {streaked}, {loaded}"
        );
    }

    #[test]
    fn a_dry_brush_catches_the_ridges_and_skips_the_hollows() {
        let _style = styled(Style::DEFAULT);
        let (w, h) = (256, 112);
        let mut skim = Painting::with_size(w, h, CREAM);
        let mut full = Painting::with_size(w, h, CREAM);
        for x in (16..w).step_by(32) {
            let band = Sweep {
                load: 2.0,
                ..Sweep::new(Tool::Flat, Width::Even(28.0), [0.24, 0.32, 0.56], x as u32)
            };
            for s in sweep_path(&[[x as f32, 0.0], [x as f32, h as f32]], &band) {
                skim.stroke(&s, None);
                full.stroke(&s, None);
            }
        }
        // Sort the horizontal stroke's middle by the paint height before it crosses the ridges.
        let mut middle: Vec<_> = (48..64)
            .flat_map(|y| (56..200).map(move |x| y * w + x))
            .collect();
        middle.sort_unstable_by(|&i, &j| skim.thick[i].total_cmp(&skim.thick[j]));
        let third = middle.len() / 3;
        let tooth = (skim.thick[middle[third / 2]]
            + skim.thick[middle[middle.len() - 1 - third / 2]])
            * 0.5;
        for (p, tooth) in [(&mut skim, tooth), (&mut full, 0.0)] {
            p.keep_coverage();
            let drag = Sweep {
                tooth,
                load: 0.3,
                opacity: 0.75,
                ..Sweep::new(Tool::Flat, Width::Even(32.0), [0.92, 0.76, 0.44], 11)
            };
            for s in sweep_path(&[[4.0, 56.0], [252.0, 56.0]], &drag) {
                p.stroke(&s, None);
            }
        }
        let thirds = |p: &Painting| {
            let cv = p.coverage().unwrap();
            let mean =
                |pixels: &[usize]| pixels.iter().map(|&i| cv[i]).sum::<f32>() / pixels.len() as f32;
            (
                mean(&middle[..third]),
                mean(&middle[middle.len() - third..]),
            )
        };
        let (low, high) = thirds(&skim);
        assert!(
            high > low + 0.25,
            "at tooth {tooth}, coverage in the hollows {low}, on the ridges {high}"
        );
        let (low, high) = thirds(&full);
        assert!(
            low > 0.65 && (high - low).abs() < 0.05,
            "at tooth 0, coverage in the hollows {low}, on the ridges {high}"
        );
    }

    #[test]
    fn a_dry_brush_over_bare_canvas_follows_the_weave() {
        let _style = styled(Style::DEFAULT);
        let (w, h) = (256, 92);
        let origin = [17, 29];
        let measure = |weave, tooth| {
            let mut p = Painting::with_size(w, h, CREAM).with_origin(origin);
            p.weave = weave;
            p.keep_coverage();
            let drag = Sweep {
                tooth,
                ..Sweep::new(Tool::Flat, Width::Even(44.0), [0.56, 0.36, 0.24], 11)
            };
            for s in sweep_path(&[[4.0, 46.0], [252.0, 46.0]], &drag) {
                p.stroke(&s, None);
            }
            let cv = p.coverage().unwrap();
            let mut samples = Vec::new();
            for y in 32..60 {
                for x in 56..200 {
                    let (xf, yf) = ((x + origin[0]) as f32, (y + origin[1]) as f32);
                    let g = grain(xf, yf);
                    samples.push((g, cv[y * w + x]));
                }
            }
            let n = samples.len() as f32;
            let mean_g = samples.iter().map(|s| s.0).sum::<f32>() / n;
            let mean_a = samples.iter().map(|s| s.1).sum::<f32>() / n;
            let (mut gg, mut aa, mut ga) = (0.0, 0.0, 0.0);
            for (g, a) in samples {
                gg += (g - mean_g).powi(2);
                aa += (a - mean_a).powi(2);
                ga += (g - mean_g) * (a - mean_a);
            }
            (mean_a, ga / (gg * aa).sqrt())
        };
        let (low, woven) = measure(WEAVE, 0.09);
        let (_, smooth) = measure(0.0, 0.09);
        let (high, _) = measure(WEAVE, 0.18);
        assert!(
            woven > 0.75 && smooth.abs() < 0.05,
            "coverage correlation with threads {woven}, without {smooth}"
        );
        assert!(
            high < low,
            "mean coverage at low tooth {low}, high tooth {high}"
        );
    }

    // Center on the window mean and normalize each lag using only pairs inside the window.
    fn autocorrelations<const N: usize>(
        [width, height]: [usize; 2],
        lags: [(usize, usize); N],
        at: impl Fn(usize, usize) -> f64,
    ) -> (f64, [f64; N]) {
        let len = width * height;
        let mean = (0..len).map(|i| at(i % width, i / width)).sum::<f64>() / len as f64;
        let correlations = lags.map(|(dx, dy)| {
            let (mut aa, mut bb, mut ab) = (0.0, 0.0, 0.0);
            for y in 0..height - dy {
                for x in 0..width - dx {
                    let (a, b) = (at(x, y) - mean, at(x + dx, y + dy) - mean);
                    aa += a * a;
                    bb += b * b;
                    ab += a * b;
                }
            }
            ab / (aa * bb).sqrt()
        });
        (mean, correlations)
    }

    #[test]
    fn a_dry_brush_breaks_raggedly_not_on_a_lattice() {
        let _style = styled(Style::DEFAULT);
        let mut p = Painting::with_size(256, 120, CREAM);
        let path = [[4.0, 60.0], [252.0, 60.0]];
        let coat = Sweep {
            load: 0.3,
            ..Sweep::new(Tool::Flat, Width::Even(44.0), [0.24, 0.32, 0.56], 17)
        };
        for s in sweep_path(&path, &coat) {
            p.stroke(&s, None);
        }
        p.keep_coverage();
        let drag = Sweep {
            tooth: 0.3,
            load: 0.35,
            ..Sweep::new(Tool::Flat, Width::Even(44.0), [0.92, 0.76, 0.44], 11)
        };
        for s in sweep_path(&path, &drag) {
            p.stroke(&s, None);
        }

        let cv = p.coverage().unwrap();
        let lags = [(4, 0), (0, 4), (8, 0)];
        let (mean, correlations) = autocorrelations([140, 24], lags, |x, y| {
            f64::from(cv[(48 + y) * 256 + 58 + x])
        });
        // Measured with the sine grid in the tooth block, at (4, 0), (0, 4) and (8, 0) pixels.
        const SINE_GRID: [f64; 3] = [0.885_029_144, 0.805_648_988, 0.865_877_137];
        assert!(mean > 0.15 && mean < 0.85, "mean drag coverage {mean}");
        for ((lag, actual), sine) in lags.into_iter().zip(correlations).zip(SINE_GRID) {
            assert!(
                actual <= 0.5 * sine,
                "lag {lag:?} autocorrelation {actual:.9} exceeds half the sine-grid value {sine:.9} (all lags {correlations:.9?}, mean coverage {mean:.9})"
            );
        }
    }

    #[test]
    fn the_lit_weave_is_irregular_with_grain() {
        let _style = styled(Style::DEFAULT);
        let (side, margin) = (256, 16);
        let mut p = Painting::with_size(side, side, [0.5; 3]);
        p.weave = 0.1;
        assert!(!p.weave_grain);
        let lags = [(4, 0), (0, 4), (4, 4)];
        let measure = |p: &Painting| {
            let lit = p.lit();
            let rgb = lit.as_chunks::<3>().0;
            let at = |x: usize, y: usize| {
                f64::from(lum3(rgb[(margin + y) * side + margin + x].map(f32::from)))
            };
            autocorrelations([side - 2 * margin; 2], lags, at).1
        };
        let lattice = measure(&p);
        p.weave_grain = true;
        let grain = measure(&p);
        eprintln!(
            "luminance autocorrelation at {lags:?}, lattice {lattice:.9?}, grain {grain:.9?}"
        );
        for ((lag, grain_r), lattice_r) in lags.into_iter().zip(grain).zip(lattice) {
            assert!(
                grain_r <= 0.5 * lattice_r,
                "at lag {lag:?}, grain autocorrelation {grain_r:.9} exceeds half the lattice value {lattice_r:.9}"
            );
        }
    }

    #[test]
    fn grain_is_the_same_through_a_window() {
        let _style = styled(Style::DEFAULT);
        let drag = Sweep {
            tooth: 0.09,
            load: 0.35,
            ..Sweep::new(Tool::Flat, Width::Even(44.0), [0.56, 0.36, 0.24], 11)
        };
        let paint = |[w, h]: [usize; 2], origin: [usize; 2]| {
            let mut p = Painting::with_size(w, h, CREAM).with_origin(origin);
            p.keep_coverage();
            let [ox, oy] = origin.map(|v| v as f32);
            let path = [[24.0 - ox, 80.0 - oy], [256.0 - ox, 80.0 - oy]];
            for s in sweep_path(&path, &drag) {
                p.stroke(&s, None);
            }
            p
        };
        let origin = [40, 30];
        let window = paint([200, 100], origin);
        let whole = paint([300, 200], [0, 0]);
        let (local, full) = (window.coverage().unwrap(), whole.coverage().unwrap());
        for y in 0..100 {
            for x in 0..200 {
                assert_eq!(
                    local[y * 200 + x],
                    full[(y + origin[1]) * 300 + x + origin[0]],
                    "coverage differs at window pixel ({x}, {y})"
                );
            }
        }
    }

    fn blue_band(keep_wet: bool) -> Painting {
        let mut p = Painting::with_size(192, 120, CREAM);
        p.keep_coverage();
        if keep_wet {
            p.keep_wet();
        }
        let blue = Sweep::new(Tool::Flat, Width::Even(44.0), [0.20, 0.40, 0.82], 19);
        for s in sweep_path(&[[96.0, -6.0], [96.0, 126.0]], &blue) {
            p.stroke(&s, None);
        }
        p
    }

    fn blue_band_and_yellow_stroke() -> (Painting, Stroke) {
        let yellow = Sweep {
            wet: 0.6,
            ..Sweep::new(Tool::Flat, Width::Even(22.0), [0.98, 0.78, 0.04], 23)
        };
        (
            blue_band(true),
            sweep_path(&[[6.0, 60.0], [186.0, 60.0]], &yellow)[0],
        )
    }

    fn dark_band_and_light_touch(undercoat_wet: f32) -> (Painting, Stroke) {
        let mut p = Painting::with_size(256, 96, CREAM);
        p.keep_wet();
        for (id, y) in [(11, 32.0), (19, 64.0)] {
            let dark = Sweep {
                wet: undercoat_wet,
                ..Sweep::new(Tool::Flat, Width::Even(64.0), [0.23, 0.27, 0.13], id)
            };
            for s in sweep_path(&[[-64.0, y], [320.0, y]], &dark) {
                p.stroke(&s, None);
            }
        }
        let light = Sweep::new(Tool::Filbert, Width::Even(26.0), [0.92, 0.86, 0.65], 23);
        (
            p,
            Stroke {
                part: None,
                ..sweep_path(&[[4.0, 48.0], [252.0, 48.0]], &light)[0]
            },
        )
    }

    #[test]
    fn a_wet_touch_melts_into_open_paint() {
        let _style = styled(Style::DEFAULT);
        let edges = |wet| {
            let (mut p, touch) = dark_band_and_light_touch(0.3);
            let before = p.col.clone();
            p.stroke(&Stroke { wet, ..touch }, None);
            // Average the touch's contrast against the paint it covered over the middle 100 px of its length.
            let w = p.size()[0];
            let mut profile: Vec<_> = p
                .col
                .chunks_exact(w)
                .zip(before.chunks_exact(w))
                .map(|(after, before)| {
                    (78..178)
                        .map(|x| contrast(after[x], before[x]))
                        .sum::<f32>()
                        / 100.0
                })
                .collect();
            let mid = profile.len() / 2;
            // The two sides can carry different mixtures. Take each side's full contrast 6.5–8.5 px
            // off centre, just inside the margin, and interpolate the crossings on the way out from there.
            profile[mid..].reverse();
            [&profile[..mid], &profile[mid..]].map(|side| {
                let side = &side[..mid - 6];
                let core = side[side.len() - 3..].iter().sum::<f32>() / 3.0;
                let crossing = |fraction: f32| {
                    let level = fraction * core;
                    let (i, pair) = side
                        .windows(2)
                        .enumerate()
                        .rev()
                        .find(|(_, p)| p[0] < level && level <= p[1])
                        .expect("edge must cross the threshold");
                    i as f32 + (level - pair[0]) / (pair[1] - pair[0])
                };
                crossing(0.9) - crossing(0.1)
            })
        };
        let (dry, wet) = (edges(0.0), edges(0.8));
        let widths =
            format!("10–90% edge widths (upper, lower) were {dry:.3?} px dry and {wet:.3?} px wet");
        assert!(
            wet[0] >= 3.0 * dry[0] && wet[1] >= 3.0 * dry[1],
            "{widths}, expected at least 3× on both sides"
        );
        eprintln!("{widths}");
    }

    #[test]
    fn the_skip_table_follows_the_bristles_noise() {
        // Stratify the original lattice along all four axes: 65,536 samples per entry instead of 16,777,216.
        // Allow half a percentage point of coverage for sampling error.
        for i in [9, 12, 16, 20] {
            let dry_k = i as f32 / 20.0;
            let mut sum = 0.0;
            for id in (0..256).step_by(8) {
                for b in (-8..56).step_by(2) {
                    for j in 0..4 {
                        for u in (-128..128).step_by(16) {
                            let n = noise(u as f32 / 10.0, b as f32 + j as f32 / 4.0, id ^ 9);
                            sum += f64::from(1.0 - smooth(0.45, 0.8, dry_k * (0.35 + 0.65 * n)));
                        }
                    }
                }
            }
            let measured = sum / 65_536.0;
            assert!(
                (measured - f64::from(MEAN_SKIP_COVERAGE[i])).abs() <= 0.005,
                "dryness {dry_k}: measured {measured}, table {}",
                MEAN_SKIP_COVERAGE[i]
            );
        }
    }

    // The cream lay-in and horizontal touches of the U14g lift-off measurements.
    fn lift_ground() -> Painting {
        let mut p = Painting::with_size(256, 128, [233., 227., 212.].map(|v| v / 255.));
        p.keep_wet();
        for (id, y) in (0..=128).step_by(16).enumerate() {
            let band = Sweep {
                wet: 0.3,
                ..Sweep::new(
                    Tool::Flat,
                    Width::Even(40.0),
                    [180., 170., 162.].map(|v| v / 255.),
                    id as u32 + 1,
                )
            };
            for s in sweep_path(&[[-128.0, y as f32], [384.0, y as f32]], &band) {
                p.stroke(&s, None);
            }
        }
        p
    }

    const LIFT_SEEDS: std::ops::Range<u32> = 1000..1016;

    // The share of the coverage change between neighbours `steps` apart (both in the zone) that happens in single
    // steps of more than half the paint (|d| > 0.5): blocky edges score high, frayed ones low.
    fn hard_step_share(
        cov: &[f32],
        w: usize,
        steps: &[(usize, usize)],
        zone: impl Fn(usize, usize) -> bool,
    ) -> f64 {
        let (mut hard, mut all) = (0.0f64, 0.0f64);
        for i in 0..cov.len() {
            let (x, y) = (i % w, i / w);
            if !zone(x, y) {
                continue;
            }
            for (nx, ny) in steps.iter().map(|&(dx, dy)| (x + dx, y + dy)) {
                if nx < w && ny * w + nx < cov.len() && zone(nx, ny) {
                    let d =
                        f64::from(cov[i].clamp(0.0, 1.0) - cov[ny * w + nx].clamp(0.0, 1.0)).abs();
                    all += d;
                    if d > 0.5 {
                        hard += d;
                    }
                }
            }
        }
        hard / all
    }

    fn lift_over_set_paint_share(seed: u32, steps: &[(usize, usize)]) -> f64 {
        let mut p = lift_ground();
        p.dry();
        p.keep_coverage();
        let flat = Sweep {
            load: 0.6,
            ..Sweep::new(
                Tool::Flat,
                Width::Even(30.0),
                [110., 123., 148.].map(|v| v / 255.),
                seed,
            )
        };
        for s in sweep_path(&[[40.0, 64.0], [240.0, 64.0]], &flat) {
            p.stroke(&s, None);
        }
        let w = p.size()[0];
        hard_step_share(p.coverage().unwrap(), w, steps, |x, y| {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            (240.0 - 45.0..=240.0 + 7.5).contains(&fx) && (fy - 64.0).abs() <= 12.0
        })
    }

    fn mean_share(f: impl Fn(u32) -> f64) -> f64 {
        LIFT_SEEDS.map(f).sum::<f64>() / LIFT_SEEDS.len() as f64
    }

    #[test]
    fn a_lift_off_over_set_paint_frays_without_square_steps() {
        let _style = styled(Style::DEFAULT);
        // Paintings-C11. Share of the coverage change in hard steps over the last 45 px of a flat lifting off
        // set paint, mean of 16 seeds: main .324, continuous .090: bar .207.
        let share = mean_share(|seed| lift_over_set_paint_share(seed, &[(1, 0), (0, 1)]));
        assert!(share < 0.207, "hard-step share {share:.3}");
        // Across the stroke only (the bristles' sides): main .525, continuous .133, and .301 with the skip noise
        // read per bristle again (each bristle its own row, tips still blended): bar .217, between the last two.
        let across = mean_share(|seed| lift_over_set_paint_share(seed, &[(0, 1)]));
        assert!(
            across < 0.217,
            "hard-step share across the stroke {across:.3}"
        );
    }

    // A Flat 27 laid at `angle` degrees across the middle of a 220 x 120 canvas, carrying a second colour, and the
    // pixels well inside it (coverage above .98, so the stroke's own sides are left out).
    fn lane_stroke(seed: u32, angle: f32) -> (Painting, Vec<bool>) {
        let (w, h) = (220usize, 120usize);
        let mut p = Painting::with_size(w, h, [0.85, 0.82, 0.77]);
        p.keep_coverage();
        let flat = Sweep {
            alt: [0.95, 0.62, 0.38],
            load: 0.8,
            ..Sweep::new(Tool::Flat, Width::Even(27.0), [0.80, 0.30, 0.16], seed)
        };
        let (dx, dy) = (angle.to_radians().cos(), angle.to_radians().sin());
        for s in sweep_path(
            &[
                [110.0 - 80.0 * dx, 60.0 - 80.0 * dy],
                [110.0 + 80.0 * dx, 60.0 + 80.0 * dy],
            ],
            &flat,
        ) {
            p.stroke(&s, None);
        }
        let inside = p.coverage().unwrap().iter().map(|&c| c > 0.98).collect();
        (p, inside)
    }

    // Hard colour steps per 1000 pixels inside the stroke: neighbours (down the column) more than .03 apart in some
    // channel while the pixels either side of the pair each stay within .008 of it: a step, not a gradient.
    fn hard_colour_steps(seed: u32) -> f64 {
        let (p, inside) = lane_stroke(seed, 8.0);
        let w = p.size()[0];
        let dist = |a: usize, b: usize| {
            (0..3)
                .map(|k| (p.col[a][k] - p.col[b][k]).abs())
                .fold(0.0, f32::max)
        };
        let (mut steps, mut area) = (0usize, 0usize);
        for i in 2 * w..p.col.len() - 2 * w {
            if !(inside[i - w] && inside[i] && inside[i + w] && inside[i + 2 * w]) {
                continue;
            }
            area += 1;
            steps += (dist(i, i + w) > 0.03
                && dist(i - w, i) < 0.008
                && dist(i + w, i + 2 * w) < 0.008) as usize;
        }
        1000.0 * steps as f64 / area as f64
    }

    #[test]
    fn a_strokes_colour_lanes_meet_without_stairs() {
        let _style = styled(Style::DEFAULT);
        // Paintings-C11b: each bristle's own colour changed in one hard step at its side, so on a stroke laid at a
        // shallow angle the lanes met the pixel grid as bristle-wide stairs. Hard colour steps per 1000 px inside a
        // Flat 27 at 8 degrees, mean of 16 seeds: main 123.2, the 2 px fade 0.38: bar 61.8, halfway.
        let steps = mean_share(hard_colour_steps);
        assert!(steps < 61.8, "hard colour steps per 1000 px {steps:.3}");
    }

    // How far apart a stroke's colour lanes sit: the mean change of the row means between rows 3 px apart, inside a
    // Flat 27 laid level (so its rows are its lanes).
    fn lane_contrast(seed: u32) -> f64 {
        let (p, inside) = lane_stroke(seed, 0.0);
        let w = p.size()[0];
        let rows: Vec<Option<[f64; 3]>> = (0..p.size()[1])
            .map(|y| {
                let px: Vec<usize> = (y * w + 50..y * w + 170).filter(|&i| inside[i]).collect();
                (px.len() > 100).then(|| {
                    [0, 1, 2].map(|k| {
                        px.iter().map(|&i| f64::from(p.col[i][k])).sum::<f64>() / px.len() as f64
                    })
                })
            })
            .collect();
        let pairs: Vec<f64> = rows
            .windows(4)
            .filter_map(|r| Some((r[0]?, r[3]?)))
            .map(|(a, b)| (0..3).map(|k| (a[k] - b[k]).abs()).sum::<f64>())
            .collect();
        pairs.iter().sum::<f64>() / pairs.len() as f64
    }

    #[test]
    fn a_strokes_colour_lanes_stay_distinct() {
        let _style = styled(Style::DEFAULT);
        // Paintings-C11b's fade must not wash the lanes into one colour. Mean change between rows 3 px apart inside
        // a level Flat 27, mean of 16 seeds: main .0823, the 2 px fade .0801, each bristle's colour blended into
        // the next across the whole bristle .0693 (lanes washed out), one colour for every bristle .0037: bar .0747,
        // halfway between the fade and the whole-bristle blend.
        let lanes = mean_share(lane_contrast);
        assert!(lanes > 0.0747, "lane contrast {lanes:.4}");
    }

    fn knife_share(seed: u32) -> f64 {
        let mut p = Painting::with_size(360, 240, [0.16, 0.15, 0.13]);
        p.keep_coverage();
        let knife = Sweep {
            load: 1.0,
            ..Sweep::new(Tool::Knife, Width::Even(40.0), [0.91, 0.89, 0.84], seed)
        };
        let (dx, dy) = (30.0f32.to_radians().cos(), 30.0f32.to_radians().sin());
        let (a, b) = (
            [180.0 - 150.0 * dx, 120.0 - 150.0 * dy],
            [180.0 + 150.0 * dx, 120.0 + 150.0 * dy],
        );
        for s in sweep_path(&[a, b], &knife) {
            p.stroke(&s, None);
        }
        let w = p.size()[0];
        hard_step_share(p.coverage().unwrap(), w, &[(1, 0), (0, 1)], |x, y| {
            let (rx, ry) = (x as f32 + 0.5 - a[0], y as f32 + 0.5 - a[1]);
            let (t, v) = (rx * dx + ry * dy, -rx * dy + ry * dx);
            (60.0..=240.0).contains(&t) && v.abs() <= 16.0
        })
    }

    #[test]
    fn a_knife_breaks_along_its_drag_not_in_cells() {
        let _style = styled(Style::DEFAULT);
        // Paintings-C11. Share of the coverage change in hard steps over the middle 60% of a 300 px knife drag at
        // 30 degrees, mean of 16 seeds: main .517, continuous .335: bar .426.
        let share = mean_share(knife_share);
        assert!(share < 0.426, "hard-step share {share:.3}");
    }

    // The coverage window at `at` (size 256 x 128) of the lift-off stroke laid on a plain canvas of `canvas` size,
    // after another stroke if `other`.
    fn lone_stroke_window(seed: u32, canvas: [usize; 2], at: [f32; 2], other: bool) -> Vec<f32> {
        let mut p = Painting::with_size(canvas[0], canvas[1], CREAM);
        p.keep_coverage();
        let flat = |seed| Sweep {
            load: 0.6,
            ..Sweep::new(
                Tool::Flat,
                Width::Even(30.0),
                [110., 123., 148.].map(|v| v / 255.),
                seed,
            )
        };
        if other {
            for s in sweep_path(&[[10.0, 170.0], [300.0, 170.0]], &flat(7)) {
                p.stroke(&s, None);
            }
        }
        for s in sweep_path(
            &[[40.0 + at[0], 64.0 + at[1]], [240.0 + at[0], 64.0 + at[1]]],
            &flat(seed),
        ) {
            p.stroke(&s, None);
        }
        let cov = p.coverage().unwrap();
        let (ox, oy) = (at[0] as usize, at[1] as usize);
        (0..128)
            .flat_map(|y| cov[(y + oy) * canvas[0] + ox..(y + oy) * canvas[0] + ox + 256].to_vec())
            .collect()
    }

    #[test]
    fn a_strokes_breakup_depends_only_on_its_seed_and_shape() {
        let _style = styled(Style::DEFAULT);
        for seed in 1000..1004 {
            let alone = lone_stroke_window(seed, [256, 128], [0.0, 0.0], false);
            let moved = lone_stroke_window(seed, [320, 192], [37.0, 21.0], true);
            assert!(
                alone.iter().any(|&a| a > 0.0),
                "seed {seed}: the stroke laid nothing"
            );
            assert!(
                alone
                    .iter()
                    .zip(&moved)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "seed {seed}: the breakup changed with where the stroke lies"
            );
        }
    }

    fn lift_touch(tool: Tool, width: usize, length: f32, wet: f32, seed: u32) -> Stroke {
        let rows = width / 2;
        let cy = (64 - rows / 2) as f32 + rows as f32 / 2.0;
        let brush = Sweep {
            wet,
            load: 0.8,
            ..Sweep::new(
                tool,
                Width::Even(width as f32),
                [110., 123., 148.].map(|v| v / 255.),
                seed,
            )
        };
        let path = [[128.0 - length / 2.0, cy], [128.0 + length / 2.0, cy]];
        let strokes = sweep_path(&path, &brush);
        assert_eq!(strokes.len(), 1);
        strokes[0]
    }

    fn lift_percentile(values: &mut [f32], fraction: f32) -> f32 {
        values.sort_unstable_by(f32::total_cmp);
        let at = fraction * (values.len() - 1) as f32;
        values[at.floor() as usize]
            + at.fract() * (values[at.ceil() as usize] - values[at.floor() as usize])
    }

    // Each row's 90% to 10% contrast width, and the mean profile's 50% end, relative to the undisturbed ground.
    fn lift_profile(touch: &Stroke, path_length: f32, dried: bool) -> (Vec<f32>, f32) {
        let mut p = lift_ground();
        if dried {
            p.dry();
        }
        let before = p.col.clone();
        p.stroke(touch, None);
        let core_start = (128.0 - path_length / 8.0 - 0.5).ceil() as usize;
        let core_end = (128.0 + path_length / 8.0 - 0.5).ceil() as usize;
        let core = |row: &[f32]| {
            row[core_start..core_end].iter().sum::<f32>() / (core_end - core_start) as f32
        };
        let crossing = |row: &[f32], level: f32| {
            let (i, pair) = row
                .windows(2)
                .enumerate()
                .rfind(|(_, p)| p[0] >= level && level > p[1])
                .expect("the touch must lift off");
            i as f32 + 0.5 + (level - pair[0]) / (pair[1] - pair[0])
        };
        let rows = touch.width as usize / 2;
        let start = 64 - rows / 2;
        let mut average = vec![0.0; p.size()[0]];
        let mut widths = Vec::with_capacity(rows);
        for y in start..start + rows {
            let row: Vec<_> = (y * average.len()..(y + 1) * average.len())
                .map(|i| lum3(before[i]) - lum3(p.col[i]))
                .collect();
            let full = core(&row);
            widths.push(crossing(&row, 0.1 * full) - crossing(&row, 0.9 * full));
            for (mean, value) in average.iter_mut().zip(row) {
                *mean += value / rows as f32;
            }
        }
        (widths, crossing(&average, 0.5 * core(&average)))
    }

    #[test]
    fn a_wet_touch_melts_where_it_lifts_off() {
        let _style = styled(Style::DEFAULT);
        // New M2 uses the shortest melted middle row and the dried rows' p25. U14g's 64-seed medians
        // were 5.46 on S1 and 6.66 on S7, margins of 3.46 and 4.66 above the required twofold widening.
        for (tool, width, length, wet) in [
            (Tool::Flat, 36, 160.0, 0.6),
            (Tool::Filbert, 26, 120.0, 0.9),
        ] {
            let mut ratios: Vec<_> = LIFT_SEEDS
                .map(|seed| {
                    let touch = lift_touch(tool, width, length, wet, seed);
                    let (melted, _) = lift_profile(&touch, length, false);
                    let (mut dried, _) = lift_profile(&touch, length, true);
                    melted.into_iter().fold(f32::INFINITY, f32::min)
                        / lift_percentile(&mut dried, 0.25)
                })
                .collect();
            let median = lift_percentile(&mut ratios, 0.5);
            assert!(median >= 2.0, "{tool:?}: median lift width ratio {median}");
        }
    }

    #[test]
    fn the_lift_off_melt_keeps_the_stroke_length() {
        let _style = styled(Style::DEFAULT);
        // Mean signed movement of the 50% end in U14g was +0.298 px on S4 and +0.334 px on S7.
        // The 1 px tolerance leaves 0.702 px and 0.666 px for the smaller seed panel.
        for (tool, width, length, wet) in
            [(Tool::Flat, 12, 60.0, 0.6), (Tool::Filbert, 26, 120.0, 0.9)]
        {
            let movement = LIFT_SEEDS
                .map(|seed| {
                    let touch = lift_touch(tool, width, length, wet, seed);
                    lift_profile(&touch, length, false).1 - lift_profile(&touch, length, true).1
                })
                .sum::<f32>()
                / LIFT_SEEDS.len() as f32;
            assert!(
                movement.abs() <= 1.0,
                "{tool:?}: mean 50% end moved {movement} px"
            );
        }
    }

    #[test]
    fn a_short_dabs_melt_stays_short() {
        let _style = styled(Style::DEFAULT);
        // H1's 30 px path makes a 37.2 px stroke. U14g's furthest changed pixel centre was 12.5 px
        // beyond the path in 64 seeds, leaving 0.776 px inside the cap plus one pixel of raster tolerance.
        for seed in LIFT_SEEDS {
            let touch = lift_touch(Tool::Flat, 60, 30.0, 0.6, seed);
            let mut p = lift_ground();
            let (colour, thickness) = (p.col.clone(), p.thick.clone());
            p.stroke(&touch, None);
            let last = (0..p.col.len())
                .filter(|&i| p.col[i] != colour[i] || p.thick[i] != thickness[i])
                .map(|i| i % p.size()[0])
                .max()
                .expect("dab must paint");
            let past_end = last as f32 + 0.5 - 143.0;
            // END_CAP (0.33) written out, so that a larger cap fails here.
            assert!(
                past_end <= 0.33 * touch.len + 1.0,
                "seed {seed}: last paint {past_end} px past the path"
            );
        }
    }

    // Pin the unlit RGB8 frames, the same colour plane measured by the U14 touch harness.
    fn paint_fingerprint(p: &Painting) -> u64 {
        fingerprint(
            p.col
                .iter()
                .flatten()
                .map(|&v| (v.clamp(0.0, 1.0) * 255.0).round() as u8),
        )
    }

    #[test]
    fn the_dry_brush_keeps_its_frame() {
        let _style = styled(Style::DEFAULT);
        let mut p = Painting::with_size(256, 92, CREAM).with_origin([17, 29]);
        let drag = Sweep {
            tooth: 0.09,
            ..Sweep::new(Tool::Flat, Width::Even(44.0), [0.56, 0.36, 0.24], 1000)
        };
        for s in sweep_path(&[[4.0, 46.0], [252.0, 46.0]], &drag) {
            p.stroke(&s, None);
        }
        // New fingerprint with the colour-lane fade (paintings-C11b).
        assert_eq!(paint_fingerprint(&p), 0xb980_1300_016c_1421);
    }

    #[test]
    fn a_scumble_over_the_same_set_paint_keeps_its_frame() {
        let _style = styled(Style::DEFAULT);
        let (mut p, touch) = dark_band_and_light_touch(0.0);
        p.dry();
        p.stroke(&Stroke { wet: 0.8, ..touch }, None);
        // New fingerprint with the colour-lane fade (paintings-C11b).
        assert_eq!(paint_fingerprint(&p), 0x9434_e39c_4055_b7b3);
    }

    #[test]
    fn a_scumble_depends_only_on_the_set_paint() {
        let _style = styled(Style::DEFAULT);
        let (mut set, touch) = dark_band_and_light_touch(0.3);
        set.dry();
        let [w, h] = set.size();
        let mut copy = Painting::with_size(w, h, CREAM);
        copy.col.copy_from_slice(&set.col);
        copy.thick.copy_from_slice(&set.thick);
        copy.keep_wet(); // the paint already on the canvas counts as set
        copy.strokes = set.strokes; // The native fixture's standalone touch takes its seed from the next stroke number.
        let scumble = Stroke { wet: 0.8, ..touch };
        set.stroke(&scumble, None);
        copy.stroke(&scumble, None);
        assert!(
            bytemuck::cast_slice::<_, u8>(&set.col) == bytemuck::cast_slice::<_, u8>(&copy.col),
            "scumbled colour differs"
        );
        assert!(
            bytemuck::cast_slice::<_, u8>(&set.thick) == bytemuck::cast_slice::<_, u8>(&copy.thick),
            "scumbled thickness differs"
        );
    }

    #[test]
    fn a_wet_touch_on_set_paint_keeps_its_edge() {
        let _style = styled(Style::DEFAULT);
        let (mut dry, touch) = dark_band_and_light_touch(0.3);
        let (mut wet, _) = dark_band_and_light_touch(0.3);
        dry.dry();
        wet.dry();
        dry.stroke(&touch, None);
        wet.stroke(&Stroke { wet: 0.8, ..touch }, None);
        assert!(
            bytemuck::cast_slice::<_, u8>(&wet.col) == bytemuck::cast_slice::<_, u8>(&dry.col),
            "colour differs on set paint"
        );
        assert!(
            bytemuck::cast_slice::<_, u8>(&wet.thick) == bytemuck::cast_slice::<_, u8>(&dry.thick),
            "thickness differs on set paint"
        );
    }

    #[test]
    fn wet_into_wet_mixes_as_pigment_where_the_paint_is_open() {
        let _style = styled(Style::DEFAULT);
        let (mut into, yellow) = blue_band_and_yellow_stroke();
        let (mut over, _) = blue_band_and_yellow_stroke();
        let open = into.open_paint().unwrap().to_vec();
        assert_eq!(into.coverage(), into.open_paint());
        let w = into.size()[0];
        let green = |[r, g, b]: [f32; 3]| g - r.max(b);
        let blue_green = green(into.col[60 * w + 96]);
        into.stroke(&yellow, None);
        over.stroke(&Stroke { wet: 0.0, ..yellow }, None);
        // Even the greenest RGB average of this yellow and blue has less than 0.05 green excess.
        for y in 54..66 {
            for x in 86..106 {
                let i = y * w + x;
                let mixed = green(into.col[i]);
                assert!(
                    mixed > 0.1 && mixed > blue_green && mixed > green(over.col[i]),
                    "green excess at ({x}, {y}): {mixed}"
                );
            }
        }
        let mut on_ground = 0;
        for (i, &before) in open.iter().enumerate() {
            if before == 0.0 {
                assert_eq!(
                    into.col[i], over.col[i],
                    "wet paint changed the stroke on bare ground at pixel {i}"
                );
                on_ground += usize::from(into.col[i] != CREAM);
            }
        }
        assert!(on_ground > 1000);
        assert_eq!(into.coverage(), into.open_paint());
    }

    // Joint contrast, side contrast and green excess to the left of the joint, all over the blue band.
    fn yellow_sweep_contrasts(keep_wet: bool, wet: f32, opacity: f32) -> (f32, f32, f32) {
        let mut p = blue_band(keep_wet);
        let yellow = Sweep {
            wet,
            opacity,
            ..Sweep::new(Tool::Flat, Width::Even(30.0), [0.98, 0.78, 0.04], 23)
        };
        let pieces = sweep_path(&[[6.0, 60.0], [96.0, 60.0], [186.0, 60.0]], &yellow);
        let [first, second] = pieces.as_slice() else {
            panic!("expected two pieces")
        };
        let first_end = first.c[0] + first.len / 2.0;
        let second_start = second.c[0] - second.len / 2.0;
        let joint = ((first_end + second_start) / 2.0).round() as usize;
        for s in &pieces {
            p.stroke(s, None);
        }

        // Average the same middle bristles at the overlap and on either side.
        let mean = |x: usize| {
            let w = p.size()[0];
            let mut sum = [0.0; 3];
            for y in 54..66 {
                for rgb in &p.col[y * w + x - 2..y * w + x + 2] {
                    for k in 0..3 {
                        sum[k] += rgb[k];
                    }
                }
            }
            sum.map(|v| v / (12.0 * 4.0))
        };
        let left = mean(joint - 12);
        let right = mean(joint + 12);
        let middle = mean(joint);
        let side_mean = std::array::from_fn(|k| (left[k] + right[k]) / 2.0);
        (
            contrast(middle, side_mean),
            contrast(left, right),
            left[1] - left[0].max(left[2]),
        )
    }

    #[test]
    fn a_wet_sweeps_joints_do_not_show() {
        let _style = styled(Style::DEFAULT);
        let (joint_contrast, side_contrast, wet_green) = yellow_sweep_contrasts(true, 0.7, 1.0);
        let (_, _, dry_green) = yellow_sweep_contrasts(true, 0.0, 1.0);
        assert!(
            wet_green > dry_green + 0.1,
            "green excess over blue was {wet_green:.6} wet and {dry_green:.6} dry"
        );
        assert!(
            joint_contrast <= side_contrast + 0.01,
            "joint contrast {joint_contrast:.6}, side contrast {side_contrast:.6}"
        );
    }

    #[test]
    fn a_thin_sweeps_joints_do_not_show() {
        let _style = styled(Style::DEFAULT);
        let (joint, sides, _) = yellow_sweep_contrasts(true, 0.0, 0.5);
        let (untracked_joint, untracked_sides, _) = yellow_sweep_contrasts(false, 0.0, 0.5);
        assert!(
            untracked_joint > untracked_sides + 0.05,
            "untracked joint contrast {untracked_joint:.6}, side contrast {untracked_sides:.6}"
        );
        assert!(
            joint <= sides + 0.01,
            "tracked joint contrast {joint:.6}, side contrast {sides:.6}"
        );
    }

    #[test]
    fn a_wet_stroke_laid_again_works_into_its_own_first_coat() {
        let _style = styled(Style::DEFAULT);
        let (mut once, _) = blue_band_and_yellow_stroke();
        let (mut twice, _) = blue_band_and_yellow_stroke();
        let yellow = Sweep {
            wet: 0.7,
            ..Sweep::new(Tool::Flat, Width::Even(30.0), [0.98, 0.78, 0.04], 23)
        };
        let pieces = sweep_path(&[[6.0, 60.0], [96.0, 60.0], [186.0, 60.0]], &yellow);
        assert_eq!(pieces.len(), 2);
        for s in &pieces {
            once.stroke(s, None);
            twice.stroke(s, None);
        }
        for s in &pieces {
            twice.stroke(s, None);
        }

        let w = once.size()[0];
        let margin = 0.053; // Half the smallest red increase measured over the middle of the band.
        for y in 54..66 {
            for x in 86..106 {
                let i = y * w + x;
                let red_once = once.col[i][0];
                let red_twice = twice.col[i][0];
                assert!(
                    red_twice > red_once + margin,
                    "at ({x}, {y}) red was {red_once:.6} after one coat and {red_twice:.6} after two, expected an increase greater than {margin}"
                );
            }
        }
    }

    #[test]
    fn dried_paint_is_painted_over_not_into() {
        let _style = styled(Style::DEFAULT);
        let (mut dried, yellow) = blue_band_and_yellow_stroke();
        let (mut over, _) = blue_band_and_yellow_stroke();
        assert!(dried.open_paint().unwrap().iter().any(|&a| a > 0.9));
        dried.dry();
        assert!(dried.open_paint().unwrap().iter().all(|&a| a == 0.0));
        dried.stroke(&yellow, None);
        over.stroke(&Stroke { wet: 0.0, ..yellow }, None);
        assert!(
            dried.col == over.col,
            "a wet brush mixed into paint that had set"
        );
        assert!(dried.open_paint().unwrap()[60 * dried.size()[0] + 96] > 0.9);
    }

    #[test]
    #[should_panic(expected = "keep_wet")]
    fn a_wet_stroke_without_keep_wet_is_refused() {
        let mut p = Painting::with_size(96, 48, CREAM);
        let sweep = Sweep {
            wet: 0.6,
            ..Sweep::new(Tool::Flat, Width::Even(18.0), [0.5; 3], 1)
        };
        for s in sweep_path(&[[4.0, 24.0], [92.0, 24.0]], &sweep) {
            p.stroke(&s, None);
        }
    }

    /// One flat sweep of `width`, dark on the bare canvas, with `softness`; the painting after it (on the GPU with
    /// `OIL_TEST_BACKEND=gpu`) and the share of the stroke's colour in each row of column 960, rows 440..640.
    fn soft_sided(width: f32, softness: Option<f32>, gpu: bool) -> (Painting, Vec<f32>) {
        let mut p = if gpu { bare() } else { Painting::new() };
        let ground = p.col[100 * WI + 960];
        let sweep = Sweep {
            softness,
            ..Sweep::new(Tool::Flat, Width::Even(width), [0.1; 3], 7)
        };
        for s in sweep_path(&[[700.0, 540.0], [1220.0, 540.0]], &sweep) {
            p.stroke(&s, None);
        }
        let p = done(p);
        let share = (440..640)
            .map(|y| (ground[0] - p.col[y * WI + 960][0]) / (ground[0] - 0.1))
            .collect();
        (p, share)
    }

    /// How far a side of a soft-sided profile (from soft_sided) takes to go from 10 % to 90 % of its core's share.
    fn side_10_90(share: &[f32]) -> f32 {
        let core = share[100];
        let first = |k: f32| share.iter().position(|&a| a >= k * core).unwrap() as f32;
        first(0.9) - first(0.1)
    }

    #[test]
    fn a_strokes_softness_widens_its_sides_and_keeps_its_core() {
        // paintings-B22: a soft-sided light on set paint took three strokes; `softness` says it in one. Unset is
        // the tool's own margin (the pixels of every stroke that doesn't say otherwise); 34 px gives a side about
        // 20 px wide from 10 % to 90 %, with the same full-value core. With `OIL_TEST_BACKEND=gpu` the GPU lays the
        // same (Cmd.edge_soft carries it).
        let _style = styled(Style::DEFAULT);
        let (_, own) = soft_sided(110.0, None, test_gpu());
        let (soft_p, soft) = soft_sided(110.0, Some(34.0), test_gpu());
        let (own_side, soft_side) = (side_10_90(&own), side_10_90(&soft));
        assert!(own_side <= 4.0, "the flat's own side is {own_side} px");
        assert!(
            (18.0..=24.0).contains(&soft_side),
            "a softness of 34 px gives a {soft_side} px side"
        );
        assert!(
            (soft[100] - own[100]).abs() < 0.02,
            "the core moved: {} against {}",
            soft[100],
            own[100]
        );
        let (_, same) = soft_sided(110.0, Some(1.2 + 0.03 * 110.0), test_gpu());
        assert_eq!(
            same, own,
            "softness at the tool's own margin is not the same stroke"
        );
        if test_gpu() {
            let (cpu, _) = soft_sided(110.0, Some(34.0), false);
            let (a, b) = (cpu.lit(), soft_p.lit());
            let big = a
                .iter()
                .zip(&b)
                .filter(|(x, y)| x.abs_diff(**y) > 5)
                .count();
            assert!(
                big * 100_000 <= a.len(),
                "{big} values differ by more than 5 levels between the CPU and the GPU"
            );
        }
    }

    fn impasto_disc(p: &mut Painting, ridges: f32) {
        let mut seed = 0u32;
        for dy in (-64..=64).step_by(8) {
            for dx in (-64..=64).step_by(8) {
                if dx * dx + dy * dy > 70 * 70 {
                    continue;
                }
                let (x, y) = ((100 + dx) as f32, (100 + dy) as f32);
                let angle: f32 = if seed.is_multiple_of(2) { 0.3 } else { -0.3 };
                let (sx, sy) = (9.5 * angle.cos(), 9.5 * angle.sin());
                let brush = Sweep {
                    load: 4.0,
                    ridges,
                    ..Sweep::new(Tool::Filbert, Width::Even(16.0), rgb01(rgb(0xe9dcb6)), seed)
                };
                for s in sweep_path(&[[x - sx, y - sy], [x + sx, y + sy]], &brush) {
                    p.stroke(&s, None);
                }
                seed += 1;
            }
        }
    }

    #[test]
    fn level_paint_is_smooth_and_still_stands_up() {
        let _style = styled(Style::DEFAULT);
        let disc = |ridges| {
            let mut p = Painting::with_size(200, 200, CREAM);
            impasto_disc(&mut p, ridges);
            let mut heights = Vec::new();
            for y in 45..155 {
                for x in 45..155 {
                    if (x as f32 + 0.5 - 100.0).powi(2) + (y as f32 + 0.5 - 100.0).powi(2)
                        <= 55.0 * 55.0
                    {
                        heights.push(f64::from(p.thick[y * 200 + x]));
                    }
                }
            }
            let mean = heights.iter().sum::<f64>() / heights.len() as f64;
            let std = (heights.iter().map(|h| (h - mean).powi(2)).sum::<f64>()
                / heights.len() as f64)
                .sqrt();
            (std, mean)
        };
        // paintings-C13. The disc's interior std was 0.161041726239902 ridged and 0.000000002445994 level.
        // Its mean was 1.065035184891600 ridged and 2.240000009511646 level. Require half the ridged mean.
        let (ridged_std, ridged_mean) = disc(1.0);
        let (std, mean) = disc(0.0);
        assert!(
            std <= 0.080520864342948,
            "S1: level std {std}, ridged {ridged_std}"
        );
        assert!(
            mean >= 0.532517592445800,
            "S2: level mean {mean}, ridged {ridged_mean}"
        );

        let flat = |width, ridges| {
            let mut p = Painting::with_size(200, 200, CREAM);
            p.keep_coverage();
            let brush = Sweep {
                load: 1.2,
                ridges,
                ..Sweep::new(Tool::Flat, Width::Even(width), rgb01(rgb(0xe9dcb6)), 7)
            };
            for s in sweep_path(&[[20.0, 100.0], [180.0, 100.0]], &brush) {
                p.stroke(&s, None);
            }
            let mut heights: Vec<_> = p
                .thick
                .iter()
                .zip(p.coverage().unwrap())
                .filter_map(|(&h, &a)| (a > 0.0).then_some(h))
                .collect();
            f64::from(lift_percentile(&mut heights, 0.95))
        };
        // Ridged p95 at 8 and 48 px was 0.324338644742966 and 1.178886532783508 (ratio 3.634739652185946).
        // Level p95 was 0.672000050544739 at both widths (ratio 1). The bar is halfway between the ratios.
        let ridged_ratio = flat(48.0, 1.0) / flat(8.0, 1.0);
        let ratio = flat(48.0, 0.0) / flat(8.0, 0.0);
        assert!(
            ratio <= 2.317369826092973,
            "W-level: level p95 ratio {ratio}, ridged {ridged_ratio}"
        );
    }

    fn thin_over_impasto(p: &mut Painting, ridges: f32, dry: bool, opacity: f32) {
        p.body = 0.9;
        for i in 0..8 {
            let y = (30 + 20 * i) as f32;
            let brush = Sweep {
                load: 4.0,
                ridges,
                ..Sweep::new(Tool::Flat, Width::Even(30.0), rgb01(rgb(0xe9dcb6)), 1 + i)
            };
            for s in sweep_path(&[[20.0, y], [280.0, y]], &brush) {
                p.stroke(&s, None);
            }
        }
        if dry {
            p.dry();
        }
        for i in 0..8 {
            let y = (10 + 25 * i) as f32;
            let brush = Sweep {
                load: 0.3,
                opacity,
                ..Sweep::new(Tool::Flat, Width::Even(40.0), rgb01(rgb(0x7a5a30)), 100 + i)
            };
            for s in sweep_path(&[[150.0, y], [290.0, y]], &brush) {
                p.stroke(&s, None);
            }
        }
    }

    #[test]
    fn dried_impasto_stands_under_thin_paint_and_open_paint_levels() {
        let _style = styled(Style::DEFAULT);
        let p90 = |dry, opacity| {
            let mut p = Painting::with_size(300, 200, rgb01(rgb(0x8a7a62)));
            p.keep_wet();
            thin_over_impasto(&mut p, 1.0, dry, opacity);
            let mut heights: Vec<_> = (20..180)
                .flat_map(|y| &p.thick[y * 300 + 170..y * 300 + 270])
                .copied()
                .collect();
            f64::from(lift_percentile(&mut heights, 0.9))
        };
        // paintings-C13. Under opaque paint, replacing gave p90 0.250746279954910 and keeping the set paint
        // 1.901028037071228 with dry(); without dry() the impasto is still open and is replaced: 0.250746279954910.
        // Under the veil on dry paint, replacing gave 1.380701065063477 and keeping the set paint 1.901028037071228.
        let dry = p90(true, 1.0);
        assert!(
            dry >= 1.075887158513069,
            "A: p90 under opaque paint on dry impasto {dry}"
        );
        let wet = p90(false, 1.0);
        assert!(
            wet <= 1.075887158513069,
            "A-wet: p90 under opaque paint on open impasto {wet}"
        );
        let veil = p90(true, 0.25);
        assert!(
            veil >= 1.640864551067352,
            "A-veil: p90 under the veil on dry impasto {veil}"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn level_and_accumulating_thickness_match_on_the_gpu() {
        let _style = styled(Style::DEFAULT);
        if !gpu_here() {
            return;
        }

        for overpaint in [false, true] {
            let (mut cpu, mut gpu) = (Painting::new(), Painting::new());
            gpu.rec = Some(Box::new(gpu::Recorder::new(gpu.col.clone())));
            for p in [&mut cpu, &mut gpu] {
                impasto_disc(p, 0.0);
                if overpaint {
                    // level impasto: ridged load-4 flats already differ between the backends on main (7d160b2:
                    // 1742 thickness values by more than 1e-3, the worst 0.74 at the stroke's side), not this change
                    thin_over_impasto(p, 0.0, true, 1.0);
                }
            }
            let mut gpu = done(gpu);
            // The frame parity tolerance is in 8-bit levels. Body 0 reads the colour alone, then lighting the
            // actual body reads its thickness too. Neither canvas tracks wet paint, so dry() between passes is inert.
            for body in [0.0, cpu.body] {
                cpu.body = body;
                gpu.body = body;
                let (a, b) = (cpu.lit(), gpu.lit());
                let differences = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b));
                let diff = differences.clone().filter(|&d| d > 0).count();
                let big = differences.filter(|&d| d > 5).count();
                assert!(
                    diff * 10_000 <= a.len() && big * 100_000 <= a.len(),
                    "overpaint {overpaint}, body {body}: {diff} values differ, {big} by more than 5"
                );
            }
        }
    }

    #[test]
    fn ridges_one_lays_as_before() {
        let _style = styled(Style::DEFAULT);
        let brush = Sweep::new(Tool::Filbert, Width::Even(16.0), rgb01(rgb(0xe9dcb6)), 7);
        assert_eq!(brush.ridges, 1.0);
        let mut default = Painting::with_size(200, 200, CREAM);
        let mut explicit = Painting::with_size(200, 200, CREAM);
        for s in sweep_path(&[[20.0, 90.0], [100.0, 100.0], [180.0, 90.0]], &brush) {
            default.stroke(&s, None);
            explicit.stroke(&Stroke { ridges: 1.0, ..s }, None);
        }
        assert_eq!(
            bytemuck::cast_slice::<_, u8>(&default.col),
            bytemuck::cast_slice::<_, u8>(&explicit.col)
        );
        assert_eq!(
            bytemuck::cast_slice::<_, u8>(&default.thick),
            bytemuck::cast_slice::<_, u8>(&explicit.thick)
        );
    }

    /// A knife slab 40 px wide from x 800 to 1000 along row 540, with `end`, on the bare canvas (on the GPU with
    /// `OIL_TEST_BACKEND=gpu`): the painting, and in each row 526..554 the first column from 760 where the slab's
    /// colour covers half the ground.
    fn knife_slab(end: Option<f32>, gpu: bool) -> (Painting, Vec<f32>) {
        let mut p = if gpu { bare() } else { Painting::new() };
        let ground = p.col[100 * WI + 960];
        let sweep = Sweep {
            end,
            ..Sweep::new(Tool::Knife, Width::Even(40.0), [0.1; 3], 11)
        };
        for s in sweep_path(&[[800.0, 540.0], [1000.0, 540.0]], &sweep) {
            p.stroke(&s, None);
        }
        let p = done(p);
        let lands = (526..554)
            .map(|y| {
                (760..900)
                    .find(|&x| (ground[0] - p.col[y * WI + x][0]) / (ground[0] - 0.1) >= 0.5)
                    .unwrap() as f32
            })
            .collect();
        (p, lands)
    }

    #[test]
    fn a_knifes_end_cuts_straight_at_its_angle() {
        // paintings-B15: a knife slab always ended round; `end` cuts both its ends on one straight line. Square, the
        // landing edge stays within 2 px of one column across the slab's middle (the knife's own end wanders over
        // 6 px or more); at 30 degrees it runs at tan 30 = 0.58 px per row. With `OIL_TEST_BACKEND=gpu` the GPU lays
        // the same (strokes.wgsl mirrors the cut).
        let _style = styled(Style::DEFAULT);
        let spread = |v: &[f32]| {
            v.iter().fold(f32::MIN, |a, &b| a.max(b)) - v.iter().fold(f32::MAX, |a, &b| a.min(b))
        };
        let (_, own) = knife_slab(None, test_gpu());
        let (_, square) = knife_slab(Some(0.0), test_gpu());
        assert!(
            spread(&own) >= 6.0,
            "the knife's own end spans {} px",
            spread(&own)
        );
        assert!(
            spread(&square) <= 2.0,
            "a square end spans {} px",
            spread(&square)
        );
        let (oblique_p, oblique) = knife_slab(Some(30f32.to_radians()), test_gpu());
        let slope = (oblique[oblique.len() - 1] - oblique[0]) / (oblique.len() - 1) as f32;
        assert!(
            (slope - 30f32.to_radians().tan()).abs() < 0.1,
            "a 30 degree end runs at {slope} px per row"
        );
        if test_gpu() {
            let (cpu, _) = knife_slab(Some(30f32.to_radians()), false);
            let (a, b) = (cpu.lit(), oblique_p.lit());
            let big = a
                .iter()
                .zip(&b)
                .filter(|(x, y)| x.abs_diff(**y) > 5)
                .count();
            assert!(
                big * 100_000 <= a.len(),
                "{big} values differ by more than 5 levels between the CPU and the GPU"
            );
        }
    }

    #[test]
    fn the_gpu_recorder_refuses_strokes_it_cannot_lay_without_panicking() {
        let _style = styled(Style::DEFAULT);
        let mut p = Painting::with_size(96, 48, CREAM);
        p.dynamics.thickness = 1.2;
        p.rec = Some(Box::new(gpu::Recorder::new(p.col.clone())));
        let sweep = Sweep::new(Tool::Flat, Width::Even(18.0), [0.5; 3], 1);
        let ordinary = sweep_path(&[[4.0, 24.0], [92.0, 24.0]], &sweep)[0];
        let reason = "a stroke uses wet, tooth or alt_share, or the canvas keeps its paint wet (keep_wet), which the GPU does not lay yet: paint this canvas on the CPU";
        let before = p.recorded_strokes();
        for s in [
            Stroke {
                tooth: 0.3,
                ..ordinary
            },
            Stroke {
                wet: 0.6,
                ..ordinary
            },
            Stroke {
                alt_share: 0.5,
                ..ordinary
            },
        ] {
            p.stroke(&s, None);
            assert_eq!(p.recorded_strokes(), before);
            assert_eq!(p.rec.as_ref().unwrap().refused.as_deref(), Some(reason));
        }
        p.stroke(&ordinary, None);
        assert_eq!(p.recorded_strokes(), Some(1));
        let rec = p.rec.as_ref().unwrap();
        assert_eq!(rec.refused.as_deref(), Some(reason));
        #[cfg(not(target_arch = "wasm32"))]
        assert_eq!(gpu::render(rec).unwrap_err(), reason);

        p.rec = Some(Box::new(gpu::Recorder::new(p.col.clone())));
        p.keep_wet();
        let before = p.recorded_strokes();
        p.stroke(&ordinary, None);
        assert_eq!(p.recorded_strokes(), before);
        assert_eq!(p.rec.as_ref().unwrap().refused.as_deref(), Some(reason));
    }

    #[test]
    fn the_new_fields_at_their_defaults_lay_the_same_paint() {
        // wet, tooth and alt_share at their defaults lay exactly the paint they always did; and keeping wet paint
        // changes nothing for a sweep that never overlaps itself (its overlapping pieces are covered once: see
        // a_thin_sweeps_joints_do_not_show).
        let _style = styled(Style::DEFAULT);
        let path = [[6.0, 18.0], [68.0, 62.0], [124.0, 36.0], [186.0, 78.0]];
        let lay = |p: &mut Painting, path: &[[f32; 2]], explicit: bool| {
            for (tool, col, id) in [
                (Tool::Flat, [0.16, 0.34, 0.62], 11),
                (Tool::Filbert, [0.82, 0.38, 0.15], 23),
            ] {
                let sweep = Sweep::new(tool, Width::Even(16.0 + id as f32), col, id);
                assert_eq!((sweep.alt_share, sweep.tooth, sweep.wet), (0.22, 0.0, 0.0));
                let sweep = if explicit {
                    Sweep {
                        alt_share: ALT_SHARE,
                        tooth: 0.0,
                        wet: 0.0,
                        ..sweep
                    }
                } else {
                    sweep
                };
                for s in sweep_path(path, &sweep) {
                    p.stroke(&s, None);
                }
            }
        };
        let same = |a: &Painting, b: &Painting| {
            bytemuck::cast_slice::<_, u8>(&a.col) == bytemuck::cast_slice::<_, u8>(&b.col)
                && bytemuck::cast_slice::<_, u8>(&a.thick)
                    == bytemuck::cast_slice::<_, u8>(&b.thick)
        };
        let mut plain = Painting::with_size(192, 96, CREAM);
        let mut explicit = Painting::with_size(192, 96, CREAM);
        assert!(plain.open_paint().is_none());
        explicit.body = 0.4;
        lay(&mut plain, &path, false);
        lay(&mut explicit, &path, true);
        assert!(same(&plain, &explicit));

        let line = [path[0], path[3]];
        let mut untracked = Painting::with_size(192, 96, CREAM);
        let mut kept = Painting::with_size(192, 96, CREAM);
        kept.keep_wet();
        lay(&mut untracked, &line, false);
        lay(&mut kept, &line, true);
        assert!(kept.open_paint().unwrap().iter().any(|&a| a > 0.0));
        assert!(same(&untracked, &kept));
        plain.dry();
        assert!(plain.open_paint().is_none());
        plain.keep_wet();
        assert!(plain.open_paint().unwrap().iter().all(|&a| a == 0.0));
    }

    #[test]
    fn a_canvas_of_any_size_paints_what_the_films_canvas_paints_there() {
        // The same strokes on a 400 x 240 canvas and on the film's canvas (on the same ground) lay the same paint,
        // to the bit, where the small one reaches (one stroke runs off its right edge); its light is the same but
        // for the last two rows and columns, which light the edge of the canvas there.
        let _style = styled(Style::DEFAULT);
        ZOOM.with(|z| z.set(1.0));
        let (w, h) = (400, 240);
        let mut strokes = sample_strokes(0.0, 0.0);
        strokes.push(Stroke {
            c: [390.0, 150.0],
            angle: 0.2,
            len: 90.0,
            ..strokes[0]
        });
        let mut small = Painting::with_size(w, h, CREAM);
        assert_eq!((small.size(), small.col.len()), ([w, h], w * h));
        let mut big = Painting::new();
        for v in [&mut big.col, &mut big.flat, &mut big.behind] {
            v.fill(CREAM);
        }
        for s in &strokes {
            small.stroke(s, None);
            big.stroke(s, None);
        }
        let (ls, lb) = (small.lit(), big.lit());
        let mut lit_px = 0;
        for y in 0..h {
            for x in 0..w {
                let (i, j) = (y * w + x, y * WI + x);
                assert!(
                    small.col[i] == big.col[j] && small.thick[i] == big.thick[j],
                    "paint differs at ({x}, {y})"
                );
                if x + 2 < w && y + 2 < h {
                    assert_eq!(
                        ls[i * 3..i * 3 + 3],
                        lb[j * 3..j * 3 + 3],
                        "light differs at ({x}, {y})"
                    );
                    lit_px += (small.thick[i] > 0.0) as usize;
                }
            }
        }
        assert!(
            lit_px > 5000,
            "the strokes must have painted something ({lit_px} pixels)"
        );
    }

    #[test]
    fn a_canvas_of_any_size_makes_its_plain_picture_only_when_a_scene_painter_needs_it() {
        // Strokes alone never make the plain picture of a canvas from `with_size` (they read it as the ground); a
        // scene painter makes it first, so it paints there exactly what it paints on the film's canvas on that
        // ground.
        let _style = styled(Style::DEFAULT);
        ZOOM.with(|z| z.set(1.0));
        let mut lean = Painting::with_size(WI, HI, CREAM);
        let mut full = Painting::new();
        for v in [&mut full.col, &mut full.flat, &mut full.behind] {
            v.fill(CREAM);
        }
        for s in &sample_strokes(300.0, 200.0) {
            lean.stroke(s, None);
            full.stroke(s, None);
        }
        assert!(
            lean.flat.is_empty() && lean.wet.is_empty() && lean.behind.is_empty(),
            "strokes alone made the plain picture"
        );
        assert!(
            lean.col == full.col && lean.thick == full.thick,
            "strokes on a lean canvas laid other paint"
        );
        let disc: Vec<[f32; 2]> = (0..28)
            .map(|i| {
                let a = i as f32 / 28.0 * std::f32::consts::TAU;
                [900.0 + 120.0 * a.cos(), 500.0 + 90.0 * a.sin()]
            })
            .collect();
        for p in [&mut lean, &mut full] {
            brush_fill(p, &disc, [0.2, 0.4, 0.6], 1.0, 0.0, 1.0, 0.0, 7);
        }
        assert_eq!(
            (lean.flat.len(), lean.wet.len(), lean.behind.len()),
            (WI * HI, WI * HI, WI * HI)
        );
        assert!(
            lean.col == full.col && lean.thick == full.thick,
            "a scene painter painted a lean canvas differently"
        );
        assert!(
            lean.flat == full.flat && lean.wet == full.wet && lean.behind == full.behind,
            "the plain pictures differ"
        );
    }

    #[test]
    fn varnish_and_weave_are_the_paintings_own() {
        // Unless set, a painting is lit with the varnish and weave it always was (`a_new_canvas_paints_as_it_always_has`
        // holds their fingerprints). Set, they change the light and nothing else: no weave lights bare canvas evenly,
        // and less varnish lights paint nearer its own colour.
        let _style = styled(Style::DEFAULT);
        ZOOM.with(|z| z.set(1.0));
        let mut p = Painting::with_size(96, 48, [0.8, 0.35, 0.2]);
        assert_eq!((p.varnish, p.weave), (1.2, 0.02));
        let chroma = |px: &[u8]| {
            px.chunks(3)
                .map(|c| (*c.iter().max().unwrap() - *c.iter().min().unwrap()) as u32)
                .sum::<u32>()
        };
        let woven = p.lit();
        assert!(
            woven.chunks(3).any(|c| c != &woven[..3]),
            "the weave does not show"
        );
        p.weave = 0.0;
        let even = p.lit();
        assert!(
            even.chunks(3).all(|c| c == &even[..3]),
            "no weave still shows threads"
        );
        p.varnish = 1.0;
        let own = p.lit();
        assert!(
            chroma(&own) < chroma(&even),
            "less varnish is not nearer the paint's own colour"
        );
        p.stroke(&sample_strokes(0.0, 0.0)[0], None);
        let mut q = Painting::with_size(96, 48, [0.8, 0.35, 0.2]);
        q.stroke(&sample_strokes(0.0, 0.0)[0], None);
        assert!(
            p.col == q.col && p.thick == q.thick,
            "varnish or weave changed the paint"
        );
    }

    #[test]
    fn coverage_is_kept_only_when_asked_and_changes_nothing() {
        let _style = styled(Style::DEFAULT);
        ZOOM.with(|z| z.set(1.0));
        let paint = |keep: bool| {
            let mut p = Painting::with_size(400, 240, CREAM);
            assert!(p.coverage().is_none() && p.layer_rgba().is_none());
            if keep {
                p.keep_coverage();
            }
            for s in sample_strokes(0.0, 0.0) {
                p.stroke(&s, None);
            }
            p
        };
        let (plain, kept) = (paint(false), paint(true));
        assert!(
            plain.col == kept.col && plain.thick == kept.thick && plain.lit() == kept.lit(),
            "keeping coverage changed the painting"
        );
        let cv = kept.coverage().expect("coverage is kept");
        assert!(cv.iter().all(|a| (0.0..=1.0).contains(a)));
        for (i, a) in cv.iter().enumerate() {
            // coverage is where the strokes laid paint, and only there
            assert_eq!(
                *a > 0.0,
                kept.col[i] != CREAM || kept.thick[i] > 0.0,
                "coverage and paint disagree at pixel {i}"
            );
        }
        assert!(
            cv.iter().filter(|a| **a >= 1.0).count() > 2000,
            "an opaque stroke covers the canvas fully"
        );
    }

    #[test]
    fn a_layer_is_the_paint_alone_whatever_it_was_laid_on() {
        let _style = styled(Style::DEFAULT);
        ZOOM.with(|z| z.set(1.0));
        let (w, h) = (400, 240);
        // (the strokes say what they picked up, so the paint is the same on any ground)
        let strokes: Vec<Stroke> = sample_strokes(0.0, 0.0)
            .into_iter()
            .map(|s| Stroke {
                picked: Some([0.5, 0.42, 0.3]),
                ..s
            })
            .collect();
        let layer = |mut p: Painting| {
            p.keep_coverage();
            for s in &strokes {
                p.stroke(s, None);
            }
            let rgba = p.layer_rgba().expect("coverage is kept");
            (p, rgba)
        };
        // bare canvas is fully transparent
        let mut bare = Painting::with_size(w, h, CREAM);
        bare.keep_coverage();
        assert!(bare.layer_rgba().unwrap().iter().all(|v| *v == 0));
        let (cream, on_cream) = layer(Painting::with_size(w, h, CREAM));
        let (_, on_dark) = layer(Painting::with_size(w, h, [0.12, 0.1, 0.16]));
        // and on the film's toned ground, which is not one colour (its layer is cut to the small canvas's corner)
        let (_, on_toned) = layer(Painting::new());
        assert_eq!(on_cream.len(), w * h * 4);
        let lit = cream.lit();
        let (mut opaque, mut worst) = (0, 0u8);
        for y in 0..h - 2 {
            for x in 0..w - 2 {
                let (i, j) = (y * w + x, y * WI + x);
                let px = &on_cream[i * 4..i * 4 + 4];
                for other in [&on_dark[i * 4..i * 4 + 4], &on_toned[j * 4..j * 4 + 4]] {
                    assert_eq!(px[3], other[3], "alpha differs at ({x}, {y})");
                    if px[3] > 0 {
                        worst = worst.max((0..3).map(|k| px[k].abs_diff(other[k])).max().unwrap());
                    }
                }
                // where the paint covers the canvas completely the layer is what `lit` shows
                let cv = cream.coverage().unwrap();
                let full = |x: usize, y: usize| cv[y * w + x] >= 1.0;
                if x > 0
                    && y > 0
                    && full(x, y)
                    && full(x - 1, y)
                    && full(x + 1, y)
                    && full(x, y - 1)
                    && full(x, y + 1)
                {
                    assert_eq!(
                        px[..3],
                        lit[i * 3..i * 3 + 3],
                        "a fully covered pixel at ({x}, {y}) is not lit as `lit` lights it"
                    );
                    assert_eq!(px[3], 255);
                    opaque += 1;
                }
            }
        }
        assert!(
            worst <= 1,
            "the layer changed with the ground under it, by {worst} levels"
        );
        assert!(opaque > 2000, "only {opaque} fully covered pixels");
    }

    /// A ribbon's stripe: a flat run low, an S rising 120 px, a flat run high, sampled finer through the S (canvas
    /// pixels, on a 1/64 px grid so it can be moved by whole pixels exactly).
    fn ribbon_path(dx: f32, dy: f32) -> Vec<[f32; 2]> {
        let mut pts = vec![];
        let mut x = -40.0f32;
        while x <= 900.0 {
            let t = ((x - 380.0) / 160.0).clamp(0.0, 1.0);
            let y = 170.0 - 120.0 * t * t * t * (t * (6.0 * t - 15.0) + 10.0);
            pts.push([x + dx, (y * 64.0).round() / 64.0 + dy]);
            x += if (330.0..=590.0).contains(&x) {
                2.0
            } else {
                10.0
            };
        }
        pts
    }
    const NIB: Nib = Nib {
        width: 27.0,
        angle: 0.349_065_8,
        edge: 0.3,
    };
    /// The bits of everything a stroke says, to compare two exactly.
    fn bits(s: &Stroke) -> Vec<u32> {
        let mut v = vec![
            s.tool as u32,
            s.along.to_bits(),
            s.angle.to_bits(),
            s.len.to_bits(),
            s.width.to_bits(),
            s.bend.to_bits(),
        ];
        v.extend(
            s.c.iter()
                .chain(&s.col)
                .chain(&s.alt)
                .chain(s.picked.iter().flatten())
                .map(|f| f.to_bits()),
        );
        v.extend(
            [
                s.alt_share,
                s.opacity,
                s.pickup,
                s.wet,
                s.load,
                s.tooth,
                s.span.0,
                s.span.1,
            ]
            .map(f32::to_bits),
        );
        let (id, lands, lifts) = s.part.unwrap_or_default();
        v.extend([id, lands as u32, lifts as u32, s.picked.is_some() as u32]);
        v
    }

    #[test]
    fn a_sweep_along_a_ribbon_is_one_stroke_in_pieces() {
        let _style = styled(Style::DEFAULT);
        ZOOM.with(|z| z.set(1.0));
        let path = ribbon_path(0.0, 0.0);
        let (terracotta, marigold) = ([0.85, 0.33, 0.18], [0.94, 0.66, 0.23]);
        // the brush drags more of its neighbour's wet paint as it goes
        let dragged = |t: f32| {
            std::array::from_fn(|k| terracotta[k] + (marigold[k] - terracotta[k]) * 0.3 * t)
        };
        let sweep = Sweep {
            load: 1.35,
            pickup: 1.6,
            picked: Picked::Along(&dragged),
            ..Sweep::new(Tool::Flat, Width::Nib(NIB), terracotta, 0x51A7)
        };
        let strokes = sweep_path(&path, &sweep);
        assert_eq!(
            strokes.len(),
            path.len() - 1,
            "a piece from each point to the next"
        );
        // one stroke: its pieces share its bristles, run end to end along it, and it lands once and lifts once
        for (j, (s, w)) in strokes.iter().zip(path.windows(2)).enumerate() {
            assert_eq!(s.c, [(w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0]);
            assert_eq!(s.part, Some((0x51A7, j == 0, j == strokes.len() - 1)));
            assert_eq!(s.width, NIB.mark(s.angle));
            assert!(
                s.len > s.width * 0.12 && s.load == 1.35 && s.pickup == 1.6 && s.col == terracotta
            );
            if j > 0 {
                let before = &strokes[j - 1];
                assert_eq!(s.span.0, before.span.1);
                assert!(
                    s.along > before.along && s.picked.unwrap()[1] >= before.picked.unwrap()[1]
                );
            }
        }
        assert_eq!(
            (strokes[0].span.0, strokes[strokes.len() - 1].span.1),
            (0.0, 1.0)
        );
        // the nib at 20 degrees: thin along the flats, wide through the S
        let flat = strokes[0].width;
        let widest = strokes.iter().map(|s| s.width).fold(0.0, f32::max);
        assert!(
            (flat - 27.0 * 0.342).abs() < 0.01 && widest > 2.5 * flat,
            "flat {flat}, widest {widest}"
        );
        // and it paints the path, solidly, and nothing far from it
        let mut p = Painting::with_size(960, 220, CREAM);
        p.keep_coverage();
        for s in &strokes {
            p.stroke(s, None);
        }
        let cv = p.coverage().unwrap();
        for q in path.iter().filter(|q| (40.0..820.0).contains(&q[0])) {
            let (x, y) = (q[0] as usize, q[1].round() as usize);
            assert!(
                cv[y * 960 + x] > 0.9,
                "the stripe is thin at ({x}, {y}): {}",
                cv[y * 960 + x]
            );
            for far in [y - 40, y + 40] {
                assert_eq!(
                    cv[far * 960 + x],
                    0.0,
                    "paint at ({x}, {far}), far from the stripe"
                );
            }
        }
        let opaque = p
            .layer_rgba()
            .unwrap()
            .chunks(4)
            .filter(|px| px[3] == 255)
            .count();
        assert!(opaque > 5000, "only {opaque} opaque pixels");
    }

    #[test]
    fn a_nib_is_wide_across_its_edge_and_thin_along_it() {
        let nib = Nib {
            width: 20.0,
            angle: 0.35,
            edge: 0.25,
        };
        let half_pi = std::f32::consts::FRAC_PI_2;
        assert!(
            (nib.mark(nib.angle + half_pi) - 20.0).abs() < 1e-4
                && (nib.mark(nib.angle - half_pi) - 20.0).abs() < 1e-4
        );
        // along its own edge, either way, only the edge's breadth
        assert_eq!(
            (
                nib.mark(nib.angle),
                nib.mark(nib.angle + std::f32::consts::PI)
            ),
            (5.0, 5.0)
        );
        // 30 degrees off the edge: half its width; the same either side
        assert!((nib.mark(nib.angle + std::f32::consts::FRAC_PI_6) - 10.0).abs() < 1e-4);
        for d in [0.1f32, 0.7, 1.2, 2.9] {
            assert!((nib.mark(nib.angle + d) - nib.mark(nib.angle - d)).abs() < 1e-4);
            assert!((nib.mark(nib.angle + d) - 20.0 * d.sin().abs().max(0.25)).abs() < 1e-4);
        }
        // every way of giving a sweep its width
        let path = ribbon_path(0.0, 0.0);
        let ws: Vec<f32> = (0..path.len()).map(|i| 8.0 + (i % 7) as f32).collect();
        let press = |i: usize| 0.8 + 0.05 * (i % 9) as f32;
        let by = |i: usize, dir: f32| nib.mark(dir) * press(i);
        for (width, want) in [
            (
                Width::Even(12.0),
                &(|_: usize, _: f32| 12.0f32) as &dyn Fn(usize, f32) -> f32,
            ),
            (Width::Points(&ws), &|i: usize, _: f32| {
                (ws[i] + ws[i + 1]) * 0.5
            }),
            (Width::Nib(nib), &|_: usize, dir: f32| nib.mark(dir)),
            (Width::By(&by), &by),
        ] {
            for (i, s) in sweep_path(&path, &Sweep::new(Tool::Flat, width, [0.5; 3], 1))
                .iter()
                .enumerate()
            {
                assert_eq!(s.width, want(i, s.angle), "piece {i}");
                assert_eq!(
                    s.len,
                    (path[i + 1][0] - path[i][0]).hypot(path[i + 1][1] - path[i][1])
                        + s.width * 0.12
                );
            }
        }
    }

    #[test]
    fn a_sweep_paints_the_same_every_time_and_anywhere() {
        let _style = styled(Style::DEFAULT);
        ZOOM.with(|z| z.set(1.0));
        let press: Vec<f32> = (0..200)
            .map(|i| 1.0 + 0.2 * ((i as f32) * 0.37).sin())
            .collect();
        let width = |i: usize, dir: f32| NIB.mark(dir) * (press[i] + press[i + 1]) * 0.5;
        let sweep = Sweep {
            alt: [0.99, 0.8, 0.42],
            pickup: 1.2,
            load: 1.2,
            ..Sweep::new(Tool::Filbert, Width::By(&width), [0.94, 0.66, 0.23], 7)
        };
        let paint = |dx: f32, dy: f32| {
            let strokes = sweep_path(&ribbon_path(dx, dy), &sweep);
            let mut p = Painting::with_size(1100, 300, CREAM);
            p.keep_coverage();
            for s in &strokes {
                p.stroke(s, None);
            }
            (strokes, p)
        };
        let ((a, pa), (b, pb)) = (paint(0.0, 0.0), paint(0.0, 0.0));
        assert!(
            a.iter().map(bits).eq(b.iter().map(bits)),
            "the same sweep gave different strokes"
        );
        assert!(
            pa.col == pb.col && pa.thick == pb.thick && pa.layer_rgba() == pb.layer_rgba(),
            "the same strokes painted differently"
        );
        // moved by whole pixels, it is the same strokes moved, and lays the same paint there
        let (dx, dy) = (93, 41);
        let (moved, pm) = paint(dx as f32, dy as f32);
        for (s, m) in a.iter().zip(&moved) {
            assert_eq!(
                bits(&Stroke {
                    c: [s.c[0] + dx as f32, s.c[1] + dy as f32],
                    ..*s
                }),
                bits(m)
            );
        }
        let (cv, cm) = (pa.coverage().unwrap(), pm.coverage().unwrap());
        for y in 0..300 - dy {
            for x in 0..1100 - dx {
                let (i, j) = (y * 1100 + x, (y + dy) * 1100 + x + dx);
                assert!(
                    pa.col[i] == pm.col[j] && pa.thick[i] == pm.thick[j] && cv[i] == cm[j],
                    "moved, it painted ({x}, {y}) differently"
                );
            }
        }
    }

    #[test]
    fn a_stroke_laid_as_two_paths_is_the_one_stroke() {
        let path = ribbon_path(0.0, 0.0);
        let whole = sweep_path(
            &path,
            &Sweep::new(Tool::Flat, Width::Nib(NIB), [0.2, 0.5, 0.53], 3),
        );
        let m = path.len() / 3;
        let total: f32 = path
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
            .sum();
        let first: f32 = path[..=m]
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
            .sum();
        let t = first / total;
        let base = Sweep::new(Tool::Flat, Width::Nib(NIB), [0.2, 0.5, 0.53], 3);
        let mut halves = sweep_path(
            &path[..=m],
            &Sweep {
                span: (0.0, t),
                ..base
            },
        );
        halves.extend(sweep_path(
            &path[m..],
            &Sweep {
                span: (t, 1.0),
                along: first,
                ..base
            },
        ));
        assert_eq!(halves.len(), whole.len());
        for (j, (h, w)) in halves.iter().zip(&whole).enumerate() {
            assert_eq!(
                (h.c, h.angle, h.width, h.part),
                (w.c, w.angle, w.width, w.part),
                "piece {j}"
            );
            assert!(
                (h.along - w.along).abs() < 1e-2
                    && (h.span.0 - w.span.0).abs() < 1e-5
                    && (h.span.1 - w.span.1).abs() < 1e-5,
                "piece {j}"
            );
        }
    }

    #[test]
    fn a_layer_lifted_a_rectangle_at_a_time_is_the_whole_layer() {
        let _style = styled(Style::DEFAULT);
        ZOOM.with(|z| z.set(1.0));
        let (w, h) = (400, 240);
        let mut p = Painting::with_size(w, h, CREAM);
        assert!(p.layer_rgba_in([0, 0], [10, 10]).is_none());
        p.keep_coverage();
        p.view = 2.4;
        for s in sample_strokes(0.0, 0.0) {
            p.stroke(&s, None);
        }
        let whole = p.layer_rgba().unwrap();
        for (o, sz) in [
            ([0, 0], [w, h]),
            ([0, 0], [1, 1]),
            ([w - 1, h - 1], [1, 1]),
            ([13, 7], [100, 50]),
            ([350, 200], [50, 40]),
            ([0, 100], [w, 1]),
            ([217, 0], [3, h]),
            ([5, 5], [0, 9]),
        ] {
            let part = p.layer_rgba_in(o, sz).unwrap();
            assert_eq!(part.len(), sz[0] * sz[1] * 4);
            for y in 0..sz[1] {
                let at = ((o[1] + y) * w + o[0]) * 4;
                assert!(
                    part[y * sz[0] * 4..(y + 1) * sz[0] * 4] == whole[at..at + sz[0] * 4],
                    "{o:?} {sz:?}: row {y} differs"
                );
            }
        }
    }

    fn assert_window_matches_canvas(weave_grain: bool) {
        let _style = styled(Style::DEFAULT);
        ZOOM.with(|z| z.set(1.0));
        let (w, h) = (400, 240);
        let paint = |size: [usize; 2], origin: [usize; 2]| {
            let mut p = Painting::with_size(size[0], size[1], CREAM).with_origin(origin);
            p.weave_grain = weave_grain;
            p.keep_coverage();
            p.view = 2.4;
            for s in sample_strokes(-(origin[0] as f32), -(origin[1] as f32)) {
                p.stroke(&s, None);
            }
            p
        };
        let whole = paint([w, h], [0, 0]);
        assert_eq!(whole.origin(), [0, 0]);
        let rgb = whole.lit();
        let layer = whole.layer_rgba().unwrap();
        for (o, sz) in [
            ([96, 40], [200, 150]),
            ([131, 0], [57, h]),
            ([0, 77], [w, 90]),
        ] {
            let win = paint(sz, o);
            assert_eq!(win.origin(), o);
            let window_rgb = win.lit();
            let part = win.layer_rgba().unwrap();
            let (x0, x1) = (
                if o[0] == 0 { 0 } else { 2 },
                if o[0] + sz[0] == w { sz[0] } else { sz[0] - 2 },
            );
            let (y0, y1) = (
                if o[1] == 0 { 0 } else { 2 },
                if o[1] + sz[1] == h { sz[1] } else { sz[1] - 2 },
            );
            for y in y0..y1 {
                for x in x0..x1 {
                    let (i, j) = (y * sz[0] + x, (y + o[1]) * w + x + o[0]);
                    assert!(
                        win.col[i] == whole.col[j] && win.thick[i] == whole.thick[j],
                        "{o:?}: the window painted ({x}, {y}) differently"
                    );
                    assert_eq!(
                        window_rgb[i * 3..i * 3 + 3],
                        rgb[j * 3..j * 3 + 3],
                        "RGB differs at window {o:?}, pixel ({x}, {y})"
                    );
                    assert_eq!(
                        part[i * 4..i * 4 + 4],
                        layer[j * 4..j * 4 + 4],
                        "{o:?}: the window lit ({x}, {y}) differently"
                    );
                }
            }
        }
    }

    #[test]
    fn a_window_onto_a_canvas_paints_and_lights_as_the_canvas_does_there() {
        assert_window_matches_canvas(false);
    }

    #[test]
    fn a_window_lights_the_grain_as_the_whole_canvas_does() {
        assert_window_matches_canvas(true);
    }
}
