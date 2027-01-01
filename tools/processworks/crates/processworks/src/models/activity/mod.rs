//! Liquids by activity coefficients: an excess Gibbs energy ([`Excess`]) on top of each compound's vapour pressure,
//! with dissolved gases by Henry's law. The vapour is an ideal gas, or any equation of state for moderate pressures.
//!
//! What is assumed:
//! - A liquid's fugacity doesn't depend on pressure (no Poynting correction): 2 to 4% low for a small molecule at 50 bar.
//! - A compound hotter than its critical point, and not declared a dissolved gas, keeps the vapour pressure that its
//!   curve gives when it is carried on straight in `ln p` against `1/T`.
//! - With an ideal vapour the heat of vaporisation is `R T² d ln p/dT`, Clausius and Clapeyron's for an ideal gas:
//!   a few percent high at 1 bar and ever more towards the critical point, where it should vanish and doesn't. With an
//!   equation of state for the vapour most of that error goes (3% is left for water at 10 bar).
//! - A dissolved gas follows Henry's law whatever its concentration. That holds up to a few percent in the liquid; an
//!   equilibrium with a liquid of more than 20% dissolved gas is refused.
//! - A salt's `cp_gas` and `liquid_density` are read as its heat capacity and density in solution. Its solid is
//!   in [`crate::solids`].

mod nrtl;
mod pitzer;
mod surface;

pub use nrtl::{Nrtl, NrtlPair};
pub use pitzer::{Parameter, Pitzer, Salt};
pub use surface::{Group, Surface};

use super::{Model, Phase, Props, Want, departure};
use crate::{Compound, Curve, Error, R, Result, T_REF};
use std::cell::RefCell;

/// An interaction over temperature: `a + b/(R T)`, `b` in J/mol.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Law {
    pub a: f64,
    pub b: f64,
}

impl Law {
    /// The one with this value and slope (1/K) at 298.15 K.
    pub fn from_slope(value: f64, slope: f64) -> Self {
        Law {
            a: value + slope * T_REF,
            b: -slope * R * T_REF * T_REF,
        }
    }

    /// Its value and derivative by temperature.
    fn at(&self, t: f64) -> (f64, f64) {
        let hot = self.b / (R * t);
        (self.a + hot, -hot / t)
    }
}

/// An excess Gibbs energy over compounds numbered from 0.
pub trait Excess: Send + Sync {
    /// Its short name, as in a flowsheet file.
    fn name(&self) -> &str;

    /// How many compounds it is for.
    fn size(&self) -> usize;

    /// The pairs of compounds that it has no parameters for (`[i, i]` when they are missing inside one compound).
    /// It works them out as if they had no interaction energy.
    fn missing(&self) -> Vec<[usize; 2]>;

    /// Whether it can describe two liquids.
    fn splits_liquids(&self) -> bool {
        true
    }

    /// A compound that never leaves the liquid.
    fn salt(&self) -> Option<usize> {
        None
    }

    /// Whether the equations hold for a liquid that is part of an answer.
    fn check(&self, _t: f64, _x: &[f64]) -> Result<()> {
        Ok(())
    }

    /// Put `ln γᵢ` in `out.ln_phi`, `∂ ln γᵢ/∂T` in `out.dt` and `n ∂ ln γᵢ/∂nⱼ` in `out.dn`, as far as `want` goes.
    fn ln_gamma(&self, t: f64, x: &[f64], want: Want, out: &mut Props);
}

/// The solubility of a gas in a solvent: `ln(H/Pa)`, `H` its fugacity over its mole fraction as that goes to zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Henry {
    pub gas: usize,
    pub solvent: usize,
    pub ln_h: Law,
}

impl Henry {
    /// From a solubility at 298.15 K in mol/(m³ Pa) and its slope `d ln/d(1/T)` in K, the form of Sander's compilation
    /// (Atmos. Chem. Phys. 23, 10901, 2023). `density` is the solvent's, mol/m³.
    pub fn from_solubility(
        gas: usize,
        solvent: usize,
        solubility: f64,
        slope: f64,
        density: f64,
    ) -> Self {
        let a = (density / solubility).ln() + slope / T_REF;
        let b = -slope * R;
        Henry {
            gas,
            solvent,
            ln_h: Law { a, b },
        }
    }
}

/// The most dissolved gas, as a mole fraction, that a liquid may have in an answer.
const MOST_GAS: f64 = 0.2;

/// `ln` of the vapour pressure of a salt in Pa: as good as none.
pub(crate) const LN_SALT_PRESSURE: f64 = -300.0;

/// What to do about interactions nobody has parameters for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Missing {
    /// Say which, as an error.
    #[default]
    Refuse,
    /// Go on without an interaction energy between them; a gas dissolves in a solvent it has no constant for as it
    /// does, on average, in the others. [`Activity::missing`] says which pairs these are.
    Ideal,
}

/// What an [`Activity`] model is made of.
#[derive(Default)]
pub struct Setup {
    pub compounds: Vec<Compound>,
    /// `None`: Raoult's law.
    pub excess: Option<Box<dyn Excess>>,
    /// Every compound that is the gas of one of these is a dissolved gas; all others are solvents. Interactions of
    /// the excess energy with a dissolved gas, and what it says of the gas itself, are not used.
    pub henry: Vec<Henry>,
    /// An equation of state for the vapour, over the same compounds. `None`: an ideal gas.
    pub vapor: Option<Box<dyn Model>>,
    pub missing: Missing,
}

/// How a compound's fugacity in the liquid is found.
enum Liquid {
    /// From its vapour pressure; what it adds to the liquid's volume from its density.
    Solvent { pressure: Curve, density: Curve },
    /// It stays there: what it adds to the liquid's volume from its density.
    Salt { density: Curve },
    /// From Henry's constants, one for every compound (zero for other gases).
    Gas { ln_h: Vec<Law>, volume: f64 },
}

/// Liquids by activity coefficients under an ideal or real vapour.
pub struct Activity {
    compounds: Vec<Compound>,
    excess: Option<Box<dyn Excess>>,
    vapor: Option<Box<dyn Model>>,
    liquid: Vec<Liquid>,
    gases: bool,
    missing: Vec<[usize; 2]>,
}

#[derive(Default)]
struct Scratch {
    /// The solvents' mole fractions among themselves.
    w: Vec<f64>,
    pure: Vec<f64>,
    props: Props,
    /// `ln Hᵢₛ − ln Hᵢ` of one gas.
    off: Vec<f64>,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

impl Activity {
    pub fn new(setup: Setup) -> Result<Self> {
        let Setup {
            compounds,
            excess,
            henry,
            vapor,
            missing: policy,
        } = setup;
        let n = compounds.len();
        if n == 0 {
            return Err(Error::input("a model needs at least one compound"));
        }
        if excess.as_ref().is_some_and(|e| e.size() != n)
            || vapor.as_ref().is_some_and(|v| v.compounds().len() != n)
        {
            return Err(Error::input(format!(
                "the parts of the model are not all for {n} compounds"
            )));
        }
        let mut constants: Vec<Vec<Option<Law>>> = vec![Vec::new(); n];
        for h in &henry {
            if h.gas >= n || h.solvent >= n || h.gas == h.solvent {
                return Err(Error::input(
                    "a Henry's constant for a pair that is not there",
                ));
            }
            if constants[h.gas].is_empty() {
                constants[h.gas] = vec![None; n];
            }
            constants[h.gas][h.solvent] = Some(h.ln_h);
        }
        let is_gas: Vec<bool> = constants.iter().map(|c| !c.is_empty()).collect();
        if is_gas.iter().all(|g| *g) {
            return Err(Error::input("dissolved gases need a solvent"));
        }

        let mut missing = excess.as_ref().map_or_else(Vec::new, |e| e.missing());
        missing.retain(|[i, j]| !is_gas[*i] && !is_gas[*j]);
        let mut liquid = Vec::with_capacity(n);
        for (i, (c, given)) in compounds.iter().zip(constants).enumerate() {
            if excess.as_ref().and_then(|e| e.salt()) == Some(i) {
                liquid.push(Liquid::Salt {
                    density: *c.need(&c.liquid_density, "liquid density")?,
                });
                continue;
            }
            if !is_gas[i] {
                liquid.push(Liquid::Solvent {
                    pressure: *c.need(&c.vapor_pressure, "vapour pressure")?,
                    density: *c.need(&c.liquid_density, "liquid density")?,
                });
                continue;
            }
            let known: Vec<Law> = (0..n)
                .filter(|s| !is_gas[*s])
                .filter_map(|s| given[s])
                .collect();
            if known.is_empty() {
                return Err(Error::input(format!(
                    "{} has a Henry's constant only in another dissolved gas",
                    c.name
                )));
            }
            let mean = |f: fn(&Law) -> f64| known.iter().map(f).sum::<f64>() / known.len() as f64;
            let mean = Law {
                a: mean(|l| l.a),
                b: mean(|l| l.b),
            };
            let ln_h = (0..n)
                .map(|s| match given[s] {
                    _ if is_gas[s] => Law::default(),
                    Some(law) => law,
                    None => {
                        missing.push([i, s]);
                        mean
                    }
                })
                .collect();
            if c.vc.is_nan() || c.vc <= 0.0 {
                return Err(Error::Missing {
                    compound: c.name.clone(),
                    what: "critical volume",
                });
            }
            liquid.push(Liquid::Gas {
                ln_h,
                // Tyn and Calus's volume at the boiling point (their constant is for cm³/mol), which is near the
                // partial volume of a dissolved gas.
                volume: 0.285e-6 * (c.vc * 1e6).powf(1.048),
            });
        }
        if policy == Missing::Refuse && !missing.is_empty() {
            let names: Vec<String> = missing
                .iter()
                .map(|[i, j]| format!("{} and {}", compounds[*i].name, compounds[*j].name))
                .collect();
            return Err(Error::input(format!(
                "no {} parameters for {}",
                excess.as_ref().map_or("Henry's law", |e| e.name()),
                names.join("; ")
            )));
        }
        if let Some(excess) = excess.as_ref().filter(|e| e.salt().is_none()) {
            let solvents = is_gas.iter().filter(|g| !**g).count() as f64;
            let x: Vec<f64> = is_gas
                .iter()
                .map(|g| if *g { 0.0 } else { 1.0 / solvents })
                .collect();
            let mut out = Props::default();
            excess.ln_gamma(T_REF, &x, Want::Fugacity, &mut out);
            if let Some(i) = (0..n).find(|i| !is_gas[*i] && !out.ln_phi[*i].is_finite()) {
                return Err(Error::Missing {
                    compound: compounds[i].name.clone(),
                    what: "molecule in the activity model",
                });
            }
        }
        Ok(Activity {
            gases: is_gas.contains(&true),
            compounds,
            excess,
            vapor,
            liquid,
            missing,
        })
    }

    /// The pairs without parameters, which [`Missing::Ideal`] let through.
    pub fn missing(&self) -> &[[usize; 2]] {
        &self.missing
    }

    fn vapor(&self, t: f64, p: f64, x: &[f64], want: Want, out: &mut Props) -> Result<()> {
        if let Some(vapor) = &self.vapor {
            vapor.props(t, p, x, Phase::Vapor, want, out)?;
            if out.root == Some(Phase::Liquid) {
                return Err(Error::OutOfRange(format!(
                    "{} has no vapour at {t:.2} K and {p:.4e} Pa",
                    vapor.name()
                )));
            }
        } else {
            reset(out, x.len(), want);
            out.volume = R * t / p;
        }
        out.root = Some(Phase::Vapor);
        Ok(())
    }

    fn liquid(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        want: Want,
        out: &mut Props,
        s: &mut Scratch,
    ) -> Result<()> {
        let n = x.len();
        let (slopes, hessian) = (want >= Want::Slopes, want >= Want::Hessian);
        out.root = Some(Phase::Liquid);
        let is_gas = |i: usize| matches!(self.liquid[i], Liquid::Gas { .. });
        let solvent: f64 = if self.gases {
            (0..n).filter(|i| !is_gas(*i)).map(|i| x[i]).sum()
        } else {
            1.0
        };
        if solvent <= 0.0 {
            return Err(Error::OutOfRange(
                "a liquid of dissolved gases without a solvent".into(),
            ));
        }
        s.w.clear();
        s.w.extend((0..n).map(|i| if is_gas(i) { 0.0 } else { x[i] / solvent }));
        match &self.excess {
            Some(excess) => excess.ln_gamma(t, &s.w, want, out),
            None => reset(out, n, want),
        }
        if hessian && self.gases {
            // The excess energy is that of the solvents alone.
            for i in 0..n {
                for j in 0..n {
                    let d = &mut out.dn[i * n + j];
                    *d = if is_gas(i) || is_gas(j) {
                        0.0
                    } else {
                        *d / solvent
                    };
                }
            }
        }
        if slopes {
            out.dp.clear();
            out.dp.resize(n, -1.0 / p);
        }
        for (i, liquid) in self.liquid.iter().enumerate() {
            if let Liquid::Salt { .. } = liquid {
                out.ln_phi[i] += LN_SALT_PRESSURE - p.ln();
            } else if let Liquid::Solvent { pressure, .. } = liquid {
                let sat = pressure.at(t);
                let slope = pressure.slope(t);
                out.ln_phi[i] += (sat / p).ln();
                if slopes {
                    out.dt[i] += slope / sat;
                }
                if let Some(vapor) = &self.vapor {
                    // The pure liquid has the fugacity of its vapour at its own vapour pressure.
                    s.pure.clear();
                    s.pure.resize(n, 0.0);
                    s.pure[i] = 1.0;
                    let want = want.min(Want::Slopes);
                    vapor.props(t, sat, &s.pure, Phase::Vapor, want, &mut s.props)?;
                    out.ln_phi[i] += s.props.ln_phi[i];
                    if slopes {
                        out.dt[i] += s.props.dt[i] + s.props.dp[i] * slope;
                    }
                }
            } else {
                out.ln_phi[i] = -p.ln();
                if slopes {
                    out.dt[i] = 0.0;
                }
            }
        }
        // Gases add Σ nᵢ ln Hᵢ to the Gibbs energy, ln Hᵢ the solvents' mole-weighted mean: so a gas changes the
        // solvents' fugacities too where they differ as solvents, as Gibbs and Duhem ask.
        for (i, liquid) in self.liquid.iter().enumerate() {
            let Liquid::Gas { ln_h, .. } = liquid else {
                continue;
            };
            let share = x[i] / solvent;
            let mut add = |pick: fn((f64, f64)) -> f64, into: &mut [f64]| {
                s.off.clear();
                s.off.extend(ln_h.iter().map(|law| pick(law.at(t))));
                let mean: f64 = s.w.iter().zip(&s.off).map(|(w, l)| w * l).sum();
                into[i] += mean;
                for (j, off) in s.off.iter_mut().enumerate() {
                    *off = if is_gas(j) { 0.0 } else { *off - mean };
                    into[j] += share * *off;
                }
            };
            if slopes {
                add(|(_, slope)| slope, &mut out.dt);
            }
            add(|(value, _)| value, &mut out.ln_phi);
            if hessian {
                for j in (0..n).filter(|j| !is_gas(*j)) {
                    let cross = s.off[j] / solvent;
                    out.dn[i * n + j] += cross;
                    out.dn[j * n + i] += cross;
                    for k in (0..n).filter(|k| !is_gas(*k)) {
                        out.dn[j * n + k] -= share * (s.off[j] + s.off[k]) / solvent;
                    }
                }
            }
        }
        out.volume = x
            .iter()
            .zip(&self.liquid)
            .map(|(x, liquid)| match liquid {
                // Past its fit (the critical point, mostly) a density has no straight line to go on along.
                Liquid::Solvent { density, .. } | Liquid::Salt { density } => {
                    x / density.at(t.min(density.t_max))
                }
                Liquid::Gas { volume, .. } => x * volume,
            })
            .sum();
        if out.volume.is_finite()
            && out.volume > 0.0
            && out.ln_phi.iter().all(|f| f.is_finite())
            && (!slopes || out.dt.iter().all(|f| f.is_finite()))
            && (!hessian || out.dn.iter().all(|f| f.is_finite()))
        {
            Ok(())
        } else {
            Err(Error::OutOfRange(format!(
                "{} has no liquid at {t:.2} K: too far outside its data",
                self.name()
            )))
        }
    }
}

/// All the coefficients of an ideal mixture.
fn reset(out: &mut Props, n: usize, want: Want) {
    let zero = |v: &mut Vec<f64>, n| {
        v.clear();
        v.resize(n, 0.0);
    };
    zero(&mut out.ln_phi, n);
    if want >= Want::Slopes {
        zero(&mut out.dt, n);
        zero(&mut out.dp, n);
    }
    if want >= Want::Hessian {
        zero(&mut out.dn, n * n);
    }
}

impl Model for Activity {
    fn name(&self) -> &str {
        self.excess.as_ref().map_or("ideal", |e| e.name())
    }

    fn compounds(&self) -> &[Compound] {
        &self.compounds
    }

    fn props(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        phase: Phase,
        want: Want,
        out: &mut Props,
    ) -> Result<()> {
        match phase {
            Phase::Vapor => self.vapor(t, p, x, want, out),
            Phase::Liquid => {
                SCRATCH.with_borrow_mut(|scratch| self.liquid(t, p, x, want, out, scratch))
            }
        }
    }

    fn heat(&self, t: f64, p: f64, x: &[f64], props: &Props) -> Result<(f64, f64)> {
        // Asked of the phases of an answer only: on the way there a trial liquid may hold any amount of gas.
        if props.root == Some(Phase::Liquid) {
            if let Some(excess) = &self.excess {
                excess.check(t, x)?;
            }
            let gas: f64 = self
                .liquid
                .iter()
                .zip(x)
                .map(|(l, x)| {
                    if matches!(l, Liquid::Gas { .. }) {
                        *x
                    } else {
                        0.0
                    }
                })
                .sum();
            if gas > MOST_GAS {
                return Err(Error::OutOfRange(format!(
                    "at {t:.2} K and {p:.4e} Pa the liquid would be {:.0}% dissolved gas, too much for Henry's law",
                    100.0 * gas
                )));
            }
        }
        departure(self, t, p, x, props)
    }

    fn salt(&self) -> Option<usize> {
        let salt = self.excess.as_ref().and_then(|e| e.salt());
        salt.filter(|_| self.compounds.len() == 2)
    }

    fn splits_liquids(&self) -> bool {
        self.excess.as_ref().is_some_and(|e| e.splits_liquids())
    }
}
