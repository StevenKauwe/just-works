//! ocrworks for JavaScript: `new Engine(detection, recognition)` with the networks' bytes, then `read(bytes)` or
//! `readRgba(width, height, rgba)` for each image.
use js_sys::Reflect;
use ocrworks::Choice;
use serde::Serialize;
use std::str::FromStr;
use wasm_bindgen::prelude::*;
#[cfg(feature = "wasm-threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// The two pinned network files to fetch: `{detection, recognition}`, each `{file, url, bytes, sha256}`.
#[wasm_bindgen]
pub fn weights() -> Result<JsValue, JsError> {
    #[derive(Serialize)]
    struct Both {
        detection: ocrworks::Weights,
        recognition: ocrworks::Weights,
    }
    to_js(&Both {
        detection: ocrworks::DETECTION,
        recognition: ocrworks::RECOGNITION,
    })
}

/// The largest image `read` takes: `{bytes, pixels, side}`, the file's size, its pixels and its longest side.
#[wasm_bindgen]
pub fn limits() -> Result<JsValue, JsError> {
    #[derive(Serialize)]
    struct Limits {
        bytes: usize,
        pixels: u64,
        side: u32,
    }
    to_js(&Limits {
        bytes: ocrworks::MAX_BYTES,
        pixels: ocrworks::MAX_PIXELS,
        side: ocrworks::MAX_SIDE,
    })
}

/// The two networks, loaded once (see ocrworks::Engine). Throws an Error when the bytes are not the pinned weights.
#[wasm_bindgen]
pub struct Engine(ocrworks::Engine);

#[wasm_bindgen]
impl Engine {
    #[wasm_bindgen(constructor)]
    pub fn new(detection: Vec<u8>, recognition: Vec<u8>) -> Result<Engine, JsError> {
        Ok(Engine(ocrworks::Engine::new(detection, recognition)?))
    }

    /// Read a PNG, JPEG or WebP file's bytes: `{width, height, turned, text, lines: [{text, confidence, bbox, corners,
    /// words: [{text, confidence, bbox, corners}]}], device}`, each bbox `{x, y, width, height}` and the corners `[x, y]`
    /// in the upright image's pixels (see ocrworks::Page). `device` is "auto" (the default),
    /// "cpu" or "gpu". An image it can't read throws an Error whose `kind` says why: "not-image" (not one of those
    /// formats), "damaged", "bytes" or "size" (over `limits()`), or "ocr".
    pub fn read(&self, bytes: &[u8], device: Option<String>) -> Result<JsValue, JsValue> {
        self.page(|| ocrworks::Image::decode(bytes), device)
    }

    /// Read RGBA pixels, as a canvas's `getImageData(...).data` holds them; returns what `read` does.
    #[wasm_bindgen(js_name = readRgba)]
    pub fn read_rgba(
        &self,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        device: Option<String>,
    ) -> Result<JsValue, JsValue> {
        self.page(|| ocrworks::Image::from_rgba(width, height, rgba), device)
    }
}

impl Engine {
    fn page(
        &self,
        image: impl FnOnce() -> Result<ocrworks::Image, ocrworks::Error>,
        device: Option<String>,
    ) -> Result<JsValue, JsValue> {
        #[derive(Serialize)]
        struct Read {
            #[serde(flatten)]
            page: ocrworks::Page,
            text: String,
            device: ocrworks::Ran,
        }
        let choice =
            Choice::from_str(device.as_deref().unwrap_or("auto")).map_err(|e| JsError::new(&e))?;
        let device = ocrworks::device(choice).map_err(|e| JsError::new(&e))?;
        let page = image()
            .and_then(|image| self.0.read(&image))
            .map_err(thrown)?;
        Ok(to_js(&Read {
            text: page.text(),
            page,
            device,
        })?)
    }
}

/// An Error with the engine's message and its `kind`.
fn thrown(error: ocrworks::Error) -> JsValue {
    let kind = error.kind();
    let thrown = JsValue::from(JsError::from(error));
    Reflect::set(&thrown, &"kind".into(), &kind.into()).unwrap_throw();
    thrown
}

/// Plain objects, as JSON.parse would give.
fn to_js(value: &impl Serialize) -> Result<JsValue, JsError> {
    Ok(value.serialize(&serde_wasm_bindgen::Serializer::json_compatible())?)
}
