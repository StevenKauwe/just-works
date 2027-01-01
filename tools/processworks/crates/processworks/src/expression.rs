//! Small formulas over the results of a flowsheet: `units.heater.heat + 2 * streams.top.flow`.
//!
//! Numbers, `+ - * / ^`, parentheses, `min`, `max`, `abs`, `sqrt`, `ln`, `exp`, and paths into the results (see
//! [`crate::Solution::to_json`]): names joined by dots. A name with a space or a sign in it goes in quotes,
//! `streams.top.z.'carbon dioxide'`; a plain one may hold hyphens (`streams.off-gas.flow`), so a minus after a path
//! needs a space before it.

use crate::{Error, Result};
use std::fmt;

/// Names joined by dots, from the outermost in: `units.heater.heat`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Path(Vec<String>);

impl Path {
    pub fn parse(text: &str) -> Result<Self> {
        let mut reader = Reader::new(text);
        let path = reader.path()?;
        reader.end()?;
        Ok(path)
    }

    pub fn names(&self) -> &[String] {
        &self.0
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, name) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(".")?;
            }
            if !name.is_empty() && name.chars().all(plain) {
                f.write_str(name)?;
            } else {
                let quote = if name.contains('\'') { '"' } else { '\'' };
                write!(f, "{quote}{name}{quote}")?;
            }
        }
        Ok(())
    }
}

/// What a name can hold without quotes.
fn plain(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

#[derive(Debug, Clone)]
enum Op {
    Number(f64),
    Path(Path),
    Unary(fn(f64) -> f64),
    Binary(fn(f64, f64) -> f64),
}

/// A formula, ready to be worked out.
#[derive(Debug, Clone)]
pub struct Expression {
    text: String,
    /// In postfix order, so that no formula, however deep, needs recursion to work out.
    ops: Vec<Op>,
}

impl fmt::Display for Expression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl Expression {
    pub fn parse(text: &str) -> Result<Self> {
        let mut reader = Reader::new(text);
        reader.sum()?;
        reader.end()?;
        Ok(reader.finish(text))
    }

    /// Every path in it.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.ops.iter().filter_map(|op| match op {
            Op::Path(path) => Some(path),
            _ => None,
        })
    }

    /// The path, when it is one and nothing else.
    pub fn as_path(&self) -> Option<&Path> {
        match &self.ops[..] {
            [Op::Path(path)] => Some(path),
            _ => None,
        }
    }

    /// Its value, with `get` giving that of each path. An operation without a finite answer is an error.
    pub fn value(&self, get: impl Fn(&Path) -> Result<f64>) -> Result<f64> {
        let mut stack: Vec<f64> = Vec::new();
        for op in &self.ops {
            // The parser only writes operations that find their operands.
            let mut pop = || stack.pop().unwrap_or(f64::NAN);
            let value = match op {
                Op::Number(x) => *x,
                Op::Path(path) => get(path)?,
                Op::Unary(f) => f(pop()),
                Op::Binary(f) => {
                    let right = pop();
                    f(pop(), right)
                }
            };
            if !value.is_finite() {
                return Err(Error::OutOfRange(format!(
                    "\"{self}\" has no value there (a division by zero, or a logarithm or root of a negative number)"
                )));
            }
            stack.push(value);
        }
        Ok(stack.pop().unwrap_or(f64::NAN))
    }
}

/// How the sides of a [`Condition`] compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    AtMost,
    AtLeast,
    Equal,
}

/// Something that has to hold: `streams.top.z.benzene >= 0.99`.
#[derive(Debug, Clone)]
pub struct Condition {
    pub left: Expression,
    pub relation: Relation,
    pub right: Expression,
}

impl Condition {
    pub fn parse(text: &str) -> Result<Self> {
        let signs = [
            ("<=", Relation::AtMost),
            (">=", Relation::AtLeast),
            ("=", Relation::Equal),
        ];
        let (at, sign, relation) = signs
            .iter()
            .find_map(|(sign, relation)| text.find(sign).map(|at| (at, sign, *relation)))
            .ok_or_else(|| Error::input(format!("\"{text}\" needs one of <=, >= and =")))?;
        Ok(Condition {
            left: Expression::parse(text[..at].trim())?,
            relation,
            right: Expression::parse(text[at + sign.len()..].trim())?,
        })
    }
}

impl fmt::Display for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = match self.relation {
            Relation::AtMost => "<=",
            Relation::AtLeast => ">=",
            Relation::Equal => "=",
        };
        write!(f, "{} {sign} {}", self.left, self.right)
    }
}

/// How deep parentheses, signs and powers can go.
const DEEPEST: usize = 100;

struct Reader<'a> {
    text: &'a str,
    /// How far it has read, in bytes.
    at: usize,
    depth: usize,
    ops: Vec<Op>,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Self {
        Reader {
            text,
            at: 0,
            depth: 0,
            ops: Vec::new(),
        }
    }

    fn finish(self, text: &str) -> Expression {
        Expression {
            text: text.to_owned(),
            ops: self.ops,
        }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn skip_space(&mut self) {
        self.at = self.text.len() - self.rest().trim_start().len();
    }

    /// Step over `c` (after any space) if it is next.
    fn take(&mut self, c: char) -> bool {
        self.skip_space();
        let found = self.rest().starts_with(c);
        if found {
            self.at += c.len_utf8();
        }
        found
    }

    /// Read on while `keep` holds.
    fn run(&mut self, keep: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|c| !keep(c)).unwrap_or(rest.len());
        self.at += end;
        &rest[..end]
    }

    fn fail<T>(&self, expected: &str) -> Result<T> {
        let found = match self.rest().chars().next() {
            Some(_) => format!("\"{}\"", self.rest().chars().take(20).collect::<String>()),
            None => "its end".to_owned(),
        };
        Err(Error::input(format!(
            "in \"{}\": expected {expected}, found {found}",
            self.text
        )))
    }

    fn end(&mut self) -> Result<()> {
        self.skip_space();
        if self.rest().is_empty() {
            Ok(())
        } else {
            self.fail("an operator or the end")
        }
    }

    fn sum(&mut self) -> Result<()> {
        self.product()?;
        loop {
            let f: fn(f64, f64) -> f64 = if self.take('+') {
                |a, b| a + b
            } else if self.take('-') {
                |a, b| a - b
            } else {
                return Ok(());
            };
            self.product()?;
            self.ops.push(Op::Binary(f));
        }
    }

    fn product(&mut self) -> Result<()> {
        self.signed()?;
        loop {
            let f: fn(f64, f64) -> f64 = if self.take('*') {
                |a, b| a * b
            } else if self.take('/') {
                |a, b| a / b
            } else {
                return Ok(());
            };
            self.signed()?;
            self.ops.push(Op::Binary(f));
        }
    }

    /// A sign binds less than a power: `-2^2` is −4.
    fn signed(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err(Error::input("a formula nested too deeply"));
        }
        if self.take('-') {
            self.signed()?;
            self.ops.push(Op::Unary(|x| -x));
        } else {
            self.atom()?;
            if self.take('^') {
                self.signed()?;
                self.ops.push(Op::Binary(f64::powf));
            }
        }
        self.depth -= 1;
        Ok(())
    }

    fn atom(&mut self) -> Result<()> {
        if self.take('(') {
            self.sum()?;
            return self.close();
        }
        self.skip_space();
        match self.rest().chars().next() {
            Some(c) if c.is_ascii_digit() || c == '.' => self.number(),
            Some(c) if c.is_alphabetic() => {
                let start = self.at;
                let name = self.run(|c| c.is_alphanumeric() || c == '_');
                if self.take('(') {
                    self.function(name)
                } else {
                    self.at = start;
                    let path = self.path()?;
                    self.ops.push(Op::Path(path));
                    Ok(())
                }
            }
            _ => self.fail("a number, a path or \"(\""),
        }
    }

    fn close(&mut self) -> Result<()> {
        if self.take(')') {
            Ok(())
        } else {
            self.fail("\")\"")
        }
    }

    fn number(&mut self) -> Result<()> {
        let start = self.at;
        self.run(|c| c.is_ascii_digit() || c == '.');
        let mantissa = self.at;
        if self.rest().starts_with(['e', 'E']) {
            self.at += 1;
            if self.rest().starts_with(['+', '-']) {
                self.at += 1;
            }
            if self.run(|c| c.is_ascii_digit()).is_empty() {
                self.at = mantissa;
            }
        }
        match self.text[start..self.at].parse::<f64>() {
            Ok(x) if x.is_finite() => {
                self.ops.push(Op::Number(x));
                Ok(())
            }
            _ => {
                self.at = start;
                self.fail("a number")
            }
        }
    }

    fn function(&mut self, name: &str) -> Result<()> {
        let two: Option<fn(f64, f64) -> f64> = match name {
            "min" => Some(f64::min),
            "max" => Some(f64::max),
            _ => None,
        };
        if let Some(f) = two {
            self.sum()?;
            while self.take(',') {
                self.sum()?;
                self.ops.push(Op::Binary(f));
            }
            return self.close();
        }
        let f: fn(f64) -> f64 = match name {
            "abs" => f64::abs,
            "sqrt" => f64::sqrt,
            "ln" => f64::ln,
            "exp" => f64::exp,
            _ => {
                return Err(Error::input(format!(
                    "in \"{}\": no function is called \"{name}\"; there are min, max, abs, sqrt, ln and exp",
                    self.text
                )));
            }
        };
        self.sum()?;
        self.close()?;
        self.ops.push(Op::Unary(f));
        Ok(())
    }

    fn path(&mut self) -> Result<Path> {
        self.skip_space();
        let mut names = Vec::new();
        loop {
            let quote = self.rest().chars().next().filter(|c| "'\"".contains(*c));
            let name = if let Some(quote) = quote {
                self.at += 1;
                let name = self.run(|c| c != quote);
                if !self.rest().starts_with(quote) {
                    return self.fail("a closing quote");
                }
                self.at += 1;
                name
            } else {
                self.run(plain)
            };
            if name.is_empty() {
                return self.fail("a name");
            }
            names.push(name.to_owned());
            if !self.rest().starts_with('.') {
                return Ok(Path(names));
            }
            self.at += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(text: &str) -> Result<f64> {
        Expression::parse(text)?.value(|path| match path.to_string().as_str() {
            "streams.off-gas.flow" => Ok(3.0),
            "a.'carbon dioxide'.2" => Ok(5.0),
            other => Err(Error::input(format!("no {other}"))),
        })
    }

    #[test]
    fn follows_the_rules_of_arithmetic() {
        for (text, want) in [
            ("1 + 2 * 3 - 4 / 8", 6.5),
            ("8 / 4 / 2 - 1 - 1", -1.0),
            ("-2^2 + 2^-1 + 2^3^2", 508.5),
            ("--3 * -(1.5e1 + .5)", -46.5),
            (
                "max(1, 2, 3) * min(4, 5) + sqrt(abs(-16)) + ln(exp(2))",
                18.0,
            ),
            ("2 * streams.off-gas.flow - 1", 5.0),
            ("a.\"carbon dioxide\".2 / 5", 1.0),
        ] {
            let got = value(text).unwrap();
            assert!((got - want).abs() < 1e-12, "{text}: {got}");
        }
    }

    #[test]
    fn nonsense_is_an_error_not_a_number() {
        let deep = "(".repeat(100_000);
        let signs = "-".repeat(100_000);
        for text in [
            "", "1 +", "(1", "1)", "1 2", "foo(1)", "1..2", "a.", "a.'b", "1/0", "1/(1/0)",
            "ln(0)", "sqrt(-1)", "1e999", "$", "min()", "a.b", &deep, &signs,
        ] {
            assert!(value(text).is_err(), "{text}");
        }
        // Long is fine.
        assert_eq!(value(&vec!["1"; 50_000].join("+")).unwrap(), 50_000.0);
    }

    #[test]
    fn conditions_have_two_sides() {
        let c = Condition::parse("a.b * 2 >= 0.99").unwrap();
        assert_eq!(c.relation, Relation::AtLeast);
        assert_eq!(c.to_string(), "a.b * 2 >= 0.99");
        for text in ["a.b", "a.b > 1", "<= 1", "1 <= 2 <= 3"] {
            assert!(Condition::parse(text).is_err(), "{text}");
        }
    }
}
