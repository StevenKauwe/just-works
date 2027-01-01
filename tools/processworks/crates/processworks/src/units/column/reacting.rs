//! Reactions in the liquid on some stages. One with a speed adds what it makes to a stage's balances. One that goes to
//! equilibrium takes away a balance instead: what it made is whatever the balance of one of its compounds lacks, which
//! goes from the other balances, and in the place of that one stands that it is at equilibrium.

use super::solve::{At, Cascade, Leaving, State, dot};
use crate::models::{Phase, Want};
use crate::numeric;
use crate::reactions::{Chemistry, Kinetics, P_STANDARD, Reaction};
use crate::{Equilibrium, Kind, PhaseAt, Props, Result};

#[derive(Clone)]
pub(super) struct Reacting<'a> {
    pub kinetics: &'a [Kinetics],
    /// m³ (of liquid, or of a bed of catalyst) that the kinetics count on each stage.
    pub volume: Vec<f64>,
    pub settling: Option<Settling<'a>>,
    /// On the way to a solution: how much the reactions count.
    pub part: f64,
}

/// Reactions that go to equilibrium on some stages.
#[derive(Clone)]
pub(super) struct Settling<'a> {
    pub chemistry: &'a Chemistry,
    pub on: Vec<bool>,
    /// The compound (of those used) whose balance gives way, reaction by reaction.
    pub pivots: Vec<usize>,
    /// What the reactions make of each used compound per mole of each pivot, row by row, and the heat that releases,
    /// J/mol.
    pub rows: Vec<f64>,
    pub heat: Vec<f64>,
}

/// What reactions with a speed make on a stage.
#[derive(Debug, Clone, Default)]
pub(super) struct Made {
    /// mol/s of each compound, and its slopes by the logarithms of the liquid's amounts and of the temperature, row by
    /// row; the heat released, W, and its slopes.
    pub made: Vec<f64>,
    pub by: Vec<f64>,
    pub heat: f64,
    pub heat_by: Vec<f64>,
}

/// How far a stage is from its chemical equilibrium: `ln K − ln Q` of each reaction, and the slopes of `ln Q/K` by the
/// logarithms of the liquid's amounts and of the temperature.
#[derive(Debug, Clone, Default)]
pub(super) struct Apart {
    pub miss: Vec<f64>,
    pub by: Vec<f64>,
}

impl<'a> Settling<'a> {
    pub fn new(chemistry: &'a Chemistry, used: &[usize], on: Vec<bool>) -> Option<Self> {
        let given: Vec<_> = chemistry.reactions().collect();
        let (n, c) = (given.len(), used.len());
        // [ν | 1], reduced.
        let w = c + n;
        let mut a = vec![0.0; n * w];
        for (r, reaction) in given.iter().enumerate() {
            for (k, &i) in used.iter().enumerate() {
                a[r * w + k] = reaction.nu[i];
            }
            a[r * w + c + r] = 1.0;
        }
        let mut pivots = Vec::new();
        for r in 0..n {
            let best = (0..c).max_by(|x, y| a[r * w + x].abs().total_cmp(&a[r * w + y].abs()))?;
            let top = a[r * w + best];
            if top.abs() < 1e-9 {
                return None;
            }
            a[r * w..(r + 1) * w].iter_mut().for_each(|v| *v /= top);
            let row = a[r * w..(r + 1) * w].to_vec();
            for (q, line) in a.chunks_exact_mut(w).enumerate() {
                let f = line[best];
                if q != r && f != 0.0 {
                    line.iter_mut().zip(&row).for_each(|(v, p)| *v -= f * p);
                }
            }
            pivots.push(best);
        }
        Some(Settling {
            chemistry,
            on,
            pivots,
            heat: (0..n)
                .map(|r| (0..n).map(|q| -a[r * w + c + q] * given[q].heat).sum())
                .collect(),
            rows: a
                .chunks_exact(w)
                .flat_map(|l| l[..c].iter().copied())
                .collect(),
        })
    }
}

impl Reacting<'_> {
    /// What settles on `stage`, if anything does.
    pub fn settles(&self, stage: usize) -> Option<&Settling<'_>> {
        self.settling.as_ref().filter(|s| s.on[stage])
    }
}

impl Cascade<'_> {
    /// What the kinetics make on a stage from its liquid `l`.
    pub fn made(&self, stage: usize, t: f64, l: &[f64], props: &mut Props) -> Result<Option<Made>> {
        let Some(reacting) = &self.reacting else {
            return Ok(None);
        };
        let volume = reacting.volume[stage];
        if reacting.kinetics.is_empty() || volume == 0.0 {
            return Ok(None);
        }
        let (c, p) = (l.len(), self.p[stage]);
        let mut rates = |t: f64, l: &[f64]| -> Result<Vec<f64>> {
            let flow: f64 = l.iter().sum();
            let x = self.whole(&l.iter().map(|l| l / flow).collect::<Vec<_>>());
            self.model
                .props(t, p, &x, Phase::Liquid, Want::Fugacity, props)?;
            let state = Equilibrium {
                t,
                p,
                z: x.clone(),
                phases: vec![PhaseAt {
                    kind: Kind::Liquid,
                    fraction: 1.0,
                    x,
                    ln_phi: props.ln_phi.clone(),
                    h: 0.0,
                    s: 0.0,
                    v: props.volume,
                }],
            };
            reacting
                .kinetics
                .iter()
                .map(|k| Ok(volume * k.rate(self.model, &state)?))
                .collect()
        };
        const BY: f64 = 1e-6;
        let here = rates(t, l)?;
        let mut out = Made {
            made: vec![0.0; c],
            by: vec![0.0; c * (c + 1)],
            heat: 0.0,
            heat_by: vec![0.0; c + 1],
        };
        for (r, k) in reacting.kinetics.iter().enumerate() {
            let extent = reacting.part * here[r];
            for (m, &i) in out.made.iter_mut().zip(&self.used) {
                *m += k.reaction.nu[i] * extent;
            }
            out.heat -= k.reaction.heat * extent;
        }
        let mut near = l.to_vec();
        for k in 0..=c {
            let there = if k < c {
                near[k] = l[k] * (1.0 + BY);
                let there = rates(t, &near)?;
                near[k] = l[k];
                there
            } else {
                rates(t * (1.0 + BY), l)?
            };
            for (r, kinetics) in reacting.kinetics.iter().enumerate() {
                let slope = reacting.part * (there[r] - here[r]) / BY;
                for (i, &a) in self.used.iter().enumerate() {
                    out.by[i * (c + 1) + k] += kinetics.reaction.nu[a] * slope;
                }
                out.heat_by[k] -= kinetics.reaction.heat * slope;
            }
        }
        Ok(Some(out))
    }

    /// How far the liquid `l` of a stage is from chemical equilibrium, where something settles.
    pub fn apart(&self, stage: usize, t: f64, l: &Leaving) -> Result<Option<Apart>> {
        let Some(settling) = self.reacting.as_ref().and_then(|r| r.settles(stage)) else {
            return Ok(None);
        };
        let c = l.x.len();
        let ln_k = settling.chemistry.constants(self.model, t)?;
        let warm = settling.chemistry.constants(self.model, t * (1.0 + 1e-6))?;
        let ln_p = (self.p[stage] / P_STANDARD).ln();
        let mut out = Apart::default();
        for (r, reaction) in settling.chemistry.reactions().enumerate() {
            let nu: Vec<f64> = self.used.iter().map(|&i| reaction.nu[i]).collect();
            let f: Vec<f64> = (0..c)
                .map(|i| {
                    if nu[i] == 0.0 {
                        0.0
                    } else {
                        l.x[i].ln() + l.ln_phi[i] + ln_p
                    }
                })
                .collect();
            out.miss.push(ln_k[r] - dot(&nu, &f));
            let all: f64 = nu.iter().sum();
            for k in 0..c {
                let bent: f64 = (0..c).map(|i| nu[i] * l.dn[i * c + k]).sum();
                out.by.push(nu[k] + (bent - all) * l.x[k]);
            }
            out.by
                .push(t * dot(&nu, &l.dt) - (warm[r] - ln_k[r]) / 1e-6);
        }
        Ok(Some(out))
    }

    /// What the reactions would make, mol/s of each compound, of feeds that met on one stage: equilibrium where they
    /// settle, half of what there is where they have a speed.
    pub fn likely(&self, t: f64, feeds: &[f64]) -> Vec<f64> {
        let mut left = feeds.to_vec();
        let Some(reacting) = &self.reacting else {
            return vec![0.0; left.len()];
        };
        let p = self.p[self.stages() / 2];
        let mut props = Props::default();
        if let Some(settling) = &reacting.settling {
            let fed = self.whole(feeds);
            let there = settling
                .chemistry
                .equilibrium(self.model, t, p, &fed, None, |x| {
                    let sum: f64 = x.iter().sum();
                    let x: Vec<f64> = x.iter().map(|x| x / sum).collect();
                    self.model
                        .props(t, p, &x, Phase::Liquid, Want::Fugacity, &mut props)?;
                    Ok(props.ln_phi.clone())
                });
            if let Ok(there) = there {
                left.iter_mut()
                    .zip(&self.used)
                    .for_each(|(l, &i)| *l = there[i]);
            }
        }
        for k in reacting.kinetics {
            let nu = |i: usize| k.reaction.nu[i];
            let most = self
                .used
                .iter()
                .zip(&left)
                .filter(|(i, _)| nu(**i) < 0.0)
                .map(|(&i, f)| f / -nu(i))
                .fold(f64::INFINITY, f64::min);
            for (l, &i) in left.iter_mut().zip(&self.used) {
                *l += nu(i) * 0.5 * most;
            }
        }
        left.iter().zip(feeds).map(|(l, f)| l - f).collect()
    }

    /// The heat released by making `made` of the feeds, W.
    pub fn heat_of(&self, made: &[f64]) -> f64 {
        let Some(reacting) = &self.reacting else {
            return 0.0;
        };
        let settled = reacting
            .settling
            .iter()
            .flat_map(|s| s.chemistry.reactions());
        let all: Vec<&Reaction> = reacting
            .kinetics
            .iter()
            .map(|k| &k.reaction)
            .chain(settled)
            .collect();
        // Extents by least squares; where a reaction is there twice, any share of it does.
        let mut matrix = Vec::new();
        for (a, x) in all.iter().enumerate() {
            for (b, y) in all.iter().enumerate() {
                let ridge = if a == b { 1e-9 } else { 0.0 };
                matrix.push(dot(&x.nu, &y.nu) + ridge);
            }
        }
        let by = |r: &&Reaction| self.used.iter().zip(made).map(|(&i, m)| r.nu[i] * m).sum();
        let mut extents: Vec<f64> = all.iter().map(by).collect();
        if !numeric::solve(&mut matrix, &mut extents) {
            return 0.0;
        }
        -all.iter()
            .zip(&extents)
            .map(|(r, e)| r.heat * e)
            .sum::<f64>()
    }

    /// What the reactions make on each stage and the heat they release there.
    pub fn done(&self, state: &State, at: &[At]) -> Vec<Made> {
        let c = self.compounds();
        (0..self.stages())
            .map(|j| {
                let mut out = Made {
                    made: vec![0.0; c],
                    ..Made::default()
                };
                if let Some(made) = &at[j].made {
                    out.made.clone_from(&made.made);
                    out.heat = made.heat;
                }
                if let Some(settling) = self.reacting.as_ref().and_then(|r| r.settles(j)) {
                    for (q, extent) in self.settled(state, at, j).iter().enumerate() {
                        for (i, m) in out.made.iter_mut().enumerate() {
                            *m += settling.rows[q * c + i] * extent;
                        }
                        out.heat += settling.heat[q] * extent;
                    }
                }
                out
            })
            .collect()
    }
}
