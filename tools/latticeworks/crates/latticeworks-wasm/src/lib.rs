//! Keep integer values in JSON text across the JavaScript boundary.
use js_sys::Function;
use jw_device::{Choice, Ran};
use latticeworks::{Hint, Observer, Stats};
use serde_json::json;
use wasm_bindgen::prelude::*;
#[cfg(feature = "wasm-threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

struct Events {
    callback: Option<Function>,
    error: Option<JsValue>,
}
impl Events {
    fn call(&mut self, data: &str) -> bool {
        let Some(f) = &self.callback else {
            return false;
        };
        if self.error.is_some() {
            return true;
        }
        match f.call1(&JsValue::UNDEFINED, &data.into()) {
            Ok(v) => v.as_bool().unwrap_or(false),
            Err(e) => {
                self.error = Some(e);
                true
            }
        }
    }
}
impl Observer for Events {
    fn cancelled(&mut self) -> bool {
        self.call("")
    }
    fn progress(&mut self, tier: usize, stats: &Stats) {
        self.call(&json!({"type":"progress","tier":tier,"stats":stats}).to_string());
    }
    fn solution(&mut self, tier: usize, values: &[i64], scores: &[i64]) {
        self.call(
            &json!({"type":"solution","tier":tier,"values":values,"objectives":scores}).to_string(),
        );
    }
}
fn error(e: impl ToString) -> JsValue {
    JsValue::from_str(&e.to_string())
}
#[wasm_bindgen]
pub fn solve(
    model: &str,
    limits: &str,
    device: &str,
    callback: Option<Function>,
    hint: Option<String>,
) -> Result<String, JsValue> {
    let choice = device.parse::<Choice>().map_err(error)?;
    ran_on(choice, 1).map_err(error)?;
    let m = serde_json::from_str(model).map_err(error)?;
    let limits = serde_json::from_str(limits).map_err(error)?;
    let hint = hint
        .as_deref()
        .map(serde_json::from_str::<Hint>)
        .transpose()
        .map_err(error)?;
    let mut events = Events {
        callback,
        error: None,
    };
    let solution =
        latticeworks::solve_hinted(&m, limits, hint.as_ref(), &mut events).map_err(error)?;
    let mut result = json!(solution);
    if let Some(e) = events.error {
        return Err(e);
    }
    result["device"] = json!(ran_on(choice, solution.stats.workers).map_err(error)?);
    Ok(result.to_string())
}

#[wasm_bindgen]
pub fn check(model: &str, values: &str) -> Result<String, JsValue> {
    let m = serde_json::from_str(model).map_err(error)?;
    let x: Vec<i64> = serde_json::from_str(values).map_err(error)?;
    let scores = latticeworks::check(&m, &x).map_err(error)?;
    Ok(json!(scores).to_string())
}

fn ran_on(choice: Choice, workers: usize) -> Result<Ran, String> {
    match choice {
        Choice::Auto => Ok(Ran::cpu(workers, latticeworks::CPU_ONLY)),
        Choice::Cpu => Ok(Ran::cpu(workers, "asked for")),
        Choice::Gpu => Err(format!(
            "LatticeWorks has no GPU solve path: {}",
            latticeworks::CPU_ONLY
        )),
    }
}
