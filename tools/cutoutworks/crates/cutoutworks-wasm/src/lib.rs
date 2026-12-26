//! cutoutworks for JavaScript: `await Engine.load(weights)` with the network's bytes, then `await engine.cut(bytes)`
//! for each photo.
use cutoutworks::{Choice, Format, Picture, Quality, Ran, Size};
use serde::Serialize;
use std::str::FromStr;
use wasm_bindgen::prelude::*;
#[cfg(feature = "wasm-threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// The network's files, each `{file, bytes, sha256}`: `original` as its authors publish it at `url`, and `packed`,
/// which a `Packer` makes of it and `Engine.load` takes. See site/weights.js for fetching it once.
#[wasm_bindgen]
pub fn weights() -> Result<JsValue, JsError> {
    #[derive(Serialize)]
    struct Weights {
        url: &'static str,
        original: cutoutworks::Pin,
        packed: cutoutworks::Pin,
    }
    to_js(&Weights {
        url: cutoutworks::URL,
        original: cutoutworks::ORIGINAL,
        packed: cutoutworks::WEIGHTS,
    })
}

/// Packs the authors' file to 4 bits a weight as it is downloaded: `push` each piece, then `finish`.
#[wasm_bindgen]
#[derive(Default)]
pub struct Packer(cutoutworks::Packer);

#[wasm_bindgen]
impl Packer {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Packer {
        Self::default()
    }
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), JsError> {
        Ok(self.0.push(bytes)?)
    }
    /// The packed file. Throws an Error when what was given is not the authors' pinned file.
    pub fn finish(self) -> Result<Vec<u8>, JsError> {
        Ok(self.0.finish()?)
    }
}

/// The network, loaded once.
#[wasm_bindgen]
pub struct Engine(cutoutworks::Engine);

#[wasm_bindgen]
impl Engine {
    /// `device` is "auto" (the default: the GPU where the browser has WebGPU, else the CPU), "cpu" or "gpu".
    /// Throws an Error when the bytes are not the packed weights or the device can't be had.
    pub async fn load(weights: Vec<u8>, device: Option<String>) -> Result<Engine, JsError> {
        let choice = Choice::from_str(device.as_deref().unwrap_or("auto"));
        let choice = choice.map_err(|e| JsError::new(&e))?;
        Ok(Engine(cutoutworks::Engine::load(weights, choice).await?))
    }

    /// Cut the subject out of a JPEG, PNG or WebP file's bytes. `format` is "png" (the default), "webp-lossless",
    /// "webp" or, with a background, "jpeg"; `quality` (90 if left out) is for the last two. `background` is a colour
    /// such as "ffffff" to put the subject on instead of on nothing. `size` is how closely the network looks, the side
    /// of the square the photo is squeezed to: 512, 1024, or 2048 for thin things in a large photo, up to ten times as
    /// slow; left out, 1024 on the GPU and 512 on the CPU. Throws an Error saying why a photo can't be cut out, which
    /// may be that it has no clear subject.
    pub async fn cut(
        &self,
        bytes: Vec<u8>,
        format: Option<String>,
        quality: Option<u8>,
        background: Option<String>,
        size: Option<u32>,
    ) -> Result<Cutout, JsError> {
        let wrong = |e: String| JsError::new(&e);
        let format = Format::from_str(format.as_deref().unwrap_or("png")).map_err(wrong)?;
        let background = background
            .map(|b| cutoutworks::colour(&b))
            .transpose()
            .map_err(wrong)?;
        let size = size
            .map(|side| Size::from_str(&side.to_string()))
            .transpose()
            .map_err(wrong)?;
        if format == Format::Jpeg && background.is_none() {
            return Err(JsError::new(
                "a JPEG can't be transparent: choose png or webp, or a background",
            ));
        }
        let photo = Picture::decode(&bytes)?;
        let cutout = self.0.cut(&photo, background, size).await?;
        Ok(Cutout {
            image: cutout
                .picture
                .encode(format, Quality::Fixed(quality.unwrap_or(90)))?,
            mask: cutout.mask_png()?,
            mime: format.mime(),
            width: cutout.picture.width,
            height: cutout.picture.height,
            coverage: cutout.coverage,
            seen: cutout.seen as u32,
            profile: cutout.picture.profile.as_str(),
            ran: self.0.ran(),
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
    /// Side of the square the photo was squeezed to for the network.
    #[wasm_bindgen(readonly)]
    pub seen: u32,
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
    /// What ran the network: `{kind: "gpu", name, api}` or `{kind: "cpu", threads, why}`.
    #[wasm_bindgen(getter)]
    pub fn device(&self) -> Result<JsValue, JsError> {
        to_js(&self.ran)
    }
}

/// Plain objects, as JSON.parse would give.
fn to_js(value: &impl Serialize) -> Result<JsValue, JsError> {
    Ok(value.serialize(&serde_wasm_bindgen::Serializer::json_compatible())?)
}
