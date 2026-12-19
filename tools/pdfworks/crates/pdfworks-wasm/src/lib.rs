//! pdfworks for JavaScript: `new Pdf(bytes)`, then each page's `text(i)` and `thumbnail(i, width, height)`.
use js_sys::{Object, Reflect};
use pdfworks::{Choice, Ran};
use std::str::FromStr;
use wasm_bindgen::prelude::*;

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
        let choice =
            Choice::from_str(device.as_deref().unwrap_or("auto")).map_err(|e| JsError::new(&e))?;
        let ran = pdfworks::device(choice).map_err(|e| JsError::new(&e))?;
        let thumb = self.0.thumbnail(index as usize, max_width, max_height)?;
        Ok(Thumbnail(thumb, ran))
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
