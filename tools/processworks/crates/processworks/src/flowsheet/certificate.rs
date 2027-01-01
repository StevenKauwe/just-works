//! What is certain about a solution: how far off each of its balances and equilibria can be, rounding included. Each
//! number comes from a check whose guarantee is proved ([`crate::proved`], `docs/proofs.md`), not from the solver.

use super::solve::Solution;
use crate::proved::balance::{Carried, Heat, Made, arisen, atoms, missing, spends};
use crate::proved::phases::{Both, Placed, Share, equal, escape, places, whole};
use crate::proved::{Near, exact, sum};
use crate::reactions::atoms_of;
use crate::{Kind, Outcome, Stream};
use serde::Serialize;
use std::collections::BTreeMap;

/// Every number is a bound that the true one doesn't pass. `None` where there is none to give: for a compound without a
/// formula, say, or a number too large.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Certificate {
    pub plant: Kept,
    /// By name.
    pub units: BTreeMap<String, UnitBounds>,
    /// By name.
    pub streams: BTreeMap<String, StreamBounds>,
}

/// What can be lost or come from nowhere on the way from what goes in to what comes out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kept {
    /// Of any compound, mol/s.
    pub material: Option<f64>,
    /// Of any element, mol/s.
    pub atoms: Option<f64>,
    /// W
    pub energy: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnitBounds {
    #[serde(flatten)]
    pub kept: Kept,
    /// How much entropy can go missing, W/K: the second law says none. Only where no heat comes or goes, for it isn't
    /// known how hot what it goes to is, and nothing reacts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entropy: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StreamBounds {
    /// How far its phases' amounts of any compound can be from the whole's, and mole fractions from adding up to one.
    pub fractions: Option<f64>,
    /// The logarithm of how far apart the model's fugacities of any compound in two fluid phases can be: of those compounds
    /// that are at least 1e-60 of each phase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ln_fugacity: Option<f64>,
}

/// Mole fractions under this are as good as none.
const TRACE: f64 = 1e-60;

/// The smallest limit that something is certain to keep.
fn limit(x: Near) -> Option<f64> {
    let limit = x.size();
    x.within(limit).then_some(limit)
}

/// The largest of some limits: none if one of them isn't known.
fn worst(limits: impl IntoIterator<Item = Option<f64>>) -> Option<f64> {
    limits
        .into_iter()
        .try_fold(0.0, |worst: f64, x| Some(worst.max(x?)))
}

/// What limits add up to.
fn together<'a>(limits: impl IntoIterator<Item = &'a Option<f64>>) -> Option<f64> {
    let limits: Vec<f64> = limits.into_iter().copied().collect::<Option<_>>()?;
    limit(sum(&limits, |x| exact(*x)))
}

/// One thing that the phases of streams carry, where `of` is how much there is in a mole of each phase.
fn phases(streams: &[&Stream], of: impl Fn(&crate::PhaseAt) -> f64) -> Vec<Carried> {
    let each = streams
        .iter()
        .flat_map(|s| s.state.phases.iter().map(|p| (s.flow, p)));
    each.map(|(flow, p)| Carried {
        flow,
        share: p.fraction,
        per_mole: of(p),
    })
    .collect()
}

/// A unit's bounds, compound by compound and element by element.
struct Unit {
    material: Vec<Option<f64>>,
    atoms: Option<Vec<Option<f64>>>,
    energy: Option<f64>,
    entropy: Option<f64>,
}

impl Unit {
    /// `holds` is how many atoms of each element each compound has.
    fn new(
        inlets: &[&Stream],
        outlets: &[&Stream],
        outcome: &Outcome,
        compounds: usize,
        holds: Option<&[Vec<f64>]>,
    ) -> Self {
        let amount = |streams: &[&Stream], c: usize| -> Vec<Carried> {
            let of = |s: &&Stream| Carried {
                flow: s.flow,
                share: 1.0,
                per_mole: s.z()[c],
            };
            streams.iter().map(of).collect()
        };
        let material: Vec<_> = (0..compounds)
            .map(|c| {
                let made: Vec<f64> = outcome.made.get(c).copied().into_iter().collect();
                limit(missing(&amount(inlets, c), &amount(outlets, c), &made))
            })
            .collect();
        let atoms = holds.map(|holds| {
            let of = |element: &Vec<f64>| {
                let made = outcome.made.iter().zip(element);
                let made: Vec<_> = made.map(|(&rate, &holds)| Made { rate, holds }).collect();
                // The atoms that were made out of nothing, and those that went with the compounds that did.
                let lost = element.iter().zip(&material);
                let lost: Option<Vec<_>> = lost
                    .map(|(&holds, limit)| {
                        Some(Made {
                            rate: (*limit)?,
                            holds,
                        })
                    })
                    .collect();
                together(&[limit(atoms(&made)), limit(atoms(&lost?))])
            };
            holds.iter().map(of).collect()
        });
        let heat = [outcome.heat, outcome.work, outcome.released];
        let energy = limit(missing(
            &phases(inlets, |p| p.h),
            &phases(outlets, |p| p.h),
            &heat,
        ));
        let entropy = (outcome.heat == 0.0 && outcome.made.iter().all(|m| *m == 0.0))
            .then(|| {
                let (into, out) = (phases(inlets, |p| p.s), phases(outlets, |p| p.s));
                let none: &[Heat] = &[];
                let most = limit(arisen(&into, &out, none))?;
                // Twice that, for what adding it up again rounds.
                [0.0, 2.0 * most]
                    .into_iter()
                    .find(|limit| spends(&into, &out, none, *limit))
            })
            .flatten();
        Unit {
            material,
            atoms,
            energy,
            entropy,
        }
    }

    fn bounds(&self) -> UnitBounds {
        UnitBounds {
            kept: Kept {
                material: worst(self.material.iter().copied()),
                atoms: self.atoms.as_ref().and_then(|a| worst(a.iter().copied())),
                energy: self.energy,
            },
            entropy: self.entropy,
        }
    }
}

fn stream(s: &Stream) -> StreamBounds {
    let state = &s.state;
    let placed = (0..state.z.len()).map(|c| {
        let share = |p: &crate::PhaseAt| Share {
            phase: p.fraction,
            x: p.x[c],
        };
        let compound = Placed {
            z: state.z[c],
            shares: state.phases.iter().map(share).collect(),
        };
        let off = sum(&compound.shares, |s| exact(s.phase) * exact(s.x)) - exact(compound.z);
        limit(off).filter(|l| places(&[compound], *l))
    });
    let adds_up = |x: &[f64]| limit(sum(x, |x| exact(*x)) - exact(1.0)).filter(|l| whole(x, *l));
    let fractions = worst(
        placed
            .chain([adds_up(&state.z)])
            .chain(state.phases.iter().map(|p| adds_up(&p.x))),
    );
    let fluid: Vec<_> = state
        .phases
        .iter()
        .filter(|p| p.kind != Kind::Solid)
        .collect();
    let pairs = (0..fluid.len()).flat_map(|i| (0..i).map(move |j| (i, j)));
    let apart = pairs.flat_map(|(i, j)| {
        let (a, b) = (fluid[i], fluid[j]);
        // What is in only one of them, as a salt is, has no fugacity in the other.
        let both = (0..a.x.len()).filter(|c| a.x[*c] >= TRACE && b.x[*c] >= TRACE);
        both.map(|c| {
            let pair = Both {
                x: a.x[c],
                ln_phi: a.ln_phi[c],
                x_other: b.x[c],
                ln_phi_other: b.ln_phi[c],
            };
            let off = escape(pair.x, pair.ln_phi) - escape(pair.x_other, pair.ln_phi_other);
            limit(off).filter(|l| equal(&[pair], *l))
        })
    });
    StreamBounds {
        fractions,
        ln_fugacity: if fluid.len() > 1 { worst(apart) } else { None },
    }
}

impl Solution {
    /// What is certain about it.
    pub fn certificate(&self) -> Certificate {
        let sheet = &self.sheet;
        let shape = &*sheet.shape;
        let compounds = sheet.model.compounds();
        let made = |line: &usize| {
            let (node, port) = shape.lines[*line].from;
            &self.outcomes[node].outlets[port]
        };
        let formulas: Option<Vec<_>> = compounds.iter().map(|c| atoms_of(c).ok()).collect();
        let holds: Option<Vec<Vec<f64>>> = formulas.map(|formulas| {
            let elements: std::collections::BTreeSet<_> =
                formulas.iter().flat_map(|f| f.keys()).collect();
            let of = |e: &String| {
                formulas
                    .iter()
                    .map(|f| f.get(e).copied().unwrap_or(0.0))
                    .collect()
            };
            elements.into_iter().map(of).collect()
        });
        let each: Vec<(&str, Unit)> = (0..sheet.nodes.len())
            .filter(|i| sheet.nodes[*i].kind.is_some())
            .map(|i| {
                let inlets: Vec<&Stream> = shape.inlets[i].iter().map(made).collect();
                let outlets: Vec<&Stream> = shape.outlets[i].iter().map(made).collect();
                let unit = Unit::new(
                    &inlets,
                    &outlets,
                    &self.outcomes[i],
                    compounds.len(),
                    holds.as_deref(),
                );
                (&*sheet.nodes[i].name, unit)
            })
            .collect();
        // What the whole loses is at most what its units lose together: each stream that one of them takes is, to the bit,
        // what another or a feed gives.
        let plant = Kept {
            material: worst(
                (0..compounds.len()).map(|c| together(each.iter().map(|(_, u)| &u.material[c]))),
            ),
            atoms: holds.as_ref().and_then(|holds| {
                worst((0..holds.len()).map(|e| {
                    let of = |(_, u): &(&str, Unit)| u.atoms.as_ref().and_then(|a| a[e]);
                    together(&each.iter().map(of).collect::<Vec<_>>())
                }))
            }),
            energy: together(each.iter().map(|(_, u)| &u.energy)),
        };
        Certificate {
            plant,
            units: each
                .iter()
                .map(|(name, unit)| ((*name).to_owned(), unit.bounds()))
                .collect(),
            streams: shape
                .lines
                .iter()
                .enumerate()
                .map(|(i, line)| (line.name.clone(), stream(made(&i))))
                .collect(),
        }
    }
}
