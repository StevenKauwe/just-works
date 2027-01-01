//! Systems of linear equations: how far a solution is from the true one, whatever solved it.

use super::near::{Near, exact, sum};

/// A coefficient of an equation, and the value found for its unknown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Term {
    pub a: f64,
    pub x: f64,
}

/// An equation: its terms add up to `b`.
#[derive(Debug, Clone, PartialEq)]
pub struct Equation {
    pub terms: Vec<Term>,
    pub b: f64,
}

fn off(equation: &Equation) -> Near {
    sum(&equation.terms, |t| exact(t.a) * exact(t.x)) - exact(equation.b)
}

/// Every equation holds but for `limit`.
pub fn solves(equations: &[Equation], limit: f64) -> bool {
    equations.iter().all(|e| off(e).within(limit))
}

/// A term of an entry of the product of two matrices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Product {
    pub c: f64,
    pub a: f64,
}

/// An entry of that product, and what it would be were the one matrix the other's inverse.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub products: Vec<Product>,
    pub one: f64,
}

/// A line of that product, and the line of the near-inverse that it is from.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub entries: Vec<Entry>,
    pub inverse: Vec<f64>,
}

/// The near-inverse is off by `part` at most, and its lines add up to `size` at most, signs aside.
pub fn inverts(lines: &[Line], part: f64, size: f64) -> bool {
    lines.iter().all(|l| {
        sum(&l.entries, |e| {
            (sum(&e.products, |p| exact(p.c) * exact(p.a)) - exact(e.one)).abs()
        })
        .within(part)
            && sum(&l.inverse, |c| exact(*c).abs()).within(size)
    })
}

/// The system `a x = b`, row by row, with the values found for `x`.
pub fn equations(a: &[f64], x: &[f64], b: &[f64]) -> Vec<Equation> {
    let n = x.len();
    let terms = |i: usize| {
        (0..n)
            .map(move |j| Term {
                a: a[i * n + j],
                x: x[j],
            })
            .collect()
    };
    (0..n)
        .map(|i| Equation {
            terms: terms(i),
            b: b[i],
        })
        .collect()
}

/// The product of `c` and `a`, both `n` by `n`, for [`inverts`].
pub fn lines(c: &[f64], a: &[f64], n: usize) -> Vec<Line> {
    let entry = |i: usize, j: usize| Entry {
        products: (0..n)
            .map(|k| Product {
                c: c[i * n + k],
                a: a[k * n + j],
            })
            .collect(),
        one: if i == j { 1.0 } else { 0.0 },
    };
    (0..n)
        .map(|i| Line {
            entries: (0..n).map(|j| entry(i, j)).collect(),
            inverse: (0..n).map(|k| c[i * n + k]).collect(),
        })
        .collect()
}
