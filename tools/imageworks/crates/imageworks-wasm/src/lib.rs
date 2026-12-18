//! ImageWorks for JavaScript.
use imageworks::{Choice, Format, Options, Ran};
use js_sys::{Object, Reflect};
use std::str::FromStr;
use wasm_bindgen::prelude::*;
#[cfg(feature = "wasm-threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// Fit a JPEG, PNG or WebP into `max_width`×`max_height` as `format` ("jpeg", "png" or "webp"; `quality` is JPEG's,
/// 1 to 100). `device` is "auto" (the default), "cpu" or "gpu". Throws an Error saying why a picture can't be fitted.
#[wasm_bindgen]
pub fn fit(
    bytes: &[u8],
    max_width: u32,
    max_height: u32,
    format: &str,
    quality: u8,
    device: Option<String>,
) -> Result<Fitted, JsError> {
    let choice =
        Choice::from_str(device.as_deref().unwrap_or("auto")).map_err(|e| JsError::new(&e))?;
    let format = Format::from_str(format).map_err(|e| JsError::new(&e))?;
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
