//! pdfworks for JavaScript: `new Pdf(bytes)`, then each page's `text(i)` and `thumbnail(i, width, height)`, and
//! `redact({boxes, find})` for a new PDF.
use js_sys::JSON;
use pdfworks::{Choice, Ran, Redacted, Redaction};
use serde::Serialize;
use std::str::FromStr;
use wasm_bindgen::prelude::*;
#[cfg(feature = "wasm-threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// A PDF, read once (see pdfworks::open). Throws an Error saying why it can't be read.
#[wasm_bindgen]
pub struct Pdf(pdfworks::Document);

#[wasm_bindgen]
impl Pdf {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>) -> Result<Pdf, JsError> {
        Ok(Pdf(pdfworks::open(bytes)?))
    }

    /// How many pages it has.
    #[wasm_bindgen(getter)]
    pub fn pages(&self) -> u32 {
        self.0.pages() as u32
    }

    /// Page `index` (0-based) as shown: `[width, height]` in points.
    pub fn size(&self, index: u32) -> Result<Vec<f32>, JsError> {
        let (w, h) = self.0.size(index as usize)?;
        Ok(vec![w, h])
    }

    /// The text of page `index` (0-based), lines and word spaces in drawing order.
    pub fn text(&self, index: u32) -> Result<String, JsError> {
        Ok(self.0.text(index as usize)?)
    }

    /// Page `index` (0-based) as a PNG fitting `max_width`×`max_height`. `device` is "auto" (the default), "cpu" or
    /// "gpu".
    pub fn thumbnail(
        &self,
        index: u32,
        max_width: u32,
        max_height: u32,
        device: Option<String>,
    ) -> Result<Thumbnail, JsError> {
        let ran = pdfworks::device(choice(device)?).map_err(|e| JsError::new(&e))?;
        let thumb = self.0.thumbnail(index as usize, max_width, max_height)?;
        Ok(Thumbnail(thumb, ran))
    }

    /// A new PDF without what `what` names (see pdfworks::Redaction): `{boxes: [{page, x, y, width, height}], find:
    /// ["phrase"], reviewed: false, dpi: 200}`, each with a default; pages are 0-based and boxes in points from the
    /// top left corner of the page as shown. Throws an Error, and returns no file, when it can't be sure. A name it
    /// doesn't know is an Error too, so a misspelt option can't leave something in.
    pub fn redact(&self, what: JsValue, device: Option<String>) -> Result<NewPdf, JsError> {
        let ran = pdfworks::redaction_device(choice(device)?).map_err(|e| JsError::new(&e))?;
        let what = JSON::stringify(&what)
            .ok()
            .and_then(|json| json.as_string())
            .ok_or_else(|| JsError::new("redact takes an object: {boxes, find, reviewed, dpi}"))?;
        let what: Redaction = serde_json::from_str(&what)?;
        Ok(NewPdf(self.0.redact(&what)?, ran))
    }
}

fn choice(device: Option<String>) -> Result<Choice, JsError> {
    Choice::from_str(device.as_deref().unwrap_or("auto")).map_err(|e| JsError::new(&e))
}

/// A plain object.
fn to_js(value: &impl Serialize) -> Result<JsValue, JsError> {
    JSON::parse(&serde_json::to_string(value)?).map_err(|_| JsError::new("not JSON"))
}

/// A redacted PDF.
#[wasm_bindgen]
pub struct NewPdf(Redacted, Ran);

#[wasm_bindgen]
impl NewPdf {
    /// The PDF file.
    #[wasm_bindgen(getter)]
    pub fn pdf(&self) -> Vec<u8> {
        self.0.pdf.clone()
    }
    /// What was done (see pdfworks::Report): `{found_on: [pages], pages: [{dpi, boxes, words, words_left_out,
    /// unsearchable, not_drawn}]}`.
    #[wasm_bindgen(getter)]
    pub fn report(&self) -> Result<JsValue, JsError> {
        to_js(&self.0.report)
    }
    #[wasm_bindgen(getter)]
    pub fn device(&self) -> Result<JsValue, JsError> {
        to_js(&self.1)
    }
}

#[wasm_bindgen]
pub struct Thumbnail(pdfworks::Thumbnail, Ran);

#[wasm_bindgen]
impl Thumbnail {
    /// The PNG file.
    #[wasm_bindgen(getter)]
    pub fn png(&self) -> Vec<u8> {
        self.0.png.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.0.width
    }
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.0.height
    }
    #[wasm_bindgen(getter)]
    pub fn device(&self) -> Result<JsValue, JsError> {
        to_js(&self.1)
    }
}
