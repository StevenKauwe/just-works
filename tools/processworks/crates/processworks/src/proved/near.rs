//! Numbers that carry a bound on their error.
//!
//! [`Near`] is a double `v` and a bound `e`: the number that it stands for is no further than `e` from `v`. Every
//! operation works out its own rounding error and passes on that of its operands, so a formula written with them ends
//! in a number and in how far that can be from the formula worked out without any rounding. That the bounds hold is
//! proved (`proofs/src/Near.antt`). Exponentials and logarithms come from multiplication alone, and trust nothing of the
//! platform's mathematics library.
//!
//! What can't be bounded (a division by something that may be zero, a number beyond 2²⁰⁰) is [`UNKNOWN`], and stays so.

use std::ops::{Add, Div, Mul, Neg, Sub};

/// A number known to within `e` of `v`; not known at all where `e` is infinite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Near {
    pub v: f64,
    pub e: f64,
}

/// The largest number, and the largest error, that count as known: 2²⁰⁰.
const MOST: f64 = 1.606_938_044_258_990_3e60;
/// The smallest divisor: 2⁻²⁰⁰.
const LEAST: f64 = 6.223_015_277_861_142e-61;
/// 2⁻⁵²: an operation's rounding error is at most half of this, for each unit of its result.
const ULP: f64 = f64::EPSILON;
/// 1 + 2⁻⁴⁵, which makes up for the rounding of the bounds themselves.
const MORE: f64 = 1.000_000_000_000_028_4;
/// 2⁻⁶⁰⁰: more than what is lost where results are too small to be rounded in proportion.
const FLOOR: f64 = 2.409_919_865_102_884e-181;

pub const UNKNOWN: Near = Near {
    v: 0.0,
    e: f64::INFINITY,
};

/// A double, which is known exactly.
pub fn exact(x: f64) -> Near {
    if x.abs() <= MOST {
        Near { v: x, e: 0.0 }
    } else {
        UNKNOWN
    }
}

/// `v`, which one operation gave, where what went into it can have moved it by `m`.
fn near(v: f64, m: f64) -> Near {
    let e = (m + v.abs() * ULP) * MORE + FLOOR;
    if v.abs() <= MOST && e <= MOST {
        Near { v, e }
    } else {
        UNKNOWN
    }
}

/// What stands for a number that is no further than `by` from the one that `x` stands for.
fn wider(x: Near, by: f64) -> Near {
    if x.known() {
        near(x.v, x.e + by)
    } else {
        UNKNOWN
    }
}

impl Add for Near {
    type Output = Near;
    fn add(self, o: Near) -> Near {
        if self.known() && o.known() {
            near(self.v + o.v, self.e + o.e)
        } else {
            UNKNOWN
        }
    }
}

impl Sub for Near {
    type Output = Near;
    fn sub(self, o: Near) -> Near {
        if self.known() && o.known() {
            near(self.v - o.v, self.e + o.e)
        } else {
            UNKNOWN
        }
    }
}

impl Neg for Near {
    type Output = Near;
    fn neg(self) -> Near {
        Near {
            v: -self.v,
            e: self.e,
        }
    }
}

impl Mul for Near {
    type Output = Near;
    fn mul(self, o: Near) -> Near {
        if self.known() && o.known() {
            near(
                self.v * o.v,
                (self.v.abs() + self.e) * o.e + o.v.abs() * self.e,
            )
        } else {
            UNKNOWN
        }
    }
}

impl Div for Near {
    type Output = Near;
    fn div(self, o: Near) -> Near {
        if self.known() && o.known() && LEAST <= o.v.abs() && o.e + o.e <= o.v.abs() {
            let q = self.v / o.v;
            near(q, (self.e + q.abs() * o.e) / (o.v.abs() - o.e))
        } else {
            UNKNOWN
        }
    }
}

impl Near {
    pub fn known(self) -> bool {
        self.e <= MOST
    }

    /// How far from zero it can be, at most.
    pub fn size(self) -> f64 {
        (self.v.abs() + self.e) * MORE + FLOOR
    }

    /// No more than `limit` away from zero, for certain.
    pub fn within(self, limit: f64) -> bool {
        self.known() && limit <= MOST && self.size() <= limit
    }

    /// More than zero, for certain.
    pub fn positive(self) -> bool {
        self.known() && self.e < self.v
    }

    /// Zero or more, for certain.
    pub fn nonnegative(self) -> bool {
        self.known() && self.e <= self.v
    }

    /// Its size, whatever its sign.
    pub fn abs(self) -> Near {
        Near {
            v: self.v.abs(),
            e: self.e,
        }
    }

    pub fn sqrt(self) -> Near {
        if self.known() && LEAST <= self.v && self.e <= self.v {
            let r = self.v.sqrt();
            near(r, self.e / r)
        } else {
            UNKNOWN
        }
    }

    /// `exp`, halving the exponent often enough for a polynomial, then squaring as often. How often changes only how
    /// good the bound is.
    pub fn exp(self) -> Near {
        halved(self, halvings(self.v))
    }

    /// The natural logarithm: a guess, whose exponential says how good it is.
    pub fn ln(self) -> Near {
        let guess = logarithm(self.v);
        let off = self / exact(guess).exp() - exact(1.0);
        if off.within(0.25) {
            wider(exact(guess), off.size() * 2.0)
        } else {
            UNKNOWN
        }
    }
}

impl Near {
    /// This, which is more than zero, to the power `y`.
    pub fn powf(self, y: Near) -> Near {
        (y * self.ln()).exp()
    }
}

/// About the natural logarithm of a normal number over 0, the same on every machine.
fn logarithm(x: f64) -> f64 {
    let bits = x.to_bits();
    let power = (bits / (1 << 52)) as f64 - 1023.0;
    let rest = f64::from_bits(bits % (1 << 52) + (1023 << 52));
    // ln(√2 (1 + s)/(1 - s)) = ln(2)/2 + 2 (s + s³/3 + s⁵/5 + …), with s² under 0.03
    let s = (rest - std::f64::consts::SQRT_2) / (rest + std::f64::consts::SQRT_2);
    let series = [21.0, 19.0, 17.0, 15.0, 13.0, 11.0, 9.0, 7.0, 5.0, 3.0, 1.0]
        .iter()
        .fold(0.0, |sum, n| sum * (s * s) + 1.0 / n);
    (power + 0.5) * std::f64::consts::LN_2 + 2.0 * s * series
}

/// How often to halve an exponent so that it is at most 1/8.
fn halvings(x: f64) -> u32 {
    (0..20)
        .find(|k| x.abs() <= 0.125 * f64::from(1_u32 << k))
        .unwrap_or(20)
}

fn halved(x: Near, times: u32) -> Near {
    if times == 0 {
        polynomial(x)
    } else {
        let half = halved(x * exact(0.5), times - 1);
        half * half
    }
}

/// 13! exp(x) without its terms from x¹⁴ on.
fn polynomial(x: Near) -> Near {
    if x.within(0.25) {
        let p = x + exact(13.0);
        let p = p * x + exact(156.0);
        let p = p * x + exact(1_716.0);
        let p = p * x + exact(17_160.0);
        let p = p * x + exact(154_440.0);
        let p = p * x + exact(1_235_520.0);
        let p = p * x + exact(8_648_640.0);
        let p = p * x + exact(51_891_840.0);
        let p = p * x + exact(259_459_200.0);
        let p = p * x + exact(1_037_836_800.0);
        let p = p * x + exact(3_113_510_400.0);
        let p = p * x + exact(6_227_020_800.0);
        let p = p * x + exact(6_227_020_800.0);
        wider(p / exact(6_227_020_800.0), REST)
    } else {
        UNKNOWN
    }
}

/// 2⁻⁶⁰, more than what the polynomial leaves out.
const REST: f64 = 8.673_617_379_884_035e-19;

/// The sum of what `of` makes of each of `xs`, from the last to the first.
pub fn sum<T>(xs: &[T], of: impl Fn(&T) -> Near) -> Near {
    xs.iter().rev().fold(exact(0.0), |sum, x| sum + of(x))
}
