//! Properties over temperature, in the forms that tables of them use (the numbers are those of DIPPR's).

use super::near::{Near, exact};

/// The constants of a form.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Constants {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
}

/// `a + b T + c T² + d T³ + e T⁴`
pub fn polynomial(k: &Constants, t: f64) -> Near {
    let t = exact(t);
    exact(k.a) + t * (exact(k.b) + t * (exact(k.c) + t * (exact(k.d) + t * exact(k.e))))
}

/// `x/sinh(x)`
fn over_sinh(x: Near) -> Near {
    (x + x) / (x.exp() - (-x).exp())
}

/// `x/cosh(x)`
fn over_cosh(x: Near) -> Near {
    (x + x) / (x.exp() + (-x).exp())
}

fn square(x: Near) -> Near {
    x * x
}

/// `a + b ((c/T)/sinh(c/T))² + d ((e/T)/cosh(e/T))²` (107)
pub fn aly_lee(k: &Constants, t: f64) -> Near {
    exact(k.a)
        + exact(k.b) * square(over_sinh(exact(k.c) / exact(t)))
        + exact(k.d) * square(over_cosh(exact(k.e) / exact(t)))
}

/// `exp(a + b/T + c ln T + d T^e)` (101)
pub fn exponential(k: &Constants, t: f64) -> Near {
    let t = exact(t);
    (exact(k.a) + exact(k.b) / t + exact(k.c) * t.ln() + exact(k.d) * t.powf(exact(k.e))).exp()
}

/// `exp(a − b/(T + c))`
pub fn antoine(k: &Constants, t: f64) -> Near {
    (exact(k.a) - exact(k.b) / (exact(t) + exact(k.c))).exp()
}

/// How far below the critical point, as a part of it: `1 − T/Tc`
fn below(t: f64, tc: f64) -> Near {
    exact(1.0) - exact(t) / exact(tc)
}

/// `pc exp((a τ + b τ^1.5 + c τ^2.5 + d τ^5)/Tr)`
pub fn wagner(k: &Constants, tc: f64, pc: f64, t: f64) -> Near {
    let x = below(t, tc);
    let all = exact(k.a) * x
        + exact(k.b) * x.powf(exact(1.5))
        + exact(k.c) * x.powf(exact(2.5))
        + exact(k.d) * x.powf(exact(5.0));
    exact(pc) * (all / (exact(t) / exact(tc))).exp()
}

/// `a / b^(1 + (1 − T/c)^d)` (105)
pub fn rackett(k: &Constants, t: f64) -> Near {
    exact(k.a) / exact(k.b).powf(exact(1.0) + below(t, k.c).powf(exact(k.d)))
}

/// `a + b τ^0.35 + c τ^(2/3) + d τ + e τ^(4/3)` (116)
pub fn density(k: &Constants, tc: f64, t: f64) -> Near {
    let x = below(t, tc);
    exact(k.a)
        + exact(k.b) * x.powf(exact(0.35))
        + exact(k.c) * x.powf(exact(2.0) / exact(3.0))
        + exact(k.d) * x
        + exact(k.e) * x.powf(exact(4.0) / exact(3.0))
}

/// `a τ^(b + c Tr + d Tr² + e Tr³)` (106)
pub fn watson(k: &Constants, tc: f64, t: f64) -> Near {
    let tr = exact(t) / exact(tc);
    let power = exact(k.b) + tr * (exact(k.c) + tr * (exact(k.d) + tr * exact(k.e)));
    exact(k.a) * below(t, tc).powf(power)
}

/// `a T^b / (1 + c/T + d/T²)` (102)
pub fn power(k: &Constants, t: f64) -> Near {
    let t = exact(t);
    exact(k.a) * t.powf(exact(k.b)) / (exact(1.0) + exact(k.c) / t + exact(k.d) / (t * t))
}

/// `a + exp(b/T + c + d T + e T²)`
pub fn offset(k: &Constants, t: f64) -> Near {
    let t = exact(t);
    exact(k.a) + (exact(k.b) / t + exact(k.c) + t * (exact(k.d) + t * exact(k.e))).exp()
}
