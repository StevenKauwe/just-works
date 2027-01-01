//! Property models by the names a flowsheet uses.
//!
//! What a flowsheet doesn't say about a pair of compounds comes from the built-in tables ([`crate::interactions`]). For
//! an equation of state a pair that isn't there has no interaction (`k` = 0), as is usual; an activity coefficient
//! model without one is worth nothing, so that is an error unless the flowsheet says `"missing": "ideal"`.

use super::Model;
use super::activity::{
    Activity, Excess, Group, Henry, Law, Missing, Nrtl, NrtlPair, Setup, Surface,
};
use super::cpa::Cpa;
use super::cubic::{Cubic, Kind, Prsv2};
use super::gerg::Gerg;
use super::pcsaft::PcSaft;
use super::steam::Steam;
use crate::suggest::suggest;
use crate::{Compound, Error, Result, T_REF, interactions, salts};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Every kind of model.
pub const KINDS: &[&str] = &[
    "pr", "pr78", "prsv2", "srk", "pc-saft", "cpa", "gerg", "steam", "ideal", "nrtl", "uniquac",
    "wilson", "unifac", "pitzer",
];

/// The model `kind` for `compounds`, with the rest of a flowsheet's `model` object as its `options`.
pub fn build(
    kind: &str,
    compounds: Vec<Compound>,
    options: Map<String, Value>,
) -> Result<Arc<dyn Model>> {
    let within = |e: Error| match e {
        Error::Input(what) => Error::Input(format!("model {kind}: {what}")),
        other => other,
    };
    if kind != "pitzer"
        && let Some(salt) = compounds.iter().find(|c| salts::entry(c).is_some())
    {
        return Err(Error::input(format!(
            "{} is a salt, which only the model \"pitzer\" describes",
            salt.name
        )));
    }
    match kind {
        "pr" | "pr78" | "prsv2" | "srk" => cubic(kind, compounds, options),
        "pc-saft" => {
            let pairs = pairs(&compounds, read(options)?);
            pairs.and_then(|pairs| {
                let mut model = PcSaft::new(compounds)?;
                pairs
                    .iter()
                    .for_each(|(i, j, k)| model.set_interaction(*i, *j, *k));
                Ok(Arc::new(model) as Arc<dyn Model>)
            })
        }
        "cpa" => {
            let pairs = pairs(&compounds, read(options)?);
            pairs.and_then(|pairs| {
                let mut model = Cpa::new(compounds)?;
                pairs
                    .iter()
                    .for_each(|(i, j, k)| model.set_interaction(*i, *j, *k));
                Ok(Arc::new(model) as Arc<dyn Model>)
            })
        }
        "gerg" => read::<NoOptions>(options).and_then(|_| Ok(Arc::new(Gerg::new(compounds)?) as _)),
        "steam" => read::<NoOptions>(options).and_then(|_| {
            let [water] = <[Compound; 1]>::try_from(compounds)
                .map_err(|_| Error::input("the steam tables are for water alone"))?;
            Ok(Arc::new(Steam::new(water)?) as _)
        }),
        "pitzer" => {
            read::<NoOptions>(options).and_then(|_| Ok(Arc::new(salts::model(compounds)?) as _))
        }
        "ideal" | "nrtl" | "uniquac" | "wilson" | "unifac" => activity(kind, compounds, options),
        _ => {
            return Err(Error::input(format!(
                "no model is called \"{kind}\"{}; there are {}",
                suggest(kind, KINDS.iter().copied()),
                KINDS.join(", ")
            )));
        }
    }
    .map_err(within)
}

fn read<T: DeserializeOwned>(options: Map<String, Value>) -> Result<T> {
    serde_json::from_value(options.into()).map_err(|e| Error::unread(&e))
}

/// Which of `compounds` goes by `name`.
fn place(compounds: &[Compound], name: &str) -> Result<usize> {
    let names = || compounds.iter().map(|c| c.name.as_str());
    names().position(|n| n == name).ok_or_else(|| {
        Error::input(format!(
            "\"{name}\" is not one of the compounds{}",
            suggest(name, names())
        ))
    })
}

fn pair(compounds: &[Compound], [a, b]: &[String; 2]) -> Result<(usize, usize)> {
    let (i, j) = (place(compounds, a)?, place(compounds, b)?);
    if i == j {
        return Err(Error::input(format!("a pair of \"{a}\" with itself")));
    }
    Ok((i, j))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoOptions {}

/// Interactions `kᵢⱼ` of an equation of state.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EosOptions {
    #[serde(default)]
    pairs: Vec<EosPair>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EosPair {
    of: [String; 2],
    k: f64,
}

fn pairs(compounds: &[Compound], options: EosOptions) -> Result<Vec<(usize, usize, f64)>> {
    let read = |p: &EosPair| pair(compounds, &p.of).map(|(i, j)| (i, j, p.k));
    options.pairs.iter().map(read).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CubicOptions {
    #[serde(default)]
    pairs: Vec<EosPair>,
    /// `[κ₁, κ₂, κ₃]` by compound: PRSV2 only.
    #[serde(default)]
    kappa: BTreeMap<String, Prsv2>,
}

fn cubic(
    name: &str,
    compounds: Vec<Compound>,
    options: Map<String, Value>,
) -> Result<Arc<dyn Model>> {
    let CubicOptions { pairs: own, kappa } = read(options)?;
    let kind = match name {
        "pr" => Kind::Pr,
        "pr78" => Kind::Pr78,
        "prsv2" => Kind::Prsv2,
        _ => Kind::Srk,
    };
    let mut model = Cubic::new(kind, compounds.clone())?;
    if kind == Kind::Prsv2 {
        for (i, compound) in compounds.iter().enumerate() {
            let own = kappa.get(&compound.name).copied();
            let constants = own
                .or_else(|| interactions::prsv2(&compound.cas))
                // Nothing is fitted for the cut of an oil: the acentric factor has to do.
                .or_else(|| compound.oil.as_ref().map(|_| [0.0; 3]))
                .ok_or_else(|| {
                    Error::input(format!(
                        "no fitted constants for {0}: give \"kappa\": {{\"{0}\": [κ1, κ2, κ3]}}",
                        compound.name
                    ))
                })?;
            model.set_polar(i, constants);
        }
    } else if !kappa.is_empty() {
        return Err(Error::input("\"kappa\" belongs to prsv2"));
    }
    kappa
        .keys()
        .try_for_each(|name| place(&compounds, name).map(drop))?;
    built_in(&mut model, kind, &compounds);
    for (i, j, k) in pairs(&compounds, EosOptions { pairs: own })? {
        model.set_interaction(i, j, k);
    }
    model.match_densities()?;
    Ok(Arc::new(model))
}

/// Set the built-in interactions: those fitted with Soave's equation for that one, else Peng and Robinson's.
fn built_in(model: &mut Cubic, kind: Kind, compounds: &[Compound]) {
    let interaction = if kind == Kind::Srk {
        interactions::srk
    } else {
        interactions::pr
    };
    for (j, b) in compounds.iter().enumerate() {
        for (i, a) in compounds[..j].iter().enumerate() {
            if let Some(k) = interaction(&a.cas, &b.cas) {
                model.set_interaction(i, j, k);
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivityOptions {
    #[serde(default)]
    pairs: Vec<ActivityPair>,
    /// Compounds that are dissolved gases, and how well each solvent takes them.
    #[serde(default)]
    henry: Vec<Solubility>,
    /// The equation of state for the vapour: `"ideal"`, `"pr"` ...
    #[serde(default)]
    vapor: Vapor,
    #[serde(default)]
    missing: IfMissing,
}

/// `a + b/(R T)` both ways, `b` in J/mol: `τ` of NRTL, `ln τ` of UNIQUAC, `ln Λ` of Wilson.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivityPair {
    of: [String; 2],
    #[serde(default)]
    a12: f64,
    #[serde(default)]
    a21: f64,
    b12: f64,
    b21: f64,
    /// NRTL's non-randomness.
    alpha: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Solubility {
    gas: String,
    solvent: String,
    /// At 298.15 K, mol/(m³ Pa).
    solubility: f64,
    /// `d ln(solubility)/d(1/T)`, K.
    slope: f64,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
enum Vapor {
    #[default]
    Ideal,
    Pr,
    Srk,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
enum IfMissing {
    #[default]
    Refuse,
    Ideal,
}

fn activity(
    kind: &str,
    compounds: Vec<Compound>,
    options: Map<String, Value>,
) -> Result<Arc<dyn Model>> {
    let options: ActivityOptions = read(options)?;
    let excess = excess(kind, &compounds, &options.pairs)?;
    let henry = options.henry.iter().map(|h| {
        let (gas, solvent) = pair(&compounds, &[h.gas.clone(), h.solvent.clone()])?;
        if !(h.solubility > 0.0 && h.solubility.is_finite() && h.slope.is_finite()) {
            return Err(Error::input(format!(
                "a solubility of {} in {}",
                h.gas, h.solvent
            )));
        }
        let density = compounds[solvent]
            .liquid_density
            .as_ref()
            .ok_or_else(|| Error::Missing {
                compound: h.solvent.clone(),
                what: "liquid density",
            })?;
        let density = density.at(T_REF);
        Ok(Henry::from_solubility(
            gas,
            solvent,
            h.solubility,
            h.slope,
            density,
        ))
    });
    let henry = henry.collect::<Result<_>>()?;
    let vapor = |kind| -> Result<Option<Box<dyn Model>>> {
        let mut model = Cubic::new(kind, compounds.clone())?;
        built_in(&mut model, kind, &compounds);
        Ok(Some(Box::new(model)))
    };
    let vapor = match options.vapor {
        Vapor::Ideal => None,
        Vapor::Pr => vapor(Kind::Pr)?,
        Vapor::Srk => vapor(Kind::Srk)?,
    };
    let missing = match options.missing {
        IfMissing::Refuse => Missing::Refuse,
        IfMissing::Ideal => Missing::Ideal,
    };
    Ok(Arc::new(Activity::new(Setup {
        compounds,
        excess,
        henry,
        vapor,
        missing,
    })?))
}

fn excess(
    kind: &str,
    compounds: &[Compound],
    own: &[ActivityPair],
) -> Result<Option<Box<dyn Excess>>> {
    let n = compounds.len();
    if matches!(kind, "ideal" | "unifac") && !own.is_empty() {
        return Err(Error::input("it takes no pairs"));
    }
    if let Some(p) = own.iter().find(|p| (kind == "nrtl") != p.alpha.is_some()) {
        let need = if kind == "nrtl" { "needs an" } else { "has no" };
        return Err(Error::input(format!(
            "the pair {} and {} {need} \"alpha\"",
            p.of[0], p.of[1]
        )));
    }
    // Every pair of places with their CAS numbers.
    let all = (0..n).flat_map(|j| (0..j).map(move |i| (i, j)));
    let all = all.map(|(i, j)| (i, j, &*compounds[i].cas, &*compounds[j].cas));
    let own = own.iter().map(|p| {
        let (i, j) = pair(compounds, &p.of)?;
        let laws = [Law { a: p.a12, b: p.b12 }, Law { a: p.a21, b: p.b21 }];
        Ok((i, j, laws, p.alpha))
    });
    let own = own.collect::<Result<Vec<_>>>()?;
    let law = |a, b| Law { a, b };
    Ok(match kind {
        "ideal" => None,
        "nrtl" => {
            let mut model = Nrtl::new(n);
            for (i, j, a, b) in all {
                if let Some(p) = interactions::nrtl(a, b) {
                    let (tau_ij, tau_ji) = (law(0.0, p.b12), law(0.0, p.b21));
                    model.set(
                        i,
                        j,
                        NrtlPair {
                            tau_ij,
                            tau_ji,
                            alpha: p.alpha,
                        },
                    );
                }
            }
            for (i, j, [tau_ij, tau_ji], alpha) in own {
                let alpha = alpha.expect("checked above");
                model.set(
                    i,
                    j,
                    NrtlPair {
                        tau_ij,
                        tau_ji,
                        alpha,
                    },
                );
            }
            Some(Box::new(model))
        }
        "wilson" | "uniquac" => {
            let mut model = if kind == "wilson" {
                Surface::wilson(n)
            } else {
                let size = compounds.iter().map(|c| {
                    interactions::uniquac_rq(&c.cas).ok_or_else(|| Error::Missing {
                        compound: c.name.clone(),
                        what: "UNIQUAC's r and q",
                    })
                });
                let (r, q) = size.collect::<Result<Vec<_>>>()?.into_iter().unzip();
                Surface::uniquac(r, q)?
            };
            for (i, j, a, b) in all {
                if kind == "wilson" {
                    if let Some(p) = interactions::wilson(a, b) {
                        model.set(i, j, law(p.a12, p.b12), law(p.a21, p.b21));
                    }
                } else if let Some(p) = interactions::uniquac(a, b) {
                    model.set(i, j, law(0.0, p.b12), law(0.0, p.b21));
                }
            }
            own.into_iter()
                .for_each(|(i, j, [ij, ji], _)| model.set(i, j, ij, ji));
            Some(Box::new(model))
        }
        _ => Some(Box::new(unifac(compounds)?)),
    })
}

fn unifac(compounds: &[Compound]) -> Result<Surface> {
    let mut ids: Vec<u16> = Vec::new();
    let mut molecules = Vec::with_capacity(compounds.len());
    for c in compounds {
        let of = interactions::unifac_groups(&c.cas).ok_or_else(|| Error::Missing {
            compound: c.name.clone(),
            what: "UNIFAC groups",
        })?;
        let mut molecule = Vec::with_capacity(of.len());
        for (id, count) in of {
            let at = ids.iter().position(|i| i == id).unwrap_or_else(|| {
                ids.push(*id);
                ids.len() - 1
            });
            molecule.push((at, f64::from(*count)));
        }
        molecules.push(molecule);
    }
    let groups = ids.iter().map(|id| {
        let g = interactions::unifac_subgroup(*id).expect("the tables know their own groups");
        Group {
            main: g.main,
            r: g.r,
            q: g.q,
        }
    });
    let groups: Vec<Group> = groups.collect();
    Surface::unifac(&groups, &molecules, |m, n| {
        interactions::unifac_a(m, n).map(|a| Law {
            a: 0.0,
            b: -a * crate::R,
        })
    })
}
