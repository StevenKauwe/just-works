//! Closing in on a root between two points where a function has opposite signs: the steps of Brent's method (*Algorithms
//! for Minimization without Derivatives*, 1973), which [`numeric::root`](crate::numeric::root) takes.

/// `b` is the best point so far, `a` the one before it, and the root is between `b` and `c`. `fa`, `fb` and `fc` are the
/// function there, `d` the last step and `e` the one before.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bracket {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub fa: f64,
    pub fb: f64,
    pub fc: f64,
    pub d: f64,
    pub e: f64,
}

/// One of them is below 0 and the other above.
pub fn opposite(x: f64, y: f64) -> bool {
    (x < 0.0 && 0.0 < y) || (y < 0.0 && 0.0 < x)
}

/// The bracket with the function's values `fa` at `a` and `fb` at `b`.
pub fn bracket(a: f64, b: f64, fa: f64, fb: f64) -> Bracket {
    Bracket {
        a,
        b,
        c: a,
        fa,
        fb,
        fc: fa,
        d: b - a,
        e: b - a,
    }
}

/// With the sign change between `b` and `c`, wherever the last step has left it.
fn around(s: Bracket) -> Bracket {
    if opposite(s.fb, s.fc) {
        s
    } else {
        bracket(s.a, s.b, s.fa, s.fb)
    }
}

/// With the better end as `b`.
fn better(s: Bracket) -> Bracket {
    if s.fc.abs() < s.fb.abs() {
        Bracket {
            a: s.b,
            b: s.c,
            c: s.b,
            fa: s.fb,
            fb: s.fc,
            fc: s.fb,
            d: s.d,
            e: s.e,
        }
    } else {
        s
    }
}

/// Set up for the next step, or to stop.
pub fn ready(s: Bracket) -> Bracket {
    better(around(s))
}

/// How near the root is near enough, for `tol`: no nearer than doubles can tell apart.
pub fn enough(s: Bracket, tol: f64) -> f64 {
    2.0 * f64::EPSILON * s.b.abs() + 0.5 * tol
}

/// Whether a bracket that is [`ready`] has closed in on the root.
pub fn closed(s: Bracket, tol: f64) -> bool {
    (0.5 * (s.c - s.b)).abs() <= enough(s, tol)
}

/// Where a step of `d` goes, and no less far than is enough.
fn stepped(s: Bracket, d: f64, e: f64, m: f64, least: f64) -> Bracket {
    let by = if least < d.abs() {
        d
    } else if m < 0.0 {
        -least
    } else {
        least
    };
    Bracket {
        a: s.b,
        b: s.b + by,
        c: s.c,
        fa: s.fb,
        fb: s.fb,
        fc: s.fc,
        d,
        e,
    }
}

/// The step `p / q` of an interpolation, where it is well inside the bracket and gets there fast; else halfway.
fn interpolated(s: Bracket, p: f64, q: f64, m: f64, least: f64) -> Bracket {
    let q = if 0.0 < p { -q } else { q };
    let p = p.abs();
    let inside = 3.0 * m * q - (least * q).abs();
    let faster = (s.e * q).abs();
    let limit = if inside <= faster { inside } else { faster };
    if 2.0 * p < limit {
        stepped(s, p / q, s.d, m, least)
    } else {
        stepped(s, m, m, m, least)
    }
}

/// Where to look next: `b` of the answer, whose `fb` is still to be worked out.
pub fn next(s: Bracket, tol: f64) -> Bracket {
    let least = enough(s, tol);
    let m = 0.5 * (s.c - s.b);
    if least <= s.e.abs() && s.fb.abs() < s.fa.abs() {
        let t = s.fb / s.fa;
        if s.a == s.c {
            interpolated(s, 2.0 * m * t, 1.0 - t, m, least)
        } else {
            let q = s.fa / s.fc;
            let r = s.fb / s.fc;
            let p = t * (2.0 * m * q * (q - r) - (s.b - s.a) * (r - 1.0));
            interpolated(s, p, (q - 1.0) * (r - 1.0) * (t - 1.0), m, least)
        }
    } else {
        stepped(s, m, m, m, least)
    }
}

/// With the function's value at `b`.
pub fn told(s: Bracket, fb: f64) -> Bracket {
    Bracket {
        a: s.a,
        b: s.b,
        c: s.c,
        fa: s.fa,
        fb,
        fc: s.fc,
        d: s.d,
        e: s.e,
    }
}
