//! A person's own ChemSep files of pairs, for a flowsheet or a simulation.
//!
//! None of their values are in this crate: they go back to a published collection that nobody has said may be passed on.
//! Whoever has ChemSep has them in its folder `ipd`, one file per model: `nrtl.ipd`, `uniquac.ipd`, `wilson.ipd`,
//! `pr.ipd`, `srk.ipd`. After a line `[IPD]` such a file has settings (`Units=cal/mol`), comments behind `#`, and a line
//! per pair: two CAS numbers, the values, and where they are from.
//!
//! An activity model's values are energies `A` between unlike molecules: NRTL's `τ = A/(R T)`, UNIQUAC's
//! `ln τ = −A/(R T)`, and Wilson's `ln Λ₁₂ = ln(V₂/V₁) − A₁₂/(R T)` with the volumes of the liquids, here at 25 °C.

use crate::{Compound, Error, R, Result, T_REF, compounds};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// A flowsheet or simulation with the pairs filled in.
#[derive(Debug, Clone, PartialEq)]
pub struct Filled {
    /// The file's text: only its `model` is another.
    pub text: String,
    pub pairs: Vec<Found>,
    /// The pairs that ChemSep's file doesn't have, and that the flowsheet doesn't give either.
    pub missing: Vec<[String; 2]>,
    /// The pairs the flowsheet gives itself, which stay as they are.
    pub kept: Vec<[String; 2]>,
}

/// A pair that was filled in.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub of: [String; 2],
    /// What ChemSep's file says about it.
    pub source: String,
    /// How many lines the file has for the pair. The first one is taken.
    pub choices: usize,
}

/// How a model's values are written in ChemSep's files.
struct Layout {
    /// What a file for the model says it is.
    title: &'static str,
    file: &'static str,
    values: usize,
}

fn layout(kind: &str) -> Result<Layout> {
    let (title, file, values) = match kind {
        "nrtl" => ("NRTL", "nrtl.ipd", 3),
        "uniquac" => ("UNIQUAC", "uniquac.ipd", 2),
        "wilson" => ("Wilson", "wilson.ipd", 2),
        "pr" | "pr78" | "prsv2" => ("Peng-Robinson", "pr.ipd", 1),
        "srk" => ("Soave-Redlich-Kwong", "srk.ipd", 1),
        _ => {
            return Err(Error::input(format!(
                "ChemSep's files have pairs for nrtl, uniquac, wilson, pr and srk, not for the model \"{kind}\""
            )));
        }
    };
    Ok(Layout {
        title,
        file,
        values,
    })
}

struct Row<'a> {
    cas: [&'a str; 2],
    values: Vec<f64>,
    source: &'a str,
}

/// The file's pairs, with energies in J/mol.
fn rows<'a>(text: &'a str, layout: &Layout) -> Result<Vec<Row<'a>>> {
    let Some((head, body)) = text.split_once("[IPD]") else {
        return Err(Error::input(
            "it is not one of ChemSep's files of pairs: there is no line [IPD]",
        ));
    };
    let setting = |name: &str| {
        let mut settings = body.lines().filter_map(|l| l.split_once('='));
        settings
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
    };
    let about = format!("{head}{}", setting("Comment").unwrap_or_default()).to_lowercase();
    if !about.contains(&layout.title.to_lowercase()) {
        return Err(Error::input(format!(
            "it doesn't say that it is for {}: ChemSep's file for that is {}",
            layout.title, layout.file
        )));
    }
    let unit = if layout.values == 1 {
        1.0
    } else {
        match setting("Units").map(str::to_lowercase).as_deref() {
            Some("cal/mol") => 4.184,
            Some("j/mol") => 1.0,
            Some("k") => R,
            other => {
                return Err(Error::input(format!(
                    "its units are {}, not cal/mol, J/mol or K",
                    other.unwrap_or("not given")
                )));
            }
        }
    };
    let mut rows = Vec::new();
    for (at, line) in text.lines().enumerate().skip(head.lines().count()) {
        let line = line.trim();
        // Settings and comments; a pair starts with a CAS number.
        if !line.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let wrong = |what: &str| Error::input(format!("line {}: {what}: {line}", at + 1));
        let mut rest = line;
        let mut word = || {
            let (word, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            rest = after.trim_start();
            word
        };
        let cas = [word(), word()];
        if !cas.iter().all(|c| c.split('-').count() == 3) {
            return Err(wrong("the compounds are not given by CAS number"));
        }
        let mut values = Vec::new();
        for k in 0..layout.values {
            let value: f64 = word()
                .parse()
                .ok()
                .filter(|v: &f64| v.is_finite())
                .ok_or_else(|| wrong(&format!("it needs {} values", layout.values)))?;
            values.push(if k < 2 { value * unit } else { value });
        }
        rows.push(Row {
            cas,
            values,
            source: rest,
        });
    }
    if rows.is_empty() {
        return Err(Error::input("it has no pairs"));
    }
    Ok(rows)
}

/// The pair as a flowsheet writes it, for compounds in the order of the row.
fn pair(kind: &str, of: [&Compound; 2], v: &[f64]) -> Result<Value> {
    // To nine digits: the file's own five to eight, without the dust of a change of units.
    let tidy = |x: f64| format!("{x:.8e}").parse::<f64>().unwrap_or(x);
    let names = [&of[0].name, &of[1].name];
    Ok(match (kind, v) {
        ("nrtl", &[a12, a21, alpha]) => {
            json!({"of": names, "b12": tidy(a12), "b21": tidy(a21), "alpha": alpha})
        }
        ("uniquac", &[a12, a21]) => json!({"of": names, "b12": tidy(-a12), "b21": tidy(-a21)}),
        ("wilson", &[a12, a21]) => {
            let density = |c: &Compound| {
                let curve = c.liquid_density.as_ref().ok_or_else(|| Error::Missing {
                    compound: c.name.clone(),
                    what: "liquid density",
                })?;
                Ok::<_, Error>(curve.at(T_REF))
            };
            let ratio = tidy((density(of[0])? / density(of[1])?).ln());
            json!({"of": names, "a12": ratio, "a21": -ratio, "b12": tidy(-a12), "b21": tidy(-a21)})
        }
        (_, k) => json!({"of": names, "k": k[0]}),
    })
}

/// The name of ChemSep's file with the pairs of the model that a flowsheet or simulation asks for, such as `nrtl.ipd`.
pub fn file_for(flowsheet: &str) -> Result<&'static str> {
    Ok(layout(&Asked::read(flowsheet)?.kind)?.file)
}

#[derive(Deserialize)]
struct Top<'a> {
    compounds: Vec<String>,
    #[serde(default)]
    oils: BTreeMap<String, Value>,
    #[serde(borrow)]
    model: &'a RawValue,
}

/// What a flowsheet says about its model.
struct Asked<'a> {
    compounds: Vec<Compound>,
    model: &'a str,
    kind: String,
    options: Map<String, Value>,
    own: Vec<Value>,
}

impl<'a> Asked<'a> {
    fn read(text: &'a str) -> Result<Self> {
        let top: Top = serde_json::from_str(text).map_err(|e| Error::unread(&e))?;
        let wrong = || Error::input("\"model\" is a name, or an object with its \"kind\"");
        let mut options = match serde_json::from_str(top.model.get()) {
            Ok(Value::String(kind)) => Map::from_iter([("kind".to_string(), kind.into())]),
            Ok(Value::Object(options)) => options,
            _ => return Err(wrong()),
        };
        let kind = options.remove("kind");
        let kind = kind.as_ref().and_then(Value::as_str).ok_or_else(wrong)?;
        let own = match options.remove("pairs") {
            None => Vec::new(),
            Some(Value::Array(own)) => own,
            Some(_) => return Err(Error::input("\"pairs\" is a list")),
        };
        let names = top.compounds.iter().filter(|n| !top.oils.contains_key(*n));
        let named = names.map(|name| {
            let mut compound = compounds::find(name)?;
            compound.name.clone_from(name);
            Ok(compound)
        });
        Ok(Asked {
            compounds: named.collect::<Result<_>>()?,
            model: top.model.get(),
            kind: kind.to_string(),
            options,
            own,
        })
    }

    fn gives(&self, a: &str, b: &str) -> bool {
        self.own.iter().any(|p| {
            let of = [p["of"][0].as_str(), p["of"][1].as_str()];
            of == [Some(a), Some(b)] || of == [Some(b), Some(a)]
        })
    }
}

/// A flowsheet or a simulation with every pair of its compounds that `ipd`, the text of one of ChemSep's files, has
/// values for. They come before the built-in ones, and what the flowsheet says itself before them.
pub fn fill(flowsheet: &str, ipd: &str) -> Result<Filled> {
    let asked = Asked::read(flowsheet)?;
    let rows = rows(ipd, &layout(&asked.kind)?)?;
    let (mut pairs, mut missing, mut kept) = (Vec::new(), Vec::new(), Vec::new());
    let mut written = asked.own.clone();
    for (i, a) in asked.compounds.iter().enumerate() {
        for b in &asked.compounds[i + 1..] {
            let of = [a.name.clone(), b.name.clone()];
            if asked.gives(&a.name, &b.name) {
                kept.push(of);
                continue;
            }
            let (ab, ba) = (
                [a.cas.as_str(), b.cas.as_str()],
                [b.cas.as_str(), a.cas.as_str()],
            );
            let mut found = rows.iter().filter(|r| r.cas == ab || r.cas == ba);
            let Some(row) = found.next() else {
                missing.push(of);
                continue;
            };
            let order = if row.cas == ab { [a, b] } else { [b, a] };
            written.push(pair(&asked.kind, order, &row.values)?);
            pairs.push(Found {
                of,
                source: row.source.to_string(),
                choices: 1 + found.count(),
            });
        }
    }
    let mut model = format!("{{\"kind\": {}", Value::from(asked.kind.as_str()));
    for (key, value) in &asked.options {
        model += &format!(", {}: {value}", Value::from(key.as_str()));
    }
    let lines: Vec<String> = written.iter().map(|p| format!("\n    {p}")).collect();
    model += &format!(", \"pairs\": [{}\n  ]}}", lines.join(","));
    // `model` is a part of the text itself, so this is where it starts.
    let start = asked.model.as_ptr() as usize - flowsheet.as_ptr() as usize;
    let end = start + asked.model.len();
    Ok(Filled {
        text: format!("{}{model}{}", &flowsheet[..start], &flowsheet[end..]),
        pairs,
        missing,
        kept,
    })
}
