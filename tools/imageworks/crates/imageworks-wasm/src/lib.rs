//! ImageWorks for JavaScript.
use imageworks::{Choice, Format, Options, Quality, Ran};
use js_sys::{Object, Reflect};
use std::str::FromStr;
use wasm_bindgen::prelude::*;
#[cfg(feature = "wasm-threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// Fit a JPEG, PNG or WebP into `max_width`×`max_height` as `format` ("jpeg", "png", "webp" or "webp-lossless").
/// `quality` is for JPEG and lossy WebP: a number from 1 to 100 (80 if left out), or `{ target }` to search for a
/// quality that looks just that close to the fitted picture: "medium", "high", "very-high", "visually-lossless" or an
/// SSIMULACRA2 score from 0 to 100. `device` is "auto" (the default), "cpu" or "gpu". Throws an Error saying why a
/// picture can't be fitted.
#[wasm_bindgen]
pub fn fit(
    bytes: &[u8],
    max_width: u32,
    max_height: u32,
    format: &str,
    #[wasm_bindgen(unchecked_param_type = "number | { target: number | string } | undefined")]
    quality: JsValue,
    device: Option<String>,
) -> Result<Fitted, JsError> {
    let choice =
        Choice::from_str(device.as_deref().unwrap_or("auto")).map_err(|e| JsError::new(&e))?;
    let format = Format::from_str(format).map_err(|e| JsError::new(&e))?;
    let quality = read_quality(&quality).map_err(|e| JsError::new(&e))?;
    let ran = imageworks::device(choice).map_err(|e| JsError::new(&e))?;
    let fitted = imageworks::fit(
        bytes,
        &Options {
            max_width,
            max_height,
            format,
            quality,
        },
    )?;
    Ok(Fitted(fitted, ran))
}

fn read_quality(value: &JsValue) -> Result<Quality, String> {
    let wrong = || "quality is a whole number from 1 to 100, or { target }".to_string();
    if value.is_undefined() || value.is_null() {
        return Ok(Options::default().quality);
    }
    if let Some(q) = value.as_f64() {
        return (q.fract() == 0. && (1. ..=100.).contains(&q))
            .then_some(Quality::Fixed(q as u8))
            .ok_or_else(wrong);
    }
    let target = Reflect::get(value, &"target".into()).map_err(|_| wrong())?;
    match (target.as_f64(), target.as_string()) {
        (Some(score), _) => Quality::target(&score.to_string()),
        (_, Some(name)) => Quality::target(&name),
        _ => Err(wrong()),
    }
}

#[wasm_bindgen]
pub struct Fitted(imageworks::Fitted, Ran);

#[wasm_bindgen]
impl Fitted {
    #[wasm_bindgen(getter)]
    pub fn bytes(&self) -> Vec<u8> {
        self.0.bytes.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn format(&self) -> String {
        self.0.format.as_str().into()
    }
    #[wasm_bindgen(getter)]
    pub fn mime(&self) -> String {
        self.0.format.mime().into()
    }
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.0.width
    }
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.0.height
    }
    #[wasm_bindgen(getter=sourceWidth)]
    pub fn source_width(&self) -> u32 {
        self.0.source_width
    }
    #[wasm_bindgen(getter=sourceHeight)]
    pub fn source_height(&self) -> u32 {
        self.0.source_height
    }
    #[wasm_bindgen(getter)]
    pub fn orientation(&self) -> u16 {
        self.0.orientation
    }
    #[wasm_bindgen(getter)]
    pub fn profile(&self) -> String {
        self.0.profile.as_str().into()
    }
    /// The quality a JPEG or lossy WebP was coded at.
    #[wasm_bindgen(getter)]
    pub fn quality(&self) -> Option<u8> {
        self.0.quality
    }
    /// With a target: the file's score.
    #[wasm_bindgen(getter)]
    pub fn score(&self) -> Option<f64> {
        self.0.judged.map(|j| j.score)
    }
    /// With a target: whether the score reaches it. If not, the file is at quality 100.
    #[wasm_bindgen(getter=targetMet)]
    pub fn target_met(&self) -> Option<bool> {
        self.0.judged.map(|j| j.met())
    }
    #[wasm_bindgen(getter)]
    pub fn device(&self) -> Object {
        let obj = Object::new();
        let set = |key: &str, value: JsValue| {
            Reflect::set(&obj, &key.into(), &value).unwrap_throw();
        };
        match &self.1 {
            Ran::Cpu { threads, why } => {
                set("kind", "cpu".into());
                set("threads", (*threads as f64).into());
                set("why", why.into());
            }
            Ran::Gpu { name, api } => {
                set("kind", "gpu".into());
                set("name", name.into());
                set("api", api.into());
            }
        }
        obj
    }
}
