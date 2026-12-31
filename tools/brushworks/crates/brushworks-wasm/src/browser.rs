//! The JavaScript side of the binding (see the crate's documentation).

use std::cell::RefCell;

use wasm_bindgen::prelude::*;

use crate::{Options, scene, shapes};

thread_local! {
    static PROGRESS: RefCell<Option<js_sys::Function>> = const { RefCell::new(None) };
}

fn object(fields: &[(&str, JsValue)]) -> Result<JsValue, JsValue> {
    let o = js_sys::Object::new();
    for (key, value) in fields {
        js_sys::Reflect::set(&o, &JsValue::from_str(key), value)?;
    }
    Ok(o.into())
}

fn error(e: JsValue) -> JsError {
    JsError::new(&e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

/// Choose "auto" (real WebGPU when available, else CPU), "cpu" or "gpu".
/// Resolves to {kind: "gpu", name, api} or {kind: "cpu", threads, why}.
/// Only "gpu" rejects when no GPU is available.
#[wasm_bindgen]
pub async fn use_device(choice: String) -> Result<JsValue, JsError> {
    let choice = choice
        .parse::<brushworks::Choice>()
        .map_err(|e| JsError::new(&e))?;
    let ran = brushworks::use_device(choice)
        .await
        .map_err(|e| JsError::new(&e))?;
    js_sys::JSON::parse(&serde_json::to_string(&ran)?).map_err(error)
}

/// Have each painting call `f(fraction)` (0 to 1) as it goes through its shapes; `null` to stop.
#[wasm_bindgen]
pub fn set_progress(f: Option<js_sys::Function>) {
    let on = f.is_some();
    PROGRESS.with(|p| *p.borrow_mut() = f);
    brushworks::set_progress(on.then_some(progress as fn(f32)));
}

fn progress(fraction: f32) {
    PROGRESS.with(|p| {
        if let Some(f) = &*p.borrow() {
            let _ = f.call1(&JsValue::NULL, &JsValue::from_f64(f64::from(fraction)));
        }
    });
}

/// Paint a scene's marks (`scene::encode`, a Float32Array) with `options_json` (`Options`): resolves to
/// `{pixels, width, height, device}` with RGBA pixels. Calls `on_step(pixels, k, steps)` for k from 1 to
/// `steps - 1`.
#[wasm_bindgen]
pub async fn paint_shapes(
    marks: Vec<f32>,
    options_json: String,
    on_step: Option<js_sys::Function>,
) -> Result<JsValue, JsError> {
    let o = Options::from_json(&options_json).map_err(|e| JsError::new(&e))?;
    let marks = scene::decode(&marks).map_err(|e| JsError::new(&e))?;
    let mut reveal = |k: usize, pixels: &[u8]| {
        if let Some(f) = &on_step {
            let _ = f.call3(
                &JsValue::NULL,
                &js_sys::Uint8ClampedArray::from(pixels),
                &JsValue::from_f64(k as f64),
                &JsValue::from_f64(o.steps as f64),
            );
        }
    };
    let (w, h) = (
        o.width.min(brushworks::WIDTH),
        o.height.min(brushworks::HEIGHT),
    );
    let gpu = if matches!(brushworks::device(), brushworks::Ran::Gpu { .. }) {
        match shapes::paint_async(
            &marks,
            o.light(),
            o.brushes,
            o.seed,
            o.width,
            o.height,
            o.steps,
            &mut reveal,
        )
        .await
        {
            Ok(pixels) => Some(pixels),
            Err(_) if matches!(brushworks::device(), brushworks::Ran::Cpu { .. }) => None,
            Err(e) => return Err(JsError::new(&e)),
        }
    } else {
        None
    };
    let pixels = match gpu {
        Some(pixels) => pixels,
        None => shapes::paint_revealed(
            marks,
            o.light(),
            o.brushes,
            o.seed,
            o.width,
            o.height,
            o.steps,
            &mut reveal,
        )
        .map_err(|e| JsError::new(&e))?,
    };
    object(&[
        (
            "pixels",
            js_sys::Uint8ClampedArray::from(&pixels[..]).into(),
        ),
        ("width", w.into()),
        ("height", h.into()),
        (
            "device",
            js_sys::JSON::parse(&serde_json::to_string(&brushworks::device())?).map_err(error)?,
        ),
    ])
    .map_err(error)
}

/// A `brushworks-program/1` program painted (at time `t` if given and the program is animated):
/// `{pixels, width, height}`, `pixels` its RGBA (a Uint8ClampedArray).
#[wasm_bindgen]
pub fn paint_program(json: &str, t: Option<f64>) -> Result<JsValue, JsError> {
    let (w, h, pixels) = crate::paint_program(json, t).map_err(|e| JsError::new(&e))?;
    object(&[
        (
            "pixels",
            js_sys::Uint8ClampedArray::from(&pixels[..]).into(),
        ),
        ("width", w.into()),
        ("height", h.into()),
    ])
    .map_err(error)
}
