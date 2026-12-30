//! meshworks for JavaScript: `new Model(bytes)`, then `check(options)`.
use meshworks::Choice;
use serde::de::value::MapDeserializer;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::str::FromStr;
use wasm_bindgen::prelude::*;
#[cfg(feature = "wasm-threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// The options `check` takes, with what they are when left out: `{layer_height, first_layer, line_width, overhang,
/// bridge, gap, bed_width, bed_depth, max_height}`, in millimetres and degrees.
#[wasm_bindgen(js_name = defaultOptions)]
pub fn default_options() -> Result<JsValue, JsError> {
    to_js(&meshworks::Options::default())
}

/// A model read from a file. Call `free()` when done with it.
#[wasm_bindgen]
pub struct Model(meshworks::Mesh);

#[wasm_bindgen]
impl Model {
    /// Read the bytes of an STL or 3MF file. Throws an Error that says what is wrong with it.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8]) -> Result<Model, JsError> {
        Ok(Model(meshworks::Mesh::read(bytes)?))
    }

    /// Check it: the report of the README, as plain objects, with the `device` that ran. `options` is an object with
    /// any of `defaultOptions()`; `device` is "auto" (the default), "cpu" or "gpu".
    pub fn check(&self, options: JsValue, device: Option<String>) -> Result<JsValue, JsError> {
        #[derive(Serialize)]
        struct Checked {
            #[serde(flatten)]
            report: meshworks::Report,
            device: meshworks::Ran,
        }
        let choice =
            Choice::from_str(device.as_deref().unwrap_or("auto")).map_err(|e| JsError::new(&e))?;
        let device = meshworks::device(choice).map_err(|e| JsError::new(&e))?;
        let options = match options.is_undefined() || options.is_null() {
            true => meshworks::Options::default(),
            // By way of a map: read as Options at once, a misspelled name would be passed over.
            false => {
                let given: BTreeMap<String, f64> = serde_wasm_bindgen::from_value(options)?;
                let given = MapDeserializer::<_, serde::de::value::Error>::new(given.into_iter());
                meshworks::Options::deserialize(given)?
            }
        };
        let report = self.0.check(&options)?;
        to_js(&Checked { report, device })
    }

    /// The corners of the triangles, nine numbers to each, to draw it with.
    pub fn positions(&self) -> Vec<f32> {
        self.0.positions()
    }
}

/// Plain objects, as JSON.parse would give.
fn to_js(value: &impl Serialize) -> Result<JsValue, JsError> {
    Ok(value.serialize(&serde_wasm_bindgen::Serializer::json_compatible())?)
}
