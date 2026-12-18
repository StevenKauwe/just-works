//! photoworks in JavaScript: `scrub(bytes)` returns the clean file and what was removed (see the photoworks crate).
use js_sys::{Array, Object, Reflect};
use wasm_bindgen::prelude::*;

/// Scrub a JPEG, PNG or WebP file (see photoworks::scrub). Throws an Error saying why a file can't be scrubbed.
#[wasm_bindgen]
pub fn scrub(bytes: &[u8]) -> Result<Scrubbed, JsError> {
    photoworks::scrub(bytes)
        .map(Scrubbed)
        .map_err(|e| JsError::new(&e.to_string()))
}

#[wasm_bindgen]
pub struct Scrubbed(photoworks::Clean);

#[wasm_bindgen]
impl Scrubbed {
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
    pub fn orientation(&self) -> u16 {
        self.0.orientation
    }

    #[wasm_bindgen(getter)]
    pub fn location(&self) -> bool {
        self.0.location
    }

    #[wasm_bindgen(getter)]
    pub fn removed(&self) -> Array {
        let removed = Array::new();
        for r in &self.0.removed {
            let entry = Object::new();
            Reflect::set(&entry, &"kind".into(), &r.kind.as_str().into()).unwrap_throw();
            Reflect::set(&entry, &"bytes".into(), &JsValue::from_f64(r.bytes as f64))
                .unwrap_throw();
            removed.push(&entry);
        }
        removed
    }
}
