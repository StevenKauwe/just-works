//! Results as tables for people: °C, bar, kW. The JSON they are made from is in SI.

use processworks::Compound;
use processworks::chemsep::Filled;
use serde_json::Value;
use std::fmt::Write;

/// Columns lined up: the first `left` to the left, the others to the right.
fn table(left: usize, rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|c| {
            rows.iter()
                .filter_map(|r| r.get(c))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut out = String::new();
    for row in rows {
        let mut line = String::new();
        for (c, (cell, &width)) in row.iter().zip(&widths).enumerate() {
            let gap = if c == 0 { "" } else { "  " };
            let _ = if c < left {
                write!(line, "{gap}{cell:<width$}")
            } else {
                write!(line, "{gap}{cell:>width$}")
            };
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// Five digits that matter.
fn number(x: f64) -> String {
    let size = x.abs();
    if size == 0.0 {
        "0".into()
    } else if (1e-3..1e6).contains(&size) {
        let digits = (4 - size.log10().floor() as i32).max(0) as usize;
        format!("{x:.digits$}")
    } else {
        format!("{x:.4e}")
    }
}

/// A bound in one digit, rounded up.
fn at_most(x: f64) -> String {
    let power = x.log10().floor() as i32;
    (1..=20)
        .map(|digit| format!("{:.0e}", f64::from(digit) * 10_f64.powi(power)))
        .find(|text| text.parse().is_ok_and(|bound: f64| x <= bound))
        .unwrap_or_else(|| x.to_string())
}

/// A setting as it is written, with fewer digits: the JSON has them all.
fn short(amount: &Value) -> String {
    let text = words(amount);
    let (value, unit) = text.split_once(' ').unwrap_or((text, ""));
    value.parse().map_or(text.to_owned(), |x| {
        format!("{} {unit}", number(x)).trim_end().to_owned()
    })
}

fn get(value: &Value, key: &str) -> f64 {
    value[key].as_f64().unwrap_or(f64::NAN)
}

fn words(value: &Value) -> &str {
    value.as_str().unwrap_or("-")
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn keys(value: &Value) -> Vec<&String> {
    value
        .as_object()
        .map(|o| o.keys().collect())
        .unwrap_or_default()
}

fn row<const N: usize>(cells: [&str; N]) -> Vec<String> {
    cells.map(str::to_owned).into()
}

/// A solved flowsheet.
pub fn run(r: &Value) -> String {
    let mut out = String::new();
    if let Some(name) = r["name"].as_str().filter(|n| !n.is_empty()) {
        let _ = writeln!(out, "{name}\n");
    }
    let order = &r["order"];
    let compounds = list(&order["streams"])
        .next()
        .map(|s| keys(&r["streams"][words(s)]["z"]))
        .unwrap_or_default();
    let mut rows = vec![row([
        "stream", "from", "to", "°C", "bar", "mol/s", "kg/s", "vapour",
    ])];
    rows[0].extend(compounds.iter().map(|c| format!("x {c}")));
    for name in list(&order["streams"]).map(words) {
        let s = &r["streams"][name];
        let mut line = row([name, words(&s["from"]), words(&s["to"])]);
        line.push(format!("{:.2}", get(s, "t") - 273.15));
        line.push(number(get(s, "p") / 1e5));
        line.push(number(get(s, "flow")));
        line.push(number(get(s, "mass_flow")));
        line.push(format!("{:.4}", get(s, "vapor_fraction")));
        line.extend(compounds.iter().map(|c| format!("{:.5}", get(&s["z"], c))));
        rows.push(line);
    }
    out.push_str(&table(3, &rows));

    let mut rows = vec![row(["unit", "kind", "heat kW", "work kW", ""])];
    for name in list(&order["units"]).map(words) {
        let u = &r["units"][name];
        let mut line = row([name, words(&u["kind"])]);
        line.push(number(get(u, "heat") / 1e3));
        line.push(number(get(u, "work") / 1e3));
        let more: Vec<String> = keys(u)
            .into_iter()
            .filter(|k| !["heat", "work", "kind"].contains(&k.as_str()))
            .filter_map(|k| Some(format!("{k} {}", number(u[k].as_f64()?))))
            .collect();
        line.push(more.join(", "));
        rows.push(line);
    }
    if rows.len() > 1 {
        // The last column is words again: pad it by hand.
        let widest = rows.iter().map(|r| r[4].chars().count()).max().unwrap_or(0);
        rows.iter_mut()
            .for_each(|r| r[4] = format!("{:<widest$}", r[4]));
        let _ = write!(out, "\n{}", table(2, &rows));
    }
    let _ = writeln!(out);
    for s in list(&r["specs"]) {
        let (vary, value, until) = (words(&s["vary"]), short(&s["value"]), words(&s["until"]));
        let _ = writeln!(
            out,
            "spec: {vary} = {value} makes {until} = {}",
            number(get(s, "equals"))
        );
    }
    for l in list(&r["loops"]) {
        let names = |key: &str| list(&l[key]).map(words).collect::<Vec<_>>().join(", ");
        let guessed = match names("guessed") {
            none if none.is_empty() => none,
            some => format!(", from guesses of {some}"),
        };
        let _ = writeln!(
            out,
            "solved together: {} in {} passes{guessed}",
            names("units"),
            l["passes"]
        );
    }
    let b = &r["balance"];
    let _ = writeln!(
        out,
        "balances close to {:.0e} of the mass and {:.0e} of the energy",
        get(b, "mass"),
        get(b, "energy")
    );
    let plant = &r["certificate"]["plant"];
    let bounds: Vec<String> = [
        ("material", "mol/s of any compound"),
        ("atoms", "mol/s of any element's atoms"),
        ("energy", "W"),
    ]
    .iter()
    .filter_map(|(key, unit)| Some(format!("{} {unit}", at_most(plant[*key].as_f64()?))))
    .collect();
    if !bounds.is_empty() {
        let _ = writeln!(
            out,
            "certain, rounding included, by proved checks: no unit or recycle loses or gains more than {} in all",
            bounds.join(", ")
        );
    }
    out + &doubts(r)
}

/// Which data to take with care.
fn doubts(r: &Value) -> String {
    let mut out = String::new();
    for (name, what) in r["doubtful"].as_object().into_iter().flatten() {
        let what: Vec<&str> = list(what).map(words).collect();
        let _ = writeln!(
            out,
            "doubtful: the {} of {name} (its sources disagree, or it is an estimate)",
            what.join(" and ")
        );
    }
    out
}

pub fn sweep(r: &Value) -> String {
    let head = |key: &str| list(&r[key]).map(|v| words(v).to_owned());
    let count = list(&r["vary"]).count();
    let mut rows = vec![head("vary").chain(head("show")).collect::<Vec<_>>()];
    let mut failed = Vec::new();
    for line in list(&r["rows"]) {
        let mut cells: Vec<String> = list(&line["settings"])
            .map(|v| words(v).to_owned())
            .collect();
        if let Some(error) = line["error"].as_str() {
            failed.push(format!("{}: {error}\n", cells.join(", ")));
            cells.extend(list(&r["show"]).map(|_| "failed".to_owned()));
        } else {
            cells.extend(list(&line["values"]).map(|v| number(v.as_f64().unwrap_or(f64::NAN))));
        }
        rows.push(cells);
    }
    let mut out = table(count, &rows);
    if !failed.is_empty() {
        let _ = write!(out, "\n{}", failed.concat());
    }
    for ranking in list(&r["ranking"]) {
        let _ = writeln!(out, "\nwhat moves {}", words(&ranking["show"]));
        let widest = list(&ranking["by"])
            .map(|i| get(i, "swing"))
            .fold(0.0, f64::max);
        let rows: Vec<Vec<String>> = list(&ranking["by"])
            .map(|i| {
                let share = if widest > 0.0 {
                    get(i, "swing") / widest
                } else {
                    0.0
                };
                let bar = "█".repeat((share * 30.0).round() as usize);
                let ends = format!("{} to {}", number(get(i, "least")), number(get(i, "most")));
                vec![words(&i["vary"]).to_owned(), ends, bar]
            })
            .collect();
        out.push_str(&table(3, &rows));
    }
    out
}

pub fn optimum(r: &Value) -> String {
    let mut out = run(&r["solution"]);
    let (what, goal) = match r["minimize"].as_str() {
        Some(goal) => ("least", goal),
        None => ("most", words(&r["maximize"])),
    };
    let _ = writeln!(
        out,
        "\n{what} {goal}: {} (solved {} times)",
        number(get(r, "value")),
        r["solved"]
    );
    for s in list(&r["settings"]) {
        let _ = writeln!(out, "  {} = {}", words(&s["vary"]), short(&s["value"]));
    }
    for c in list(&r["conditions"]) {
        let _ = writeln!(
            out,
            "  {}: {} and {}",
            words(&c["condition"]),
            number(get(c, "left")),
            number(get(c, "right"))
        );
    }
    out
}

/// One state and its phases.
pub fn state(s: &Value) -> String {
    let phases: Vec<&Value> = list(&s["phases"]).collect();
    let mut rows = vec![row(["", "whole"])];
    rows[0].extend(phases.iter().map(|p| words(&p["kind"]).to_owned()));
    let mut line = |name: &str, whole: f64, of: &dyn Fn(&Value) -> f64| {
        let mut cells = vec![name.to_owned(), number(whole)];
        cells.extend(phases.iter().map(|p| number(of(p))));
        rows.push(cells);
    };
    line("share of the moles", 1.0, &|p| get(p, "fraction"));
    line("density, kg/m³", get(s, "density"), &|p| get(p, "density"));
    line("enthalpy, kJ/mol", get(s, "h") / 1e3, &|p| {
        get(p, "h") / 1e3
    });
    line("entropy, J/(mol K)", get(s, "s"), &|p| get(p, "s"));
    for c in keys(&s["z"]) {
        line(&format!("x {c}"), get(&s["z"], c), &|p| get(&p["x"], c));
    }
    format!(
        "{:.3} °C, {} bar\n\n{}{}",
        get(s, "t") - 273.15,
        number(get(s, "p") / 1e5),
        table(1, &rows),
        doubts(s)
    )
}

pub fn compounds(found: &[Compound]) -> String {
    let mut rows = vec![row([
        "name",
        "formula",
        "CAS",
        "g/mol",
        "Tc °C",
        "pc bar",
        "ω",
        "boils °C",
        "doubtful",
    ])];
    for c in found {
        let mut line = row([&c.name, &c.formula, &c.cas]);
        line.push(number(c.molar_mass * 1e3));
        line.push(format!("{:.2}", c.tc - 273.15));
        line.push(number(c.pc / 1e5));
        line.push(format!("{:.4}", c.omega));
        line.push(c.tb.map_or_else(|| "-".into(), |t| format!("{:.2}", t - 273.15)));
        line.push(c.doubtful.join(", "));
        rows.push(line);
    }
    table(3, &rows)
}

/// Which pairs were filled in from ChemSep's file, and which it doesn't have.
pub fn chemsep(filled: &Filled) -> String {
    let mut rows = vec![row(["pair", "from"])];
    for pair in &filled.pairs {
        let mut from = pair.source.clone();
        if pair.choices > 1 {
            write!(from, " (the first of {} in the file)", pair.choices).unwrap();
        }
        rows.push(vec![pair.of.join(" + "), from]);
    }
    for of in &filled.kept {
        rows.push(row([&of.join(" + "), "the flowsheet's own, kept"]));
    }
    for of in &filled.missing {
        let none = "not in the file: what ProcessWorks has, if anything";
        rows.push(row([&of.join(" + "), none]));
    }
    table(2, &rows)
}

/// What happened over time: the values in `show`, or each vessel's temperature, pressure and level and every flow.
pub fn history(r: &Value, show: &[String]) -> Result<String, String> {
    /// More rows than this are thinned out.
    const MOST: usize = 40;
    let name = |c: &Value| words(&c["name"]).to_owned();
    let all: Vec<&Value> = list(&r["columns"]).collect();
    let picked: Vec<&Value> = if show.is_empty() {
        let usual = [".t", ".p", ".level", ".flow"];
        let told = |c: &&Value| usual.iter().any(|end| name(c).ends_with(end));
        all.into_iter().filter(told).collect()
    } else {
        let find = |wanted: &String| {
            let found = all.iter().find(|c| name(c) == *wanted).copied();
            found.ok_or_else(|| {
                let names: Vec<String> = all.iter().map(|c| name(c)).collect();
                format!(
                    "nothing is called \"{wanted}\"; there are {}",
                    names.join(", ")
                )
            })
        };
        show.iter().map(find).collect::<Result<_, _>>()?
    };
    // A unit for people, and how to get there from SI.
    fn people(unit: &str) -> (&str, f64, f64) {
        match unit {
            "K" => ("°C", 1.0, -273.15),
            "Pa" => ("bar", 1e-5, 0.0),
            "W" => ("kW", 1e-3, 0.0),
            other => (
                if matches!(other, "1" | "SI") {
                    ""
                } else {
                    other
                },
                1.0,
                0.0,
            ),
        }
    }
    let head = |c: &&Value| {
        format!("{} {}", name(c), people(words(&c["unit"])).0)
            .trim_end()
            .to_owned()
    };
    let mut rows = vec![vec!["min".to_owned()]];
    rows[0].extend(picked.iter().map(head));
    let times: Vec<f64> = list(&r["time"]).filter_map(Value::as_f64).collect();
    let every = times.len().div_ceil(MOST).max(1);
    for (i, time) in times.iter().enumerate() {
        if i % every != 0 && i + 1 != times.len() {
            continue;
        }
        let mut cells = vec![format!("{:.2}", time / 60.0)];
        cells.extend(picked.iter().map(|c| {
            let (_, scale, add) = people(words(&c["unit"]));
            let value = c["values"][i].as_f64();
            value.map_or("-".to_owned(), |x| number(x * scale + add))
        }));
        rows.push(cells);
    }
    let mut out = String::new();
    if let Some(title) = r["name"].as_str().filter(|n| !n.is_empty()) {
        let _ = writeln!(out, "{title}\n");
    }
    out.push_str(&table(0, &rows));
    let events: Vec<&Value> = list(&r["events"]).collect();
    if !events.is_empty() {
        out.push('\n');
    }
    for e in events {
        let _ = writeln!(
            out,
            "{:.2} min: {}",
            get(e, "time") / 60.0,
            words(&e["what"])
        );
    }
    Ok(out + &doubts(r))
}
