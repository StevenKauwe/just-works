//! Gas hydrates: ice-like solids of water and small gas molecules, which plug wet gas lines well above 0 °C.
//!
//! The statistical model of van der Waals and Platteeuw: gas molecules sit one to a cage, held as Langmuir's sites hold
//! them, and pay for what the empty cage structure lacks in stability beside liquid water (or ice). It needs the fugacity
//! of every guest and the activity of the water, and takes both from the thermodynamic model of the stream, so that
//! methanol and glycols inhibit as far as that model makes them lower the activity of water (model `cpa` is made for
//! that). Salt can be given beside it, since no model of gases has salts.
//!
//! Described are the structures I and II, with the guests of [`guests`]. Not described: structure H, which needs a large
//! guest, double hydrates of tetrahydrofuran or hydrogen, how fast hydrates form, and how much of them forms.
//!
//! Where the numbers come from, all open to read:
//! - Langmuir's constants of methane, ethane, propane, the butanes, nitrogen and carbon dioxide: Chem. Eng. Sci. 43, 2661
//!   (1988), as table 2 of Braz. J. Chem. Eng. 38 (2021), "An examination of the prediction of hydrate formation
//!   conditions in the presence of thermodynamic inhibitors" (CC BY 4.0), prints them. Hydrogen sulfide's: PMC9133728,
//!   table 2 (CC BY 3.0).
//! - The empty cages against water: a thesis of the University of KwaZulu-Natal on hydrate dissociation, table 3-12 and
//!   equation 3.40.
//!
//! The tests measure it against published data. Outside what they cover, [`Formation::unchecked`] says so in words.

use crate::models::activity::Pitzer;
use crate::models::{Phase, Want};
use crate::numeric::root;
use crate::salts;
use crate::solids::melting;
use crate::{Error, Model, Props, Result, flash};

const T0: f64 = 273.15;
const WATER: &str = "7732-18-5";
const ATM: f64 = 101_325.0;

/// How the cages are stacked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Structure {
    One,
    Two,
}

impl Structure {
    pub fn name(self) -> &'static str {
        match self {
            Structure::One => "I",
            Structure::Two => "II",
        }
    }

    /// Small and large cages for each molecule of water.
    fn cages(self) -> [f64; 2] {
        match self {
            Structure::One => [1.0 / 23.0, 3.0 / 23.0],
            Structure::Two => [2.0 / 17.0, 1.0 / 17.0],
        }
    }

    /// The empty cages less liquid water at 0 °C: Gibbs energy and enthalpy (J/mol), and volume (m³/mol).
    fn empty(self) -> (f64, f64, f64) {
        match self {
            Structure::One => (1_264.0, -4_858.0, 4.6e-6),
            Structure::Two => (883.0, -5_201.0, 5.0e-6),
        }
    }
}

/// The heat capacity of the empty cages less that of liquid water at 0 °C, J/(mol K), and its rise for each kelvin.
const HEAT_CAPACITY: (f64, f64) = (-38.12, 0.141);

/// Langmuir's constants `A` (K/atm) and `B` (K) of `C = A/T exp(B/T)` in the small and the large cage.
type Cages = [Option<(f64, f64)>; 2];

struct Guest {
    cas: &'static str,
    name: &'static str,
    /// Where hydrates of it alone were checked, K.
    alone: (f64, f64),
    one: Cages,
    two: Cages,
}

const fn guest(
    cas: &'static str,
    name: &'static str,
    alone: (f64, f64),
    one: Cages,
    two: Cages,
) -> Guest {
    Guest {
        cas,
        name,
        alone,
        one,
        two,
    }
}

/// Published constants (see the top), but carbon dioxide's in the large cage of structure I, which are fitted here, with the
/// model `cpa`, to PMC9142623 from 273 to 282 K, and checked against PMC9535651 and PMC12756754.
const GUESTS: [Guest; 8] = [
    guest(
        "74-82-8",
        "methane",
        (242.5, 287.7),
        [Some((0.722_8e-3, 3_187.0)), Some((23.35e-3, 2_653.0))],
        [Some((0.220_7e-3, 3_453.0)), Some((100.0e-3, 1_916.0))],
    ),
    guest(
        "74-84-0",
        "ethane",
        (272.6, 287.5),
        [None, Some((3.039e-3, 3_861.0))],
        [None, Some((240.0e-3, 2_967.0))],
    ),
    guest(
        "74-98-6",
        "propane",
        (272.6, 278.5),
        [None; 2],
        [None, Some((5.455e-3, 4_638.0))],
    ),
    guest(
        "75-28-5",
        "isobutane",
        (272.6, 275.5),
        [None; 2],
        [None, Some((189.3e-3, 3_800.0))],
    ),
    guest(
        "106-97-8",
        "n-butane",
        (0.0, 0.0),
        [None; 2],
        [None, Some((30.51e-3, 3_699.0))],
    ),
    guest(
        "7727-37-9",
        "nitrogen",
        (243.5, 291.5),
        [Some((1.617e-3, 2_905.0)), Some((6.078e-3, 2_431.0))],
        [Some((0.174_2e-3, 3_082.0)), Some((18.00e-3, 1_728.0))],
    ),
    guest(
        "124-38-9",
        "carbon dioxide",
        (272.1, 283.4),
        [Some((0.247_4e-3, 3_410.0)), Some((1.458e-3, 3_713.0))],
        [Some((0.084_5e-3, 3_615.0)), Some((851.0e-3, 2_025.0))],
    ),
    guest(
        "7783-06-4",
        "hydrogen sulfide",
        (272.6, 303.0),
        [Some((3.034_3e-3, 3_736.0)), Some((16.740e-3, 3_610.9))],
        [Some((2.375_8e-3, 3_750.6)), Some((73.631e-3, 2_854.1))],
    ),
];

const NITROGEN: &str = "7727-37-9";
const METHANE: &str = "74-82-8";
const BUTANE: &str = "106-97-8";
const SULFIDE: &str = "7783-06-4";
/// Propane and the butanes, which go into structure II.
const HEAVIER: [&str; 3] = ["74-98-6", "75-28-5", BUTANE];

/// Inhibitors, and the share of the mass of them and water together up to which they were checked, over methane.
const INHIBITORS: [(&str, f64); 3] = [("107-21-1", 0.5), ("111-46-6", 0.4), ("67-56-1", 0.3)];
/// Salts likewise: the share of the brine's mass.
const SALTS: [(&str, f64); 2] = [("7647-14-5", 0.092), ("7447-40-7", 0.115)];
/// Hydrocarbons that go into cages too large for the gases above, or into another structure: cyclopentane, cyclohexane,
/// benzene and neopentane.
const LARGE_GUESTS: [&str; 4] = ["287-92-3", "110-82-7", "71-43-2", "463-82-1"];
/// Where mixtures were checked, K and Pa.
const MIXTURES: (std::ops::RangeInclusive<f64>, f64) = (274.0..=293.0, 11.5e6);

/// The names of the gases that are known to make hydrates here.
pub fn guests() -> impl Iterator<Item = &'static str> {
    GUESTS.iter().map(|g| g.name)
}

/// What lowers the activity of the water beside what the model has in it.
#[derive(Debug, Clone, Copy)]
pub struct Brine {
    entry: &'static salts::Entry,
    molality: f64,
}

impl Brine {
    /// Water with a built-in salt, `share` of its mass.
    pub fn new(salt: &str, share: f64) -> Result<Self> {
        let entry = salts::find(salt)
            .ok_or_else(|| Error::input(format!("no salt here is called \"{salt}\"")))?;
        if !(share > 0.0 && share < 1.0) {
            return Err(Error::input(format!(
                "a share of {share} of {salt} in brine: it must be between 0 and 1"
            )));
        }
        Ok(Brine {
            entry,
            molality: share / (1.0 - share) / entry.compound.molar_mass,
        })
    }

    fn ln_activity(&self, t: f64) -> Result<f64> {
        let osmotic = Pitzer::new(self.entry.salt)?
            .coefficients_at(t, self.molality)?
            .1;
        let ions: f64 = self.entry.salt.ions.iter().sum();
        Ok(-osmotic * ions * self.molality * 0.018_015_28)
    }
}

/// Where hydrates begin.
#[derive(Debug, Clone, PartialEq)]
pub struct Formation {
    /// K
    pub t: f64,
    /// Pa
    pub p: f64,
    pub structure: Structure,
    /// The molecules of water for each of gas in it.
    pub hydration: f64,
    /// Why this is beyond what was checked against measurements, or how far off measurements it is likely to be on the
    /// unsafe side, in words; empty where neither holds.
    pub unchecked: Vec<String>,
}

/// How far a mixture is within the hydrate region, for the more stable of the two structures.
#[derive(Debug, Clone, Copy)]
struct Force {
    /// `ln` of the water's fugacity less that of water in the hydrate: hydrates form where it is above zero.
    excess: f64,
    structure: Structure,
    hydration: f64,
}

/// A mixture with water and at least one guest, looked at for hydrates.
struct Mixture<'a> {
    model: &'a dyn Model,
    z: &'a [f64],
    brine: Option<Brine>,
    water: usize,
    guests: Vec<(usize, &'static Guest)>,
}

impl<'a> Mixture<'a> {
    fn new(model: &'a dyn Model, z: &'a [f64], brine: Option<Brine>) -> Result<Self> {
        let compounds = model.compounds();
        if z.len() != compounds.len() {
            return Err(Error::input(
                "there must be a mole fraction for every compound",
            ));
        }
        let there = |i: &usize| z[*i] > 0.0;
        let water = (0..z.len())
            .filter(there)
            .find(|i| compounds[*i].cas == WATER)
            .ok_or_else(|| Error::input("hydrates are made of water, and there is none in it"))?;
        let guests: Vec<_> = (0..z.len())
            .filter(there)
            .filter_map(|i| Some((i, GUESTS.iter().find(|g| g.cas == compounds[i].cas)?)))
            .collect();
        if guests.is_empty() {
            return Err(Error::input(format!(
                "nothing in it is known to make hydrates here: there are {}",
                self::guests().collect::<Vec<_>>().join(", ")
            )));
        }
        let gas: f64 = guests.iter().map(|g| z[g.0]).sum();
        if guests
            .iter()
            .any(|(i, g)| g.cas == BUTANE && z[*i] > 0.99 * gas)
        {
            return Err(Error::input(
                "n-butane makes hydrates only together with a smaller gas, and there is none in it",
            ));
        }
        Ok(Mixture {
            model,
            z,
            brine,
            water,
            guests,
        })
    }

    fn force(&self, t: f64, p: f64) -> Result<Force> {
        let r = self.model.gas_constant();
        let fluid = flash::ln_fugacities(self.model, t, p, self.z)?;
        let mut pure = vec![0.0; self.z.len()];
        pure[self.water] = 1.0;
        let mut liquid = Props::default();
        self.model
            .props(t, p, &pure, Phase::Liquid, Want::Fugacity, &mut liquid)?;
        if liquid.root == Some(Phase::Vapor) {
            return Err(Error::OutOfRange(format!(
                "water has no liquid at {t:.2} K and {p:.4e} Pa, against which its activity counts"
            )));
        }
        let mut activity = fluid[self.water] - liquid.ln_phi[self.water];
        if let Some(brine) = &self.brine {
            activity += brine.ln_activity(t)?;
        }
        // Where ice forms first, the water is worth what it is worth in ice.
        let ice = melting(WATER).expect("the table has ice");
        if t < ice.t {
            let volume = ice.density.map_or(liquid.volume, |d| 1.0 / d);
            let gibbs = ice.heat * (1.0 - t / ice.t)
                - ice.step * ((ice.t - t) - t * (ice.t / t).ln())
                - (volume - liquid.volume) * p;
            activity = activity.min(-gibbs / (r * t));
        }
        let both = [Structure::One, Structure::Two].map(|structure| {
            let (gibbs, heat, volume) = structure.empty();
            // The heat capacity is `at_zero + rise t`, and the enthalpy `base + at_zero t + rise t²/2`.
            let (_, rise) = HEAT_CAPACITY;
            let at_zero = HEAT_CAPACITY.0 - rise * T0;
            let base = heat - at_zero * T0 - rise * T0 * T0 / 2.0;
            // The empty cages against liquid water, over R T.
            let empty = gibbs / (r * T0)
                + (base * (1.0 / t - 1.0 / T0) - at_zero * (t / T0).ln() - rise * (t - T0) / 2.0)
                    / r
                + volume * p / (r * t);
            let (mut filled, mut held) = (0.0, 0.0);
            for (k, cages) in structure.cages().into_iter().enumerate() {
                let sites = self.guests.iter().filter_map(|(i, guest)| {
                    let of = match structure {
                        Structure::One => guest.one,
                        Structure::Two => guest.two,
                    };
                    let (a, b) = of[k]?;
                    Some(a / t * (b / t).exp() * p / ATM * fluid[*i].exp())
                });
                let sum: f64 = sites.sum();
                filled += cages * sum.ln_1p();
                held += cages * sum / (1.0 + sum);
            }
            Force {
                excess: activity - empty + filled,
                structure,
                hydration: 1.0 / held,
            }
        });
        let [one, two] = both;
        Ok(if one.excess >= two.excess { one } else { two })
    }

    fn at(&self, t: f64, p: f64) -> Result<Formation> {
        let force = self.force(t, p)?;
        Ok(Formation {
            t,
            p,
            structure: force.structure,
            hydration: force.hydration,
            unchecked: self.unchecked(t, p),
        })
    }

    /// What of this was not checked against measurements.
    fn unchecked(&self, t: f64, p: f64) -> Vec<String> {
        let mut out = Vec::new();
        let mut say = |what: String| out.push(what);
        let compounds = self.model.compounds();
        let gas: f64 = self.guests.iter().map(|g| self.z[g.0]).sum();
        let share = |cas: &str| -> f64 {
            let of = self.guests.iter().find(|g| g.1.cas == cas);
            of.map_or(0.0, |g| self.z[g.0] / gas)
        };
        if let Some((_, one)) = self.guests.iter().find(|g| self.z[g.0] >= 0.99 * gas) {
            if !(one.alone.0..=one.alone.1).contains(&t) {
                say(format!(
                    "{} was checked from {} to {} K",
                    one.name, one.alone.0, one.alone.1
                ));
            }
            // Dissertation ir.library.osaka-u.ac.jp 25262. With the published constants structure II alone would form 6 to
            // 10 K too cold; refitted to pure nitrogen, they put mixtures with much carbon dioxide into the wrong structure.
            if one.cas == NITROGEN {
                say("nitrogen forms structure II: what is said here of structure I was checked for its temperature only".into());
            }
        } else {
            let (range, most) = MIXTURES;
            if !range.contains(&t) || p > most {
                say(format!(
                    "mixed gases were checked from {} to {} K, up to {} bar",
                    range.start(),
                    range.end(),
                    most / 1e5
                ));
            }
            if share(METHANE) < 0.99 && HEAVIER.iter().any(|cas| share(cas) > 0.0) {
                say("natural gas formed hydrates up to 2.7 K warmer than foretold here: allow for it".into());
            }
            if (0.01..=0.18).contains(&share(SULFIDE)) {
                say(
                    "sour gas formed hydrates up to 2.5 K warmer than foretold here: allow for it"
                        .into(),
                );
            }
            if share(METHANE) < 0.199 {
                say("mixed gases were checked with 20 % or more of methane".into());
            }
            if share(NITROGEN) > 0.6 {
                say("mixed gases were checked with up to 60 % of nitrogen".into());
            }
            if share(BUTANE) > 0.01 {
                say("n-butane was checked up to 1 % of the gas".into());
            }
            if share(SULFIDE) > 0.18 {
                say("hydrogen sulfide was checked up to 18 % of a mixed gas".into());
            } else if share(SULFIDE) > 0.0 && HEAVIER.iter().any(|cas| share(cas) > 0.0) {
                say("hydrogen sulfide beside propane or the butanes was not checked".into());
            }
        }
        let kind = self.model.name();
        if !["srk", "pr", "cpa"].contains(&kind) {
            say(format!(
                "hydrates were checked with the models srk, pr and cpa, not {kind}"
            ));
        }
        // What is dissolved counts where the water is.
        let split = flash::tp(self.model, t, p, self.z).ok();
        let liquid = split.as_ref().and_then(|e| {
            e.liquids()
                .max_by(|a, b| a.x[self.water].total_cmp(&b.x[self.water]))
        });
        let x = liquid.map_or(self.z, |l| &l.x);
        let mass = |i: usize| x[i] * compounds[i].molar_mass;
        let mut dissolved = 0;
        for (i, c) in compounds.iter().enumerate() {
            let known = i == self.water || self.guests.iter().any(|g| g.0 == i);
            if known || self.z[i] <= 0.0 {
                continue;
            }
            if let Some((_, most)) = INHIBITORS.iter().find(|s| s.0 == c.cas) {
                dissolved += 1;
                if kind != "cpa" {
                    say(format!("{} was checked with the model cpa only", c.name));
                } else if mass(i) > (most + 1e-3) * (mass(i) + mass(self.water)) {
                    say(format!(
                        "{} was checked up to {:.0} % of its mass with the water's",
                        c.name,
                        100.0 * most
                    ));
                }
            } else if LARGE_GUESTS.contains(&c.cas.as_str()) {
                say(format!(
                    "{} makes hydrates of its own that are not described here",
                    c.name
                ));
            } else if c.oil.is_none()
                && !(c.formula.starts_with('C')
                    && c.formula
                        .chars()
                        .all(|a| a == 'C' || a == 'H' || a.is_ascii_digit()))
            {
                say(format!("what {} does to hydrates was not checked", c.name));
            }
        }
        if let Some(brine) = &self.brine {
            dissolved += 1;
            let salt = &brine.entry.compound;
            let share = 1.0 - 1.0 / (1.0 + brine.molality * salt.molar_mass);
            match SALTS.iter().find(|s| s.0 == salt.cas) {
                None => say(format!(
                    "what {} does to hydrates was not checked",
                    salt.name
                )),
                Some((_, most)) if share > *most => say(format!(
                    "{} was checked up to {:.0} % of the brine's mass",
                    salt.name,
                    100.0 * most
                )),
                _ => {}
            }
        }
        if dissolved > 1 {
            say("inhibitors were checked one at a time".into());
        } else if dissolved == 1 && share(METHANE) < 0.99 {
            say("inhibitors were checked over methane only".into());
        }
        out
    }
}

/// The temperature below which hydrates form in the mixture `z` (which must have water in it) at `p`; `None` where there are
/// none down to 200 K.
pub fn temperature(
    model: &dyn Model,
    p: f64,
    z: &[f64],
    brine: Option<Brine>,
) -> Result<Option<Formation>> {
    let mixture = Mixture::new(model, z, brine)?;
    // Down from warmer than any hydrate of these gases at pressures that pipes hold.
    let (mut hot, mut trouble) = (None, None);
    let mut t = 325.0;
    while t > 200.0 {
        match mixture.force(t, p) {
            Ok(force) if force.excess < 0.0 => hot = Some(t),
            Ok(_) => {
                let Some(hot) = hot else {
                    return Err(Error::OutOfRange(format!(
                        "hydrates are there at {t:.1} K already, warmer than this model of them holds"
                    )));
                };
                let t = root("where hydrates form", t, hot, 1e-9, |t| {
                    Ok(mixture.force(t, p)?.excess)
                })?;
                return mixture.at(t, p).map(Some);
            }
            Err(e) => {
                trouble = Some(e);
                if hot.is_some() {
                    break;
                }
            }
        }
        t -= 2.5;
    }
    trouble.map_or(Ok(None), Err)
}

/// The lowest pressure at which hydrates form in the mixture `z` (which must have water in it) at `t`; `None` where there
/// are none up to 1000 bar.
pub fn pressure(
    model: &dyn Model,
    t: f64,
    z: &[f64],
    brine: Option<Brine>,
) -> Result<Option<Formation>> {
    let mixture = Mixture::new(model, z, brine)?;
    let (mut low, mut trouble) = (None, None);
    let mut ln_p = 1e4f64.ln();
    while ln_p < 1e8f64.ln() {
        match mixture.force(t, ln_p.exp()) {
            Ok(force) if force.excess < 0.0 => low = Some(ln_p),
            Ok(_) => {
                let Some(low) = low else {
                    return Err(Error::OutOfRange(format!(
                        "hydrates are there at {:.3e} Pa already",
                        ln_p.exp()
                    )));
                };
                let ln_p = root("where hydrates form", low, ln_p, 1e-10, |ln_p| {
                    Ok(mixture.force(t, ln_p.exp())?.excess)
                })?;
                return mixture.at(t, ln_p.exp()).map(Some);
            }
            Err(e) => {
                trouble = Some(e);
                if low.is_some() {
                    break;
                }
            }
        }
        ln_p += 0.2;
    }
    trouble.map_or(Ok(None), Err)
}
