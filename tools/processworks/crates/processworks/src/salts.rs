//! Salts in water: the built-in ones, for the model `"pitzer"`, and the solids they come out as.
//!
//! `src/data/salts.txt` holds them; `scripts/salts.py` makes it and says where every number is from. Coefficients and
//! solubility products were fitted together, so they are only right together.
//!
//! Temperatures and molalities reach as far as the tests hold the model against measurements; beyond, it is an error.
//!
//! A salt has no critical point and no vapour pressure: only water with one salt is described, and no other model takes
//! it.

use crate::compounds::{Form, find as find_compound};
use crate::models::activity::{Activity, Excess, Parameter, Pitzer, Salt, Setup};
use crate::{Compound, Curve, Error, Result};
use std::sync::OnceLock;

/// A solid that a salt leaves water as: `log10 K = c0 + c1 T + c2/T + c3 log10 T + c4/T² + c5 T²` for falling apart into
/// the ions and its water, molal.
#[derive(Debug, Clone, PartialEq)]
pub struct SaltSolid {
    pub name: String,
    /// How many molecules of water it takes along.
    pub waters: f64,
    /// Where it can be the solid that comes out, K.
    pub t_min: f64,
    pub t_max: f64,
    /// m³/mol
    pub volume: f64,
    /// J/(mol K), taken as the same at any temperature.
    pub heat_capacity: f64,
    constants: [f64; 6],
}

impl Entry {
    /// The molality up to which no solid can come out that the table doesn't have, at a temperature none of its solids
    /// cover: the strength of the brine that freezes last, from table 1 of arXiv 2403.01028 (23.3, 21.6 and 17.3 to 17.4 % by
    /// mass for NaCl, MgCl2 and MgSO4) and, for CaCl2, the 30 % up to which CoolProp 7 has its brine freeze to ice.
    pub(crate) fn unlisted(&self, t: f64) -> f64 {
        match self.compound.formula.as_str() {
            // Below 0 °C with two molecules of water in it.
            "NaCl" => 5.1,
            // From 10 °C up its hydrates dissolve better than what is known of the solution.
            "CaCl2" if t < 283.15 => 3.86,
            // Colder than the solids listed there are richer hydrates.
            "MgCl2" => 2.8,
            "MgSO4" => 1.75,
            _ => self.salt.most,
        }
    }
}

impl SaltSolid {
    /// `ln K` and its derivative by temperature.
    pub fn ln_k(&self, t: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.constants;
        let ten = std::f64::consts::LN_10;
        (
            ten * (a + b * t + c / t + d * t.log10() + e / (t * t) + f * t * t),
            ten * (b - c / (t * t) + d / (t * ten) - 2.0 * e / t.powi(3) + 2.0 * f * t),
        )
    }
}

/// A built-in salt.
#[derive(Debug, Clone)]
pub struct Entry {
    pub compound: Compound,
    pub salt: Salt,
    pub solids: Vec<SaltSolid>,
}

const WRITTEN_BY_SCRIPT: &str = "scripts/salts.py writes this file, and the tests read all of it";

/// Every built-in salt.
pub fn all() -> &'static [Entry] {
    static SALTS: OnceLock<Vec<Entry>> = OnceLock::new();
    SALTS.get_or_init(|| {
        let mut salts: Vec<Entry> = Vec::new();
        for line in include_str!("data/salts.txt").lines() {
            let fields: Vec<&str> = line.split("; ").collect();
            match fields[0] {
                "salt" => salts.push(salt(&fields)),
                "solid" => {
                    let owner = salts.iter_mut().find(|s| s.compound.cas == fields[2]);
                    let [t_min, t_max] = numbers(fields[4]);
                    let [volume] = numbers(fields[6]);
                    owner.expect(WRITTEN_BY_SCRIPT).solids.push(SaltSolid {
                        name: fields[1].to_owned(),
                        waters: numbers::<1>(fields[3])[0],
                        t_min,
                        t_max,
                        volume: volume * 1e-6,
                        heat_capacity: numbers::<1>(fields[7])[0],
                        constants: numbers(fields[5]),
                    });
                }
                _ => {}
            }
        }
        salts
    })
}

fn numbers<const N: usize>(text: &str) -> [f64; N] {
    let all: Option<Vec<f64>> = text.split(' ').map(|x| x.parse().ok()).collect();
    all.and_then(|x| x.try_into().ok())
        .expect(WRITTEN_BY_SCRIPT)
}

fn salt(fields: &[&str]) -> Entry {
    let [grams] = numbers(fields[4]);
    let [t_min, t_max] = numbers(fields[7]);
    let [heat] = numbers(fields[13]);
    let volume: [f64; 4] = numbers(fields[14]);
    // The model takes a density, one over the volume: a polynomial through it at five temperatures.
    let at = |k: usize| t_min + (t_max - t_min) * k as f64 / 4.0;
    let density = |t: f64| 1e6 / volume.iter().rev().fold(0.0, |sum, c| sum * t + c);
    Entry {
        compound: Compound {
            name: fields[1].to_owned(),
            cas: fields[2].to_owned(),
            formula: fields[3].to_owned(),
            molar_mass: grams * 1e-3,
            // As good as no vapour pressure, for whatever starts from an estimate of it.
            pc: 1e-130,
            cp_gas: Some(Curve::new(
                Form::Polynomial([heat, 0.0, 0.0, 0.0, 0.0]),
                t_min,
                t_max,
            )),
            liquid_density: Some(Curve::new(
                Form::Polynomial(through(std::array::from_fn(|k| (at(k), density(at(k)))))),
                t_min,
                t_max,
            )),
            ..Compound::default()
        },
        salt: Salt {
            ions: numbers(fields[5]),
            charges: numbers(fields[6]),
            beta0: Parameter(numbers(fields[9])),
            beta1: Parameter(numbers(fields[10])),
            beta2: Parameter(numbers(fields[11])),
            c_phi: Parameter(numbers(fields[12])),
            most: numbers::<1>(fields[8])[0],
            t_min,
            t_max,
        },
        solids: Vec::new(),
    }
}

/// The polynomial through five points, by Newton's divided differences.
fn through(points: [(f64, f64); 5]) -> [f64; 5] {
    let mut d = points.map(|p| p.1);
    for k in 1..5 {
        for i in (k..5).rev() {
            d[i] = (d[i] - d[i - 1]) / (points[i].0 - points[i - k].0);
        }
    }
    let mut c = [0.0; 5];
    for i in (0..5).rev() {
        // c ← c (T − Tᵢ) + dᵢ
        for k in (1..5).rev() {
            c[k] = c[k - 1] - points[i].0 * c[k];
        }
        c[0] = d[i] - points[i].0 * c[0];
    }
    c
}

/// The salt of this name, formula or CAS number.
pub fn find(name: &str) -> Option<&'static Entry> {
    let name = name.trim();
    all().iter().find(|s| {
        let c = &s.compound;
        c.name.eq_ignore_ascii_case(name) || c.formula == name || c.cas == name
    })
}

/// The built-in compound or salt of this name.
pub(crate) fn or_salt(name: &str, compound: Result<Compound>) -> Result<Compound> {
    match compound {
        Err(Error::UnknownCompound { .. }) if let Some(salt) = find(name) => {
            Ok(salt.compound.clone())
        }
        other => other,
    }
}

/// The salt that `compound` is, if it is a built-in one.
pub(crate) fn entry(compound: &Compound) -> Option<&'static Entry> {
    all().iter().find(|s| s.compound.cas == compound.cas)
}

/// Water with one of the built-in salts, in either order.
pub fn model(compounds: Vec<Compound>) -> Result<Activity> {
    let wrong = || {
        let known: Vec<&str> = all().iter().map(|s| s.compound.name.as_str()).collect();
        Error::input(format!(
            "it is for water and one salt: {}",
            known.join(", ")
        ))
    };
    let water = find_compound("water")?.cas;
    let [a, b] = compounds.as_slice() else {
        return Err(wrong());
    };
    let (salt, first) = match (entry(a), entry(b)) {
        (None, Some(salt)) if a.cas == water => (salt, false),
        (Some(salt), None) if b.cas == water => (salt, true),
        _ => return Err(wrong()),
    };
    let excess = Pitzer::new(salt.salt)?;
    let excess = if first { excess.salt_first() } else { excess };
    Activity::new(Setup {
        compounds,
        excess: Some(Box::new(excess) as Box<dyn Excess>),
        ..Setup::default()
    })
}
