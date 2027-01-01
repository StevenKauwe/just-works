//! The built-in compounds, and finding one by what people call it.
//!
//! `src/data/compounds.txt` holds them; `scripts/compounds.py` makes it and says where every number is from. It is
//! read once, at the first question.

use std::{collections::HashMap, str::FromStr, sync::OnceLock};

use super::{Compound, Curve, Form};
use crate::{Error, Result};

const WRITTEN_BY_SCRIPT: &str =
    "scripts/compounds.py writes this file, and the tests read all of it";

/// What only some models need of a compound: see [`crate::interactions`].
pub(crate) struct Extra {
    /// UNIFAC subgroups and how many of each.
    pub groups: Vec<(u16, u16)>,
    pub uniquac: Option<[f64; 2]>,
    pub wilson_volume: Option<f64>,
    pub prsv2: Option<[f64; 3]>,
}

#[derive(Default)]
struct Database {
    compounds: Vec<Compound>,
    extras: Vec<Extra>,
    /// All that each compound is called, as [`key`] writes it: name, CAS number, formula, synonyms.
    keys: Vec<Vec<String>>,
    by_cas: HashMap<&'static str, usize>,
    by_name: HashMap<String, usize>,
    by_formula: HashMap<String, Vec<usize>>,
}

/// Every built-in compound, by name.
pub fn all() -> &'static [Compound] {
    &database().compounds
}

/// The compound with this name, synonym, CAS number or formula, whatever its case, spaces and punctuation.
///
/// A formula that several compounds share is an error that names them; an unknown name is one that suggests others.
pub fn find(name: &str) -> Result<Compound> {
    let db = database();
    let wanted = key(name);
    if let Some(&i) = db.by_name.get(&wanted) {
        return Ok(db.compounds[i].clone());
    }
    match db.by_formula.get(&wanted).map(Vec::as_slice) {
        Some(&[i]) => Ok(db.compounds[i].clone()),
        Some(several) => Err(Error::input(format!(
            "\"{name}\" is the formula of several compounds: {}",
            db.names(several).join(", ")
        ))),
        None => Err(Error::UnknownCompound {
            name: name.to_owned(),
            close: db.names(&db.close(name, &wanted)),
        }),
    }
}

/// The compounds whose name, synonym, CAS number or formula holds `text`, best match first; when none does, those
/// with a close name. Empty text gives them all.
pub fn search(text: &str) -> Vec<Compound> {
    let db = database();
    if text.trim().is_empty() {
        return db.compounds.clone();
    }
    let wanted = key(text);
    let mut found = if wanted.is_empty() {
        Vec::new()
    } else {
        db.nearest(|k| holds(k, &wanted))
    };
    if found.is_empty() {
        found = db.close(text, &wanted);
    }
    found.iter().map(|&i| db.compounds[i].clone()).collect()
}

pub(crate) fn extra(cas: &str) -> Option<&'static Extra> {
    let db = database();
    db.by_cas.get(cas).map(|&i| &db.extras[i])
}

/// Lower-case letters and digits only, with prefixes and spellings that mean the same written the same: "tert-" as
/// "t-", "sec-" as "s-", "i-" as "iso", "ortho-" as "o-", "sulph" as "sulf". `key` in the script must agree.
fn key(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    let mut out = String::with_capacity(name.len());
    let mut words = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .peekable();
    while let Some(word) = words.next() {
        out.push_str(match word {
            _ if words.peek().is_none() => word,
            "tert" => "t",
            "sec" => "s",
            "i" => "iso",
            "ortho" => "o",
            "meta" => "m",
            "para" => "p",
            other => other,
        });
    }
    for (one, other) in [("sulph", "sulf"), ("tertbut", "tbut"), ("secbut", "sbut")] {
        if out.contains(one) {
            out = out.replace(one, other);
        }
    }
    out
}

/// Whether `text` is written as a CAS number, and if so whether its last digit, the check on the others, is right.
fn cas_number(text: &str) -> Option<bool> {
    let parts: Vec<&str> = text.trim().split('-').collect();
    let [first, second, check] = parts[..] else {
        return None;
    };
    let digits = |s: &str, n: std::ops::RangeInclusive<usize>| {
        n.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
    };
    if !(digits(first, 2..=7) && digits(second, 2..=2) && digits(check, 1..=1)) {
        return None;
    }
    let all = first.bytes().chain(second.bytes()).rev();
    let sum: usize = all.zip(1..).map(|(b, n)| usize::from(b - b'0') * n).sum();
    Some(sum % 10 == usize::from(check.as_bytes()[0] - b'0'))
}

/// How well `key` answers `wanted`, less being better: it is the same, begins with it, or holds it; shorter first.
fn holds(key: &str, wanted: &str) -> Option<(usize, usize)> {
    // `find` would first take a long `wanted` apart, for every key.
    if wanted.len() > key.len() {
        return None;
    }
    let at = key.find(wanted)?;
    let kind = usize::from(at > 0) + usize::from(key.len() > wanted.len());
    Some((kind, key.len()))
}

impl Database {
    fn names(&self, which: &[usize]) -> Vec<String> {
        which
            .iter()
            .map(|&i| self.compounds[i].name.clone())
            .collect()
    }

    /// The compounds that `score` gives a number for any key of, lowest first.
    fn nearest(&self, score: impl Fn(&str) -> Option<(usize, usize)>) -> Vec<usize> {
        let mut found: Vec<_> = self
            .keys
            .iter()
            .enumerate()
            .filter_map(|(i, keys)| Some((keys.iter().filter_map(|k| score(k)).min()?, i)))
            .collect();
        found.sort_unstable();
        found.into_iter().map(|(_, i)| i).collect()
    }

    /// Up to five compounds with a name near `wanted`, the key of `text`: a few slips of the pen away, or with it
    /// inside. A CAS number is near none unless its check digit shows a slip.
    fn close(&self, text: &str, wanted: &str) -> Vec<usize> {
        if let Some(right) = cas_number(text) {
            let near = |c: &Compound| !right && distance(&key(&c.cas), wanted) == 1;
            let all = 0..self.compounds.len();
            return all.filter(|&i| near(&self.compounds[i])).take(5).collect();
        }
        // Nothing is near a text much longer than every name, and comparing would take long.
        if wanted.len() < 3 || wanted.len() > 100 {
            return Vec::new();
        }
        let mut near = self.nearest(|k| {
            let slips = distance(k, wanted);
            if slips <= (wanted.len().div_ceil(4)).max(1) {
                Some((slips, k.len()))
            } else {
                holds(k, wanted).map(|(_, len)| (wanted.len(), len))
            }
        });
        near.truncate(5);
        near
    }

    fn add(&mut self, line: &'static str) {
        let i = self.compounds.len();
        let mut fields = line.split('\t');
        let mut next = || fields.next().expect(WRITTEN_BY_SCRIPT);
        let [name, cas, formula] = [(); 3].map(|()| next());
        let [grams, tc, pc, vc, omega] = [(); 5].map(|()| number::<f64>(next()));
        let sources = next();
        let [tb, tm, h_formation, g_formation] = [(); 4].map(|()| numbers(next()).map(|[x]| x));
        let synonyms = next();
        self.extras.push(Extra {
            groups: next().split_whitespace().map(group).collect(),
            uniquac: numbers(next()),
            wilson_volume: numbers(next()).map(|[v]| v),
            prsv2: numbers(next()),
        });
        let curves = [(); 9].map(|()| next());
        let mut doubtful = Vec::new();
        if sources.as_bytes()[2] == b'e' {
            doubtful.push("critical volume");
        }
        if sources.contains('?') {
            doubtful.push("critical point");
        }
        if sources.contains('!') {
            doubtful.push("vapour pressure");
        }
        if sources.contains('~') {
            doubtful.push("energy of formation");
        }
        if sources.contains('H') {
            doubtful.push("heat of vaporisation");
        }
        if sources.contains('L') {
            doubtful.push("liquid viscosity");
        }
        let estimated = [
            (1, b'j', "heat capacity"),
            // Led on to an estimate where it is hot: a capital says that it was refitted.
            (4, b'S', "liquid viscosity"),
            (4, b'M', "liquid viscosity"),
            (5, b'e', "gas viscosity"),
            (6, b'e', "liquid conductivity"),
            (7, b'e', "gas conductivity"),
            (8, b'e', "surface tension"),
        ];
        for (i, source, what) in estimated {
            if curves[i].as_bytes().first() == Some(&source) {
                doubtful.push(what);
            }
        }
        let [
            vapor_pressure,
            cp_gas,
            liquid_density,
            vaporization,
            liquid_viscosity,
            gas_viscosity,
            liquid_conductivity,
            gas_conductivity,
            surface_tension,
        ] = curves.map(curve);
        self.compounds.push(Compound {
            name: name.to_owned(),
            cas: cas.to_owned(),
            formula: formula.to_owned(),
            molar_mass: grams / 1000.0,
            tc,
            pc,
            vc,
            omega,
            tb,
            tm,
            h_formation,
            g_formation,
            vapor_pressure,
            cp_gas,
            liquid_density,
            vaporization,
            liquid_viscosity,
            gas_viscosity,
            liquid_conductivity,
            gas_conductivity,
            surface_tension,
            doubtful,
            oil: None,
        });
        let synonyms = synonyms.split('|').filter(|s| !s.is_empty());
        let names: Vec<_> = [name, cas].into_iter().chain(synonyms).map(key).collect();
        for name in &names {
            self.by_name.insert(name.clone(), i);
        }
        let formula = key(formula);
        self.by_formula.entry(formula.clone()).or_default().push(i);
        self.by_cas.insert(cas, i);
        self.keys.push([names, vec![formula]].concat());
    }
}

/// How many letters to add, drop or change to get from `a` to `b` (Levenshtein).
fn distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.bytes().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.bytes().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(x != y)).min(above.min(row[j]) + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

fn database() -> &'static Database {
    static DATABASE: OnceLock<Database> = OnceLock::new();
    DATABASE.get_or_init(|| {
        let mut db = Database::default();
        let text = include_str!("../data/compounds.txt");
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            db.add(line);
        }
        db
    })
}

pub(crate) fn number<T: FromStr>(text: &str) -> T {
    text.parse().ok().expect(WRITTEN_BY_SCRIPT)
}

/// The numbers in `text`, or `None` when it is empty.
fn numbers<const N: usize>(text: &str) -> Option<[f64; N]> {
    let mut parts = text.split(' ');
    (!text.is_empty()).then(|| [(); N].map(|()| number(parts.next().expect(WRITTEN_BY_SCRIPT))))
}

fn group(text: &str) -> (u16, u16) {
    let (id, count) = text.split_once(':').expect(WRITTEN_BY_SCRIPT);
    (number(id), number(count))
}

/// `<source><form> <largest error of the fit, %> <t_min> <t_max> <constants>`
fn curve(text: &str) -> Option<Curve> {
    let mut parts = text.splitn(5, ' ');
    let form = *parts.next()?.as_bytes().get(1)?;
    let _error = parts.next()?;
    let (t_min, t_max) = (number(parts.next()?), number(parts.next()?));
    let constants = parts.next()?;
    let form = match form {
        b'P' => Form::Polynomial(numbers(constants)?),
        b'A' => Form::AlyLee(numbers(constants)?),
        b'E' => Form::Exponential(numbers(constants)?),
        b'T' => Form::Antoine(numbers(constants)?),
        b'W' => Form::Wagner(numbers(constants)?),
        b'R' => Form::Rackett(numbers(constants)?),
        b'D' => Form::Density(numbers(constants)?),
        b'H' => Form::Watson(numbers(constants)?),
        b'V' => Form::Power(numbers(constants)?),
        b'X' => Form::OffsetExponential(numbers(constants)?),
        _ => unreachable!("{WRITTEN_BY_SCRIPT}"),
    };
    Some(Curve::new(form, t_min, t_max))
}
