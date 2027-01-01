//! Two liquids on one stage. To the rest of the column they are one liquid still, whose fugacities are those the two
//! share: they go on without a jump where the second liquid comes or goes, so the equations of a column don't change.

use super::solve::Cascade;
use crate::Props;
use crate::models::{Phase, Want};
use crate::numeric;

/// The second of a stage's two liquids: the lighter part of nothing in particular, only the other one.
#[derive(Debug, Clone, Default)]
pub(super) struct Second {
    /// mol/s of each compound in it.
    pub l: Vec<f64>,
    /// How that changes with the logarithm of each amount of the whole liquid, row by row, and with that of the
    /// temperature.
    pub by: Vec<f64>,
    pub by_t: Vec<f64>,
}

/// One liquid's fugacities at some amounts, `ln fᵢ − ln p`, and their slopes by the amounts and by temperature.
struct Side {
    ln_f: Vec<f64>,
    by: Vec<f64>,
    by_t: Vec<f64>,
}

/// Below this share of the liquid a second one counts as gone.
const GONE: f64 = 1e-9;

/// What is added to the second derivatives of a stage's energy, on the scale of an ideal mixture's, until they are
/// those of a valley.
const CONVEX: [f64; 9] = [0.0, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2, 0.1, 1.0, 10.0];

impl Cascade<'_> {
    fn one(&self, t: f64, p: f64, l: &[f64], props: &mut Props) -> Option<Side> {
        let c = l.len();
        let flow: f64 = l.iter().sum();
        let x: Vec<f64> = l.iter().map(|l| l / flow).collect();
        let whole = self.whole(&x);
        self.model
            .props(t, p, &whole, Phase::Liquid, Want::Hessian, props)
            .ok()?;
        let n = whole.len();
        let mut out = Side {
            ln_f: Vec::with_capacity(c),
            by: vec![0.0; c * c],
            by_t: Vec::with_capacity(c),
        };
        for (i, &a) in self.used.iter().enumerate() {
            out.ln_f.push(x[i].ln() + props.ln_phi[a]);
            out.by_t.push(t * props.dt[a]);
            for (k, &b) in self.used.iter().enumerate() {
                out.by[i * c + k] = (props.dn[a * n + b] - 1.0) / flow;
            }
            out.by[i * c + i] += 1.0 / l[i];
        }
        out.ln_f.iter().all(|f| f.is_finite()).then_some(out)
    }

    /// The second liquid that parts from `l` (mol/s) at `t` and `p`, if one does, looked for from `like`: what it was
    /// on this stage a moment ago.
    pub fn second_liquid(
        &self,
        t: f64,
        p: f64,
        l: &[f64],
        like: Option<&[f64]>,
        props: &mut Props,
    ) -> Option<Second> {
        if let Some(like) = like
            && let Some(found) = self.parted(t, p, l, like.to_vec(), props)
        {
            return Some(found);
        }
        let from = self.unstable(t, p, l, props)?;
        self.parted(t, p, l, from, props)
    }

    /// Amounts of a second liquid that `l` would rather let out, if any: the tangent plane test, by substitution from
    /// nearly pure liquids.
    fn unstable(&self, t: f64, p: f64, l: &[f64], props: &mut Props) -> Option<Vec<f64>> {
        let c = l.len();
        let flow: f64 = l.iter().sum();
        let x: Vec<f64> = l.iter().map(|l| l / flow).collect();
        let mut ln_phi = |x: &[f64]| -> Option<Vec<f64>> {
            let whole = self.whole(x);
            self.model
                .props(t, p, &whole, Phase::Liquid, Want::Fugacity, props)
                .ok()?;
            Some(self.used.iter().map(|&i| props.ln_phi[i]).collect())
        };
        let own: Vec<f64> = ln_phi(&x)?
            .iter()
            .zip(&x)
            .map(|(f, x)| f + x.ln())
            .collect();
        let mut best: Option<(f64, Vec<f64>)> = None;
        for pure in 0..c {
            let mut y: Vec<f64> = x.iter().map(|x| 0.02 * x).collect();
            y[pure] += 0.98;
            let mut before = f64::INFINITY;
            for _ in 0..500 {
                let Some(phi) = ln_phi(&y) else { break };
                let big: Vec<f64> = own.iter().zip(&phi).map(|(d, f)| (d - f).exp()).collect();
                let sum: f64 = big.iter().sum();
                let apart = x
                    .iter()
                    .zip(&big)
                    .map(|(x, y)| (y / sum - x).abs())
                    .sum::<f64>();
                if !sum.is_finite() || apart < 1e-4 {
                    break;
                }
                y = big.iter().map(|y| y / sum).collect();
                if sum > 1.0 + 1e-9 && (sum - before).abs() < 1e-3 * (sum - 1.0) {
                    if best.as_ref().is_none_or(|b| sum > b.0) {
                        best = Some((sum, y));
                    }
                    break;
                }
                if (sum - before).abs() < 1e-11 {
                    break;
                }
                before = sum;
            }
        }
        // As much of it as leaves the two better off than the one: downhill from there never leads back to one.
        let (_, y) = best?;
        let most = y
            .iter()
            .zip(l)
            .map(|(y, l)| l / y)
            .fold(f64::INFINITY, f64::min);
        let mut part = (0.5 * most).min(0.3 * flow);
        let one: f64 = super::solve::dot(l, &own);
        while part > GONE * flow {
            let second: Vec<f64> = y.iter().map(|y| part * y).collect();
            let first: Vec<f64> = l.iter().zip(&second).map(|(l, s)| l - s).collect();
            let rest = flow - part;
            let x: Vec<f64> = first.iter().map(|f| f / rest).collect();
            let (a, b) = (ln_phi(&x)?, ln_phi(&y)?);
            let energy: f64 = (0..c)
                .map(|i| first[i] * (a[i] + x[i].ln()) + second[i] * (b[i] + y[i].ln()))
                .sum();
            if energy < one {
                return Some(second);
            }
            part *= 0.3;
        }
        None
    }

    /// Bring what is in the second liquid to where both have the same fugacities: Newton's method, each step kept
    /// inside what there is and downhill.
    fn parted(
        &self,
        t: f64,
        p: f64,
        l: &[f64],
        mut second: Vec<f64>,
        props: &mut Props,
    ) -> Option<Second> {
        let c = l.len();
        let flow: f64 = l.iter().sum();
        for (s, l) in second.iter_mut().zip(l) {
            *s = s.clamp(1e-12 * l, (1.0 - 1e-12) * l);
        }
        let mut last = false;
        for _ in 0..100 {
            let first: Vec<f64> = l.iter().zip(&second).map(|(l, s)| l - s).collect();
            let (a, b) = (
                self.one(t, p, &first, props)?,
                self.one(t, p, &second, props)?,
            );
            // Columns by how much of a compound can move at all.
            let give: Vec<f64> = (0..c).map(|i| first[i] * second[i] / l[i]).collect();
            let mut matrix = vec![0.0; c * c];
            for i in 0..c {
                for k in 0..c {
                    matrix[i * c + k] = (a.by[i * c + k] + b.by[i * c + k]) * give[k];
                }
            }
            if last {
                let mut out = Second {
                    by: vec![0.0; c * c],
                    by_t: Vec::new(),
                    l: second,
                };
                // Both stay equal: (H₁ + H₂) δl₂ = H₁ δl + (∂f₁ − ∂f₂) δT.
                for (k, l) in l.iter().enumerate() {
                    let mut side: Vec<f64> = (0..c).map(|i| a.by[i * c + k] * l).collect();
                    if !numeric::solve(&mut matrix.clone(), &mut side) {
                        return None;
                    }
                    for i in 0..c {
                        out.by[i * c + k] = side[i] * give[i];
                    }
                }
                let mut side: Vec<f64> = a.by_t.iter().zip(&b.by_t).map(|(a, b)| a - b).collect();
                if !numeric::solve(&mut matrix, &mut side) {
                    return None;
                }
                out.by_t = side.iter().zip(&give).map(|(s, g)| s * g).collect();
                return Some(out);
            }
            let gap: Vec<f64> = a.ln_f.iter().zip(&b.ln_f).map(|(a, b)| a - b).collect();
            let downhill = |step: &[f64]| -> f64 {
                step.iter()
                    .zip(&give)
                    .zip(&gap)
                    .map(|((s, g), f)| s * g * f)
                    .sum()
            };
            // Where the energy is not convex, it is made so by as little as it takes: straight down is a crawl along the
            // flat valley between two liquids that are nearly the same.
            let root: Vec<f64> = give.iter().map(|g| g.sqrt()).collect();
            let step = CONVEX.iter().find_map(|more| {
                let mut bent = vec![0.0; c * c];
                for i in 0..c {
                    for k in 0..c {
                        bent[i * c + k] = root[i] * matrix[i * c + k] / root[k];
                    }
                    bent[i * c + i] += more;
                }
                let mut step: Vec<f64> = gap.iter().zip(&root).map(|(g, r)| g * r).collect();
                numeric::solve_convex(&mut bent, &mut step).then(|| {
                    step.iter_mut().zip(&root).for_each(|(s, r)| *s /= r);
                    step
                })
            })?;
            let mut part = 1.0f64;
            for i in 0..c {
                let by = step[i] * give[i];
                let room = if by > 0.0 { first[i] } else { second[i] };
                if by != 0.0 {
                    part = part.min(0.9 * room / by.abs());
                }
            }
            let energy = |a: &Side, b: &Side, first: &[f64], second: &[f64]| {
                super::solve::dot(first, &a.ln_f) + super::solve::dot(second, &b.ln_f)
            };
            let now = energy(&a, &b, &first, &second);
            let size = step
                .iter()
                .zip(&give)
                .fold(0.0, |m: f64, (s, g)| m.max((s * g).abs()))
                / flow;
            let slope = downhill(&step);
            loop {
                let next: Vec<f64> = (0..c)
                    .map(|i| second[i] + part * step[i] * give[i])
                    .collect();
                let rest: Vec<f64> = l.iter().zip(&next).map(|(l, s)| l - s).collect();
                let there = self
                    .one(t, p, &rest, props)
                    .zip(self.one(t, p, &next, props));
                if let Some((a, b)) = there
                    && energy(&a, &b, &rest, &next) <= now - 1e-4 * part * slope + 1e-13 * now.abs()
                {
                    second = next;
                    break;
                }
                part *= 0.3;
                if part < 1e-8 {
                    break;
                }
            }
            let sum: f64 = second.iter().sum();
            let apart = (0..c)
                .map(|i| (second[i] / sum - (l[i] - second[i]) / (flow - sum)).abs())
                .fold(0.0, f64::max);
            if sum < GONE * flow || sum > (1.0 - GONE) * flow || apart < 1e-5 {
                return None;
            }
            last = size < 1e-10;
        }
        None
    }
}
