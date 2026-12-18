//! BrushWorks in a browser. Everything paints to RGBA bytes, as a canvas's `ImageData` takes them:
//!
//! - `paint_shapes(marks, options_json, on_step)`: a [`scene`] of flat shapes and strokes (its marks as numbers,
//!   [`scene::encode`]) painted on the selected device. Under auto, the CPU retries a failed GPU painting.
//! - `paint_program(json, t)`: a painting written as a `brushworks-program/1` program, at time `t` if it is
//!   animated (CPU).
//! - `paint_photo(rgba, width, height, resolution, seed, steady, device)`: a photo repainted in oil, the fast painter on
//!   the GPU, else the detailed one on the CPU.
//! - `use_device(choice)` selects auto, cpu or gpu. Shapes and photos report the device used.
//!   `set_progress(f)` has a painting call `f(fraction)` as it goes.
//!
//! Call them from a Web Worker: a painting takes from a fraction of a second to many. The Rust functions below are
//! the same calls for Rust; the `browser` module binds them for JavaScript.

pub mod scene;
pub mod shapes;

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
mod photo;

use serde::Deserialize;

/// How `paint_shapes` paints: in JSON, any of `{"seed": 1, "width": 1024, "height": 576, "light": 0, "from": 0,
/// "shade": 0, "brushes": 1, "steps": 1}` (those are the defaults).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub seed: u32,
    /// The painted region, in the marks' own pixels, from the top left (at most 1920 x 1080).
    pub width: usize,
    pub height: usize,
    /// The light: an index into [`scene::LIGHTS`], where it comes from in [`scene::FROM`], and the shadows' hue in
    /// [`scene::SHADES`].
    pub light: usize,
    pub from: usize,
    pub shade: usize,
    /// The shapes' brush size, as `Style::stroke_scale` (see [`scene::BRUSHES`]).
    pub brushes: f32,
    /// The painting is shown in this many steps: `steps - 1` on its way (`on_step`), then finished.
    pub steps: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            seed: 1,
            width: 1024,
            height: 576,
            light: 0,
            from: 0,
            shade: 0,
            brushes: 1.0,
            steps: 1,
        }
    }
}

impl Options {
    /// The options in `json` (empty for the defaults).
    pub fn from_json(json: &str) -> Result<Options, String> {
        if json.trim().is_empty() {
            return Ok(Options::default());
        }
        let o: Options = serde_json::from_str(json).map_err(|e| format!("options: {e}"))?;
        if o.width == 0
            || o.height == 0
            || o.steps == 0
            || !o.brushes.is_finite()
            || o.brushes <= 0.0
        {
            return Err("options: width, height, steps and brushes must be above 0".into());
        }
        Ok(o)
    }

    pub fn light(&self) -> scene::Light {
        scene::Light {
            preset: self.light,
            from: self.from,
            shade: self.shade,
        }
    }
}

/// A painting program rendered (at time `t` when it is animated), as `(width, height, rgba)`.
pub fn paint_program(json: &str, t: Option<f64>) -> Result<(usize, usize, Vec<u8>), String> {
    let program = brushworks_program::Program::from_json(json).map_err(|e| e.to_string())?;
    let rendered = match t {
        Some(t) => brushworks_program::render_at(&program, t),
        None => brushworks_program::render(&program),
    }
    .map_err(|e| e.to_string())?;
    Ok((rendered.width, rendered.height, shapes::rgba(&rendered.rgb)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_have_defaults_and_refuse_nonsense() {
        assert_eq!(Options::from_json(""), Ok(Options::default()));
        let o = Options::from_json(r#"{"seed": 7, "light": 2}"#).expect("options");
        assert_eq!((o.seed, o.light().preset, o.width), (7, 2, 1024));
        assert!(Options::from_json(r#"{"width": 0}"#).is_err());
        assert!(Options::from_json(r#"{"colour": 1}"#).is_err());
    }

    #[test]
    fn a_program_paints_to_rgba() {
        let json = r##"{"format":"brushworks-program/1","canvas":{"width":24,"height":16,"ground":"#336699"},
            "passes":[{"name":"paint","items":[{"stroke":{"seed":1,"tool":"flat","path":[[2,8],[22,8]],
            "width":6,"color":"#eeddcc"}}]}]}"##;
        let (w, h, px) = paint_program(json, None).expect("painted");
        assert_eq!((w, h, px.len()), (24, 16, 24 * 16 * 4));
        assert!(px.chunks(4).all(|p| p[3] == 255));
        assert_eq!(paint_program(json, Some(0.0)).expect("painted").2, px);
        assert!(paint_program("{}", None).is_err());
    }
}
