//! Which part of a model is meant: `x=min`, `z>12`, `x=0..5,y<3`, `near=10,4,0,2.5`.
use crate::Error;
use serde::Serialize;
use std::str::FromStr;

/// Some of a model's surface and inside: where it is held or pushed. Written as text, in the model's own millimetres:
///
/// - `x=min`, `z=max`: the lowest or highest end along an axis;
/// - `x<5`, `y>-2`, `z=3..8`: a side of a plane, or between two;
/// - `near=10,4,0,2.5`: within 2.5 mm of the point (10, 4, 0);
/// - `x=min,z>4`: where all of these are true.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(into = "String")]
pub struct Region(Vec<Test>);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Test {
    Low(usize),
    High(usize),
    Between(usize, f64, f64),
    Near([f64; 3], f64),
}

impl Region {
    /// The part of the model within `radius` of a point.
    pub fn near(point: [f64; 3], radius: f64) -> Region {
        Region(vec![Test::Near(point, radius)])
    }

    /// The same place once axis `k` is called `(k + by) % 3`.
    pub(crate) fn renamed(&self, by: usize) -> Region {
        let axis = |k: usize| (k + by) % 3;
        Region(
            self.0
                .iter()
                .map(|t| match *t {
                    Test::Low(k) => Test::Low(axis(k)),
                    Test::High(k) => Test::High(axis(k)),
                    Test::Between(k, low, high) => Test::Between(axis(k), low, high),
                    Test::Near(c, r) => Test::Near(crate::ways::renamed(c, by), r),
                })
                .collect(),
        )
    }

    /// Whether a point is in it, for a model from `min` to `max`, give or take `slack` along each axis.
    pub(crate) fn has(&self, p: [f64; 3], min: [f64; 3], max: [f64; 3], slack: [f64; 3]) -> bool {
        self.0.iter().all(|t| match *t {
            Test::Low(k) => p[k] <= min[k] + slack[k],
            Test::High(k) => p[k] >= max[k] - slack[k],
            Test::Between(k, low, high) => p[k] >= low - slack[k] && p[k] <= high + slack[k],
            Test::Near(c, r) => {
                let far: f64 = (0..3).map(|k| (p[k] - c[k]).powi(2)).sum();
                far <= (r + slack[0].max(slack[1]).max(slack[2])).powi(2)
            }
        })
    }
}

fn number(text: &str) -> Result<f64, Error> {
    let n: f64 = text
        .trim()
        .parse()
        .map_err(|_| Error::new(format!("{text:?} is not a number")))?;
    if n.is_finite() {
        Ok(n)
    } else {
        Err(Error::new(format!("{text:?} is not a number")))
    }
}

impl FromStr for Region {
    type Err = Error;

    fn from_str(text: &str) -> Result<Region, Error> {
        let bad = || {
            Error::new(format!(
                "{text:?} is no place on a model: write x=min, z=max, x<5, y>2, z=3..8, near=X,Y,Z,RADIUS, or several \
                 with commas"
            ))
        };
        let mut tests = Vec::new();
        let mut rest = text.trim();
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix("near=") {
                let mut parts = after.splitn(5, ',');
                let mut next = || parts.next().ok_or_else(bad).and_then(number);
                let (at, radius) = ([next()?, next()?, next()?], next()?);
                if radius < 0.0 {
                    return Err(bad());
                }
                tests.push(Test::Near(at, radius));
                rest = parts.next().unwrap_or("").trim_start();
                continue;
            }
            let (one, after) = rest.split_once(',').unwrap_or((rest, ""));
            rest = after.trim_start();
            let one = one.trim();
            let axis = match one.chars().next() {
                Some('x') => 0,
                Some('y') => 1,
                Some('z') => 2,
                _ => return Err(bad()),
            };
            let value = one[1..].trim_start();
            tests.push(if let Some(high) = value.strip_prefix('<') {
                Test::Between(axis, f64::NEG_INFINITY, number(high)?)
            } else if let Some(low) = value.strip_prefix('>') {
                Test::Between(axis, number(low)?, f64::INFINITY)
            } else {
                match value.strip_prefix('=').ok_or_else(bad)?.trim() {
                    "min" => Test::Low(axis),
                    "max" => Test::High(axis),
                    span => {
                        let (low, high) = span.split_once("..").unwrap_or((span, span));
                        let (low, high) = (number(low)?, number(high)?);
                        if low > high {
                            return Err(bad());
                        }
                        Test::Between(axis, low, high)
                    }
                }
            });
        }
        if tests.is_empty() {
            return Err(bad());
        }
        Ok(Region(tests))
    }
}

impl From<Region> for String {
    fn from(region: Region) -> String {
        let axis = |k: usize| ["x", "y", "z"][k];
        let each: Vec<String> = region
            .0
            .iter()
            .map(|t| match *t {
                Test::Low(k) => format!("{}=min", axis(k)),
                Test::High(k) => format!("{}=max", axis(k)),
                Test::Between(k, low, high) if low == f64::NEG_INFINITY => {
                    format!("{}<{high}", axis(k))
                }
                Test::Between(k, low, high) if high == f64::INFINITY => {
                    format!("{}>{low}", axis(k))
                }
                Test::Between(k, low, high) => format!("{}={low}..{high}", axis(k)),
                Test::Near([x, y, z], r) => format!("near={x},{y},{z},{r}"),
            })
            .collect();
        each.join(",")
    }
}

/// A direction written as `+x`, `-z` or `1,0,-2`, made one long.
pub fn direction(text: &str) -> Result<[f64; 3], Error> {
    let text = text.trim();
    let (sign, name) = match text.strip_prefix('-') {
        Some(name) => (-1.0, name),
        None => (1.0, text.strip_prefix('+').unwrap_or(text)),
    };
    if let Some(k) = ["x", "y", "z"].iter().position(|a| *a == name) {
        let mut d = [0.0; 3];
        d[k] = sign;
        return Ok(d);
    }
    let bad = || Error::new(format!("{text:?} is no direction: write -z, +x or 1,0,-2"));
    let each: Vec<f64> = text
        .split(',')
        .map(number)
        .collect::<Result<_, _>>()
        .map_err(|_| bad())?;
    let d: [f64; 3] = each.try_into().map_err(|_| bad())?;
    unit(d).ok_or_else(bad)
}

pub(crate) fn unit(d: [f64; 3]) -> Option<[f64; 3]> {
    let long = d.iter().map(|c| c * c).sum::<f64>().sqrt();
    (long > 0.0 && long.is_finite()).then(|| d.map(|c| c / long))
}
