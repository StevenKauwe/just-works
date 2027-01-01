//! ProcessWorks for JavaScript: the command line's verbs as functions from text to the JSON text it prints, all in SI.
//!
//! They run until they are done, on one thread: call them in a Web Worker, and split a large sweep over several.
//! `device` is `"auto"` (the default), `"cpu"` or `"gpu"`, as for every just-works tool.
//!
//! Use at your own risk: it is provided as is, with no warranty and no guarantee of any result or performance. It is for
//! studies and learning, not for designing or running real equipment. The full text is in DISCLAIMER.md.

use jw_device::{Choice, Ran};
use processworks::dynamics::Simulation;
use processworks::study::{self, Goal, Vary};
use processworks::{Condition, Expression, Flowsheet};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

type Result<T> = std::result::Result<T, JsError>;

/// `work`'s result as text, with what it ran on.
fn on(device: Option<String>, work: impl FnOnce() -> Result<Value>) -> Result<String> {
    const WHY: &str =
        "a flash branches and iterates in double precision, which WebGPU shaders don't have";
    let choice: Choice = device.as_deref().unwrap_or("auto").parse().map_err(error)?;
    let ran = match choice {
        Choice::Auto => Ran::cpu(1, WHY),
        Choice::Cpu => Ran::cpu(1, "asked for"),
        Choice::Gpu => return Err(error(format!("there is no GPU path: {WHY}"))),
    };
    let mut value = work()?;
    value["device"] = json!(ran);
    Ok(value.to_string())
}

fn error(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

/// Solve a flowsheet, given as the text of its file.
#[wasm_bindgen]
pub fn run(flowsheet: &str, device: Option<String>) -> Result<String> {
    on(device, || {
        let sheet = Flowsheet::parse(flowsheet)?;
        Ok(sheet.solve(None, &|_| ())?.to_json())
    })
}

/// Solve a flowsheet for every combination of `vary` (`"units.drum.temperature=85 C..105 C:9"`), or for each on its
/// own, and give the results in `show`.
#[wasm_bindgen]
pub fn sweep(
    flowsheet: &str,
    vary: Vec<String>,
    show: Vec<String>,
    one_at_a_time: bool,
    device: Option<String>,
) -> Result<String> {
    on(device, || {
        let sheet = Flowsheet::parse(flowsheet)?;
        let vary: Vec<Vary> = parsed(&vary, Vary::parse)?;
        let show: Vec<Expression> = parsed(&show, Expression::parse)?;
        let sweep = if one_at_a_time {
            study::one_at_a_time
        } else {
            study::grid
        };
        Ok(sweep(&sheet, &vary, &show, &|_, _| ())?.to_json())
    })
}

/// Find the settings in `vary` (`"units.drum.temperature=85 C..105 C"`) that make `result` most, or least, while the
/// conditions in `subject_to` hold.
#[wasm_bindgen]
pub fn optimize(
    flowsheet: &str,
    vary: Vec<String>,
    most: bool,
    result: &str,
    subject_to: Vec<String>,
    device: Option<String>,
) -> Result<String> {
    on(device, || {
        let sheet = Flowsheet::parse(flowsheet)?;
        let goal = if most { Goal::Maximize } else { Goal::Minimize };
        let goal = goal(Expression::parse(result)?);
        let conditions: Vec<Condition> = parsed(&subject_to, Condition::parse)?;
        let vary: Vec<&str> = vary.iter().map(String::as_str).collect();
        Ok(study::optimize(&sheet, &vary, goal, &conditions, &|_| ())?.to_json())
    })
}

/// Follow vessels, valves and controllers over time, given as the text of a simulation file.
#[wasm_bindgen]
pub fn simulate(simulation: &str, device: Option<String>) -> Result<String> {
    on(device, || {
        let simulation = Simulation::parse(simulation)?;
        Ok(simulation.to_json(&simulation.run()?))
    })
}

/// The compounds whose name, formula or CAS number matches `text`; all of them if it is empty.
#[wasm_bindgen]
pub fn compounds(text: &str) -> String {
    let found = processworks::compounds::search(text);
    let found: Vec<Value> = found.iter().map(|c| c.to_json()).collect();
    Value::from(found).to_string()
}

fn parsed<T>(texts: &[String], parse: fn(&str) -> processworks::Result<T>) -> Result<Vec<T>> {
    texts.iter().map(|t| Ok(parse(t)?)).collect()
}
