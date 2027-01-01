//! Pairs from a person's own ChemSep files. Every value here is made up: theirs are not to be passed on.

use processworks::chemsep::{file_for, fill};
use processworks::{Flowsheet, compounds};
use serde_json::{Value, json};

/// A file as ChemSep writes them.
fn ipd(title: &str, settings: &str, rows: &str) -> String {
    format!(
        "\n ------\n   ===  ChemSep ===\n  {title}\n ------\n\n[IPD]\nComment={title}\n{settings}#\n# ID/CASN  ID/CASN  A12  A21\n{rows}"
    )
    .replace('\n', "\r\n")
}

fn sheet(model: &str) -> String {
    format!(
        r#"{{
  "name": "Mine",
  "compounds": ["water", "ethyl alcohol", "acetone"],
  "model": {model},
  "feeds": {{"f": {{"t": "50 C", "p": "1 atm", "flow": 1, "composition": {{"water": 0.5, "ethyl alcohol": 0.3, "acetone": "rest"}}}}}}
}}"#
    )
}

fn model(text: &str) -> Value {
    serde_json::from_str::<Value>(text).unwrap()["model"].take()
}

const ROWS: &str = "64-17-5       7732-18-5  -100.0  1000.5  .25  1,2-Name/Water made up p1\n\
                    64-17-5       7732-18-5  -200.0  2000.0  .3   another\n\
                    \n  7732-18-5     67-64-1     0.5e3  0.12e+4  0.3\n\
                    71-43-2       108-88-3   1 2 0.3 other compounds\n";

#[test]
fn nrtl_pairs_go_into_the_model() {
    let plain = sheet(r#""nrtl""#);
    assert_eq!(file_for(&plain).unwrap(), "nrtl.ipd");
    let file = ipd("MADE UP NRTL at P=1atm.", "Units=cal/mol\n", ROWS);
    let filled = fill(&plain, &file).unwrap();
    assert_eq!(
        model(&filled.text),
        json!({"kind": "nrtl", "pairs": [
            {"of": ["ethyl alcohol", "water"], "b12": -418.4, "b21": 4186.092, "alpha": 0.25},
            {"of": ["water", "acetone"], "b12": 2092.0, "b21": 5020.8, "alpha": 0.3},
        ]})
    );
    // The rest of the file is as it was, and the two together are a flowsheet that solves.
    let (before, _) = plain.split_once(r#""nrtl""#).unwrap();
    assert!(filled.text.starts_with(before));
    assert!(filled.text.ends_with(&plain[before.len() + 6..]));
    assert_eq!(filled.pairs[0].of, ["water", "ethyl alcohol"]);
    assert_eq!(filled.pairs[0].source, "1,2-Name/Water made up p1");
    assert_eq!(filled.pairs[0].choices, 2);
    assert_eq!(filled.missing, [["ethyl alcohol", "acetone"]]);
    Flowsheet::parse(&filled.text)
        .and_then(|sheet| sheet.solve(None, &|_| ()))
        .unwrap();
}

#[test]
fn what_the_flowsheet_says_itself_stays() {
    let own = json!({"of": ["acetone", "water"], "b12": 1.0, "b21": 2.0, "alpha": 0.4});
    let asked = json!({"kind": "nrtl", "missing": "ideal", "pairs": [own.clone()]});
    let file = ipd("MADE UP NRTL", "Units=J/mol\n", ROWS);
    let filled = fill(&sheet(&asked.to_string()), &file).unwrap();
    assert_eq!(filled.kept, [["water", "acetone"]]);
    let model = model(&filled.text);
    assert_eq!(model["missing"], "ideal");
    assert_eq!(model["pairs"][0], own);
    assert_eq!(model["pairs"][1]["b12"], -100.0);
    assert_eq!(model["pairs"].as_array().unwrap().len(), 2);
    // Filling it in again changes nothing.
    assert_eq!(fill(&filled.text, &file).unwrap().text, filled.text);
}

/// UNIQUAC and Wilson have `exp(-A/(R T))`, and Wilson the volumes of the liquids in front of it.
#[test]
fn uniquac_and_wilson_have_their_signs_and_volumes() {
    let rows = "7732-18-5  67-64-1  10  20  Water/Acetone\n";
    let file = ipd("MADE UP UNIQUAC", "Units=K\n", rows);
    let filled = model(&fill(&sheet(r#""uniquac""#), &file).unwrap().text);
    assert_eq!(
        filled["pairs"],
        json!([{"of": ["water", "acetone"], "b12": -83.1446262, "b21": -166.289252}])
    );
    let file = ipd("Wilson parameters", "Units=cal/mol\n", rows);
    let filled = model(&fill(&sheet(r#""wilson""#), &file).unwrap().text);
    let volume = |name| {
        let density = compounds::find(name).unwrap().liquid_density.unwrap();
        1.0 / density.at(298.15)
    };
    let ratio = filled["pairs"][0]["a12"].as_f64().unwrap();
    assert!((ratio - f64::ln(volume("acetone") / volume("water"))).abs() < 1e-8);
    assert_eq!(filled["pairs"][0]["a21"], -ratio);
    assert_eq!(filled["pairs"][0]["b12"], -41.84);
}

#[test]
fn an_equation_of_state_takes_k() {
    let rows = "  64-17-5       7732-18-5  -0.789e-1  Ethanol/Water p730\n";
    for (kind, title) in [
        ("pr", "MADE UP Peng-Robinson"),
        ("srk", "Soave-Redlich-Kwong"),
    ] {
        let filled = fill(&sheet(&format!("\"{kind}\"")), &ipd(title, "", rows)).unwrap();
        assert_eq!(
            model(&filled.text)["pairs"],
            json!([{"of": ["ethyl alcohol", "water"], "k": -0.0789}])
        );
    }
}

#[test]
fn another_file_is_refused() {
    let good = ipd("MADE UP NRTL", "Units=cal/mol\n", ROWS);
    for (model, file, says) in [
        ("\"uniquac\"", good.clone(), "uniquac.ipd"),
        ("\"unifac\"", good.clone(), "not for the model \"unifac\""),
        ("3", good.clone(), "\"kind\""),
        ("\"nrtl\"", "a letter".into(), "[IPD]"),
        ("\"nrtl\"", good.replace("cal/mol", "BTU"), "units are btu"),
        ("\"nrtl\"", good.replace("Units=", "#"), "not given"),
        ("\"nrtl\"", good.replace("1000.5", "NaN"), "needs 3 values"),
        ("\"nrtl\"", good.replace("71-43-2", "501"), "CAS number"),
        ("\"nrtl\"", ipd("NRTL", "Units=K\n", ""), "no pairs"),
    ] {
        let error = fill(&sheet(model), &file).unwrap_err().to_string();
        assert!(error.contains(says), "{says}: {error}");
    }
}
