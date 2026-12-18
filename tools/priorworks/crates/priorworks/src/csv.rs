//! Reading a CSV table into numbers the way the reference treats a data frame: numeric columns stay numbers
//! (empty, `NA`, `NaN`, `?` mean missing), any other column is a category and becomes the rank of its value among
//! the training values in sorted order (missing or never-seen values become -1). Categorical columns are placed
//! before numeric ones, as the reference's column transformer does.

use std::io;

fn bad(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Split CSV text into rows of fields. Handles quoted fields with doubled quotes; a field may contain newlines.
/// Blank lines are skipped. Text that ends inside a quoted field is refused; record numbers count nonblank records,
/// including the header, not physical lines.
pub fn parse(text: &str) -> io::Result<Vec<Vec<String>>> {
    let mut rows = Vec::new();
    let (mut row, mut field, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            ('\r', false) => {}
            _ => field.push(c),
        }
    }
    if quoted {
        let row = rows.iter().filter(|r| !is_blank(r)).count() + 1;
        return Err(bad(format!("row {row}: unclosed quoted CSV field")));
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|r| !is_blank(r));
    Ok(rows)
}

/// Refuse a row whose field count differs from the header's (rows are numbered as `parse` numbers them).
fn same_width(rows: &[Vec<String>]) -> io::Result<()> {
    let Some((head, body)) = rows.split_first() else { return Ok(()) };
    match body.iter().enumerate().find(|(_, r)| r.len() != head.len()) {
        Some((i, r)) => Err(bad(format!("row {} has {} fields, the header has {}", i + 2, r.len(), head.len()))),
        None => Ok(()),
    }
}

fn is_blank(row: &[String]) -> bool {
    row.len() == 1 && row[0].is_empty()
}

fn missing(s: &str) -> bool {
    let s = s.trim();
    s.is_empty() || s == "?" || s.eq_ignore_ascii_case("na") || s.eq_ignore_ascii_case("nan") || s.eq_ignore_ascii_case("null")
}

/// How a table's columns turn into numbers, learned from the training file and stored with the fitted model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Schema {
    pub target: String,
    /// The target's distinct values in class-index order.
    pub labels: Vec<String>,
    /// Feature columns in model order: name, and for a categorical column its sorted categories.
    pub columns: Vec<(String, Option<Vec<String>>)>,
}

/// Whether imported CSV metadata attests to the current fit format.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchemaProvenance {
    Current,
    /// The simple unmarked text is decoder-neutral, but its original training CSV was not checked again.
    UnmarkedPlain,
}

/// Write one schema field: a backslash, tab, line feed or carriage return in it is escaped, so every record stays
/// one line of tab-separated fields.
fn escape(out: &mut String, value: &str) {
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
}

/// Read one schema field written by `escape`.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

impl Schema {
    /// Changes to the CSV fit format or validation must not reuse the old fit cache key.
    pub const FIT_EPOCH: &str = "priorworks-csv-schema-1";

    /// An epoch line followed by one record per line: `target`, each `label`, then each column as `num` or `cat` with its categories, fields
    /// separated by tabs and escaped by `escape`.
    pub fn to_text(&self) -> String {
        let mut out = String::from(Self::FIT_EPOCH);
        out.push('\n');
        let mut record = |kind: &str, fields: &mut dyn Iterator<Item = &String>| {
            out.push_str(kind);
            for f in fields {
                out.push('\t');
                escape(&mut out, f);
            }
            out.push('\n');
        };
        record("target", &mut std::iter::once(&self.target));
        for l in &self.labels {
            record("label", &mut std::iter::once(l));
        }
        for (name, cats) in &self.columns {
            match cats {
                None => record("num", &mut std::iter::once(name)),
                Some(c) => record("cat", &mut std::iter::once(name).chain(c)),
            }
        }
        out
    }

    /// Decode current fitted CSV metadata. Unmarked imports are accepted only where both historic decoders
    /// agree on the on-disk text. Their original training provenance still cannot be established.
    pub fn from_text(text: &str) -> io::Result<(Self, SchemaProvenance)> {
        let refit = || bad("this fitted model's CSV schema cannot be verified; refit it from the original CSV".into());
        let (body, provenance) = if let Some(body) = text.strip_prefix(Self::FIT_EPOCH).and_then(|rest| rest.strip_prefix('\n')) {
            (body, SchemaProvenance::Current)
        } else if text.starts_with("target\t") && !text.contains('\\') {
            (text, SchemaProvenance::UnmarkedPlain)
        } else {
            return Err(refit());
        };
        if !body.starts_with("target\t") {
            return Err(refit());
        }
        let mut s = Schema::default();
        for line in body.lines() {
            let mut p = line.split('\t').map(unescape);
            match (p.next().as_deref(), p.next()) {
                (Some("target"), Some(t)) => s.target = t,
                (Some("label"), Some(l)) => s.labels.push(l),
                (Some("num"), Some(n)) => s.columns.push((n, None)),
                (Some("cat"), Some(n)) => s.columns.push((n, Some(p.collect()))),
                _ => {}
            }
        }
        if provenance == SchemaProvenance::UnmarkedPlain && s.to_text().split_once('\n').map(|(_, tail)| tail) != Some(body) {
            return Err(refit());
        }
        Ok((s, provenance))
    }

    /// Learn the schema from training rows (first row is the header) and return it with the features
    /// (`[rows][columns]`) and class indices.
    pub fn learn(rows: &[Vec<String>], target: &str) -> io::Result<(Schema, Vec<f64>, Vec<usize>)> {
        let head = rows.first().ok_or_else(|| bad("empty table".into()))?;
        let ti = head.iter().position(|h| h.trim() == target).ok_or_else(|| bad(format!("no column named {target}; columns are {head:?}")))?;
        let body = &rows[1..];
        same_width(rows)?;
        // labels: sorted as numbers if they all are numbers, as text otherwise
        let mut labels: Vec<String> = body.iter().map(|r| r[ti].trim().to_string()).collect();
        if labels.iter().any(|l| missing(l)) {
            return Err(bad("the target column has missing values".into()));
        }
        let numeric = labels.iter().all(|l| l.parse::<f64>().is_ok());
        labels.sort_by(|a, b| if numeric { a.parse::<f64>().unwrap().total_cmp(&b.parse::<f64>().unwrap()) } else { a.cmp(b) });
        labels.dedup();
        let (mut cats, mut nums) = (Vec::new(), Vec::new());
        for (j, name) in head.iter().enumerate().filter(|(j, _)| *j != ti) {
            let is_num = body.iter().all(|r| missing(&r[j]) || r[j].trim().parse::<f64>().is_ok());
            if is_num {
                nums.push((j, name.trim().to_string(), None));
            } else {
                let mut c: Vec<String> = body.iter().filter(|r| !missing(&r[j])).map(|r| r[j].trim().to_string()).collect();
                c.sort();
                c.dedup();
                cats.push((j, name.trim().to_string(), Some(c)));
            }
        }
        let schema = Schema { target: target.to_string(), labels, columns: cats.into_iter().chain(nums).map(|(_, n, c)| (n, c)).collect() };
        let x = schema.features(rows)?;
        let y = body.iter().map(|r| schema.labels.iter().position(|l| l == r[ti].trim()).unwrap()).collect();
        Ok((schema, x, y))
    }

    /// For a numeric target (regression): the schema (no labels), the features and the target values.
    pub fn learn_numeric(rows: &[Vec<String>], target: &str) -> io::Result<(Schema, Vec<f64>, Vec<f64>)> {
        let head = rows.first().ok_or_else(|| bad("empty table".into()))?;
        let ti = head.iter().position(|h| h.trim() == target).ok_or_else(|| bad(format!("no column named {target}; columns are {head:?}")))?;
        let y = rows[1..]
            .iter()
            .enumerate()
            .map(|(i, r)| r.get(ti).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).ok_or_else(|| bad(format!("row {}: the target is not a number", i + 2))))
            .collect::<io::Result<Vec<f64>>>()?;
        // learn the columns as usual, with every row given the same stand-in label
        let mut relabelled = rows.to_vec();
        relabelled[1..].iter_mut().for_each(|r| r[ti] = "0".into());
        let (mut schema, x, _) = Schema::learn(&relabelled, target)?;
        schema.labels.clear();
        Ok((schema, x, y))
    }

    /// Features (`[rows][columns]`) of a table with a header, by column name; the target column need not be there.
    /// A row with a different number of fields than the header is refused; an explicit empty field is missing.
    pub fn features(&self, rows: &[Vec<String>]) -> io::Result<Vec<f64>> {
        let head = rows.first().ok_or_else(|| bad("empty table".into()))?;
        same_width(rows)?;
        let at: Vec<usize> = self.columns.iter().map(|(n, _)| head.iter().position(|h| h.trim() == n).ok_or_else(|| bad(format!("the table has no column named {n}")))).collect::<io::Result<_>>()?;
        let mut x = Vec::with_capacity((rows.len() - 1) * at.len());
        for (i, r) in rows[1..].iter().enumerate() {
            for (&j, (name, cats)) in at.iter().zip(&self.columns) {
                let cell = r[j].trim();
                x.push(match cats {
                    Some(c) => c.binary_search_by(|v| v.as_str().cmp(cell)).map(|k| k as f64).unwrap_or(-1.0),
                    None if missing(cell) => f64::NAN,
                    None => cell.parse::<f64>().map_err(|_| bad(format!("row {}, column {name}: '{cell}' is not a number (the column was numeric when fitting)", i + 2)))?,
                });
            }
        }
        Ok(x)
    }
}

/// What a column of a table looks like, for showing to a person before they choose a target.
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnInfo {
    pub name: String,
    /// Every non-missing cell reads as a number.
    pub numeric: bool,
    /// Distinct non-missing values.
    pub distinct: usize,
    pub missing: usize,
    /// The first few distinct values, in order of appearance.
    pub examples: Vec<String>,
}

/// Describe each column of parsed rows (first row is the header), by the same rules `Schema::learn` applies.
pub fn describe(rows: &[Vec<String>]) -> io::Result<Vec<ColumnInfo>> {
    let head = rows.first().ok_or_else(|| bad("the table is empty".into()))?;
    let body = &rows[1..];
    same_width(rows)?;
    for (j, name) in head.iter().enumerate() {
        if head[..j].iter().any(|h| h.trim() == name.trim()) {
            return Err(bad(format!("two columns are both named '{}'; column names must differ", name.trim())));
        }
    }
    Ok(head
        .iter()
        .enumerate()
        .map(|(j, name)| {
            let cells: Vec<&str> = body.iter().map(|r| r[j].trim()).filter(|c| !missing(c)).collect();
            let mut seen = std::collections::HashSet::new();
            let mut examples = Vec::new();
            for c in &cells {
                if seen.insert(*c) && examples.len() < 4 {
                    examples.push(c.to_string());
                }
            }
            ColumnInfo { name: name.trim().to_string(), numeric: cells.iter().all(|c| c.parse::<f64>().is_ok()), distinct: seen.len(), missing: body.len() - cells.len(), examples }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_inputs_stop_before_predicting() {
        let (schema, _) = Schema::from_text("target\ty\nnum\ta\ncat\tb\tone\n").unwrap();
        let bad_quote = "a,b\n1,\"two\nlines\"\n\n2,\"open";
        assert_eq!(parse(bad_quote).unwrap_err().to_string(), "row 3: unclosed quoted CSV field");
        assert_eq!(parse("\"").unwrap_err().to_string(), "row 1: unclosed quoted CSV field");
        let short = "a,b\n1,\"two\nlines\"\n\n2";
        let long = "a,b\n1,one\n2,one,extra";
        assert_eq!(schema.features(&parse(short).unwrap()).unwrap_err().to_string(), "row 3 has 1 fields, the header has 2");
        assert_eq!(schema.features(&parse(long).unwrap()).unwrap_err().to_string(), "row 3 has 3 fields, the header has 2");
        let legitimate = "b,extra,a\r\n\"two\r\nlines\",x,1\r\none,\"a \"\"quote\"\"\",\r\n";
        let rows = parse(legitimate).unwrap();
        let x = schema.features(&rows).unwrap();
        assert_eq!(&x[..2], &[1., -1.]);
        assert!(x[2].is_nan());
        assert_eq!(x[3], 0.);
    }

    #[test]
    fn unmarked_schema_import_requires_decoder_neutral_text() {
        let print = "target\ty\nlabel\t0\nlabel\t1\ncat\tsite\tnorth\tsouth\nnum\tsize\n";
        let (schema, provenance) = Schema::from_text(print).unwrap();
        assert_eq!(provenance, SchemaProvenance::UnmarkedPlain);
        assert_eq!(schema.features(&parse("site,size\nnorth,12\n").unwrap()).unwrap(), [0.0, 12.0]);
        assert_eq!(Schema::from_text(&schema.to_text()).unwrap(), (schema, SchemaProvenance::Current));
        for text in ["target\ty\ncat\tsite\tnorth\\north\tsouth\n", "target\ty\ncat\tsite\tnorth\north\tsouth\n", "priorworks-csv-schema-99\ntarget\ty\nnum\tsize\n"] {
            assert!(Schema::from_text(text).unwrap_err().to_string().contains("refit"), "{text:?}");
        }
    }

    #[test]
    fn learn_and_reuse() {
        let rows = parse("a,kind,y\n1.5,red,yes\n,\"blue, dark\",no\n3,red,yes\n").unwrap();
        let (s, x, y) = Schema::learn(&rows, "y").unwrap();
        assert_eq!(s.labels, ["no", "yes"]);
        assert_eq!(y, [1, 0, 1]);
        // categorical column first; "blue, dark" < "red"
        assert_eq!(x[0], 1.0);
        assert_eq!(x[2], 0.0);
        assert!(x[3].is_nan());
        assert_eq!(Schema::from_text(&s.to_text()).unwrap(), (s.clone(), SchemaProvenance::Current));
        let t = s.features(&parse("kind,a\ngreen,2\n").unwrap()).unwrap();
        assert_eq!(t, [-1.0, 2.0]);
        let d = describe(&rows).unwrap();
        assert_eq!((d[0].numeric, d[0].distinct, d[0].missing), (true, 2, 1));
        assert_eq!((d[1].numeric, d[1].distinct, d[1].examples.len()), (false, 2, 2));
        assert!(describe(&parse("a,a\n1,2\n").unwrap()).is_err());
    }
}
