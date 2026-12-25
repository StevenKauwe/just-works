//! cutoutworks for JavaScript: `new Engine(weights)` with the network's bytes, then `cut(bytes)` for each photo.
use cutoutworks::{Choice, Format, Picture, Quality, Ran};
use serde::Serialize;
use std::str::FromStr;
use wasm_bindgen::prelude::*;
#[cfg(feature = "wasm-threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// The pinned weights file to fetch: `{file, url, bytes, sha256}`.
#[wasm_bindgen]
pub fn weights() -> Result<JsValue, JsError> {
    to_js(&cutoutworks::WEIGHTS)
}

/// The network, loaded once. Throws an Error when the bytes are not the pinned weights.
#[wasm_bindgen]
pub struct Engine(cutoutworks::Engine);

#[wasm_bindgen]
impl Engine {
    #[wasm_bindgen(constructor)]
    pub fn new(weights: Vec<u8>) -> Result<Engine, JsError> {
        Ok(Engine(cutoutworks::Engine::new(weights)?))
    }

    /// Cut the subject out of a JPEG, PNG or WebP file's bytes. `format` is "png" (the default), "webp-lossless",
    /// "webp" or, with a background, "jpeg"; `quality` (90 if left out) is for the last two. `background` is a colour
    /// such as "ffffff" to put the subject on instead of on nothing. `device` is "auto" (the default), "cpu" or
    /// "gpu". Throws an Error saying why a photo can't be cut out, which may be that it has no clear subject.
    pub fn cut(
        &self,
        bytes: &[u8],
        format: Option<String>,
        quality: Option<u8>,
        background: Option<String>,
        device: Option<String>,
    ) -> Result<Cutout, JsError> {
        let wrong = |e: String| JsError::new(&e);
        let format = Format::from_str(format.as_deref().unwrap_or("png")).map_err(wrong)?;
        let background = background
            .map(|b| cutoutworks::colour(&b))
            .transpose()
            .map_err(wrong)?;
        if format == Format::Jpeg && background.is_none() {
            return Err(JsError::new(
                "a JPEG can't be transparent: choose png or webp, or a background",
            ));
        }
        let choice = Choice::from_str(device.as_deref().unwrap_or("auto")).map_err(wrong)?;
        let ran = cutoutworks::device(choice).map_err(wrong)?;
        let cutout = self.0.cut(&Picture::decode(bytes)?, background)?;
        Ok(Cutout {
            image: cutout
                .picture
                .encode(format, Quality::Fixed(quality.unwrap_or(90)))?,
            mask: cutout.mask_png()?,
            mime: format.mime(),
            width: cutout.picture.width,
            height: cutout.picture.height,
            coverage: cutout.coverage,
            profile: cutout.picture.profile.as_str(),
            ran,
        })
    }
}

/// A photo's subject. Reading `image` or `mask` copies it out; call `free()` when done.
#[wasm_bindgen]
pub struct Cutout {
    image: Vec<u8>,
    mask: Vec<u8>,
    mime: &'static str,
    /// The size of the photo, upright, and of the image and the mask.
    #[wasm_bindgen(readonly)]
    pub width: u32,
    #[wasm_bindgen(readonly)]
    pub height: u32,
    /// How much of the photo is subject, 0 to 1.
    #[wasm_bindgen(readonly)]
    pub coverage: f64,
    profile: &'static str,
    ran: Ran,
}

#[wasm_bindgen]
impl Cutout {
    /// The subject, as a file in the format asked for.
    #[wasm_bindgen(getter)]
    pub fn image(&self) -> Vec<u8> {
        self.image.clone()
    }
    /// How much of each pixel is subject: a grey PNG, white where it all is.
    #[wasm_bindgen(getter)]
    pub fn mask(&self) -> Vec<u8> {
        self.mask.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn mime(&self) -> String {
        self.mime.into()
    }
    /// What became of the photo's colour profile: "kept", "none" (it had none) or "dropped" (not an RGB one).
    #[wasm_bindgen(getter)]
    pub fn profile(&self) -> String {
        self.profile.into()
    }
    /// What ran: `{kind, threads, why}`.
    #[wasm_bindgen(getter)]
    pub fn device(&self) -> Result<JsValue, JsError> {
        to_js(&self.ran)
    }
}

/// Plain objects, as JSON.parse would give.
fn to_js(value: &impl Serialize) -> Result<JsValue, JsError> {
    Ok(value.serialize(&serde_wasm_bindgen::Serializer::json_compatible())?)
}
