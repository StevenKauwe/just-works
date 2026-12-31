//! Where a part breaks at last. Plastic stretched past what it takes once gives: it goes on pulling back as hard, but no
//! harder, and its neighbours take over what more there is. So a part holds more than where it first gives, until all of
//! a section does, or some of it is stretched so far that it tears.
//!
//! The plastic is taken to be as stiff as its pull over its strain is (the "deformation theory" of plasticity): right
//! for a push that only grows. The place pushed is moved on and on, and the force is what comes of it. The part's
//! turning as it goes is left out, as breaking loads mostly are worked out.
use crate::bend::{Model, Runner, STRAIGHT, Turn, counts, dot, gather, holding, own, strains};
use crate::element::Element;
use crate::solve::Problem;
use crate::{Error, Material, Pair};
use rayon::prelude::*;
use serde::Serialize;

/// A push that breaks the part.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Breaks {
    /// The most force it holds, in newtons.
    pub force: f64,
    /// How far the pushed place has moved by then, in mm.
    pub moved: f64,
}

/// Plastic that gives still pulls a little harder the further it goes, by this share of its first stiffness. Data sheets
/// don't tell; with none, nothing would say where along an even bar it gives.
const HARDER: f64 = 0.01;
/// Each step moves the place pushed on by this much of the way so far.
const ON: f64 = 1.3;
/// After so many steps it is not breaking, only bending: some thirty times as far as where it first gives.
const STEPS: usize = 14;
/// Rounds in a step, and the change in the force that ends them.
const ROUNDS: usize = 12;
const CLOSE: f64 = 4e-3;
/// The force has stopped growing when a step adds less than this.
const FLAT: f64 = 5e-3;

pub(crate) async fn find(
    model: &Model,
    element: &Element,
    material: &Material,
    last: Pair,
    runner: &mut Runner,
) -> Result<Option<Breaks>, Error> {
    let (voxels, grid) = (&model.voxels, &model.grid);
    let push: Vec<f32> = (model.push.iter().zip(&model.free))
        .map(|(p, f)| *p as f32 * f)
        .collect();
    let still = vec![STRAIGHT; grid.corners.len()];
    let mut stiff = voxels.stiff.clone();
    let mut ready = runner.ready(Problem::new(grid, &stiff, element, &still, &model.free))?;
    // The movements under a newton as the plastic is now, and those that go with the step.
    let mut u: Vec<f64> = Vec::new();
    let mut soft = vec![0f64; push.len()];
    let weight = |v: &[f32]| v.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>().sqrt();
    let all = weight(&push);
    let mut force = 0.0;
    let mut best: Option<Breaks> = None;
    let mut to = 0.0;
    for step in 0..STEPS {
        let mut settled = false;
        for round in 0..ROUNDS {
            runner.soften(&mut ready, &stiff);
            // From the last round's movements, only what is still out of balance has to be found.
            let held = holding(model, element, &stiff, &soft, &still);
            let left: Vec<f32> = (push.par_iter().zip(&held).zip(&model.free))
                .map(|((p, h), f)| (f64::from(*p) - h) as f32 * f)
                .collect();
            let near = (CLOSE / 10.0 * all / weight(&left).max(1e-30)).clamp(1e-4, 0.5);
            let Ok(more) = runner.solve(&ready, &left, near).await else {
                return Ok(best);
            };
            soft.par_iter_mut()
                .zip(&more)
                .for_each(|(s, m)| *s += f64::from(*m));
            let give = dot(&soft, &model.push);
            if step == 0 && round == 0 {
                // As far as takes some plastic to where it gives.
                let first = uses(model, element, material, &soft, &still)
                    .into_par_iter()
                    .enumerate()
                    .filter(|(e, _)| counts(voxels, *e))
                    .map(|(_, u)| u.into_iter().fold(0.0, f64::max))
                    .reduce(|| 0.0, f64::max);
                to = give / first;
            }
            let was = force;
            force = to / give;
            u = soft.par_iter().map(|s| s * force).collect();
            stiff = uses(model, element, material, &u, &still)
                .par_iter()
                .zip(&voxels.stiff)
                .map(|(uses, stiff)| stiff.map(|s| s * left_of(uses) as f32))
                .collect();
            if !force.is_finite() {
                return Ok(best);
            }
            if round > 0 && (force - was).abs() <= CLOSE * force {
                settled = true;
                break;
            }
        }
        if !settled {
            return Ok(best);
        }
        let torn = strains(model, element, &u, &still)
            .into_par_iter()
            .enumerate()
            .filter(|(e, _)| counts(voxels, *e))
            .map(|(_, [any, up])| (any.0 / last.along).max(up.0 / last.across))
            .reduce(|| 0.0, f64::max);
        let before = best.map_or(0.0, |b| b.force);
        if torn >= 1.0 {
            // It tore somewhere on the way here.
            let from = best.unwrap_or(Breaks {
                force: 0.0,
                moved: 0.0,
            });
            let part = |a: f64, b: f64| a + (b - a) / (1.0 + (torn - 1.0) * ON / (ON - 1.0));
            return Ok(Some(Breaks {
                force: part(from.force, force).max(from.force),
                moved: part(from.moved, to),
            }));
        }
        if force <= before * (1.0 + FLAT) {
            return Ok(best);
        }
        best = Some(Breaks { force, moved: to });
        to *= ON;
    }
    // It bends on and on without breaking.
    Ok(None)
}

/// What is left of a box's stiffness, from how much of what the plastic takes once is used at places in it.
fn left_of(uses: &[f64; 6]) -> f64 {
    let all: f64 = uses.iter().map(|u| u * u).sum();
    let held: f64 = uses
        .iter()
        .map(|u| u * u.min(1.0 + HARDER * (u - 1.0)))
        .sum();
    if all > 0.0 { held / all } else { 1.0 }
}

/// How much of what the plastic takes once is used, at two thirds of the way from the middle of each box to each of its
/// faces. There, a wall one box thick holds half as much again as when its surface first gives: what a bar does.
fn uses(
    model: &Model,
    element: &Element,
    material: &Material,
    u: &[f64],
    turns: &[Turn],
) -> Vec<[f64; 6]> {
    let c = material.stiffness();
    let most = material.strain_once.along * material.young.along;
    (model.grid.corners.par_iter().zip(turns))
        .with_min_len(512)
        .map(|(corners, turn)| {
            let d = own(&gather(corners, u), turn, element.size);
            let at: [[f64; 6]; 6] = std::array::from_fn(|place| {
                std::array::from_fn(|r| {
                    let row = &element.strain[place][r];
                    row.iter().zip(&d).map(|(a, b)| a * b).sum()
                })
            });
            let middle: [f64; 6] = std::array::from_fn(|r| (at[0][r] + at[1][r]) / 2.0);
            std::array::from_fn(|place| {
                let e: [f64; 6] =
                    std::array::from_fn(|r| middle[r] + (at[place][r] - middle[r]) * 2.0 / 3.0);
                let s: [f64; 6] =
                    std::array::from_fn(|r| c[r].iter().zip(&e).map(|(c, e)| c * e).sum());
                // Von Mises: what sets plastic flowing is not even pressure, only how uneven it is.
                let uneven =
                    ((s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2)) / 2.0
                        + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5]);
                let slid = element.slide * (e[4] * e[4] + e[5] * e[5]);
                let apart = (e[2].max(0.0).powi(2) + slid).sqrt();
                (uneven.sqrt() / most).max(apart / material.strain_once.across)
            })
        })
        .collect()
}
