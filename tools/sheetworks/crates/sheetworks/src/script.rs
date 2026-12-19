//! Starlark for what a mapping cannot say. A script defines `transform(row)`: it gets a dict of the row's parsed
//! fields and returns a dict of fields to add or replace, or `None`.
//!
//! Starlark has no files, network, clock or randomness, no `load` here, no `while` and no recursion, so a script
//! is a pure function of its rows. It has no step limit of its own: a loop over `range(10**9)` runs for a long
//! time, so whoever runs untrusted scripts runs them where they can be stopped (a Web Worker, a worker task).
use serde_json::{Map, Value};
use starlark::environment::{GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};

/// The most rows one call transforms.
pub const MAX_ROWS: usize = 200_000;

/// Run `transform` over every row. Returns one entry per row: the fields it returned (empty for `None`).
pub fn transform(
    script: &str,
    rows: &[Map<String, Value>],
) -> Result<Vec<Map<String, Value>>, String> {
    if rows.len() > MAX_ROWS {
        return Err(format!(
            "script: {} rows, at most {MAX_ROWS} in one call",
            rows.len()
        ));
    }
    let rows_json = serde_json::to_string(rows).map_err(|e| format!("script: {e}"))?;
    let program =
        format!("{script}\n\njson.encode([transform(r) for r in json.decode(sheetworks_rows)])\n");
    let dialect = Dialect {
        enable_load: false,
        ..Dialect::Standard
    };
    let ast =
        AstModule::parse("plugin.star", program, &dialect).map_err(|e| format!("script: {e}"))?;
    let globals = GlobalsBuilder::extended_by(&[LibraryExtension::Json]).build();
    let out = Module::with_temp_heap(|module| -> Result<String, String> {
        module.set("sheetworks_rows", module.heap().alloc(rows_json.as_str()));
        let mut eval = Evaluator::new(&module);
        let out = eval
            .eval_module(ast, &globals)
            .map_err(|e| format!("script: {e}"))?;
        out.unpack_str()
            .map(str::to_string)
            .ok_or_else(|| "script: no output".to_string())
    })?;
    let values: Vec<Value> = serde_json::from_str(&out).map_err(|e| format!("script: {e}"))?;
    values
        .into_iter()
        .enumerate()
        .map(|(i, v)| match v {
            Value::Object(m) => Ok(m),
            Value::Null => Ok(Map::new()),
            other => Err(format!(
                "script: transform returned {other} for row {i}, expected a dict or None"
            )),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows(v: Value) -> Vec<Map<String, Value>> {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn transforms_rows() {
        let script = r#"
def transform(row):
    loc = row.get("location") or ""
    if loc == "":
        return None
    return {"building": loc.split(" ")[0], "online": loc.upper().startswith("ONLINE")}
"#;
        let out = transform(
            script,
            &rows(json!([{"location": "Hall A"}, {"location": ""}, {"location": "ONLINE TBA"}])),
        )
        .unwrap();
        assert_eq!(
            out[0],
            rows(json!([{"building": "Hall", "online": false}]))[0]
        );
        assert!(out[1].is_empty());
        assert_eq!(out[2]["online"], json!(true));
    }

    #[test]
    fn same_rows_same_output() {
        let script =
            "def transform(row):\n    return {\"k\": sorted(row.keys()), \"n\": len(row)}\n";
        let r = rows(json!([{"b": 1, "a": 2}, {"c": 3}]));
        assert_eq!(
            transform(script, &r).unwrap(),
            transform(script, &r).unwrap()
        );
    }

    #[test]
    fn no_way_out() {
        for script in [
            "def transform(row):\n    return open('/etc/passwd')\n",
            "load('x.star', 'y')\ndef transform(row):\n    return None\n",
            "def transform(row):\n    return transform(row)\n",
        ] {
            assert!(transform(script, &rows(json!([{}]))).is_err(), "{script}");
        }
        let err = transform("def transform(row):\n    return 1\n", &rows(json!([{}]))).unwrap_err();
        assert!(err.contains("expected a dict"), "{err}");
    }
}
