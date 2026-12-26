//! A plugin: where a workbook's table is, what each column means, which assumptions it makes. Plain data that a
//! person (or an agent) writes once per workbook layout and that the engine runs the same way everywhere.
use crate::parse::Kind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// The format tag every plugin carries.
pub const PLUGIN_FORMAT: &str = "sheetworks.plugin/1";

/// The largest Starlark script a plugin may carry.
pub const MAX_SCRIPT_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plugin {
    pub format: String,
    pub name: String,
    pub tables: Vec<Table>,
}

/// One table: a sheet, its header row, and the rows below it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    /// What a row is (`orders`, `products`); names the table in the output.
    pub entity: String,
    pub sheet: SheetMatch,
    pub header: HeaderMatch,
    /// The fields whose values, together, name a row. Every one must be a column.
    pub key: Vec<String>,
    /// Field name to the column it is read from.
    pub columns: BTreeMap<String, Column>,
    /// Rows to leave out, after parsing: any condition that holds skips the row.
    #[serde(default)]
    pub skip_rows: Vec<Cond>,
    /// Assumptions, each shown in a column of its own that a person can overrule.
    #[serde(default)]
    pub knobs: Vec<Knob>,
    /// Columns the engine fills from outside (a program's or an agent's choice); a value a person types there is a pin.
    #[serde(default)]
    pub results: Vec<ResultColumn>,
    /// Optional Starlark: `def transform(row)` gets the row's fields and returns a dict of fields to add or
    /// replace (or `None`).
    #[serde(default)]
    pub script: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetMatch {
    /// Sheet names, compared without case and outer spaces; the first sheet that matches any is used.
    #[serde(default)]
    pub name_any: Vec<String>,
    /// A regular expression a sheet name must match, when no listed name does.
    #[serde(default)]
    pub name_matches: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeaderMatch {
    /// Header texts the header row must all hold (without case and outer spaces).
    pub row_contains: Vec<String>,
    /// How many rows from the top to look in.
    #[serde(default = "default_within")]
    pub within_rows: usize,
}

fn default_within() -> usize {
    20
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    /// Header texts this column may have; the first found is used.
    pub header_any: Vec<String>,
    #[serde(default)]
    pub parse: Kind,
    /// A required column that is missing stops the table; an optional one reads as empty.
    #[serde(default = "yes")]
    pub required: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Knob {
    pub field: String,
    /// The column header: the same words the web app shows beside the fact.
    pub label: String,
    #[serde(default)]
    pub parse: Kind,
    pub rule: Rule,
    /// The assumption in plain words, shown with every guessed value.
    pub assumption: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(rename = "if")]
    pub cond: Cond,
    pub then: Value,
    #[serde(rename = "else")]
    pub otherwise: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultColumn {
    pub field: String,
    pub label: String,
    #[serde(default)]
    pub parse: Kind,
}

/// A test on a row's parsed fields. Exactly one of `is`, `equals`, `one_of`, `matches` (each with `field`), or
/// one of `all`, `any`, `not`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cond {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is: Option<Is>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub one_of: Option<Vec<Value>>,
    /// A regular expression the field's text must match (Rust `regex`: linear time).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matches: Option<Pattern>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all: Option<Vec<Cond>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub any: Option<Vec<Cond>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not: Option<Box<Cond>>,
}

/// A condition's regular expression, compiled the first time a row is tested and kept for the rest. In JSON it is
/// the expression's text.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Pattern {
    source: String,
    compiled: OnceLock<Option<regex::Regex>>,
}

impl Pattern {
    fn is_match(&self, text: &str) -> bool {
        self.compiled
            .get_or_init(|| regex::Regex::new(&self.source).ok())
            .as_ref()
            .is_some_and(|re| re.is_match(text))
    }
}

impl From<String> for Pattern {
    fn from(source: String) -> Pattern {
        Pattern {
            source,
            compiled: OnceLock::new(),
        }
    }
}

impl From<Pattern> for String {
    fn from(pattern: Pattern) -> String {
        pattern.source
    }
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Pattern) -> bool {
        self.source == other.source
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    Blank,
    NotBlank,
}

impl Plugin {
    /// Read and check a plugin. Every problem found is reported, not only the first.
    pub fn from_json(json: &str) -> Result<Plugin, String> {
        let plugin: Plugin = serde_json::from_str(json).map_err(|e| format!("plugin: {e}"))?;
        let problems = plugin.check();
        if problems.is_empty() {
            Ok(plugin)
        } else {
            Err(format!("plugin: {}", problems.join("; ")))
        }
    }

    /// What is wrong with the plugin, in words; empty when nothing is.
    pub fn check(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.format != PLUGIN_FORMAT {
            out.push(format!(
                "format {:?}, expected {PLUGIN_FORMAT:?}",
                self.format
            ));
        }
        if self.tables.is_empty() {
            out.push("no tables".into());
        }
        let mut entities = BTreeSet::new();
        for t in &self.tables {
            let e = &t.entity;
            if !entities.insert(e) {
                out.push(format!("{e}: entity named twice"));
            }
            if t.sheet.name_any.is_empty() && t.sheet.name_matches.is_none() {
                out.push(format!("{e}: sheet needs name_any or name_matches"));
            }
            if let Some(re) = &t.sheet.name_matches
                && let Err(err) = regex::Regex::new(re)
            {
                out.push(format!("{e}: sheet.name_matches: {err}"));
            }
            if t.header.row_contains.is_empty() {
                out.push(format!("{e}: header.row_contains is empty"));
            }
            if t.key.is_empty() {
                out.push(format!("{e}: key is empty"));
            }
            for k in &t.key {
                match t.columns.get(k) {
                    None => out.push(format!("{e}: key field {k:?} is not a column")),
                    Some(c) if !c.required => {
                        out.push(format!("{e}: key field {k:?} must be required"))
                    }
                    Some(_) => {}
                }
            }
            let mut fields: BTreeSet<&str> = t.columns.keys().map(String::as_str).collect();
            let mut labels = BTreeSet::new();
            for (f, c) in &t.columns {
                if c.header_any.is_empty() {
                    out.push(format!("{e}.{f}: header_any is empty"));
                }
            }
            for (field, label) in t
                .knobs
                .iter()
                .map(|k| (&k.field, &k.label))
                .chain(t.results.iter().map(|r| (&r.field, &r.label)))
            {
                if !fields.insert(field) {
                    out.push(format!("{e}.{field}: field defined twice"));
                }
                if !labels.insert(label.trim().to_lowercase()) {
                    out.push(format!("{e}: label {label:?} used twice"));
                }
            }
            // A script may add fields, so with one, conditions may name fields the plugin does not list.
            let known = t.script.is_none().then_some(&fields);
            for k in &t.knobs {
                k.rule
                    .cond
                    .check(&format!("{e}.{}", k.field), known, &mut out);
            }
            for (i, c) in t.skip_rows.iter().enumerate() {
                c.check(&format!("{e}.skip_rows[{i}]"), known, &mut out);
            }
            if let Some(s) = &t.script
                && s.len() > MAX_SCRIPT_BYTES
            {
                out.push(format!("{e}: script is over {MAX_SCRIPT_BYTES} bytes"));
            }
        }
        out
    }
}

impl Cond {
    fn check(&self, at: &str, fields: Option<&BTreeSet<&str>>, out: &mut Vec<String>) {
        let leaf = [
            self.is.is_some(),
            self.equals.is_some(),
            self.one_of.is_some(),
            self.matches.is_some(),
        ];
        let branch = [self.all.is_some(), self.any.is_some(), self.not.is_some()];
        let n = leaf.iter().chain(&branch).filter(|&&b| b).count();
        if n != 1 {
            out.push(format!(
                "{at}: a condition needs exactly one test, found {n}"
            ));
            return;
        }
        if leaf.iter().any(|&b| b) {
            match &self.field {
                None => out.push(format!("{at}: condition needs a field")),
                Some(f) if fields.is_some_and(|fs| !fs.contains(f.as_str())) => {
                    out.push(format!("{at}: unknown field {f:?}"))
                }
                Some(_) => {}
            }
        } else if self.field.is_some() {
            out.push(format!("{at}: all, any and not take no field"));
        }
        if let Some(re) = &self.matches
            && let Err(err) = regex::Regex::new(&re.source)
        {
            out.push(format!("{at}: matches: {err}"));
        }
        for c in self.all.iter().chain(&self.any).flatten() {
            c.check(at, fields, out);
        }
        if let Some(c) = &self.not {
            c.check(at, fields, out);
        }
    }

    /// Whether the condition holds for a row's fields. Blank is a missing field, `null` or empty text.
    pub fn holds(&self, row: &BTreeMap<String, Value>) -> bool {
        let value = self
            .field
            .as_ref()
            .and_then(|f| row.get(f))
            .unwrap_or(&Value::Null);
        let blank = match value {
            Value::Null => true,
            Value::String(s) => s.trim().is_empty(),
            _ => false,
        };
        if let Some(is) = self.is {
            return (is == Is::Blank) == blank;
        }
        if let Some(v) = &self.equals {
            return same(value, v);
        }
        if let Some(vs) = &self.one_of {
            return vs.iter().any(|v| same(value, v));
        }
        if let Some(re) = &self.matches {
            let text = match value {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            return re.is_match(&text);
        }
        if let Some(cs) = &self.all {
            return cs.iter().all(|c| c.holds(row));
        }
        if let Some(cs) = &self.any {
            return cs.iter().any(|c| c.holds(row));
        }
        self.not.as_ref().is_some_and(|c| !c.holds(row))
    }
}

/// Text compares without case and outer spaces; everything else exactly.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x.trim().eq_ignore_ascii_case(y.trim()),
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_plugin_reports_every_problem() {
        let bad = json!({
            "format": "sheetworks.plugin/1", "name": "x",
            "tables": [{
                "entity": "orders", "sheet": {}, "header": {"row_contains": []}, "key": ["sku"],
                "columns": {"bin": {"header_any": ["Bin"]}},
                "knobs": [{"field": "bin", "label": "Knob", "rule": {"if": {"field": "nope", "is": "blank"}, "then": 1, "else": 2}, "assumption": "a"}],
                "skip_rows": [{"field": "bin", "is": "blank", "equals": "x"}]
            }]
        });
        let err = Plugin::from_json(&bad.to_string()).unwrap_err();
        for needle in [
            "name_any",
            "row_contains",
            "key field \"sku\"",
            "defined twice",
            "unknown field \"nope\"",
            "exactly one test",
        ] {
            assert!(err.contains(needle), "{needle} missing from {err}");
        }
    }

    #[test]
    fn conditions() {
        let row: BTreeMap<String, Value> = [
            ("bin".to_string(), json!(" ")),
            ("cap".to_string(), json!(30)),
        ]
        .into();
        let c = |v: Value| serde_json::from_value::<Cond>(v).unwrap();
        assert!(c(json!({"field": "bin", "is": "blank"})).holds(&row));
        assert!(c(json!({"field": "missing", "is": "blank"})).holds(&row));
        assert!(c(json!({"field": "cap", "equals": 30.0})).holds(&row));
        assert!(c(json!({"any": [{"field": "cap", "one_of": [10, 30]}, {"field": "bin", "is": "not_blank"}]})).holds(&row));
        assert!(c(json!({"not": {"field": "bin", "matches": "^LAB"}})).holds(&row));

        // One condition tests many rows, and is written back as the text it was read from.
        let lab = json!({"field": "bin", "matches": "^LAB"});
        let cond = c(lab.clone());
        for (bin, holds) in [("LAB 1", true), ("Store", false), ("LAB 2", true)] {
            let row = [("bin".to_string(), json!(bin))].into();
            assert_eq!(cond.holds(&row), holds, "{bin}");
        }
        assert_eq!(serde_json::to_value(&cond).unwrap(), lab);
    }
}
