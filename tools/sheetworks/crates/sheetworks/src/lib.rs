//! sheetworks: workbook cells in, typed rows out.
//!
//! A [`Plugin`] says where a workbook's table is, what each column means and how to parse it, which
//! assumptions it makes (knobs, each shown in a column a person can overrule), and which columns hold results a
//! person may pin. [`run()`] reads a workbook with it; [`write::plan`] plans the cells that show new values. Optional
//! Starlark ([`script`]) covers what a mapping cannot say. Everything is a pure function of its inputs: the same
//! plugin and cells give the same bytes, natively and in WebAssembly.
//!
//! The workbook comes in as cells ([`cells::Workbook`]), read by whatever opened the file; this crate never
//! parses a file format.
pub mod cells;
pub mod parse;
pub mod plugin;
pub mod run;
pub mod script;
pub mod write;

pub use cells::Workbook;
pub use plugin::Plugin;
pub use run::{Extract, run};
pub use write::{Plan, Update, plan};

use sha2::{Digest, Sha256};

/// Lower-case hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// [`run()`] on JSON text: plugin and cells in, the extract's JSON out.
pub fn run_json(plugin: &str, cells: &str) -> Result<String, String> {
    let extract = run(plugin, &Workbook::from_json(cells)?)?;
    serde_json::to_string(&extract).map_err(|e| e.to_string())
}

/// [`plan`] on JSON text: plugin, cells and a list of updates in, the plan's JSON out.
pub fn plan_json(plugin: &str, cells: &str, updates: &str) -> Result<String, String> {
    let updates: Vec<Update> =
        serde_json::from_str(updates).map_err(|e| format!("updates: {e}"))?;
    let plan = plan(plugin, &Workbook::from_json(cells)?, &updates)?;
    serde_json::to_string(&plan).map_err(|e| e.to_string())
}

/// The plan that shows every assumed knob in its column, on JSON text.
pub fn overlay_json(plugin: &str, cells: &str) -> Result<String, String> {
    let wb = Workbook::from_json(cells)?;
    let updates = write::assumed_knobs(plugin, &wb)?;
    serde_json::to_string(&plan(plugin, &wb, &updates)?).map_err(|e| e.to_string())
}

/// Check a plugin: an empty list when it is fine.
pub fn check_json(plugin: &str) -> Vec<String> {
    match serde_json::from_str::<Plugin>(plugin) {
        Ok(p) => p.check(),
        Err(e) => vec![e.to_string()],
    }
}
