//! Chemical reactions: what they make, the heat they release, how fast they go and where they end.
//!
//! Heats and Gibbs energies are those of ideal gases, from the compounds' enthalpies and Gibbs energies of formation
//! at 298.15 K and 1 bar and their heat capacities; how far a real mixture is from that comes from its model, through
//! the fugacities. Equilibrium constants are in fugacities over 1 bar, whatever the phases are.

use crate::models::{Phase, Want};
use crate::numeric;
use crate::quantity::{MolarEnergy, TemperatureStep};
use crate::units::find;
use crate::{Compound, Equilibrium, Error, Kind, Model, P_REF, PhaseAt, Props, R, Result, T_REF};
use serde::Deserialize;
use std::collections::BTreeMap;

/// The standard pressure of formation energies and equilibrium constants, Pa.
pub const P_STANDARD: f64 = 1e5;

/// The atoms in a formula such as `C2H6O`, `CH3OH` or `Ca(OH)2`.
pub fn atoms(formula: &str) -> Result<BTreeMap<String, f64>> {
    let wrong = || Error::input(format!("\"{formula}\" can't be read as a chemical formula"));
    let mut open: Vec<BTreeMap<String, f64>> = vec![BTreeMap::new()];
    let mut rest = formula.trim();
    let number = |rest: &mut &str| -> Result<f64> {
        let end = rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(rest.len());
        let (digits, after) = rest.split_at(end);
        *rest = after;
        if digits.is_empty() {
            Ok(1.0)
        } else {
            digits.parse().map_err(|_| wrong())
        }
    };
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '(' => open.push(BTreeMap::new()),
            ')' if open.len() > 1 => {
                let times = number(&mut rest)?;
                let group = open.pop().unwrap_or_default();
                let outer = open.last_mut().ok_or_else(wrong)?;
                for (element, count) in group {
                    *outer.entry(element).or_default() += count * times;
                }
            }
            'A'..='Z' => {
                let end = rest
                    .find(|c: char| !c.is_ascii_lowercase())
                    .unwrap_or(rest.len());
                let element = format!("{c}{}", &rest[..end]);
                rest = &rest[end..];
                let count = number(&mut rest)?;
                *open
                    .last_mut()
                    .ok_or_else(wrong)?
                    .entry(element)
                    .or_default() += count;
            }
            _ => return Err(wrong()),
        }
    }
    match (open.pop(), open.pop()) {
        (Some(all), None) if !all.is_empty() => Ok(all),
        _ => Err(wrong()),
    }
}

pub(crate) fn atoms_of(compound: &Compound) -> Result<BTreeMap<String, f64>> {
    if compound.formula.is_empty() {
        return Err(Error::Missing {
            compound: compound.name.clone(),
            what: "formula",
        });
    }
    atoms(&compound.formula)
}

/// How many moles of each compound come and go for one mole of reaction, by compound: negative for what is used up.
pub type Stoichiometry = BTreeMap<String, f64>;

/// A reaction between the compounds of a model.
#[derive(Debug, Clone)]
pub struct Reaction {
    /// Moles made per mole of reaction, for each compound of the model.
    pub nu: Vec<f64>,
    /// Heat of reaction between ideal gases at 298.15 K, J per mole of reaction: negative when exothermic.
    pub heat: f64,
}

impl Reaction {
    /// Checked for balance, element by element. `heat` is as in [`Reaction::heat`]; without it the heat comes from
    /// the enthalpies of formation.
    pub fn new(
        model: &dyn Model,
        stoichiometry: &Stoichiometry,
        heat: Option<MolarEnergy>,
    ) -> Result<Self> {
        let compounds = model.compounds();
        let mut nu = vec![0.0; compounds.len()];
        let mut balance: BTreeMap<String, (f64, f64)> = BTreeMap::new();
        for (name, count) in stoichiometry {
            let i = find(model, name)?;
            if *count == 0.0 || nu[i] != 0.0 {
                return Err(Error::input(format!(
                    "a reaction needs {name} once, with a number that is not 0"
                )));
            }
            nu[i] = *count;
            for (element, n) in atoms_of(&compounds[i])? {
                let sides = balance.entry(element).or_default();
                sides.0 += (-count * n).max(0.0);
                sides.1 += (count * n).max(0.0);
            }
        }
        if nu.iter().all(|n| *n >= 0.0) || nu.iter().all(|n| *n <= 0.0) {
            return Err(Error::input(
                "a reaction needs something used up (negative) and something made (positive)",
            ));
        }
        for (element, (used, made)) in balance {
            if (used - made).abs() > 1e-6 * (used + made) {
                return Err(Error::input(format!(
                    "the reaction doesn't balance: {used} atoms of {element} go in and {made} come out"
                )));
            }
        }
        let heat = match heat {
            Some(h) => h.0,
            None => {
                let mut sum = 0.0;
                for (c, n) in compounds.iter().zip(&nu) {
                    if *n != 0.0 {
                        sum += n * h_formation(c)?;
                    }
                }
                sum
            }
        };
        Ok(Reaction { nu, heat })
    }

    /// `ln K` at `t` from the compounds' Gibbs energies.
    pub fn ln_k(&self, model: &dyn Model, t: f64) -> Result<f64> {
        let mut sum = 0.0;
        for (c, n) in model.compounds().iter().zip(&self.nu) {
            if *n != 0.0 {
                sum -= n * potential(c, t)?;
            }
        }
        Ok(sum)
    }

    /// `ln Q`: the same product as `K`, of the fugacities there are, with a trace of a reactant that is missing.
    fn ln_quotient(&self, p: f64, phase: &PhaseAt) -> f64 {
        self.nu
            .iter()
            .enumerate()
            .filter(|(_, n)| **n != 0.0)
            .map(|(i, n)| {
                let least = if *n < 0.0 { FAINT } else { 1e-30 };
                n * ((phase.x[i].max(least) * p / P_STANDARD).ln() + phase.ln_phi[i])
            })
            .sum()
    }
}

pub(crate) fn h_formation(c: &Compound) -> Result<f64> {
    c.h_formation.ok_or_else(|| Error::Missing {
        compound: c.name.clone(),
        what: "enthalpy of formation",
    })
}

/// The standard chemical potential `μ°/RT` of the ideal gas at `t` and 1 bar, from the elements at 298.15 K.
fn potential(c: &Compound, t: f64) -> Result<f64> {
    let hf = h_formation(c)?;
    let gf = c.g_formation.ok_or_else(|| Error::Missing {
        compound: c.name.clone(),
        what: "Gibbs energy of formation",
    })?;
    // At the pressure where the ideal gas's entropy starts from zero, only the integrals over temperature are left.
    let (h, s) = c.ideal_gas(t, P_REF)?;
    Ok((hf + h - t * ((hf - gf) / T_REF + s)) / (R * t))
}

/// A number of the kind `constant · T^temperature-exponent · exp(−activation-energy/(R T)) · Π cᵢ^order`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct TermSettings {
    constant: f64,
    #[serde(default)]
    temperature_exponent: f64,
    activation_energy: Option<MolarEnergy>,
    /// By compound.
    orders: BTreeMap<String, f64>,
}

/// What rates are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Basis {
    /// mol/m³ of the phase
    Concentration,
    /// Pa
    PartialPressure,
    /// Of a liquid: fugacity over that of the pure liquid at the same temperature and pressure.
    Activity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Where {
    Vapor,
    Liquid,
}

/// A reaction with its speed, in mol of reaction per second and m³ (for a bed of catalyst: of the bed):
///
/// `rate = (forward − reverse) / (1 + Σ inhibition)^inhibition-exponent`
///
/// which is a power law without inhibition and Langmuir and Hinshelwood's (or Hougen and Watson's) form with it.
#[derive(Debug, Clone, Deserialize)]
#[serde(
    deny_unknown_fields,
    rename_all = "kebab-case",
    expecting = "a reaction: an object"
)]
pub struct KineticSettings {
    stoichiometry: Stoichiometry,
    heat_of_reaction: Option<MolarEnergy>,
    basis: Basis,
    /// The phase it happens in. Not needed where there is only one.
    phase: Option<Where>,
    forward: TermSettings,
    reverse: Option<TermSettings>,
    /// Instead of `reverse`: the reverse rate that makes the reaction stop at its equilibrium.
    #[serde(default)]
    reversible: bool,
    #[serde(default)]
    inhibition: Vec<TermSettings>,
    inhibition_exponent: Option<f64>,
}

#[derive(Debug, Clone)]
struct Term {
    constant: f64,
    exponent: f64,
    energy: f64,
    orders: Vec<(usize, f64)>,
    /// Compounds this direction uses up that its orders alone would not stop it from using below zero.
    needs: Vec<usize>,
}

impl Term {
    /// `uses`: the stoichiometric numbers of what this direction uses up, as negative numbers.
    fn new(model: &dyn Model, s: &TermSettings, uses: impl Fn(usize) -> bool) -> Result<Self> {
        if s.constant < 0.0 {
            return Err(Error::input(format!(
                "a rate constant can't be negative: {}",
                s.constant
            )));
        }
        let mut orders = Vec::new();
        for (name, order) in &s.orders {
            orders.push((find(model, name)?, *order));
        }
        let needs = (0..model.compounds().len())
            .filter(|i| uses(*i) && !orders.iter().any(|(j, o)| i == j && *o > 0.0))
            .collect();
        Ok(Term {
            constant: s.constant,
            exponent: s.temperature_exponent,
            energy: s.activation_energy.map_or(0.0, |e| e.0),
            orders,
            needs,
        })
    }

    fn at(&self, t: f64, x: &[f64], amount: &[f64]) -> f64 {
        // The reaction stops when something it uses has run out, whatever its rate depends on.
        let left: f64 = self.needs.iter().map(|&i| x[i] / (x[i] + FAINT)).product();
        self.law(t, x, amount, 0.0) * left
    }

    /// With no mole fraction counted as less than `least`.
    fn law(&self, t: f64, x: &[f64], amount: &[f64], least: f64) -> f64 {
        let k = self.constant * t.powf(self.exponent) * (-self.energy / (R * t)).exp();
        let orders = self.orders.iter().map(|&(i, order)| {
            // A negative order has no limit at zero.
            let least = if order < 0.0 { FAINT } else { least };
            (x[i].max(least) * amount[i]).powf(order)
        });
        k * orders.product::<f64>()
    }
}

/// The mole fraction below which a compound counts as run out in a rate.
const FAINT: f64 = 1e-6;

/// A reaction and its speed, ready to be evaluated.
#[derive(Debug, Clone)]
pub struct Kinetics {
    pub reaction: Reaction,
    basis: Basis,
    phase: Option<Where>,
    forward: Term,
    reverse: Option<Term>,
    reversible: bool,
    inhibition: Vec<Term>,
    inhibition_exponent: f64,
}

impl Kinetics {
    pub fn new(model: &dyn Model, s: &KineticSettings) -> Result<Self> {
        let reaction = Reaction::new(model, &s.stoichiometry, s.heat_of_reaction)?;
        if s.reverse.is_some() && s.reversible {
            return Err(Error::input("give reverse or reversible, not both"));
        }
        if s.inhibition.is_empty() && s.inhibition_exponent.is_some() {
            return Err(Error::input("inhibition-exponent without inhibition"));
        }
        if s.reversible {
            // Better now than in the middle of a reactor.
            reaction.ln_k(model, T_REF)?;
        }
        let nu = reaction.nu.clone();
        Ok(Kinetics {
            basis: s.basis,
            phase: s.phase,
            forward: Term::new(model, &s.forward, |i| nu[i] < 0.0)?,
            reverse: s
                .reverse
                .as_ref()
                .map(|r| Term::new(model, r, |i| nu[i] > 0.0))
                .transpose()?,
            reversible: s.reversible,
            inhibition: s
                .inhibition
                .iter()
                .map(|t| Term::new(model, t, |_| false))
                .collect::<Result<_>>()?,
            inhibition_exponent: s.inhibition_exponent.unwrap_or(1.0),
            reaction,
        })
    }

    /// Whether it is said to happen in a vapour.
    pub(crate) fn in_vapor(&self) -> bool {
        self.phase == Some(Where::Vapor)
    }

    /// The activity coefficients in `phase` of the compounds the rate depends on.
    fn coefficients(
        &self,
        model: &dyn Model,
        state: &Equilibrium,
        phase: &PhaseAt,
    ) -> Result<Vec<f64>> {
        if phase.kind != Kind::Liquid {
            return Err(Error::OutOfRange(
                "a rate written in activities is for a liquid, and here is a vapour".into(),
            ));
        }
        let mut out = vec![1.0; phase.x.len()];
        let mut props = Props::default();
        let terms = [&self.forward]
            .into_iter()
            .chain(&self.reverse)
            .chain(&self.inhibition);
        let mut needed: Vec<usize> = terms.flat_map(|t| &t.orders).map(|o| o.0).collect();
        needed.sort_unstable();
        needed.dedup();
        for i in needed {
            let mut pure = vec![0.0; phase.x.len()];
            pure[i] = 1.0;
            model.props(
                state.t,
                state.p,
                &pure,
                Phase::Liquid,
                Want::Fugacity,
                &mut props,
            )?;
            out[i] = (phase.ln_phi[i] - props.ln_phi[i]).exp();
        }
        Ok(out)
    }

    /// mol of reaction per second and m³ of reactor filled with `state`. In a mixture of phases the reacting phase
    /// fills its share of the volume.
    pub fn rate(&self, model: &dyn Model, state: &Equilibrium) -> Result<f64> {
        let (phase, part) = match self.phase {
            None => {
                let mut there = state.phases.iter().filter(|p| p.fraction > 0.0);
                match (there.next(), there.next()) {
                    (Some(one), None) => (one, 1.0),
                    _ => {
                        return Err(Error::OutOfRange(format!(
                            "there are several phases at {:.2} K and {:.4e} Pa: say in which phase the reaction is",
                            state.t, state.p
                        )));
                    }
                }
            }
            Some(place) => {
                let kind = match place {
                    Where::Vapor => Kind::Vapor,
                    Where::Liquid => Kind::Liquid,
                };
                let found = state
                    .phases
                    .iter()
                    .filter(|p| p.kind == kind && p.fraction > 0.0);
                let Some(phase) = found
                    .clone()
                    .max_by(|a, b| a.fraction.total_cmp(&b.fraction))
                else {
                    return Ok(0.0);
                };
                if found.count() > 1 {
                    return Err(Error::OutOfRange(format!(
                        "there are two liquids at {:.2} K and {:.4e} Pa for the reaction to be in",
                        state.t, state.p
                    )));
                }
                (phase, phase.fraction * phase.v / state.v())
            }
        };
        let amount = match self.basis {
            Basis::Concentration => vec![1.0 / phase.v; phase.x.len()],
            Basis::PartialPressure => vec![state.p; phase.x.len()],
            Basis::Activity => self.coefficients(model, state, phase)?,
        };
        let of = |term: &Term| term.at(state.t, &phase.x, &amount);
        let mut rate = of(&self.forward);
        if let Some(reverse) = &self.reverse {
            rate -= of(reverse);
        }
        if self.reversible {
            // The forward law times Q/K: also where a reactant is missing, which only the way back can make.
            let ln =
                self.reaction.ln_quotient(state.p, phase) - self.reaction.ln_k(model, state.t)?;
            let forward = self.forward.law(state.t, &phase.x, &amount, FAINT);
            rate -= forward * ln.min(600.0).exp();
        }
        if !self.inhibition.is_empty() {
            let sum: f64 = self.inhibition.iter().map(of).sum();
            rate /= (1.0 + sum).powf(self.inhibition_exponent);
        }
        if rate.is_finite() {
            Ok(rate * part)
        } else {
            Err(Error::OutOfRange(format!(
                "a reaction rate that is no number at {:.2} K",
                state.t
            )))
        }
    }
}

/// A reaction that goes all the way to its equilibrium.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct EquilibriumSettings {
    stoichiometry: Stoichiometry,
    heat_of_reaction: Option<MolarEnergy>,
    /// `[a, b, c, d, e]` of `ln K = a + b/T + c ln T + d T + e T²`; from the Gibbs energies of formation without it.
    ln_k: Option<[f64; 5]>,
    /// The equilibrium is that at a temperature this much higher than the real one.
    temperature_approach: Option<TemperatureStep>,
}

/// What the amounts at chemical equilibrium obey.
pub struct Chemistry {
    /// Which compounds react, by their place in the model.
    active: Vec<usize>,
    /// What no reaction changes, row by row over the active compounds: atoms, or combinations of moles.
    kept: Vec<Vec<f64>>,
    source: Source,
}

enum Source {
    /// Every reaction there can be between the compounds.
    All,
    /// These, each with its own `ln K` and temperature approach.
    Given(Vec<(Reaction, Option<[f64; 5]>, f64)>),
}

impl Chemistry {
    /// Whatever the atoms allow between all compounds but those in `inert`.
    pub fn free(model: &dyn Model, inert: &[String]) -> Result<Self> {
        let mut active: Vec<usize> = (0..model.compounds().len()).collect();
        for name in inert {
            let i = find(model, name)?;
            active.retain(|j| *j != i);
        }
        let mut rows: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for (k, &i) in active.iter().enumerate() {
            let c = &model.compounds()[i];
            potential(c, T_REF)?;
            for (element, n) in atoms_of(c)? {
                rows.entry(element)
                    .or_insert_with(|| vec![0.0; active.len()])[k] = n;
            }
        }
        let mut kept: Vec<Vec<f64>> = rows.into_values().collect();
        independent(&mut kept);
        Ok(Chemistry {
            active,
            kept,
            source: Source::All,
        })
    }

    /// Only these reactions.
    pub fn of(model: &dyn Model, reactions: &[EquilibriumSettings]) -> Result<Self> {
        let mut given = Vec::new();
        for s in reactions {
            let reaction = Reaction::new(model, &s.stoichiometry, s.heat_of_reaction)?;
            if s.ln_k.is_none() {
                reaction.ln_k(model, T_REF)?;
            }
            given.push((
                reaction,
                s.ln_k,
                s.temperature_approach.map_or(0.0, |t| t.0),
            ));
        }
        let active: Vec<usize> = (0..model.compounds().len())
            .filter(|i| given.iter().any(|(r, ..)| r.nu[*i] != 0.0))
            .collect();
        let mut rows: Vec<Vec<f64>> = given
            .iter()
            .map(|(r, ..)| active.iter().map(|i| r.nu[*i]).collect())
            .collect();
        let pivots = independent(&mut rows);
        if rows.len() < reactions.len() {
            return Err(Error::input(
                "one of the reactions is a sum of the others: leave it out",
            ));
        }
        // With the rows reduced, each compound that is no pivot spans one combination that every reaction keeps.
        let kept = (0..active.len())
            .filter(|j| !pivots.contains(j))
            .map(|j| {
                let mut row = vec![0.0; active.len()];
                row[j] = 1.0;
                for (r, &pivot) in rows.iter().zip(&pivots) {
                    row[pivot] = -r[j];
                }
                row
            })
            .collect();
        Ok(Chemistry {
            active,
            kept,
            source: Source::Given(given),
        })
    }

    /// The given reactions; none where every one there can be counts.
    pub(crate) fn reactions(&self) -> impl Iterator<Item = &Reaction> {
        let given = match &self.source {
            Source::All => &[][..],
            Source::Given(given) => given,
        };
        given.iter().map(|(reaction, ..)| reaction)
    }

    /// `ln K` of each given reaction at `t`, with its temperature approach.
    pub(crate) fn constants(&self, model: &dyn Model, t: f64) -> Result<Vec<f64>> {
        let Source::Given(given) = &self.source else {
            return Ok(Vec::new());
        };
        let of = |(reaction, fit, approach): &(Reaction, Option<[f64; 5]>, f64)| {
            let t = t + approach;
            match fit {
                Some([a, b, c, d, e]) => Ok(a + b / t + c * t.ln() + t * (d + t * e)),
                None => reaction.ln_k(model, t),
            }
        };
        given.iter().map(of).collect()
    }

    /// `μ°/RT` of the active compounds.
    fn potentials(&self, model: &dyn Model, t: f64) -> Result<Vec<f64>> {
        let Source::Given(given) = &self.source else {
            return self
                .active
                .iter()
                .map(|i| potential(&model.compounds()[*i], t))
                .collect();
        };
        // Any potentials that give each reaction its constant do: the smallest of them, ν (νᵀν)⁻¹ (−ln K).
        let ln_k = self.constants(model, t)?.iter().map(|k| -k).collect();
        let reactions: Vec<&Reaction> = given.iter().map(|(r, ..)| r).collect();
        let along = project(&reactions, ln_k)?;
        Ok(self
            .active
            .iter()
            .map(|i| {
                reactions
                    .iter()
                    .zip(&along)
                    .map(|(r, a)| r.nu[*i] * a)
                    .sum()
            })
            .collect())
    }

    /// The heat released by making `made` (mol/s of each compound), W, as ideal gases at 298.15 K; and how far each
    /// reaction went, where there are given ones.
    pub fn released(&self, model: &dyn Model, made: &[f64]) -> Result<(f64, Vec<f64>)> {
        let Source::Given(given) = &self.source else {
            let mut sum = 0.0;
            for &i in &self.active {
                sum -= made[i] * h_formation(&model.compounds()[i])?;
            }
            return Ok((sum, Vec::new()));
        };
        let reactions: Vec<&Reaction> = given.iter().map(|(r, ..)| r).collect();
        let by = reactions
            .iter()
            .map(|r| r.nu.iter().zip(made).map(|(n, m)| n * m).sum())
            .collect();
        let extents = project(&reactions, by)?;
        let heat = reactions.iter().zip(&extents).map(|(r, e)| -r.heat * e);
        Ok((heat.sum(), extents))
    }

    /// The moles of every compound once `feed` (mol/s) is at chemical equilibrium at `t` and `p`: the least Gibbs
    /// energy that what is kept allows. `ln_gamma` gives `ln(f z⁻¹ p⁻¹)`, how far each compound's fugacity is from an
    /// ideal gas's, for moles of all compounds. `start` is an answer from nearby, to go on from.
    pub fn equilibrium(
        &self,
        model: &dyn Model,
        t: f64,
        p: f64,
        feed: &[f64],
        start: Option<&[f64]>,
        mut ln_gamma: impl FnMut(&[f64]) -> Result<Vec<f64>>,
    ) -> Result<Vec<f64>> {
        let total: f64 = feed.iter().sum();
        let feed: Vec<f64> = feed.iter().map(|f| f / total).collect();
        // A trace of everything, below any rounding that matters, so that no logarithm is of zero.
        let b: Vec<f64> = self
            .kept
            .iter()
            .map(|row| {
                row.iter()
                    .zip(&self.active)
                    .map(|(a, i)| a * (feed[*i] + TRACE))
                    .sum()
            })
            .collect();
        let ln_p = (p / P_STANDARD).ln();
        let g0: Vec<f64> = self
            .potentials(model, t)?
            .iter()
            .map(|g| g + ln_p)
            .collect();
        let whole = |n: &[f64]| -> Vec<f64> {
            let mut all = feed.clone();
            self.active.iter().zip(n).for_each(|(i, n)| all[*i] = *n);
            all
        };
        // Gibbs energy over RT, up to what never changes; and the deviations there.
        let mut look = |n: &[f64]| -> Result<(f64, Vec<f64>)> {
            let all = whole(n);
            let sum: f64 = all.iter().sum();
            let gamma = ln_gamma(&all)?;
            let mut energy = 0.0;
            for (i, m) in all.iter().enumerate() {
                if *m > 0.0 {
                    energy += m * ((m / sum).ln() + gamma[i]);
                }
            }
            energy += n.iter().zip(&g0).map(|(n, g)| n * g).sum::<f64>();
            Ok((energy, gamma))
        };
        let inert = feed.iter().sum::<f64>() - self.active.iter().map(|i| feed[*i]).sum::<f64>();
        let ideal = |from: &[f64], gamma: &[f64]| -> Result<Vec<f64>> {
            let g: Vec<f64> = g0
                .iter()
                .zip(&self.active)
                .map(|(g, i)| g + gamma[*i])
                .collect();
            least_gibbs(&self.kept, &b, &g, inert, from)
        };
        let from = match start {
            Some(all) => self
                .active
                .iter()
                .map(|i| (all[*i] / total).max(1e-12))
                .collect(),
            None => vec![0.1 / self.active.len() as f64; self.active.len()],
        };
        let mut n = ideal(&from, &vec![0.0; feed.len()])?;
        // Each round takes the deviations as they are at the last amounts. That goes downhill in the Gibbs energy
        // (the model of it is convex and touches it there), so a short enough step always gains.
        let (mut energy, mut gamma) = look(&n)?;
        let mut before: Vec<f64> = Vec::new();
        let mut size = f64::INFINITY;
        for round in 0..300 {
            let target = ideal(&n, &gamma)?;
            let step: Vec<f64> = target.iter().zip(&n).map(|(a, b)| a - b).collect();
            size = step.iter().fold(0.0f64, |m, s| m.max(s.abs()));
            if size < 1e-11 {
                n = target;
                break;
            }
            // Every few rounds jump ahead along the slowest direction.
            let mut length = 1.0;
            if round % 3 == 2 {
                let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
                let l = dot(&step, &before) / dot(&before, &before);
                if l > 0.0 && l < 0.99 {
                    length = 1.0 / (1.0 - l);
                }
            }
            for (s, n) in step.iter().zip(&n) {
                if *s < 0.0 {
                    length = f64::min(length, f64::max(1.0, -0.9 * n / s));
                }
            }
            loop {
                let next: Vec<f64> = n.iter().zip(&step).map(|(n, s)| n + length * s).collect();
                let (e, fresh) = look(&next)?;
                if e <= energy + 1e-13 * (1.0 + energy.abs()) || length < 1e-6 {
                    (n, energy, gamma) = (next, e, fresh);
                    break;
                }
                length *= 0.5;
            }
            before = step;
        }
        if size > 1e-8 {
            return Err(Error::no_convergence(
                format!("the chemical equilibrium at {t:.2} K"),
                size,
            ));
        }
        Ok(whole(&n)
            .iter()
            .map(|m| if *m < 10.0 * TRACE { 0.0 } else { m * total })
            .collect())
    }
}

/// The share of the feed that every reacting compound is given to start from.
const TRACE: f64 = 1e-14;

/// `(νᵀν)⁻¹ b`
fn project(reactions: &[&Reaction], mut b: Vec<f64>) -> Result<Vec<f64>> {
    let mut matrix = Vec::with_capacity(b.len() * b.len());
    for a in reactions {
        for c in reactions {
            matrix.push(a.nu.iter().zip(&c.nu).map(|(a, c)| a * c).sum());
        }
    }
    if numeric::solve(&mut matrix, &mut b) {
        Ok(b)
    } else {
        Err(Error::input("the reactions are not independent"))
    }
}

/// Bring `rows` to reduced echelon form and drop those that are combinations of others. Gives the pivots' columns.
fn independent(rows: &mut Vec<Vec<f64>>) -> Vec<usize> {
    let mut pivots = Vec::new();
    let columns = rows.first().map_or(0, Vec::len);
    for column in 0..columns {
        let done = pivots.len();
        let Some(best) = (done..rows.len())
            .max_by(|a, b| rows[*a][column].abs().total_cmp(&rows[*b][column].abs()))
        else {
            break;
        };
        if rows[best][column].abs() < 1e-9 {
            continue;
        }
        rows.swap(done, best);
        let top = rows[done][column];
        rows[done].iter_mut().for_each(|v| *v /= top);
        let pivot = rows[done].clone();
        for (r, row) in rows.iter_mut().enumerate() {
            let f = row[column];
            if r != done && f != 0.0 {
                row.iter_mut().zip(&pivot).for_each(|(v, p)| *v -= f * p);
            }
        }
        pivots.push(column);
    }
    rows.truncate(pivots.len());
    pivots
}

/// The moles that minimise `Σ nᵢ (gᵢ + ln(nᵢ/N))`, where `N` counts `inert` moles besides, while `kept · n = b`.
///
/// Newton's method on the logarithms of the moles with one multiplier for each thing kept, and the step control, of
/// Gordon and McBride (NASA RP-1311, 1994, chapters 2 and 3): works from any start and for amounts of any smallness.
fn least_gibbs(
    kept: &[Vec<f64>],
    b: &[f64],
    g: &[f64],
    inert: f64,
    start: &[f64],
) -> Result<Vec<f64>> {
    let (m, count) = (kept.len(), g.len());
    let mut n = start.to_vec();
    let mut total = n.iter().sum::<f64>() + inert;
    let mut change = f64::INFINITY;
    let mut matrix = vec![0.0; (m + 1) * (m + 1)];
    let mut side = vec![0.0; m + 1];
    for _ in 0..500 {
        let mu: Vec<f64> = (0..count).map(|i| g[i] + (n[i] / total).ln()).collect();
        let sum: f64 = n.iter().sum();
        for k in 0..m {
            let row = &kept[k];
            for l in 0..=k {
                let v: f64 = (0..count).map(|i| row[i] * kept[l][i] * n[i]).sum();
                matrix[k * (m + 1) + l] = v;
                matrix[l * (m + 1) + k] = v;
            }
            let v: f64 = (0..count).map(|i| row[i] * n[i]).sum();
            matrix[k * (m + 1) + m] = v;
            matrix[m * (m + 1) + k] = v;
            side[k] = b[k] - v + (0..count).map(|i| row[i] * n[i] * mu[i]).sum::<f64>();
        }
        matrix[m * (m + 1) + m] = sum - total;
        side[m] = total - sum - inert + (0..count).map(|i| n[i] * mu[i]).sum::<f64>();
        // What there is little of has small rows and columns: bring them all to the same size.
        let scale: Vec<f64> = (0..=m)
            .map(|k| {
                if k < m {
                    1.0 / matrix[k * (m + 1) + k].sqrt()
                } else {
                    1.0
                }
            })
            .collect();
        for k in 0..=m {
            for l in 0..=m {
                matrix[k * (m + 1) + l] *= scale[k] * scale[l];
            }
            side[k] *= scale[k];
        }
        if !numeric::solve(&mut matrix, &mut side) {
            break;
        }
        side.iter_mut().zip(&scale).for_each(|(s, d)| *s *= d);
        let grow = side[m];
        let step: Vec<f64> = (0..count)
            .map(|i| grow - mu[i] + (0..m).map(|k| kept[k][i] * side[k]).sum::<f64>())
            .collect();
        let mut largest = 5.0 * grow.abs();
        let mut length = 1.0f64;
        for (s, n) in step.iter().zip(&n) {
            let ln = (n / total).ln();
            if ln > -18.420_681 {
                largest = largest.max(s.abs());
            } else if *s >= 0.0 && s - grow > 0.0 {
                length = length.min(((-ln - 9.210_340_4) / (s - grow)).abs());
            }
        }
        length = length.min(2.0 / largest.max(1e-300));
        change = n
            .iter()
            .zip(&step)
            .fold(0.0f64, |m, (n, s)| m.max(n * s.abs()));
        for (n, s) in n.iter_mut().zip(&step) {
            *n = (*n * (length * s).clamp(-200.0, 200.0).exp()).max(1e-250);
        }
        total *= (length * grow).exp();
        if change < 1e-14 && grow.abs() < 1e-13 {
            return Ok(n);
        }
    }
    if change < 1e-12 {
        return Ok(n);
    }
    Err(Error::no_convergence(
        "the least Gibbs energy of the reacting mixture",
        change,
    ))
}
