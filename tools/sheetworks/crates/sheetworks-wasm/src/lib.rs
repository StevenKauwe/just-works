//! sheetworks in the browser. Every function takes and returns JSON text, and throws the error text.
use wasm_bindgen::prelude::*;

/// Run a plugin over cells: the extract.
#[wasm_bindgen]
pub fn run(plugin: &str, cells: &str) -> Result<String, JsError> {
    sheetworks::run_json(plugin, cells).map_err(|e| JsError::new(&e))
}

/// Plan the cells that show a list of updates.
#[wasm_bindgen]
pub fn plan(plugin: &str, cells: &str, updates: &str) -> Result<String, JsError> {
    sheetworks::plan_json(plugin, cells, updates).map_err(|e| JsError::new(&e))
}

/// Plan the cells that show every assumed knob in its column.
#[wasm_bindgen]
pub fn overlay(plugin: &str, cells: &str) -> Result<String, JsError> {
    sheetworks::overlay_json(plugin, cells).map_err(|e| JsError::new(&e))
}

/// What is wrong with a plugin: a JSON list of messages, empty when nothing is.
#[wasm_bindgen]
pub fn check(plugin: &str) -> String {
    serde_json::to_string(&sheetworks::check_json(plugin)).unwrap_or_else(|_| "[]".into())
}
