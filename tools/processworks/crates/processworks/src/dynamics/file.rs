//! A simulation as a file says it.

use super::{History, Plant, simulate};
use crate::compounds::doubts;
use crate::flowsheet::file::{Strict, bind};
use crate::{Error, Model, Result, compounds};
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// A plant with the compounds in it and their properties, ready to run.
pub struct Simulation {
    pub name: String,
    pub about: String,
    pub plant: Plant,
    model: Arc<dyn Model>,
}

impl Simulation {
    /// Read one from the text of its file: the keys of a [`Plant`], and `compounds`, `model`, `name` and `about` as in
    /// a flowsheet.
    pub fn parse(text: &str) -> Result<Self> {
        let wrong = |e: serde_json::Error| Error::unread(&e);
        let Strict(Value::Object(mut file)) = serde_json::from_str(text).map_err(wrong)? else {
            return Err(Error::input("a simulation is a JSON object"));
        };
        let compounds = file
            .remove("compounds")
            .ok_or_else(|| Error::input("\"compounds\" is missing: a list of names"))?;
        let names: Vec<String> = serde_json::from_value(compounds)
            .map_err(|e| Error::input(format!("compounds: {}", Error::unread(&e))))?;
        let oils = file.remove("oils").unwrap_or_else(|| json!({}));
        let oils = serde_json::from_value(oils)
            .map_err(|e| Error::input(format!("oils: {}", Error::unread(&e))))?;
        let model = file
            .remove("model")
            .ok_or_else(|| Error::input("\"model\" is missing, such as \"pr\""))?;
        Ok(Simulation {
            name: said(&mut file, "name")?,
            about: said(&mut file, "about")?,
            plant: serde_json::from_value(file.into()).map_err(wrong)?,
            model: bind(&names, &oils, &model, compounds::find)?,
        })
    }

    pub fn run(&self) -> Result<History> {
        simulate(&*self.model, &self.plant)
    }

    /// What happened, with the simulation's name, all in SI.
    pub fn to_json(&self, history: &History) -> Value {
        let mut out = json!(history);
        out["name"] = json!(self.name);
        out["about"] = json!(self.about);
        if let Some(oils) = crate::oil::to_json(self.model.compounds()) {
            out["oils"] = oils;
        }
        out["doubtful"] = doubts(self.model.compounds());
        out
    }
}

/// The text `key`, which may be left out.
fn said(file: &mut Map<String, Value>, key: &str) -> Result<String> {
    match file.remove(key) {
        None => Ok(String::new()),
        Some(Value::String(text)) => Ok(text),
        Some(other) => Err(Error::input(format!(
            "\"{key}\" is {other}, and should be text"
        ))),
    }
}
