//! Interaction parameters from measurements of a binary mixture: activity coefficients and boiling points, at one
//! temperature or at one pressure. Least squares by Levenberg and Marquardt's method from many starts, with how sure
//! the answer is.

use crate::models::activity::{Activity, Excess, Law, Nrtl, NrtlPair, Setup, Surface};
use crate::models::cubic::{self, Cubic};
use crate::models::{Model, Phase, Props, Want};
use crate::{Compound, Error, R, Result, numeric};
use rayon::prelude::*;

/// A measurement on a mixture of the mole fraction `x` of the first compound in the liquid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Point {
    /// It boils at `t` (K) and `p` (Pa), the vapour having the mole fraction `y` of the first compound.
    Boiling {
        t: f64,
        p: f64,
        x: f64,
        y: Option<f64>,
    },
    /// Its activity coefficients at `t` (K).
    Gamma { t: f64, x: f64, ln_gamma: [f64; 2] },
}

/// The model whose parameters are wanted. Energies are in J/mol, constant over temperature, and mean what they mean in a
/// flowsheet's `pairs`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Family {
    /// `τ₁₂ = b₁₂/(R T)` and `τ₂₁`, with the non-randomness given or, if `None`, fitted as well.
    Nrtl { alpha: Option<f64> },
    /// `ln Λ₁₂ = ln(V₂/V₁) + b₁₂/(R T)` and `ln Λ₂₁`, for the liquids' molar volumes `v`: a pair's `a12` is
    /// `ln(V₂/V₁)`, and its `a21` the opposite.
    Wilson { v: [f64; 2] },
    /// `ln τ₁₂ = b₁₂/(R T)` and `ln τ₂₁`, for the molecules' volumes and surfaces.
    Uniquac { r: [f64; 2], q: [f64; 2] },
    /// The interaction `k₁₂` of Peng and Robinson's equation.
    PengRobinson,
}

/// A fitted parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    pub name: &'static str,
    pub value: f64,
    /// It is this far either side at 95% confidence, if the measurements err at random by as much as they scatter
    /// around the fit. Infinite when they say nothing about it.
    pub margin: f64,
}

/// How far the model is from one measured number, in the order of the points: `ln p`, then `y`; or both `ln γ`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Residual {
    pub point: usize,
    pub what: &'static str,
    /// Model less measurement.
    pub value: f64,
}

pub struct Fitted {
    pub parameters: Vec<Parameter>,
    pub residuals: Vec<Residual>,
    /// The root of the mean square of the residuals.
    pub rms: f64,
    /// What to be careful about, in plain words. Empty when the measurements settle every parameter.
    pub warnings: Vec<String>,
    /// The model with these parameters.
    pub model: Box<dyn Model>,
}

impl Family {
    fn names(self) -> &'static [&'static str] {
        match self {
            Family::Nrtl { alpha: None } => &["b12", "b21", "alpha"],
            Family::PengRobinson => &["k12"],
            _ => &["b12", "b21"],
        }
    }

    /// What a change of the parameter `i` has to be to matter: `R T` in an energy.
    fn scale(self, i: usize, t: f64) -> f64 {
        match self {
            Family::PengRobinson => 0.1,
            _ if i == 2 => 0.3,
            _ => R * t,
        }
    }

    /// Where to start from, in the scales.
    fn starts(self) -> Vec<Vec<f64>> {
        if self == Family::PengRobinson {
            return [-1.0, 0.0, 1.5, 4.0].map(|k| vec![k]).to_vec();
        }
        // Much of it is for liquids that keep apart.
        let away = if matches!(self, Family::Nrtl { .. }) {
            1.0
        } else {
            -1.0
        };
        let grid = [-1.5, -0.4, 0.4, 1.5, 3.5].map(|g| away * g);
        let mut starts = Vec::new();
        for a in grid {
            for b in grid {
                starts.push(match self {
                    Family::Nrtl { alpha: None } => vec![a, b, 1.0],
                    _ => vec![a, b],
                });
            }
        }
        starts
    }

    /// The model with the parameters `b`.
    fn model(self, compounds: &[Compound; 2], b: &[f64]) -> Result<Box<dyn Model>> {
        let excess: Box<dyn Excess> = match self {
            Family::PengRobinson => {
                let mut eos = Cubic::new(cubic::Kind::Pr, compounds.to_vec())?;
                eos.set_interaction(0, 1, b[0]);
                return Ok(Box::new(eos));
            }
            Family::Nrtl { alpha } => {
                let alpha = alpha.unwrap_or_else(|| b[2]);
                if alpha <= 0.0 {
                    return Err(Error::OutOfRange("a non-randomness of zero or less".into()));
                }
                let mut nrtl = Nrtl::new(2);
                let pair = NrtlPair {
                    tau_ij: Law { a: 0.0, b: b[0] },
                    tau_ji: Law { a: 0.0, b: b[1] },
                    alpha,
                };
                nrtl.set(0, 1, pair);
                Box::new(nrtl)
            }
            Family::Wilson { v } => {
                let mut wilson = Surface::wilson(2);
                let a = (v[1] / v[0]).ln();
                wilson.set(0, 1, Law { a, b: b[0] }, Law { a: -a, b: b[1] });
                Box::new(wilson)
            }
            Family::Uniquac { r, q } => {
                let mut uniquac = Surface::uniquac(r.to_vec(), q.to_vec())?;
                uniquac.set(0, 1, Law { a: 0.0, b: b[0] }, Law { a: 0.0, b: b[1] });
                Box::new(uniquac)
            }
        };
        Ok(Box::new(Activity::new(Setup {
            compounds: compounds.to_vec(),
            excess: Some(excess),
            ..Setup::default()
        })?))
    }
}

/// Fit the parameters of `family` for two compounds to `points`: the least sum of squares of the errors in `ln p`,
/// `y` and `ln γ`, all weighing the same (1% in the pressure counts as much as 0.01 in the vapour).
pub fn fit(family: Family, compounds: &[Compound; 2], points: &[Point]) -> Result<Fitted> {
    check(family, points)?;
    let names = family.names();
    let n = names.len();
    let mean_t = points.iter().map(Point::t).sum::<f64>() / points.len() as f64;
    let scales: Vec<f64> = (0..n).map(|i| family.scale(i, mean_t)).collect();
    let real = |u: &[f64]| -> Vec<f64> { u.iter().zip(&scales).map(|(u, s)| u * s).collect() };
    let misses = |u: &[f64]| -> Result<Vec<f64>> {
        residuals(&*family.model(compounds, &real(u))?, family, points)
    };
    let tries: Vec<Result<Minimum>> = family
        .starts()
        .into_par_iter()
        .map(|start| least_squares(start, &misses))
        .collect();
    let mut found = Vec::new();
    let mut failure = None;
    for result in tries {
        match result {
            Ok(minimum) => found.push(minimum),
            Err(e) => failure = Some(e),
        }
    }
    found.sort_by(|a, b| a.sum.total_cmp(&b.sum));
    let Some(best) = found.first() else {
        return Err(failure.unwrap_or_else(|| Error::no_convergence("the fit", f64::NAN)));
    };

    let free = best.misses.len() - n;
    let spread = student(free);
    let variance = best.sum / free as f64;
    let margins: Vec<f64> = match inverse(&best.normal, n) {
        Some(inverse) => (0..n)
            .map(|i| spread * (variance * inverse[i * n + i]).sqrt())
            .collect(),
        None => vec![f64::INFINITY; n],
    };
    let mut warnings = Vec::new();
    for (i, margin) in margins.iter().enumerate() {
        // Off by its scale, a parameter could as well be another.
        if margin.is_nan() || *margin > 1.0 {
            warnings.push(format!(
                "the measurements don't settle {}: it could be off by {:.3e}",
                names[i],
                margin * scales[i]
            ));
        }
    }
    // Any set of parameters below this sum is inside the 95% region (about: it takes t² for F).
    let as_good = best.sum * (1.0 + n as f64 / free as f64 * spread * spread) + 1e-18;
    let mut others: Vec<&Minimum> = Vec::new();
    for other in &found[1..] {
        let apart = |a: &Minimum| {
            a.at.iter()
                .zip(&other.at)
                .any(|(a, b)| (a - b).abs() > 0.05)
        };
        if other.sum <= as_good && apart(best) && others.iter().all(|o| apart(o)) {
            others.push(other);
        }
    }
    if let Some(other) = others.first() {
        let list: Vec<String> = names
            .iter()
            .zip(real(&other.at))
            .map(|(name, v)| format!("{name} = {v:.5e}"))
            .collect();
        warnings.push(format!(
            "another set of parameters fits as well: {}",
            list.join(", ")
        ));
    }
    let model = family.model(compounds, &real(&best.at))?;
    if let Some(point) = splits_at(&*model, family, points)? {
        warnings.push(format!(
            "the fitted model splits the liquid of point {} in two",
            point + 1
        ));
    }
    Ok(Fitted {
        parameters: names
            .iter()
            .zip(real(&best.at))
            .zip(real(&margins))
            .map(|((&name, value), margin)| Parameter {
                name,
                value,
                margin,
            })
            .collect(),
        residuals: labels(points)
            .zip(&best.misses)
            .map(|((point, what), &value)| Residual { point, what, value })
            .collect(),
        rms: (best.sum / best.misses.len() as f64).sqrt(),
        warnings,
        model,
    })
}

impl Point {
    fn t(&self) -> f64 {
        match *self {
            Point::Boiling { t, .. } | Point::Gamma { t, .. } => t,
        }
    }
}

/// The point and kind of each residual.
fn labels(points: &[Point]) -> impl Iterator<Item = (usize, &'static str)> {
    points.iter().enumerate().flat_map(|(i, point)| {
        let what: &[&str] = match point {
            Point::Boiling { y: None, .. } => &["ln p"],
            Point::Boiling { .. } => &["ln p", "y"],
            Point::Gamma { .. } => &["ln gamma 1", "ln gamma 2"],
        };
        what.iter().map(move |w| (i, *w))
    })
}

fn check(family: Family, points: &[Point]) -> Result<()> {
    let sizes: &[f64] = match &family {
        Family::Wilson { v } => v,
        Family::Uniquac { r, q } => &[r[0], r[1], q[0], q[1]],
        Family::Nrtl { alpha: Some(alpha) } => &[*alpha],
        _ => &[],
    };
    if let Some(x) = sizes.iter().find(|x| !(**x > 0.0 && x.is_finite())) {
        return Err(Error::input(format!(
            "the volumes, surfaces and non-randomness that are given must be more than 0, not {x}"
        )));
    }
    let share = |x: f64| (0.0..=1.0).contains(&x);
    for (i, point) in points.iter().enumerate() {
        let good = match *point {
            Point::Boiling { t, p, x, y } => {
                let positive = t > 0.0 && t.is_finite() && p > 0.0 && p.is_finite();
                positive && share(x) && y.is_none_or(share)
            }
            Point::Gamma { t, x, ln_gamma } => {
                if family == Family::PengRobinson {
                    return Err(Error::input(
                        "an equation of state is fitted to boiling points, not to activity coefficients",
                    ));
                }
                t > 0.0 && t.is_finite() && share(x) && ln_gamma.iter().all(|g| g.is_finite())
            }
        };
        if !good {
            return Err(Error::input(format!(
                "point {} is not a possible measurement",
                i + 1
            )));
        }
    }
    // The pure compounds say nothing about how they interact.
    let mixtures: Vec<Point> = points
        .iter()
        .filter(|p| {
            let (Point::Boiling { x, .. } | Point::Gamma { x, .. }) = p;
            *x > 0.0 && *x < 1.0
        })
        .copied()
        .collect();
    let (known, wanted) = (labels(&mixtures).count(), family.names().len());
    if known <= wanted {
        return Err(Error::input(format!(
            "{known} measurements of mixtures are too few for {wanted} parameters"
        )));
    }
    Ok(())
}

fn residuals(model: &dyn Model, family: Family, points: &[Point]) -> Result<Vec<f64>> {
    let mut out = Vec::with_capacity(2 * points.len());
    let (mut liquid, mut vapor) = (Props::default(), Props::default());
    for point in points {
        match *point {
            Point::Boiling { t, p, x, y } => {
                let (ln_p, y_model) = boiling(model, family, t, p, x, (&mut liquid, &mut vapor))?;
                out.push(ln_p - p.ln());
                if let Some(y) = y {
                    out.push(y_model - y);
                }
            }
            Point::Gamma { t, x, ln_gamma } => {
                // At any pressure: φᵢ over the pure liquid's is the activity coefficient.
                let mut at = |x: [f64; 2]| -> Result<[f64; 2]> {
                    model.props(t, 1e5, &x, Phase::Liquid, Want::Fugacity, &mut liquid)?;
                    Ok([liquid.ln_phi[0], liquid.ln_phi[1]])
                };
                let mixed = at([x, 1.0 - x])?;
                out.push(mixed[0] - at([1.0, 0.0])?[0] - ln_gamma[0]);
                out.push(mixed[1] - at([0.0, 1.0])?[1] - ln_gamma[1]);
            }
        }
    }
    Ok(out)
}

/// `ln p` where a liquid boils, and its vapour's `y₁`. The liquid is held to the one phase that was measured, even
/// where these parameters would split it, so that the sum of squares stays smooth.
fn boiling(
    model: &dyn Model,
    family: Family,
    t: f64,
    p: f64,
    x: f64,
    (liquid, vapor): (&mut Props, &mut Props),
) -> Result<(f64, f64)> {
    let mut ln_p = p.ln();
    let mut y = x;
    let xs = [x, 1.0 - x];
    for _ in 0..300 {
        let p = ln_p.exp();
        model.props(t, p, &xs, Phase::Liquid, Want::Slopes, liquid)?;
        let ys = [y, 1.0 - y];
        model.props(t, p, &ys, Phase::Vapor, Want::Slopes, vapor)?;
        let part = |i: usize| xs[i] * (liquid.ln_phi[i] - vapor.ln_phi[i]).exp();
        let sum = part(0) + part(1);
        let next = part(0) / sum;
        // Newton's step in ln p at this vapour.
        let slope: f64 = (0..2)
            .map(|i| part(i) * (liquid.dp[i] - vapor.dp[i]))
            .sum::<f64>()
            * p
            / sum;
        let step = (-sum.ln() / slope).clamp(-1.0, 1.0);
        if !step.is_finite() {
            break;
        }
        ln_p += step;
        let change = (next - y).abs();
        y = next;
        if step.abs() < 1e-12 && change < 1e-12 {
            if family == Family::PengRobinson && vapor.volume < 1.05 * liquid.volume {
                break;
            }
            return Ok((ln_p, y));
        }
    }
    Err(Error::no_convergence(
        format!("the boiling point at {t:.2} K and x = {x:.4}"),
        f64::NAN,
    ))
}

/// The first point whose liquid the model finds unstable (`n ∂ ln γ₁/∂n₂` at 1 or more).
fn splits_at(model: &dyn Model, family: Family, points: &[Point]) -> Result<Option<usize>> {
    if family == Family::PengRobinson {
        return Ok(None);
    }
    let mut props = Props::default();
    for (i, point) in points.iter().enumerate() {
        let (Point::Boiling { t, x, .. } | Point::Gamma { t, x, .. }) = *point;
        let xs = [x, 1.0 - x];
        model.props(t, 1e5, &xs, Phase::Liquid, Want::Hessian, &mut props)?;
        if props.dn[1] >= 1.0 {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// Where the sum of squares is least: the parameters in their scales, the residuals there, and `JᵀJ`.
struct Minimum {
    at: Vec<f64>,
    misses: Vec<f64>,
    sum: f64,
    normal: Vec<f64>,
}

fn square(v: &[f64]) -> f64 {
    v.iter().map(|v| v * v).sum()
}

/// Damped least squares, with derivatives by central differences.
fn least_squares(
    mut at: Vec<f64>,
    misses: &impl Fn(&[f64]) -> Result<Vec<f64>>,
) -> Result<Minimum> {
    let n = at.len();
    let mut now = misses(&at)?;
    let mut sum = square(&now);
    let mut damping = 1e-2;
    for _ in 0..200 {
        let mut jacobian = Vec::with_capacity(n);
        for j in 0..n {
            let h = 1e-5 * at[j].abs().max(1.0);
            let side = |by: f64| {
                let mut there = at.clone();
                there[j] += by;
                misses(&there)
            };
            let (up, down) = (side(h)?, side(-h)?);
            let column: Vec<f64> = up
                .iter()
                .zip(&down)
                .map(|(u, d)| (u - d) / (2.0 * h))
                .collect();
            jacobian.push(column);
        }
        let dot = |a: &[f64], b: &[f64]| -> f64 { a.iter().zip(b).map(|(a, b)| a * b).sum() };
        let normal: Vec<f64> = (0..n * n)
            .map(|k| dot(&jacobian[k / n], &jacobian[k % n]))
            .collect();
        let slope: Vec<f64> = jacobian.iter().map(|column| -dot(column, &now)).collect();
        let mut settled = false;
        loop {
            let mut matrix = normal.clone();
            for j in 0..n {
                matrix[j * n + j] += damping * (normal[j * n + j] + 1e-9);
            }
            let mut step = slope.clone();
            if numeric::solve(&mut matrix, &mut step) {
                let size = square(&step).sqrt();
                let next: Vec<f64> = at.iter().zip(&step).map(|(a, s)| a + s).collect();
                if size < 1e-9 {
                    settled = true;
                } else if size < 10.0
                    && let Ok(then) = misses(&next)
                    && square(&then) < sum
                {
                    (at, now) = (next, then);
                    sum = square(&now);
                    damping = (0.2 * damping).max(1e-12);
                    break;
                }
            }
            if settled || damping > 1e12 {
                return Ok(Minimum {
                    at,
                    misses: now,
                    sum,
                    normal,
                });
            }
            damping *= 6.0;
        }
        // Off to infinity: there is no minimum this way.
        if at.iter().any(|u| u.abs() > 40.0) {
            break;
        }
    }
    Err(Error::no_convergence("the fit", sum.sqrt()))
}

/// The inverse of an `n` by `n` matrix, or `None` if it is as good as singular.
fn inverse(matrix: &[f64], n: usize) -> Option<Vec<f64>> {
    let mut out = vec![0.0; n * n];
    for j in 0..n {
        let mut column = vec![0.0; n];
        column[j] = 1.0;
        if !numeric::solve(&mut matrix.to_vec(), &mut column) {
            return None;
        }
        for i in 0..n {
            out[i * n + j] = column[i];
        }
    }
    (0..n).all(|i| out[i * n + i] > 0.0).then_some(out)
}

/// The 97.5% point of Student's distribution: how many standard errors 95% confidence takes.
fn student(freedom: usize) -> f64 {
    match freedom {
        1 => 12.706_204_736,
        2 => 4.302_652_730,
        _ => {
            // Cornish and Fisher's expansion about the normal distribution (Abramowitz and Stegun 26.7.5): within
            // 0.2% from 3 on.
            let (z, v): (f64, f64) = (1.959_963_985, freedom as f64);
            let g1 = (z.powi(3) + z) / 4.0;
            let g2 = (5.0 * z.powi(5) + 16.0 * z.powi(3) + 3.0 * z) / 96.0;
            let g3 = (3.0 * z.powi(7) + 19.0 * z.powi(5) + 17.0 * z.powi(3) - 15.0 * z) / 384.0;
            let g4 = (79.0 * z.powi(9) + 776.0 * z.powi(7) + 1482.0 * z.powi(5)
                - 1920.0 * z.powi(3)
                - 945.0 * z)
                / 92160.0;
            z + (g1 + (g2 + (g3 + g4 / v) / v) / v) / v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn student_matches_the_tables() {
        for (freedom, want) in [(1, 12.706), (2, 4.303), (3, 3.182), (5, 2.571), (30, 2.042)] {
            assert!((student(freedom) / want - 1.0).abs() < 2e-3, "{freedom}");
        }
    }
}
