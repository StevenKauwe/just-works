use std::{array::from_fn, collections::BTreeMap};

use super::{
    FitLandmark, FitReport,
    canon::positive,
    data::{Canon, Figure, Place},
    pose::*,
};
use crate::Error;

struct Observation<'a> {
    name: &'a str,
    point: V3, // in the root frame, with all child joints already posed
    rest: V3,
    placed: V2,
    weight: f64,
    sqrt_weight: f64,
}

type Params = [f64; 6];

fn placement(q: Params) -> Place {
    Place {
        at: [q[3], q[4]],
        scale: q[5].exp(),
    }
}

fn residuals(q: Params, data: &[Observation<'_>]) -> Vec<f64> {
    let r = rotation([q[0], q[1], q[2]]);
    let place = placement(q);
    data.iter()
        .flat_map(|p| {
            let [x, y] = place.project(rotate(r, p.point));
            [
                p.sqrt_weight * (x - p.placed[0]),
                p.sqrt_weight * (y - p.placed[1]),
            ]
        })
        .collect()
}

fn cost(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum()
}

// Solve the damped normal equations by Gaussian elimination with partial pivoting.
fn solve(mut a: [Params; 6], mut b: Params) -> Option<Params> {
    for j in 0..6 {
        let pivot = (j..6).max_by(|&i, &k| a[i][j].abs().total_cmp(&a[k][j].abs()))?;
        a.swap(j, pivot);
        b.swap(j, pivot);
        let pivot_row = a[j];
        let d = pivot_row[j];
        if !d.is_finite() || d == 0. {
            return None;
        }
        for i in j + 1..6 {
            let factor = a[i][j] / d;
            for (entry, pivot) in a[i][j + 1..].iter_mut().zip(&pivot_row[j + 1..]) {
                *entry -= factor * pivot;
            }
            b[i] -= factor * b[j];
        }
    }
    for i in (0..6).rev() {
        b[i] = (b[i] - (i + 1..6).map(|k| a[i][k] * b[k]).sum::<f64>()) / a[i][i];
    }
    b.iter().all(|v| v.is_finite()).then_some(b)
}

fn minimise(mut q: Params, data: &[Observation<'_>], diagonal_floor: f64) -> (Params, f64) {
    let mut residual = residuals(q, data);
    let mut sum = cost(&residual);
    let mut lambda = 1e-3_f64;
    let mut iterations = 0;
    while iterations < 200 && sum.is_finite() {
        let columns: [Vec<f64>; 6] = from_fn(|j| {
            let h = 1e-6 * q[j].abs().max(1.);
            let mut offset = q;
            offset[j] += h;
            residuals(offset, data)
                .iter()
                .zip(&residual)
                .map(|(next, r)| (next - r) / h)
                .collect()
        });
        let inner = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let normal: [Params; 6] = from_fn(|i| from_fn(|j| inner(&columns[i], &columns[j])));
        let rhs = from_fn(|i| -inner(&columns[i], &residual));
        loop {
            iterations += 1;
            let mut damped = normal;
            for (i, row) in damped.iter_mut().enumerate() {
                row[i] += lambda * (row[i] + diagonal_floor);
            }
            if let Some(step) = solve(damped, rhs) {
                let trial = from_fn(|i| q[i] + step[i]);
                let next = residuals(trial, data);
                let loss = cost(&next);
                let accepted = loss < sum;
                if accepted {
                    q = trial;
                    residual = next;
                    sum = loss;
                    lambda = (lambda / 3.).max(1e-9);
                }
                if step.iter().all(|v| v.abs() < 1e-10) {
                    return (q, sum);
                }
                if accepted {
                    break;
                }
            }
            lambda *= 4.;
            if lambda > 1e9 || iterations == 200 {
                return (q, sum);
            }
        }
    }
    (q, sum)
}

pub(super) fn fit(
    canon: &Canon,
    figure: &Figure,
    targets: &BTreeMap<String, Vec<f64>>,
    path: &str,
) -> Result<(V3, Place, FitReport), Error> {
    let posed = frames(&canon.joints, figure.stretch, &figure.pose);
    let rest = frames(&canon.joints, figure.stretch, &BTreeMap::new());
    let mut data = Vec::new();
    for (name, target) in targets {
        let field = format!("{path}.{name}");
        let l = canon
            .landmarks
            .get(name)
            .ok_or_else(|| Error::at(&field, "unknown landmark"))?;
        let (placed, w) = match target[..] {
            [x, y] => ([x, y], l.weight),
            [x, y, w] => ([x, y], w),
            _ => return Err(Error::at(&field, "expected [x,y] or [x,y,weight]")),
        };
        positive(w, &format!("{field}[2]"))?;
        let at = mul(l.at, figure.stretch);
        data.push(Observation {
            name,
            placed,
            weight: w,
            sqrt_weight: w.sqrt(),
            point: posed[l.joint.as_str()].point(at),
            rest: rest[l.joint.as_str()].point(at),
        });
    }
    if data.len() < 3 {
        return Err(Error::at(path, "fit needs at least three landmarks"));
    }
    // A common divisor keeps large finite weights from overflowing the sums. Divide
    // the damping floor by the same factor to preserve the specified normal equations.
    let weight_scale = data.iter().map(|p| p.weight).fold(1., f64::max);
    for p in &mut data {
        p.sqrt_weight /= weight_scale.sqrt();
    }
    let weight: f64 = data.iter().map(|p| p.weight / weight_scale).sum();
    let share = |p: &Observation<'_>| (p.weight / weight_scale) / weight;
    let centroid = |point: fn(&Observation<'_>) -> V2| -> V2 {
        from_fn(|i| data.iter().map(|p| share(p) * point(p)[i]).sum())
    };
    let canvas = centroid(|p| p.placed);
    let model = centroid(|p| [p.rest[0], -p.rest[1]]);
    let squared = |[x, y]: V2, at: V2| (x - at[0]).powi(2) + (y - at[1]).powi(2);
    let canvas_var: f64 = data
        .iter()
        .map(|p| share(p) * squared(p.placed, canvas))
        .sum();
    let model_var: f64 = data
        .iter()
        .map(|p| share(p) * squared([p.rest[0], -p.rest[1]], model))
        .sum();
    let log_scale = (canvas_var.sqrt() / model_var.sqrt()).ln();
    if !log_scale.is_finite() {
        return Err(Error::at(
            path,
            "fit needs landmarks with finite, nonzero spread in both projections",
        ));
    }

    let mut best = None;
    for yaw in [-60., -30., 0., 30., 60.] {
        for pitch in [-30., 0., 30.] {
            let (q, loss) = minimise(
                [yaw, pitch, 0., canvas[0], canvas[1], log_scale],
                &data,
                1e-9 / weight_scale,
            );
            if loss.is_finite() && best.is_none_or(|(_, prev)| loss < prev) {
                best = Some((q, loss));
            }
        }
    }
    let (q, loss) = best.ok_or_else(|| Error::at(path, "fit produced no finite solution"))?;
    let angles = [q[0], q[1], q[2]];
    let place = placement(q);
    positive(place.scale, path)?;
    let r = rotation(angles);
    let landmarks = data
        .into_iter()
        .map(|p| {
            let fitted = place.project(rotate(r, p.point));
            FitLandmark {
                name: p.name.to_owned(),
                placed: p.placed,
                fitted,
                residual: from_fn(|i| fitted[i] - p.placed[i]),
                weight: p.weight,
            }
        })
        .collect();
    Ok((
        angles,
        place,
        FitReport {
            rms: (loss / weight).sqrt(),
            landmarks,
        },
    ))
}
