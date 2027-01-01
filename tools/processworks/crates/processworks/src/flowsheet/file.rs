//! What a flowsheet file says, read strictly: an unknown key, a name used twice or a composition that doesn't add up
//! is an error that says where.

use crate::expression::{Expression, Path};
use crate::models::molar_mass;
use crate::oil::{self, Oil};
use crate::quantity::{
    MassFlow, MolarEnergy, MolarFlow, Power, Pressure, Temperature, split as split_unit,
};
use crate::suggest::suggest;
use crate::{Compound, Error, Model, Result, Stream, flash, models, salts};
use serde::de::{Error as _, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct File {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub about: String,
    pub compounds: Vec<String>,
    #[serde(default)]
    pub oils: BTreeMap<String, Oil>,
    model: Strict,
    pub feeds: Named,
    #[serde(default)]
    pub units: Named,
    #[serde(default)]
    pub specs: Vec<SpecText>,
    /// What to start recycles from, by stream, written like feeds.
    #[serde(default)]
    pub guesses: Named,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "a specification: an object")]
pub(super) struct SpecText {
    pub vary: String,
    from: Strict,
    to: Strict,
    pub until: String,
    equals: Strict,
}

impl File {
    pub fn read(text: &str) -> Result<Self> {
        if !text.trim_start().starts_with('{') {
            return Err(Error::input(
                "a flowsheet is a JSON object: {\"compounds\": ...}",
            ));
        }
        serde_json::from_str(text).map_err(|e| Error::unread(&e))
    }

    pub fn model(&self) -> &Value {
        &self.model.0
    }
}

/// The property model that a file's `compounds`, `oils` and `model` ask for.
pub(crate) fn bind(
    names: &[String],
    oils: &BTreeMap<String, Oil>,
    model: &Value,
    find: fn(&str) -> Result<Compound>,
) -> Result<Arc<dyn Model>> {
    let mut found: Vec<Compound> = Vec::new();
    if let Some(oil) = oils.keys().find(|oil| !names.contains(oil)) {
        return Err(Error::input(format!(
            "oils: \"{oil}\" is not in the list of compounds"
        )));
    }
    for name in names {
        check_name(name)?;
        if let Some(oil) = oils.get(name) {
            for cut in oil.cut(name)? {
                if found.iter().any(|c| c.name == cut.name) {
                    return Err(Error::input(format!(
                        "compounds: two called \"{}\"",
                        cut.name
                    )));
                }
                found.push(cut);
            }
            continue;
        }
        let mut compound = salts::or_salt(name, find(name))?;
        if let Some(same) = found
            .iter()
            .find(|c| c.name == *name || (!c.cas.is_empty() && c.cas == compound.cas))
        {
            return Err(Error::input(format!(
                "compounds: \"{}\" and \"{name}\" are the same",
                same.name
            )));
        }
        // From here on it goes by the name the file gives it.
        compound.name.clone_from(name);
        found.push(compound);
    }
    match model {
        Value::String(kind) => models::build(kind, found, Map::new()),
        Value::Object(object) => {
            let mut options = object.clone();
            let kind =
                take_text(&mut options, "kind").map_err(|e| Error::input(format!("model: {e}")))?;
            models::build(&kind, found, options)
        }
        _ => Err(Error::input(
            "model: expected a name such as \"pr\" or an object with a \"kind\"",
        )),
    }
}

/// A JSON value in which no key comes twice (plain `serde_json` would silently keep the last).
pub(crate) struct Strict(pub(crate) Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        d.deserialize_any(AnyValue).map(Strict)
    }
}

struct AnyValue;

impl<'de> Visitor<'de> for AnyValue {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_unit<E>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, b: bool) -> std::result::Result<Value, E> {
        Ok(b.into())
    }
    fn visit_i64<E>(self, x: i64) -> std::result::Result<Value, E> {
        Ok(x.into())
    }
    fn visit_u64<E>(self, x: u64) -> std::result::Result<Value, E> {
        Ok(x.into())
    }
    fn visit_f64<E>(self, x: f64) -> std::result::Result<Value, E> {
        Ok(x.into())
    }
    fn visit_str<E>(self, text: &str) -> std::result::Result<Value, E> {
        Ok(text.into())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(Strict(value)) = seq.next_element()? {
            values.push(value);
        }
        Ok(values.into())
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<Value, A::Error> {
        Ok(Value::Object(entries(map)?.into_iter().collect()))
    }
}

/// Things by name, in the order of the file.
#[derive(Default)]
pub(super) struct Named(pub Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Named {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = Vec<(String, Value)>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object of names and what they are")
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                entries(map)
            }
        }
        d.deserialize_map(Entries).map(Named)
    }
}

fn entries<'de, A: MapAccess<'de>>(
    mut map: A,
) -> std::result::Result<Vec<(String, Value)>, A::Error> {
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    while let Some((name, Strict(value))) = map.next_entry::<String, Strict>()? {
        check_name(&name).map_err(A::Error::custom)?;
        if !seen.insert(name.clone()) {
            return Err(A::Error::custom(format!("\"{name}\" is there twice")));
        }
        entries.push((name, value));
    }
    Ok(entries)
}

/// Names go into paths, where a quote ends them.
pub(super) fn check_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || name.contains(|c: char| c == '"' || c.is_control()) {
        return Err(Error::input(format!(
            "{name:?} is not a name: it needs a letter or more, and no double quotes"
        )));
    }
    Ok(())
}

/// Take the text `key` out of `object`.
pub(super) fn take_text(object: &mut Map<String, Value>, key: &str) -> Result<String> {
    match object.remove(key) {
        Some(Value::String(text)) => Ok(text),
        Some(other) => Err(Error::input(format!(
            "\"{key}\" is {other}, and should be text"
        ))),
        None => Err(Error::input(format!("\"{key}\" is missing"))),
    }
}

/// Take the list of stream names `key` out of `object`.
pub(super) fn take_streams(object: &mut Map<String, Value>, key: &str) -> Result<Vec<String>> {
    let value = object
        .remove(key)
        .ok_or_else(|| Error::input(format!("\"{key}\" is missing: a list of stream names")))?;
    let names: Vec<String> = serde_json::from_value(value)
        .map_err(|_| Error::input(format!("\"{key}\" should be a list of stream names")))?;
    names.iter().try_for_each(|name| check_name(name))?;
    Ok(names)
}

/// A number with the unit it was written in, which only the place it is used in can turn into SI. Settings are varied
/// in their own unit.
#[derive(Debug, Clone, PartialEq)]
pub struct Amount {
    pub value: f64,
    pub unit: String,
}

impl Amount {
    /// Read `"80 C"`, or a bare number.
    pub fn parse(text: &str) -> Result<Self> {
        let (value, unit) = split_unit(text)
            .ok_or_else(|| Error::input(format!("\"{text}\" does not start with a number")))?;
        Ok(Amount {
            value,
            unit: unit.to_owned(),
        })
    }

    fn read(value: &Value) -> Result<Self> {
        match value {
            Value::Number(x) => Ok(Amount {
                value: x.as_f64().unwrap_or(f64::NAN),
                unit: String::new(),
            }),
            Value::String(text) => Amount::parse(text),
            other => Err(Error::input(format!("{other} is not a number"))),
        }
    }

    /// Another number in the same unit.
    pub fn with(&self, value: f64) -> Self {
        Amount {
            value,
            unit: self.unit.clone(),
        }
    }

    pub(crate) fn same_unit(&self, other: &Amount, what: &Path) -> Result<()> {
        if self.unit == other.unit {
            return Ok(());
        }
        Err(Error::input(format!(
            "{what}: \"{self}\" and \"{other}\" have to be written in the same unit"
        )))
    }

    fn to_value(&self) -> Value {
        if self.unit.is_empty() {
            self.value.into()
        } else {
            self.to_string().into()
        }
    }
}

impl fmt::Display for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Every digit, so that reading it back gives the same number.
        if self.value == 0.0 || (1e-4..1e15).contains(&self.value.abs()) {
            write!(f, "{}", self.value)?;
        } else {
            write!(f, "{:e}", self.value)?;
        }
        if !self.unit.is_empty() {
            write!(f, " {}", self.unit)?;
        }
        Ok(())
    }
}

/// The number at `names` inside `settings`.
pub(super) fn amount(settings: &Value, names: &[String]) -> Result<Amount> {
    let mut at = settings;
    for name in names {
        at = inside(at, name).ok_or_else(|| no_setting(at, name))?;
    }
    Amount::read(at)
}

/// Put `amount` where [`amount`] would read it.
pub(super) fn set(settings: &mut Value, names: &[String], amount: &Amount) -> Result<()> {
    let mut at = settings;
    for name in names {
        if inside(at, name).is_none() {
            return Err(no_setting(at, name));
        }
        at = match at {
            Value::Array(items) => &mut items[name.parse::<usize>().unwrap_or(0)],
            other => &mut other[name.as_str()],
        };
    }
    Amount::read(at)?;
    *at = amount.to_value();
    Ok(())
}

/// What `name` (a key, or a place counted from 0) leads to in `value`.
pub(super) fn inside<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(name),
        Value::Array(items) => name.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    }
}

fn no_setting(at: &Value, name: &str) -> Error {
    let known: Vec<&str> = at
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    Error::input(format!(
        "the file gives no \"{name}\" there to change{}",
        suggest(name, known)
    ))
}

/// A design specification: one number in the file is changed until a result comes out as asked.
#[derive(Debug, Clone)]
pub(super) struct Spec {
    pub vary: Path,
    /// Between these, in the same unit.
    pub from: Amount,
    pub to: Amount,
    pub until: Expression,
    /// SI, as results are.
    pub equals: f64,
}

impl Spec {
    pub fn read(text: &SpecText) -> Result<Self> {
        let vary = Path::parse(&text.vary)?;
        let (from, to) = (Amount::read(&text.from.0)?, Amount::read(&text.to.0)?);
        from.same_unit(&to, &vary)?;
        if from.value >= to.value {
            return Err(Error::input(format!(
                "{vary}: from {from} to {to} leaves no room; \"from\" is the lower end"
            )));
        }
        let until = Expression::parse(&text.until)?;
        Ok(Spec {
            equals: target(&text.equals.0, &until)?,
            vary,
            from,
            to,
            until,
        })
    }

    /// How far along the way `value` is, kept between 0 and 1.
    pub fn share(&self, value: f64) -> f64 {
        let (a, b) = (self.from.value, self.to.value);
        ((value - a) / (b - a)).clamp(0.0, 1.0)
    }

    /// The setting a share `u` (0 to 1) of the way along.
    pub fn at(&self, u: f64) -> Amount {
        let (a, b) = (self.from.value, self.to.value);
        self.from.with(if u >= 1.0 { b } else { a + u * (b - a) })
    }
}

/// What a result should come to, in SI. A unit is understood where the result's name says what it is.
fn target(value: &Value, until: &Expression) -> Result<f64> {
    let Value::String(text) = value else {
        return Ok(Amount::read(value)?.value);
    };
    let names = until.as_path().map(Path::names).unwrap_or_default();
    let last = names.last().map_or("", String::as_str);
    let before = names.iter().rev().nth(1).map_or("", String::as_str);
    match last {
        "t" => Temperature::parse(text).map(|x| x.0),
        "p" => Pressure::parse(text).map(|x| x.0),
        "mass_flow" => MassFlow::parse(text).map(|x| x.0),
        "h" => MolarEnergy::parse(text).map(|x| x.0),
        "heat" | "work" => Power::parse(text).map(|x| x.0),
        _ if last.ends_with("_w") => Power::parse(text).map(|x| x.0),
        _ if last.ends_with("_pa") => Pressure::parse(text).map(|x| x.0),
        _ if last == "flow" || before == "flows" => MolarFlow::parse(text).map(|x| x.0),
        _ if let Some((share, "%")) = split_unit(text) => Ok(share / 100.0),
        _ => Err(Error::input(format!(
            "\"{text}\": give a plain number here, in SI: no units are read for \"{until}\""
        ))),
    }
}

#[derive(Deserialize)]
#[serde(
    deny_unknown_fields,
    rename_all = "kebab-case",
    expecting = "a feed: an object"
)]
struct FeedText {
    t: Option<Temperature>,
    p: Option<Pressure>,
    vapor_fraction: Option<f64>,
    h: Option<MolarEnergy>,
    flow: Value,
    composition: Option<BTreeMap<String, Share>>,
    mass_composition: Option<BTreeMap<String, Share>>,
}

#[derive(Deserialize)]
#[serde(untagged, expecting = "a fraction, or \"rest\" for what is left")]
enum Share {
    Fraction(f64),
    Rest(String),
}

/// The stream a feed's `settings` describe.
pub(super) fn feed(model: &dyn Model, settings: &Value) -> Result<Stream> {
    let feed = FeedText::deserialize(settings).map_err(|e| Error::unread(&e))?;
    let compounds = model.compounds();
    let mut z = match (&feed.composition, &feed.mass_composition) {
        (Some(_), Some(_)) => {
            return Err(Error::input(
                "give \"composition\" or \"mass-composition\", not both",
            ));
        }
        (Some(by), None) => shares(model, by, false)?,
        (None, Some(by)) => shares(model, by, true)?,
        (None, None) if compounds.len() == 1 => vec![1.0],
        (None, None) => return Err(Error::input("\"composition\" is missing")),
    };
    if feed.mass_composition.is_some() {
        z.iter_mut()
            .zip(compounds)
            .for_each(|(z, c)| *z /= c.molar_mass);
        let sum: f64 = z.iter().sum();
        z.iter_mut().for_each(|z| *z /= sum);
    }
    let flow = match &feed.flow {
        Value::String(text) => match (MolarFlow::parse(text), MassFlow::parse(text)) {
            (Ok(molar), _) => molar.0,
            (_, Ok(mass)) => mass.0 / molar_mass(compounds, &z),
            (Err(a), Err(b)) => return Err(Error::input(format!("flow: {a}; or {b}"))),
        },
        other => Amount::read(other)?.value,
    };
    if !(flow.is_finite() && flow >= 0.0) {
        return Err(Error::input(format!("a flow of {flow} mol/s")));
    }
    let state = match (feed.t, feed.p, feed.vapor_fraction, feed.h) {
        (Some(t), Some(p), None, None) => flash::tp(model, t.0, p.0, &z)?,
        (None, Some(p), Some(v), None) => flash::pv(model, p.0, v, &z)?,
        (Some(t), None, Some(v), None) => flash::tv(model, t.0, v, &z)?,
        (None, Some(p), None, Some(h)) => flash::ph(model, p.0, h.0, &z)?,
        _ => {
            return Err(Error::input(
                "its state takes exactly two of: \"t\" and \"p\", \"p\" and \"vapor-fraction\", \"t\" and \
                 \"vapor-fraction\", or \"p\" and \"h\"",
            ));
        }
    };
    Ok(Stream { flow, state })
}

/// Fractions, of the moles or of the mass, in the order of the model's compounds.
fn shares(model: &dyn Model, by: &BTreeMap<String, Share>, by_mass: bool) -> Result<Vec<f64>> {
    let names = || model.compounds().iter().map(|c| c.name.as_str());
    let mut z = vec![0.0; model.compounds().len()];
    let mut rest = None;
    for (name, share) in by {
        let meant = oil::meant(model.compounds(), name, by_mass);
        if meant.is_empty() {
            return Err(Error::input(format!(
                "composition: \"{name}\" is not one of the compounds{}",
                suggest(name, names())
            )));
        }
        let give = |z: &mut [f64], x: f64| meant.iter().for_each(|(i, part)| z[*i] += x * part);
        match share {
            Share::Fraction(x) if (0.0..=1.0).contains(x) => give(&mut z, *x),
            Share::Fraction(x) => {
                return Err(Error::input(format!("composition: a fraction of {x}")));
            }
            Share::Rest(word) if word == "rest" && rest.is_none() => rest = Some(meant),
            Share::Rest(word) => {
                return Err(Error::input(format!(
                    "composition: \"{word}\" for {name}: give a fraction, or \"rest\" for one compound"
                )));
            }
        }
    }
    let sum: f64 = z.iter().sum();
    if let Some(meant) = rest {
        if sum > 1.0 + 1e-9 {
            return Err(Error::input(format!(
                "composition: the others add up to {sum}, so there is no rest"
            )));
        }
        let left = (1.0 - sum).max(0.0);
        meant.iter().for_each(|(i, part)| z[*i] += left * part);
    } else if (sum - 1.0).abs() > 2e-3 {
        // Thirds written with three digits pass; a forgotten compound doesn't.
        return Err(Error::input(format!(
            "composition: the fractions add up to {sum}, not 1"
        )));
    }
    let sum: f64 = z.iter().sum();
    z.iter_mut().for_each(|z| *z /= sum);
    Ok(z)
}
