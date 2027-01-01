//! The least value of a smooth function between bounds and under constraints: sequential quadratic programming with
//! damped BFGS updates (Powell 1978), derivatives by differences, and an exact penalty on the worst constraint that
//! also keeps every subproblem solvable. Where the function has a kink, probing along the axes takes over.

use crate::numeric;
use rayon::prelude::*;

/// A function's value, and constraints that hold when they are zero or more.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Eval {
    pub f: f64,
    pub c: Vec<f64>,
}

impl Eval {
    /// By how much the worst constraint fails.
    pub fn violation(&self) -> f64 {
        self.c.iter().fold(0.0, |m, c| m.max(-c))
    }
}

/// The function: `None` where it can't be worked out. Unknowns run from 0 to 1, and values should be around 1.
pub(super) type Function<'a> = dyn Fn(&[f64]) -> Option<Eval> + Sync + 'a;

pub(super) struct Minimum {
    pub x: Vec<f64>,
    pub at: Eval,
    /// The value and violation after each step.
    pub steps: Vec<Eval>,
    /// Whether nothing better was found around it.
    pub settled: bool,
}

/// How far to go for a derivative: recycles are solved to about 1e-9, so this leaves six digits.
const H: f64 = 3e-4;
const STEPS: usize = 100;

pub(super) fn minimize(function: &Function, x: Vec<f64>, at: Eval) -> Minimum {
    let n = x.len();
    let mut now = Minimum {
        x,
        steps: vec![at.clone()],
        at,
        settled: false,
    };
    let mut b = identity(n);
    let mut weight = 10.0;
    let mut slopes = gradient(function, &now.x, &now.at);
    for _ in 0..STEPS {
        let Some((g, j)) = &slopes else {
            // No derivative at the edge of where the function can be worked out.
            if !probe(function, &mut now, weight) {
                break;
            }
            slopes = gradient(function, &now.x, &now.at);
            continue;
        };
        let (d, multipliers) = direction(&now, &b, g, j, &mut weight);
        let size = d.iter().fold(0.0, |m: f64, d| m.max(d.abs()));
        let old = now.at.clone();
        // A few recent values count, not only the last: a strict descent creeps along curved constraints.
        let merit = |e: &Eval, weight: f64| e.f + weight * e.violation();
        let recent = now.steps.iter().rev().take(4);
        let bar = recent
            .map(|e| merit(e, weight))
            .fold(f64::NEG_INFINITY, f64::max);
        let slope: f64 = g.iter().zip(&d).map(|(g, d)| g * d).sum::<f64>()
            - weight * (old.violation() - linear_violation(&old.c, j, &d));
        let mut length = 1.0;
        let mut found = None;
        while size > 1e-6 && slope < -1e-10 && length > 1e-4 {
            let step = |(x, d): (&f64, &f64)| (x + length * d).clamp(0.0, 1.0);
            let x: Vec<f64> = now.x.iter().zip(&d).map(step).collect();
            if let Some(e) = function(&x)
                && merit(&e, weight) <= bar + 1e-4 * length * slope
            {
                found = Some((x, e));
                break;
            }
            length *= 0.4;
        }
        let Some((x, e)) = found else {
            if !probe(function, &mut now, weight) {
                break;
            }
            b = identity(n);
            slopes = gradient(function, &now.x, &now.at);
            continue;
        };
        let after = gradient(function, &x, &e);
        if let Some((g2, j2)) = &after {
            let s: Vec<f64> = x.iter().zip(&now.x).map(|(a, b)| a - b).collect();
            // The change of the Lagrangian's gradient.
            let y: Vec<f64> = (0..n)
                .map(|i| {
                    let pull = |j: &[f64]| -> f64 {
                        multipliers
                            .iter()
                            .enumerate()
                            .map(|(k, u)| u * j[k * n + i])
                            .sum()
                    };
                    g2[i] - pull(j2) - g[i] + pull(j)
                })
                .collect();
            update(&mut b, &s, &y);
        }
        now.x = x;
        now.steps.push(e.clone());
        now.at = e;
        slopes = after;
    }
    now
}

fn identity(n: usize) -> Vec<f64> {
    (0..n * n)
        .map(|k| if k % (n + 1) == 0 { 1.0 } else { 0.0 })
        .collect()
}

/// Look a little to each side along every axis, closer and closer. Moves to anything better and says so; if there is
/// nothing, `now` is settled.
fn probe(function: &Function, now: &mut Minimum, weight: f64) -> bool {
    let merit = |e: &Eval| e.f + weight * e.violation();
    let n = now.x.len();
    let mut reach = 0.05;
    while reach > 1e-6 {
        let tried: Vec<Option<(Vec<f64>, Eval)>> = (0..2 * n)
            .into_par_iter()
            .map(|k| {
                let mut x = now.x.clone();
                let by = if k % 2 == 0 { reach } else { -reach };
                x[k / 2] = (x[k / 2] + by).clamp(0.0, 1.0);
                (x != now.x).then(|| function(&x).map(|e| (x, e))).flatten()
            })
            .collect();
        let best = tried
            .into_iter()
            .flatten()
            .min_by(|a, b| merit(&a.1).total_cmp(&merit(&b.1)));
        if let Some((x, e)) = best
            && merit(&e) < merit(&now.at) - 1e-8
        {
            now.x = x;
            now.steps.push(e.clone());
            now.at = e;
            return true;
        }
        reach *= 0.2;
    }
    now.settled = true;
    false
}

/// Derivatives of the value and (row by row) of the constraints, to second order in the step also at the bounds.
fn gradient(function: &Function, x: &[f64], at: &Eval) -> Option<(Vec<f64>, Vec<f64>)> {
    let n = x.len();
    let shifted = |i: usize, by: f64| {
        let mut x = x.to_vec();
        x[i] += by;
        function(&x)
    };
    let columns: Vec<Option<Vec<f64>>> = (0..n)
        .into_par_iter()
        .map(|i| {
            let line = |e: &Eval| -> Vec<f64> {
                std::iter::once(e.f).chain(e.c.iter().copied()).collect()
            };
            let mix = |a: &Eval, b: &Eval, [w0, wa, wb]: [f64; 3]| -> Vec<f64> {
                line(at)
                    .iter()
                    .zip(line(a).iter().zip(line(b)))
                    .map(|(o, (a, b))| (w0 * o + wa * a + wb * b) / (2.0 * H))
                    .collect()
            };
            let one_side = |h: f64| {
                let (a, b) = (shifted(i, h)?, shifted(i, 2.0 * h)?);
                Some(mix(&a, &b, [-3.0, 4.0, -1.0].map(|w| w * h.signum())))
            };
            if x[i] < H {
                return one_side(H);
            }
            if x[i] > 1.0 - H {
                return one_side(-H);
            }
            match (shifted(i, H), shifted(i, -H)) {
                (Some(a), Some(b)) => Some(mix(&a, &b, [0.0, 1.0, -1.0])),
                // One side can't be worked out: keep to the other.
                (Some(_), None) if x[i] + 2.0 * H <= 1.0 => one_side(H),
                (None, Some(_)) if x[i] >= 2.0 * H => one_side(-H),
                _ => None,
            }
        })
        .collect();
    let columns: Vec<Vec<f64>> = columns.into_iter().collect::<Option<_>>()?;
    let g = columns.iter().map(|c| c[0]).collect();
    let j = (1..=at.c.len())
        .flat_map(|k| columns.iter().map(move |c| c[k]))
        .collect();
    Some((g, j))
}

fn linear_violation(c: &[f64], j: &[f64], d: &[f64]) -> f64 {
    c.iter()
        .zip(j.chunks_exact(d.len()))
        .map(|(c, row)| -(c + row.iter().zip(d).map(|(a, d)| a * d).sum::<f64>()))
        .fold(0.0, f64::max)
}

/// The step that is best for the quadratic model and the linearised constraints, and the constraints' multipliers.
/// One more unknown, how far the constraints may be missed, costs `weight` each: raised until it is no longer
/// worth it, or no use.
fn direction(
    now: &Minimum,
    b: &[f64],
    g: &[f64],
    j: &[f64],
    weight: &mut f64,
) -> (Vec<f64>, Vec<f64>) {
    let (n, m) = (g.len(), now.at.c.len());
    let w = n + 1;
    let mut hessian = identity(w);
    for (r, row) in b.chunks_exact(n).enumerate() {
        hessian[r * w..r * w + n].copy_from_slice(row);
    }
    // Rows `a·d ≥ bound`.
    let mut rows: Vec<(Vec<f64>, f64)> = Vec::new();
    for (row, c) in j.chunks_exact(n).zip(&now.at.c) {
        let mut a = row.to_vec();
        a.push(1.0);
        rows.push((a, -c));
    }
    for i in 0..w {
        for sign in [1.0, -1.0] {
            let mut a = vec![0.0; w];
            a[i] = sign;
            let bound = match (i == n, sign > 0.0) {
                (true, true) => 0.0,
                (true, false) => continue,
                (false, true) => -now.x[i],
                (false, false) => now.x[i] - 1.0,
            };
            rows.push((a, bound));
        }
    }
    loop {
        let mut gradient = g.to_vec();
        gradient.push(*weight);
        let Some((mut d, u)) = quadratic(&hessian, &gradient, &rows) else {
            return (vec![0.0; n], vec![0.0; m]);
        };
        let missed = d.pop().unwrap_or(0.0);
        let pull: f64 = u[..m].iter().sum();
        if missed < 1e-9 || *weight >= 1e6 {
            *weight = weight.max(2.0 * pull.min(1e6));
            return (d, u[..m].to_vec());
        }
        *weight *= 10.0;
    }
}

/// The least of `½ dᵀ B d + g·d` with every `a·d ≥ bound`, and the multipliers: Goldfarb and Idnani's dual method
/// (1983), which starts from the free minimum and takes in one violated constraint after another. `None` if they
/// contradict each other.
fn quadratic(b: &[f64], g: &[f64], rows: &[(Vec<f64>, f64)]) -> Option<(Vec<f64>, Vec<f64>)> {
    let n = g.len();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let over_b = |v: &[f64]| {
        let mut x = v.to_vec();
        numeric::solve(&mut b.to_vec(), &mut x).then_some(x)
    };
    let mut d: Vec<f64> = over_b(g)?.iter().map(|x| -x).collect();
    let scaled: Vec<Vec<f64>> = rows.iter().map(|r| over_b(&r.0)).collect::<Option<_>>()?;
    let mut active: Vec<usize> = Vec::new();
    let mut u: Vec<f64> = Vec::new();
    for _ in 0..50 * (n + rows.len()) {
        let slack = |k: usize, d: &[f64]| dot(&rows[k].0, d) - rows[k].1;
        let worst = (0..rows.len())
            .filter(|k| !active.contains(k))
            .map(|k| (k, slack(k, &d)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((p, _)) = worst.filter(|w| w.1 < -1e-11) else {
            let mut all = vec![0.0; rows.len()];
            active.iter().zip(&u).for_each(|(k, u)| all[*k] = *u);
            return Some((d, all));
        };
        let mut u_p = 0.0;
        loop {
            let k = active.len();
            let mut r: Vec<f64> = active
                .iter()
                .map(|a| dot(&rows[*a].0, &scaled[p]))
                .collect();
            let mut matrix: Vec<f64> = Vec::with_capacity(k * k);
            for a in &active {
                matrix.extend(active.iter().map(|c| dot(&rows[*a].0, &scaled[*c])));
            }
            if k > 0 && !numeric::solve(&mut matrix, &mut r) {
                return None;
            }
            let mut z = scaled[p].clone();
            for (a, r) in active.iter().zip(&r) {
                z.iter_mut().zip(&scaled[*a]).for_each(|(z, s)| *z -= r * s);
            }
            // How far until an active constraint lets go, and until `p` holds.
            let leaves = (0..k)
                .filter(|i| r[*i] > 1e-12)
                .map(|i| (i, u[i] / r[i]))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let bend = dot(&z, &rows[p].0);
            let holds = if bend > 1e-12 * dot(&scaled[p], &rows[p].0) {
                -slack(p, &d) / bend
            } else {
                z.fill(0.0);
                f64::INFINITY
            };
            let length = holds.min(leaves.map_or(f64::INFINITY, |l| l.1));
            if length == f64::INFINITY {
                return None;
            }
            d.iter_mut().zip(&z).for_each(|(d, z)| *d += length * z);
            u.iter_mut()
                .zip(&r)
                .for_each(|(u, r)| *u = (*u - length * r).max(0.0));
            u_p += length;
            if holds <= length {
                active.push(p);
                u.push(u_p);
                break;
            }
            if let Some((i, _)) = leaves {
                active.remove(i);
                u.remove(i);
            }
        }
    }
    None
}

/// Powell's damped update, which keeps `b` positive definite whatever `y` is.
fn update(b: &mut [f64], s: &[f64], y: &[f64]) {
    let n = s.len();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let bs: Vec<f64> = b.chunks_exact(n).map(|row| dot(row, s)).collect();
    let (sbs, sy) = (dot(s, &bs), dot(s, y));
    let share = if sy >= 0.2 * sbs {
        1.0
    } else {
        0.8 * sbs / (sbs - sy)
    };
    let y: Vec<f64> = y
        .iter()
        .zip(&bs)
        .map(|(y, b)| share * y + (1.0 - share) * b)
        .collect();
    let sy = dot(s, &y);
    if !(sbs > 1e-20 && sy > 1e-20) {
        return;
    }
    for r in 0..n {
        for c in 0..n {
            b[r * n + c] += y[r] * y[c] / sy - bs[r] * bs[c] / sbs;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From `start` between `low` and `high`, with the value divided by `size`; gives the best point and value.
    fn best(
        f: impl Fn(&[f64]) -> (f64, Vec<f64>) + Sync,
        size: f64,
        low: &[f64],
        high: &[f64],
        start: &[f64],
    ) -> (Vec<f64>, f64, usize) {
        let real = |x: &[f64]| -> Vec<f64> {
            (0..x.len())
                .map(|i| low[i] + x[i] * (high[i] - low[i]))
                .collect()
        };
        let function = |x: &[f64]| {
            let (f, c) = f(&real(x));
            (f.is_finite()).then_some(Eval { f: f / size, c })
        };
        let x: Vec<f64> = (0..start.len())
            .map(|i| (start[i] - low[i]) / (high[i] - low[i]))
            .collect();
        let at = function(&x).unwrap();
        let found = minimize(&function, x, at);
        assert!(found.settled, "{:?}", found.steps.last());
        assert!(found.at.violation() < 1e-7, "{:?}", found.at);
        (real(&found.x), found.at.f * size, found.steps.len())
    }

    #[track_caller]
    fn near(got: f64, want: f64, by: f64) {
        assert!((got - want).abs() < by, "got {got}, want {want}");
    }

    /// Problems and optima from Hock and Schittkowski, Test Examples for Nonlinear Programming Codes (1981).
    #[test]
    fn finds_the_published_optima() {
        // 71: a product and a sphere.
        let (x, f, steps) = best(
            |x| {
                let sum: f64 = x.iter().map(|x| x * x).sum();
                (
                    x[0] * x[3] * (x[0] + x[1] + x[2]) + x[2],
                    vec![
                        (x.iter().product::<f64>() - 25.0) / 25.0,
                        (sum - 40.0) / 40.0,
                        (40.0 - sum) / 40.0,
                    ],
                )
            },
            10.0,
            &[1.0; 4],
            &[5.0; 4],
            &[1.0, 5.0, 5.0, 1.0],
        );
        println!("71: {f} {x:?} in {steps}");
        near(f, 17.0140173, 1e-4);
        near(x[2], 3.8211503, 1e-2);

        // 43: Rosen and Suzuki.
        let (_, f, steps) = best(
            |x| {
                let [a, b, c, d] = [x[0], x[1], x[2], x[3]];
                (
                    a * a + b * b + 2.0 * c * c + d * d - 5.0 * a - 5.0 * b - 21.0 * c + 7.0 * d,
                    vec![
                        8.0 - a * a - b * b - c * c - d * d - a + b - c + d,
                        10.0 - a * a - 2.0 * b * b - c * c - 2.0 * d * d + a + d,
                        5.0 - 2.0 * a * a - b * b - c * c - 2.0 * a + b + d,
                    ],
                )
            },
            40.0,
            &[-4.0; 4],
            &[4.0; 4],
            &[0.0; 4],
        );
        println!("43: {f} in {steps}");
        near(f, -44.0, 1e-4);

        // 100: seven unknowns.
        let (_, f, steps) = best(
            |x| {
                let q = |x: f64| x * x;
                (
                    q(x[0] - 10.0)
                        + 5.0 * q(x[1] - 12.0)
                        + x[2].powi(4)
                        + 3.0 * q(x[3] - 11.0)
                        + 10.0 * x[4].powi(6)
                        + 7.0 * q(x[5])
                        + x[6].powi(4)
                        - 4.0 * x[5] * x[6]
                        - 10.0 * x[5]
                        - 8.0 * x[6],
                    vec![
                        (127.0
                            - 2.0 * q(x[0])
                            - 3.0 * x[1].powi(4)
                            - x[2]
                            - 4.0 * q(x[3])
                            - 5.0 * x[4])
                            / 127.0,
                        (282.0 - 7.0 * x[0] - 3.0 * x[1] - 10.0 * q(x[2]) - x[3] + x[4]) / 282.0,
                        (196.0 - 23.0 * x[0] - q(x[1]) - 6.0 * q(x[5]) + 8.0 * x[6]) / 196.0,
                        (-4.0 * q(x[0]) - q(x[1]) + 3.0 * x[0] * x[1] - 2.0 * q(x[2]) - 5.0 * x[5]
                            + 11.0 * x[6])
                            / 10.0,
                    ],
                )
            },
            700.0,
            &[-5.0; 7],
            &[5.0; 7],
            &[1.0, 2.0, 0.0, 4.0, 0.0, 1.0, 1.0],
        );
        println!("100: {f} in {steps}");
        near(f, 680.6300573, 1e-3);

        // 1: the banana valley.
        let (x, f, steps) = best(
            |x| {
                (
                    100.0 * (x[1] - x[0] * x[0]).powi(2) + (1.0 - x[0]).powi(2),
                    vec![],
                )
            },
            1.0,
            &[-2.0, -1.5],
            &[2.0, 3.0],
            &[-2.0, 1.0],
        );
        println!("1: {f} {x:?} in {steps}");
        near(x[0], 1.0, 1e-3);
    }

    #[test]
    fn copes_with_a_kink_a_hole_and_a_corner() {
        // Least at a kink, with no value beyond 0.7.
        let (x, ..) = best(
            |x| {
                (
                    (x[0] - 0.6).abs()
                        + 2.0 * (x[1] - 0.3).abs()
                        + if x[0] > 0.7 { f64::NAN } else { 0.0 },
                    vec![],
                )
            },
            1.0,
            &[0.0; 2],
            &[1.0; 2],
            &[0.1, 0.9],
        );
        near(x[0], 0.6, 1e-5);
        near(x[1], 0.3, 1e-5);
        // At two bounds.
        let (x, ..) = best(
            |x| (x[0] - x[1], vec![]),
            1.0,
            &[0.0; 2],
            &[1.0; 2],
            &[0.5, 0.5],
        );
        assert_eq!(x, [0.0, 1.0]);
    }

    #[test]
    fn constraints_that_contradict_end_where_they_are_missed_least() {
        let f = |x: &[f64]| {
            Some(Eval {
                f: x[0],
                c: vec![x[0] - 0.8, 0.4 - x[0]],
            })
        };
        let found = minimize(&f, vec![0.1], f(&[0.1]).unwrap());
        near(found.x[0], 0.6, 1e-3);
        near(found.at.violation(), 0.2, 1e-3);
    }
}
