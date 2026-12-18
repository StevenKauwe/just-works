//! A photo repainted in oil: the fast painter on the GPU through WebGPU, else the detailed one on the CPU.
use brushworks::{Dynamics, FastPhotoOptions, FastPhotoResolution, PhotoOptions};
use wasm_bindgen::prelude::*;

/// Returns {pixels, width, height, device, milliseconds}. Alpha is preserved.
/// Under auto, a fast WebGPU failure switches this photo to detailed CPU painting.
#[wasm_bindgen]
pub async fn paint_photo(
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    resolution: u32,
    seed: u32,
    steady: bool,
    device: String,
) -> Result<JsValue, JsValue> {
    let err = |s: &str| JsValue::from_str(s);
    if width == 0
        || height == 0
        || width > 4096
        || height > 4096
        || rgba.len() != width as usize * height as usize * 4
    {
        return Err(err("Expected RGBA input, 1–4096 pixels per side"));
    }
    let resolution = match resolution {
        270 => FastPhotoResolution::P270,
        540 => FastPhotoResolution::P540,
        720 => FastPhotoResolution::P720,
        1080 => FastPhotoResolution::P1080,
        _ => return Err(err("Choose 270, 540, 720 or 1080")),
    };
    let source = image::RgbImage::from_fn(width, height, |x, y| {
        let i = (y * width + x) as usize * 4;
        image::Rgb([rgba[i], rgba[i + 1], rgba[i + 2]])
    });
    let options = PhotoOptions {
        attention: false,
        ground_subject: true,
        ..Default::default()
    };
    let started = js_sys::Date::now();
    let choice = device.parse::<brushworks::Choice>()?;
    let mut ran = brushworks::use_device(choice).await?;
    let fast = if matches!(ran, brushworks::Ran::Gpu { .. }) {
        match brushworks::paint_photo_image_fast_async(
            source.clone(),
            &options,
            [0.5; 3],
            Dynamics::default(),
            seed,
            FastPhotoOptions {
                resolution,
                steady,
                upscale: true,
            },
            &mut |_, _, _| Ok(()),
        )
        .await
        {
            Ok(image) => Some(image),
            Err(e) => {
                ran = brushworks::Ran::cpu(1, choice.fall_back(e)?);
                None
            }
        }
    } else {
        None
    };
    let painted = match fast {
        Some(image) => image,
        None => brushworks::paint_photo_image(
            source,
            &options,
            [0.5; 3],
            Dynamics::default(),
            seed,
            &mut |_, _, _| {},
        )
        .map_err(|s| err(&s))?,
    };
    let painted = brushworks::resize_photo_fast(&painted, width, height);
    let mut pixels = Vec::with_capacity(rgba.len());
    for (rgb, alpha) in painted
        .as_raw()
        .as_chunks::<3>()
        .0
        .iter()
        .zip(rgba.iter().skip(3).step_by(4))
    {
        pixels.extend_from_slice(rgb);
        pixels.push(*alpha);
    }
    let result = js_sys::Object::new();
    for (key, value) in [
        (
            "pixels",
            js_sys::Uint8ClampedArray::from(pixels.as_slice()).into(),
        ),
        ("width", JsValue::from(width)),
        ("height", JsValue::from(height)),
        (
            "device",
            js_sys::JSON::parse(&serde_json::to_string(&ran).map_err(|e| err(&e.to_string()))?)?,
        ),
        (
            "milliseconds",
            JsValue::from_f64(js_sys::Date::now() - started),
        ),
    ] {
        js_sys::Reflect::set(&result, &JsValue::from_str(key), &value)?;
    }
    Ok(result.into())
}
