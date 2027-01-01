//! Results as JSON: what is printed and saved, and what the paths of an expression lead into.

use super::solve::Solution;
use super::{Flowsheet, file};
use crate::compounds::doubts;
use crate::expression::Path;
use crate::models::molar_mass;
use crate::suggest::suggest;
use crate::{Error, Kind, Model, Outcome, Result, Stream};
use serde_json::{Map, Value, json};

type Object = Map<String, Value>;

fn by_compound(model: &dyn Model, values: impl Iterator<Item = f64>) -> Value {
    let names = model.compounds().iter().map(|c| c.name.clone());
    names
        .zip(values.map(Value::from))
        .collect::<Object>()
        .into()
}

/// Everything about a stream, in SI: the paths after `streams.<name>`.
pub(super) fn stream(model: &dyn Model, s: &Stream) -> Object {
    let state = &s.state;
    let phases: Vec<Value> = state
        .phases
        .iter()
        .map(|p| {
            json!({
                "kind": match p.kind {
                    Kind::Vapor => "vapor",
                    Kind::Liquid => "liquid",
                    Kind::Solid => "solid",
                },
                "fraction": p.fraction,
                "h": p.h,
                "s": p.s,
                "density": molar_mass(model.compounds(), &p.x) / p.v,
                "x": by_compound(model, p.x.iter().copied()),
            })
        })
        .collect();
    let values = [
        ("t", s.t().into()),
        ("p", s.p().into()),
        ("flow", s.flow.into()),
        ("mass_flow", s.mass_flow(model).into()),
        ("vapor_fraction", state.vapor_fraction().into()),
        ("h", state.h().into()),
        ("s", state.s().into()),
        (
            "density",
            (molar_mass(model.compounds(), s.z()) / state.v()).into(),
        ),
        ("z", by_compound(model, s.z().iter().copied())),
        ("flows", by_compound(model, s.moles())),
        ("phases", phases.into()),
    ];
    values.map(|(k, v)| (k.to_owned(), v)).into_iter().collect()
}

/// Everything about a unit, in SI: the paths after `units.<name>`.
pub(super) fn unit(outcome: &Outcome) -> Object {
    let mut object = outcome.report.clone();
    object.insert("heat".into(), outcome.heat.into());
    object.insert("work".into(), outcome.work.into());
    object
}

/// The number that `names` lead to inside `value`.
pub(super) fn number(path: &Path, value: &Value, names: &[String]) -> Result<f64> {
    let mut at = value;
    for name in names {
        at = file::inside(at, name).ok_or_else(|| {
            let known: Vec<&str> = at
                .as_object()
                .map(|o| o.keys().map(String::as_str).collect())
                .unwrap_or_default();
            let has = if known.is_empty() {
                String::new()
            } else {
                format!("; there is {}", known.join(", "))
            };
            Error::input(format!(
                "{path}: there is no \"{name}\"{}{has}",
                suggest(name, known.iter().copied())
            ))
        })?;
    }
    at.as_f64()
        .ok_or_else(|| Error::input(format!("{path} is not a number")))
}

impl Flowsheet {
    /// Where a stream comes from and goes to.
    fn ends(&self, line: usize) -> (Value, Value) {
        let line = &self.shape.lines[line];
        let unit = |node: usize| match &self.nodes[node] {
            n if n.kind.is_some() => Value::from(n.name.clone()),
            _ => Value::Null,
        };
        (unit(line.from.0), line.to.map_or(Value::Null, unit))
    }
}

impl Solution {
    /// The whole solution, in SI: `streams` and `units` by name, `specs`, `loops`, `balance` and
    /// `certificate`. An expression's
    /// paths lead into `streams` and `units`.
    pub fn to_json(&self) -> Value {
        let sheet = &self.sheet;
        let shape = &*sheet.shape;
        let mut streams = Object::new();
        for (i, line) in shape.lines.iter().enumerate() {
            let (node, port) = line.from;
            let mut object = stream(&*sheet.model, &self.outcomes[node].outlets[port]);
            let (from, to) = sheet.ends(i);
            object.insert("from".into(), from);
            object.insert("to".into(), to);
            streams.insert(line.name.clone(), object.into());
        }
        let mut units = Object::new();
        for (node, outcome) in sheet.nodes.iter().zip(&self.outcomes) {
            if let Some(kind) = &node.kind {
                let mut object = unit(outcome);
                object.insert("kind".into(), kind.clone().into());
                units.insert(node.name.clone(), object.into());
            }
        }
        let specs: Vec<Value> = shape
            .specs
            .iter()
            .zip(&self.varied)
            .map(|(spec, value)| {
                json!({
                    "vary": spec.vary.to_string(),
                    "value": value.to_string(),
                    "until": spec.until.to_string(),
                    "equals": spec.equals,
                })
            })
            .collect();
        let loops: Vec<Value> = self
            .loops
            .iter()
            .map(|l| {
                json!({"units": l.units, "guessed": l.guessed, "passes": l.passes, "errors": l.errors})
            })
            .collect();
        let mut out = json!({
            "name": sheet.name,
            "model": sheet.model.name(),
            "doubtful": doubts(sheet.model.compounds()),
            "order": {
                "streams": sheet.streams().collect::<Vec<_>>(),
                "units": sheet.units().collect::<Vec<_>>(),
            },
            "streams": streams,
            "units": units,
            "specs": specs,
            "loops": loops,
            "balance": {"mass": self.mass_error, "energy": self.energy_error},
            "certificate": self.certificate(),
        });
        if let Some(oils) = crate::oil::to_json(sheet.model.compounds()) {
            out["oils"] = oils;
        }
        if !sheet.about.is_empty() {
            out["about"] = sheet.about.clone().into();
        }
        out
    }
}
