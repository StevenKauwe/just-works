//! Merit formulas: a small bounded arithmetic language over numeric columns. A formula is data, never executable
//! code: numbers, `[column name]`, `+ - * /`, unary signs, parentheses, `abs(x)`, `min(a, b)`, `max(a, b)` and
//! `coalesce(a, b)` (a, or b where a is missing). A missing value makes the result missing, except through
//! coalesce; dividing by zero or overflowing is an error.

/// The longest formula text, the deepest nesting and the most nodes a formula may have.
const MAX_CHARS: usize = 500;
const MAX_DEPTH: usize = 32;
const MAX_NODES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Func {
    Abs,
    Min,
    Max,
    Coalesce,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Number(f64),
    Ref(String),
    Neg(Box<Expr>),
    Call(Func, Vec<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
}

impl Expr {
    /// The formula's value; `value(name)` gives a column's value, `None` where it is missing.
    pub fn eval(&self, value: &impl Fn(&str) -> Option<f64>) -> Result<Option<f64>, String> {
        let result = match self {
            Expr::Number(v) => Some(*v),
            Expr::Ref(name) => value(name),
            Expr::Neg(e) => e.eval(value)?.map(|v| -v),
            Expr::Call(f, args) => {
                let a = args[0].eval(value)?;
                match f {
                    Func::Abs => a.map(f64::abs),
                    Func::Coalesce => match a {
                        Some(a) => Some(a),
                        None => args[1].eval(value)?,
                    },
                    Func::Min | Func::Max => {
                        let b = args[1].eval(value)?;
                        a.zip(b)
                            .map(|(a, b)| if *f == Func::Min { a.min(b) } else { a.max(b) })
                    }
                }
            }
            Expr::Binary(op, l, r) => match (l.eval(value)?, r.eval(value)?) {
                (Some(a), Some(b)) => Some(match op {
                    Op::Add => a + b,
                    Op::Sub => a - b,
                    Op::Mul => a * b,
                    Op::Div if b == 0. => return Err("Division by zero".into()),
                    Op::Div => a / b,
                }),
                _ => None,
            },
        };
        if result.is_some_and(|v| !v.is_finite()) {
            return Err("Nonfinite formula result".into());
        }
        Ok(result)
    }
}

/// Compile a formula that may refer to the columns in `names`.
pub fn compile_formula(source: &str, names: &[String]) -> Result<Expr, String> {
    if source.len() > MAX_CHARS {
        return Err(format!("Formula limit: {MAX_CHARS} characters"));
    }
    let mut p = Parser {
        text: source.as_bytes(),
        at: 0,
        nodes: 0,
        names,
    };
    let tree = p.parse(0, 0)?;
    p.space();
    if p.at != p.text.len() {
        return Err("Unexpected formula text".into());
    }
    Ok(tree)
}

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
    nodes: usize,
    names: &'a [String],
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.text.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn take(&mut self, ch: u8) -> bool {
        self.space();
        if self.text.get(self.at) == Some(&ch) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn skip_while(&mut self, f: impl Fn(u8) -> bool) -> &str {
        let start = self.at;
        while self.text.get(self.at).is_some_and(|c| f(*c)) {
            self.at += 1;
        }
        // Only ever stops on an ASCII byte or the end, so the slice is whole UTF-8.
        std::str::from_utf8(&self.text[start..self.at]).unwrap_or_default()
    }

    /// An expression whose binary operators all bind at least as tightly as `min` (1: + -, 2: * /, 3: none).
    fn parse(&mut self, min: u8, depth: usize) -> Result<Expr, String> {
        self.nodes += 1;
        if depth > MAX_DEPTH || self.nodes > MAX_NODES {
            return Err("Formula is too complex".into());
        }
        self.space();
        let mut node = match self.text.get(self.at).copied() {
            Some(sign @ (b'+' | b'-')) => {
                self.at += 1;
                let value = self.parse(3, depth + 1)?;
                if sign == b'-' {
                    Expr::Neg(Box::new(value))
                } else {
                    value
                }
            }
            Some(b'(') => {
                self.at += 1;
                let n = self.parse(0, depth + 1)?;
                if !self.take(b')') {
                    return Err("Missing closing parenthesis".into());
                }
                n
            }
            Some(b'[') => {
                self.at += 1;
                let name = self.skip_while(|c| c != b']').to_string();
                if !self.take(b']') {
                    return Err("Missing ]".into());
                }
                if !self.names.contains(&name) {
                    return Err(format!("Unknown numeric source column: {name}"));
                }
                Expr::Ref(name)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                let start = self.at;
                self.skip_while(|c| c.is_ascii_digit() || c == b'.');
                if self
                    .text
                    .get(self.at)
                    .is_some_and(|c| matches!(c, b'e' | b'E'))
                {
                    self.at += 1;
                    if self
                        .text
                        .get(self.at)
                        .is_some_and(|c| matches!(c, b'+' | b'-'))
                    {
                        self.at += 1;
                    }
                    self.skip_while(|c| c.is_ascii_digit());
                }
                let v = std::str::from_utf8(&self.text[start..self.at])
                    .unwrap_or_default()
                    .parse::<f64>()
                    .map_err(|_| "Malformed number")?;
                if !v.is_finite() {
                    return Err("Use finite constants".into());
                }
                Expr::Number(v)
            }
            Some(c) if c.is_ascii_alphabetic() => {
                let f = match self.skip_while(|c| c.is_ascii_alphabetic()) {
                    "abs" => Func::Abs,
                    "min" => Func::Min,
                    "max" => Func::Max,
                    "coalesce" => Func::Coalesce,
                    _ => return Err("Use abs, min, max or coalesce with parentheses".into()),
                };
                if !self.take(b'(') {
                    return Err("Use abs, min, max or coalesce with parentheses".into());
                }
                let mut args = vec![self.parse(0, depth + 1)?];
                while self.take(b',') {
                    args.push(self.parse(0, depth + 1)?);
                }
                if !self.take(b')') || args.len() != if f == Func::Abs { 1 } else { 2 } {
                    return Err("Wrong function arguments".into());
                }
                Expr::Call(f, args)
            }
            _ => {
                return Err(
                    "Use numbers, [column names], + - * /, abs, min, max or coalesce".into(),
                );
            }
        };
        loop {
            self.space();
            let (op, prec) = match self.text.get(self.at) {
                Some(b'+') => (Op::Add, 1),
                Some(b'-') => (Op::Sub, 1),
                Some(b'*') => (Op::Mul, 2),
                Some(b'/') => (Op::Div, 2),
                _ => break,
            };
            if prec < min {
                break;
            }
            self.at += 1;
            let right = self.parse(prec + 1, depth + 1)?;
            node = Expr::Binary(op, Box::new(node), Box::new(right));
        }
        Ok(node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(src: &str, x: Option<f64>) -> Result<Option<f64>, String> {
        compile_formula(src, &["x".into()])?.eval(&|_| x)
    }

    #[test]
    fn precedence_and_missing() {
        assert_eq!(eval("coalesce([x], 0) + 2 * 3", None), Ok(Some(6.)));
        assert_eq!(eval("[x] + 1", None), Ok(None));
        assert_eq!(eval("-[x] * 2 - 1", Some(3.)), Ok(Some(-7.)));
        assert_eq!(eval("10 - 4 - 3", None), Ok(Some(3.)));
        assert_eq!(eval("8 / 4 / 2", None), Ok(Some(1.)));
        assert_eq!(
            eval("max(min([x], 2), abs(-1.5e0))", Some(9.)),
            Ok(Some(2.))
        );
        assert!(compile_formula("fetch([x])", &["x".into()]).is_err());
        assert!(compile_formula("[y]", &["x".into()]).is_err());
        assert!(compile_formula("abs(1, 2)", &[]).is_err());
        assert!(compile_formula("1.2.3", &[]).is_err());
        assert!(compile_formula("(1", &[]).is_err());
    }

    #[test]
    fn errors_and_limits() {
        assert!(eval("1 / ([x] - 1)", Some(1.)).is_err());
        assert!(eval("1e308 * 10", None).is_err());
        assert!(compile_formula(&"(".repeat(40), &[]).is_err());
        assert!(compile_formula(&"1+".repeat(300), &[]).is_err());
    }
}
