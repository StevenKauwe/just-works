//! The parsers a plugin names, each with the formatter that writes its value back. For every parser,
//! `parse(format(v)) == v`: what we write reads back as what we meant.
use crate::cells::{Cell, number_text};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// What a column holds. Parsed values are JSON: text, integers, numbers, booleans, and canonical strings for days
/// (`"MWF"`), times (`"09:00"`) and dates (`"2030-12-31"`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Text,
    Integer,
    Number,
    /// Yes/No, Y/N, True/False, X (yes), 1/0.
    Bool,
    /// Meeting days as letters: M T W R F S U (`Th` reads as R, `Tu` as T, `Sa` as S, `Su` as U).
    Days,
    /// A time of day: a spreadsheet fraction or serial, `9:00 AM`, `09:00`, `1900-01-01T08:00:00`.
    Time,
    /// A date: a spreadsheet serial (in the workbook's [`DateSystem`]), `2030-12-31`, or `12/31/2030` (month first).
    Date,
}

/// The largest whole number a spreadsheet (a 64-bit float) holds exactly: 2^53 - 1.
pub const MAX_EXACT: i64 = 9_007_199_254_740_991;

/// How a workbook counts days in a date serial. Excel for Windows uses 1900; workbooks made with the 1904 option
/// (old Excel for Mac) count from 1 January 1904, so the same serial is four years and a day later.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DateSystem {
    #[default]
    #[serde(rename = "1900")]
    Excel1900,
    #[serde(rename = "1904")]
    Excel1904,
}

const DAY_ORDER: &str = "MTWRFSU";

/// Read one cell as `kind`. A blank cell is never passed here.
pub fn parse(kind: Kind, cell: &Cell, dates: DateSystem) -> Result<Value, String> {
    match kind {
        Kind::Text => Ok(json!(cell.text().trim())),
        Kind::Integer => match cell {
            Cell::Number(n) if n.fract() == 0.0 && n.abs() <= MAX_EXACT as f64 => {
                Ok(json!(*n as i64))
            }
            _ => match cell.text().trim().parse::<i64>() {
                Ok(n) if n.unsigned_abs() <= MAX_EXACT as u64 => Ok(json!(n)),
                Ok(_) => Err(format!(
                    "{:?} is too large to hold exactly; read it as text",
                    cell.text()
                )),
                Err(_) => Err(format!("{:?} is not a whole number", cell.text())),
            },
        },
        Kind::Number => match cell {
            Cell::Number(n) => Ok(json!(n)),
            _ => cell
                .text()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map(|n| json!(n))
                .ok_or_else(|| format!("{:?} is not a number", cell.text())),
        },
        Kind::Bool => match cell {
            Cell::Bool(b) => Ok(json!(b)),
            _ => match cell.text().trim().to_ascii_lowercase().as_str() {
                "yes" | "y" | "true" | "x" | "1" => Ok(json!(true)),
                "no" | "n" | "false" | "0" => Ok(json!(false)),
                other => Err(format!("{other:?} is not yes or no")),
            },
        },
        Kind::Days => days(&cell.text()).map(|d| json!(d)),
        Kind::Time => time(cell).map(|t| json!(t)),
        Kind::Date => date(cell, dates).map(|d| json!(d)),
    }
}

/// Write a parsed value back as a cell, in the form a person types it. `null` clears the cell.
pub fn format(kind: Kind, value: &Value) -> Result<Option<Cell>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let bad = || format!("{value} is not a {kind:?} value");
    let cell = match kind {
        Kind::Text => Cell::Text(match value {
            Value::String(s) => s.clone(),
            Value::Number(n) => number_text(n.as_f64().ok_or_else(bad)?),
            Value::Bool(b) => b.to_string(),
            _ => return Err(bad()),
        }),
        Kind::Integer => match value.as_i64().ok_or_else(bad)? {
            n if n.unsigned_abs() <= MAX_EXACT as u64 => Cell::Number(n as f64),
            n => {
                return Err(format!(
                    "{n} is too large to write exactly; write it as text"
                ));
            }
        },
        Kind::Number => Cell::Number(value.as_f64().ok_or_else(bad)?),
        Kind::Bool => Cell::Text(
            if value.as_bool().ok_or_else(bad)? {
                "Yes"
            } else {
                "No"
            }
            .into(),
        ),
        Kind::Days => Cell::Text(days(value.as_str().ok_or_else(bad)?)?),
        Kind::Time => {
            let t = value.as_str().ok_or_else(bad)?;
            let (h, m) = hm(t).ok_or_else(bad)?;
            let (h12, half) = match h {
                0 => (12, "AM"),
                1..=11 => (h, "AM"),
                12 => (12, "PM"),
                _ => (h - 12, "PM"),
            };
            Cell::Text(format!("{h12}:{m:02} {half}"))
        }
        Kind::Date => {
            let d = value.as_str().ok_or_else(bad)?;
            let (y, mo, da) = iso_date(d).ok_or_else(bad)?;
            Cell::Text(format!("{mo}/{da}/{y}"))
        }
    };
    Ok(Some(cell))
}

fn days(text: &str) -> Result<String, String> {
    let mut s = text.trim().to_string();
    for (from, to) in [
        ("Th", "R"),
        ("TH", "R"),
        ("Tu", "T"),
        ("TU", "T"),
        ("Sa", "S"),
        ("SA", "S"),
        ("Su", "U"),
        ("SU", "U"),
    ] {
        s = s.replace(from, to);
    }
    let mut seen = [false; 7];
    for c in s.chars().filter(|c| !matches!(c, ' ' | ',' | '/' | '-')) {
        let i = DAY_ORDER
            .find(c.to_ascii_uppercase())
            .ok_or_else(|| format!("{text:?} is not meeting days (M T W R F S U)"))?;
        if seen[i] {
            return Err(format!("{text:?} names a day twice"));
        }
        seen[i] = true;
    }
    if !seen.iter().any(|&d| d) {
        return Err(format!("{text:?} names no day"));
    }
    Ok(DAY_ORDER
        .chars()
        .zip(seen)
        .filter(|(_, s)| *s)
        .map(|(c, _)| c)
        .collect())
}

fn time(cell: &Cell) -> Result<String, String> {
    let bad = || format!("{:?} is not a time of day", cell.text());
    let minutes = match cell {
        Cell::Number(n) if *n >= 0.0 => (n.fract() * 1440.0).round() as u32 % 1440,
        Cell::Text(t) => text_minutes(t.trim()).ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    Ok(format!("{:02}:{:02}", minutes / 60, minutes % 60))
}

fn text_minutes(t: &str) -> Option<u32> {
    // A date-time ("1900-01-01T08:00:00" or with a space): keep the time.
    let t = match t.find(['T', ' ']) {
        Some(i) if t[..i].contains('-') => &t[i + 1..],
        _ => t,
    };
    let upper = t.to_ascii_uppercase();
    let (clock, half) = if let Some(c) = upper.strip_suffix("AM") {
        (c.trim(), Some(false))
    } else if let Some(c) = upper.strip_suffix("PM") {
        (c.trim(), Some(true))
    } else {
        (upper.trim(), None)
    };
    let mut parts = clock.split(':');
    let h: u32 = parts.next()?.trim().parse().ok()?;
    let m: u32 = parts.next().map_or(Some(0), |m| m.trim().parse().ok())?;
    if let Some(s) = parts.next() {
        let s: f64 = s.trim().parse().ok()?;
        if !(0.0..60.0).contains(&s) {
            return None;
        }
    }
    if parts.next().is_some() || m > 59 {
        return None;
    }
    let h = match half {
        Some(pm) if (1..=12).contains(&h) => h % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
        None if h < 24 => h,
        None => return None,
    };
    Some(h * 60 + m)
}

fn hm(t: &str) -> Option<(u32, u32)> {
    let (h, m) = t.split_once(':')?;
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (t.len() == 5 && h < 24 && m < 60).then_some((h, m))
}

fn date(cell: &Cell, dates: DateSystem) -> Result<String, String> {
    let bad = || format!("{:?} is not a date", cell.text());
    let (y, m, d) = match cell {
        Cell::Number(n) if dates == DateSystem::Excel1904 && *n >= 0.0 && *n < 2_957_004.0 => {
            civil(n.floor() as i64 + days_from_civil(1904, 1, 1))
        }
        Cell::Number(n) if dates == DateSystem::Excel1900 && *n >= 1.0 && *n < 2_958_466.0 => {
            // The 1900 system counts a 29 February 1900 that never was: serials after it are one day ahead.
            let serial = n.floor() as i64;
            let days = if serial > 59 { serial - 1 } else { serial };
            civil(days - 1 + days_from_civil(1900, 1, 1))
        }
        Cell::Text(t) => {
            let t = t.trim();
            let day = t.split(['T', ' ']).next().unwrap_or(t);
            iso_date(day).or_else(|| us_date(day)).ok_or_else(bad)?
        }
        _ => return Err(bad()),
    };
    Ok(format!("{y:04}-{m:02}-{d:02}"))
}

fn iso_date(t: &str) -> Option<(i64, u32, u32)> {
    let mut p = t.split('-');
    let (y, m, d) = (
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
    );
    (p.next().is_none() && t.len() == 10 && valid(y, m, d)).then_some((y, m, d))
}

fn us_date(t: &str) -> Option<(i64, u32, u32)> {
    let mut p = t.split('/');
    let (m, d, y) = (
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
        p.next()?.parse::<i64>().ok()?,
    );
    (p.next().is_none() && y >= 1000 && valid(y, m, d)).then_some((y, m, d))
}

fn valid(y: i64, m: u32, d: u32) -> bool {
    (1..=12).contains(&m) && d >= 1 && {
        let (yy, mm, dd) = civil(days_from_civil(y, m, d));
        (yy, mm, dd) == (y, m, d)
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Most cases read a 1900-system workbook.
    fn parse(kind: Kind, cell: &Cell) -> Result<Value, String> {
        super::parse(kind, cell, DateSystem::Excel1900)
    }

    #[test]
    fn both_date_systems() {
        // The same day in each system: 47848 counted from 1900, 46386 from 1904.
        let day = json!("2030-12-31");
        assert_eq!(
            super::parse(Kind::Date, &Cell::Number(47_848.0), DateSystem::Excel1900).unwrap(),
            day
        );
        assert_eq!(
            super::parse(Kind::Date, &Cell::Number(46_386.0), DateSystem::Excel1904).unwrap(),
            day
        );
        assert_eq!(
            super::parse(Kind::Date, &Cell::Number(0.0), DateSystem::Excel1904).unwrap(),
            json!("1904-01-01")
        );
        assert!(super::parse(Kind::Date, &Cell::Number(0.0), DateSystem::Excel1900).is_err());
        // Text dates do not depend on the system.
        assert_eq!(
            super::parse(Kind::Date, &text("12/31/2030"), DateSystem::Excel1904).unwrap(),
            day
        );
    }

    #[test]
    fn the_smallest_integer_is_refused_not_overflowed() {
        assert!(parse(Kind::Integer, &text(&i64::MIN.to_string())).is_err());
        assert!(format(Kind::Integer, &json!(i64::MIN)).is_err());
        assert_eq!(
            parse(Kind::Integer, &text("-9007199254740991")).unwrap(),
            json!(-MAX_EXACT)
        );
    }

    fn text(s: &str) -> Cell {
        Cell::Text(s.into())
    }

    #[test]
    fn days_are_canonical() {
        assert_eq!(parse(Kind::Days, &text("WM")).unwrap(), json!("MW"));
        assert_eq!(parse(Kind::Days, &text("TTh")).unwrap(), json!("TR"));
        assert_eq!(parse(Kind::Days, &text("M W F")).unwrap(), json!("MWF"));
        assert!(parse(Kind::Days, &text("MM")).is_err());
        assert!(parse(Kind::Days, &text("TBA")).is_err());
    }

    #[test]
    fn times_from_every_form() {
        assert_eq!(parse(Kind::Time, &text("9:00 AM")).unwrap(), json!("09:00"));
        assert_eq!(
            parse(Kind::Time, &text("12:30 PM")).unwrap(),
            json!("12:30")
        );
        assert_eq!(
            parse(Kind::Time, &text("12:05 AM")).unwrap(),
            json!("00:05")
        );
        assert_eq!(parse(Kind::Time, &text("14:00")).unwrap(), json!("14:00"));
        assert_eq!(
            parse(Kind::Time, &text("1900-01-01T08:50:00")).unwrap(),
            json!("08:50")
        );
        assert_eq!(
            parse(Kind::Time, &Cell::Number(0.375)).unwrap(),
            json!("09:00")
        );
        assert_eq!(
            parse(Kind::Time, &Cell::Number(46_000.5)).unwrap(),
            json!("12:00")
        );
        assert!(parse(Kind::Time, &text("13:00 PM")).is_err());
        assert!(parse(Kind::Time, &text("noonish")).is_err());
    }

    #[test]
    fn whole_numbers_stay_exact() {
        let max = MAX_EXACT as f64;
        assert_eq!(
            parse(Kind::Integer, &Cell::Number(max)).unwrap(),
            json!(MAX_EXACT)
        );
        assert!(parse(Kind::Integer, &Cell::Number(max + 1.0)).is_err());
        assert!(parse(Kind::Integer, &text("9007199254740993")).is_err());
        assert!(format(Kind::Integer, &json!(MAX_EXACT + 1)).is_err());
        let cells = |n: &str| {
            crate::cells::Workbook::from_json(&format!(
                r#"{{"sheets": [{{"name": "A", "rows": [[{n}]]}}]}}"#
            ))
        };
        assert!(cells("9007199254740991").is_ok());
        assert!(cells("12345678901234567890").is_err());
        assert!(cells("-9007199254740993").is_err());
    }

    #[test]
    fn dates_from_every_form() {
        assert_eq!(
            parse(Kind::Date, &text("2030-12-31")).unwrap(),
            json!("2030-12-31")
        );
        assert_eq!(
            parse(Kind::Date, &text("12/31/2030")).unwrap(),
            json!("2030-12-31")
        );
        assert_eq!(
            parse(Kind::Date, &text("2030-12-31T00:00:00")).unwrap(),
            json!("2030-12-31")
        );
        // 47848 is 2030-12-31 in the 1900 date system; 61 is 1900-03-01, past the phantom 29 February.
        assert_eq!(
            parse(Kind::Date, &Cell::Number(47_848.0)).unwrap(),
            json!("2030-12-31")
        );
        assert_eq!(
            parse(Kind::Date, &Cell::Number(61.0)).unwrap(),
            json!("1900-03-01")
        );
        assert_eq!(
            parse(Kind::Date, &Cell::Number(1.0)).unwrap(),
            json!("1900-01-01")
        );
        assert!(parse(Kind::Date, &text("2026-02-30")).is_err());
    }

    #[test]
    fn what_we_write_reads_back_the_same() {
        let cases = [
            (Kind::Text, json!("Hall A")),
            (Kind::Integer, json!(24)),
            (Kind::Number, json!(2.5)),
            (Kind::Bool, json!(true)),
            (Kind::Bool, json!(false)),
            (Kind::Days, json!("MWF")),
            (Kind::Time, json!("00:05")),
            (Kind::Time, json!("09:00")),
            (Kind::Time, json!("12:00")),
            (Kind::Time, json!("23:59")),
            (Kind::Date, json!("2030-12-31")),
            (Kind::Date, json!("2000-02-29")),
        ];
        for (kind, v) in cases {
            let cell = format(kind, &v).unwrap().unwrap();
            assert_eq!(parse(kind, &cell).unwrap(), v, "{kind:?} {cell:?}");
        }
        assert_eq!(format(Kind::Time, &Value::Null).unwrap(), None);
        assert!(format(Kind::Time, &json!("9am")).is_err());
    }
}
