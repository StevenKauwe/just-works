//! Oil fractions: an assay, a heavy end or a boiling point with a density, cut into made-up compounds ("cuts") that every
//! cubic equation of state takes like any other.
//!
//! ```json
//! "oils": {
//!   "crude": {"tbp": [[5, "70 C"], [30, "210 C"], [50, "305 C"], [70, "415 C"]], "api": 33.4, "cuts": 12},
//!   "naphtha": {"d86": [[10, "80 C"], [50, "110 C"], [90, "150 C"]], "specific-gravity": 0.74},
//!   "c7+": {"molar-mass": "184 g/mol", "specific-gravity": 0.816, "cuts": 5},
//!   "solvent": {"boiling-point": "150 C", "specific-gravity": 0.78}
//! }
//! ```
//!
//! A file lists an oil among its `compounds` and gives it a share of a composition like a compound; the cuts are called
//! `crude-1`, `crude-2` and so on, lightest first.
//!
//! Where the numbers come from:
//! - Distillations by ASTM D86 and D2887 become true boiling points as the API Technical Data Book of 1994 has it. Both
//!   are for 1 atm.
//! - All cuts of an assay have the same Watson factor, which the density of the whole decides.
//! - A heavy end is spread by a gamma distribution of the molar mass and cut into equal masses; density and boiling point
//!   follow the molar mass by Søreide's correlations.
//! - Critical point, vapour pressure and heat capacity of the ideal gas: Kesler and Lee's correlations (1976) with Lee
//!   and Kesler's vapour pressure (1975); the acentric factor is the one that gives the boiling point. Molar mass: Riazi
//!   and Daubert (1987). Liquid density: Rackett's equation through the density at 60 °F.
//!
//! Where to read the constants, each held against these digit by digit: the critical point in "PREDICTION OF PETROLEUM
//! FRACTION ENTHALPIES", part 4, equations 14 and 15 (crktech.com/wp-content/uploads/modvdw-pt4.pdf), and in chapter 57663
//! of IntechOpen (CC BY 3.0, where 811 is printed as 811.1); the vapour pressure in
//! <https://en.wikipedia.org/wiki/Lee-Kesler_method>; the molar mass and Søreide's correlations at
//! <https://pkirkham.github.io/analysis/c7plus-characterisation-with-pna/>, the density of the latter in a thesis too
//! (orbit.dtu.dk 105172037); the critical volume, by the compressibility `0.291 - 0.08 ω`, in Scientific Reports 15 (2025),
//! s41598-025-17621-x (CC BY); the distillations in the refining course of the Colorado School of Mines; the heat
//! capacity in the Journal of Chemical and Petroleum Engineering.
//!
//! The boiling points must be from 250 to 1000 K and the Watson factors from 8 to 14, or it is an error. Checked against
//! pure hydrocarbons from hexane to octacosane (342 to 705 K) and ring compounds; what boils higher is extrapolated.
//!
//! What isn't there: viscosities and conductivities, enthalpies of formation, and interactions with the gases (give them
//! as the model's `pairs`; without, they are zero).

use crate::compounds::Form;
use crate::numeric::{gauss, root};
use crate::quantity::{MolarMass, Temperature};
use crate::{Compound, Curve, Error, R, Result};
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// Which oil a cut is part of.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub oil: String,
    /// Its share of the oil's moles.
    pub share: f64,
    /// Its density over that of water, both at 60 °F.
    pub specific_gravity: f64,
}

/// An oil as a file describes it. Exactly one of the three distillations, `molar_mass` (a heavy end) or `boiling_point`
/// (a single cut; it may have a `molar_mass` too), and one measure of density.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Oil {
    /// True boiling points: `[percent of the volume boiled off, temperature]`.
    tbp: Option<Vec<(f64, Temperature)>>,
    /// By ASTM D86, percent of the volume.
    d86: Option<Vec<(f64, Temperature)>>,
    /// By ASTM D2887 (gas chromatography), percent of the mass.
    d2887: Option<Vec<(f64, Temperature)>>,
    boiling_point: Option<Temperature>,
    molar_mass: Option<MolarMass>,
    /// Density over that of water, both at 60 °F; or the same as degrees API; or the Watson factor.
    specific_gravity: Option<f64>,
    api: Option<f64>,
    watson: Option<f64>,
    /// How many cuts.
    cuts: Option<usize>,
    /// Of a heavy end: its smallest molar mass (90 g/mol unless given, for C7 and up), and the shape of the gamma
    /// distribution (1 unless given: exponential, as reservoir condensates are).
    lightest: Option<MolarMass>,
    shape: Option<f64>,
}

/// Water at 60 °F, kg/m³, and that temperature in K.
const WATER: f64 = 999.016;
const T_STANDARD: f64 = 288.705_555_555_555_6;
/// K per °R.
const RANKINE: f64 = 5.0 / 9.0;
/// Boiling points the correlations are trusted for, K.
const BOILING: std::ops::RangeInclusive<f64> = 250.0..=1000.0;

impl Oil {
    /// The compounds it is cut into, by boiling point, each with its share of the oil.
    pub fn cut(&self, name: &str) -> Result<Vec<Compound>> {
        self.cuts(name).map_err(|e| match e {
            Error::Input(what) => Error::Input(format!("oil {name}: {what}")),
            Error::OutOfRange(what) => Error::OutOfRange(format!("oil {name}: {what}")),
            other => other,
        })
    }

    fn cuts(&self, name: &str) -> Result<Vec<Compound>> {
        let curves = [
            ("tbp", &self.tbp),
            ("d86", &self.d86),
            ("d2887", &self.d2887),
        ];
        let given: Vec<&str> = curves
            .iter()
            .filter(|c| c.1.is_some())
            .map(|c| c.0)
            .chain(self.boiling_point.map(|_| "boiling-point"))
            .collect();
        if given.len() > 1 {
            return Err(Error::input(format!(
                "give only one of {}",
                given.join(", ")
            )));
        }
        if !matches!(self.cuts, None | Some(1..=40)) {
            return Err(Error::input("from 1 to 40 cuts"));
        }
        let heavy_end = given.is_empty() && self.molar_mass.is_some();
        if !heavy_end && (self.lightest.is_some() || self.shape.is_some()) {
            return Err(Error::input(
                "\"lightest\" and \"shape\" are for a heavy end, which is given by its \"molar-mass\"",
            ));
        }
        let mut cuts = if let Some(t) = self.boiling_point {
            if self.cuts.is_some_and(|n| n != 1) {
                return Err(Error::input("one boiling point makes one cut"));
            }
            let density = self.density()?;
            vec![(
                1.0,
                Cut::new(t.0, density.at(t.0), self.mass(self.molar_mass)?)?,
            )]
        } else if heavy_end {
            self.heavy_end()?
        } else {
            if self.molar_mass.is_some() {
                return Err(Error::input(
                    "the molar mass of an assay follows from its boiling points: leave out \"molar-mass\"",
                ));
            }
            let curve = match curves {
                [(_, Some(points)), ..] => Distillation::new(points)?,
                [_, (_, Some(points)), _] => convert(points, &D86)?,
                [.., (_, Some(points))] => convert(points, &D2887)?,
                _ => {
                    return Err(Error::input(
                        "say what it is by \"tbp\", \"d86\", \"d2887\", \"molar-mass\" or \"boiling-point\"",
                    ));
                }
            };
            self.assay(&curve)?
        };
        let moles: f64 = cuts.iter().map(|c| c.0).sum();
        cuts.iter_mut().for_each(|c| c.0 /= moles);
        let one = cuts.len() == 1;
        let named = cuts.into_iter().enumerate().map(|(i, (share, cut))| {
            let part = Part {
                oil: name.to_owned(),
                share,
                specific_gravity: cut.sg,
            };
            let name = if one {
                name.to_owned()
            } else {
                format!("{name}-{}", i + 1)
            };
            cut.compound(name, part)
        });
        named.collect()
    }

    fn mass(&self, given: Option<MolarMass>) -> Result<Option<f64>> {
        match given {
            Some(MolarMass(m)) if !(0.05..=2.0).contains(&m) => Err(Error::input(format!(
                "a molar mass of {m} kg/mol: it is 0.05 to 2, or text such as \"184 g/mol\""
            ))),
            other => Ok(other.map(|m| m.0)),
        }
    }

    fn density(&self) -> Result<Density> {
        let density = match (self.specific_gravity, self.api, self.watson) {
            (Some(sg), None, None) => Density::Gravity(sg),
            (None, Some(api), None) => Density::Gravity(141.5 / (api + 131.5)),
            (None, None, Some(k)) => Density::Watson(k),
            _ => {
                return Err(Error::input(
                    "its density is needed: one of \"specific-gravity\", \"api\" and \"watson\"",
                ));
            }
        };
        match density {
            Density::Gravity(sg) if !(0.5..=1.3).contains(&sg) => Err(Error::input(format!(
                "a specific gravity of {sg:.4}: it is 0.5 to 1.3"
            ))),
            Density::Watson(k) if !(8.0..=14.0).contains(&k) => Err(Error::input(format!(
                "a Watson factor of {k}: it is 8 to 14"
            ))),
            fine => Ok(fine),
        }
    }

    /// Equal volumes of the curve, with their moles.
    fn assay(&self, curve: &Distillation) -> Result<Vec<(f64, Cut)>> {
        let n = self.cuts.unwrap_or(10);
        let boiling: Vec<f64> = (0..n)
            .map(|i| {
                let ends = [i, i + 1].map(|k| k as f64 / n as f64);
                gauss(ends[0], ends[1], |v| curve.at(v)) * n as f64
            })
            .collect();
        let watson = match self.density()? {
            Density::Watson(k) => k,
            // The volumes add up to the density of the whole.
            Density::Gravity(sg) => {
                boiling.iter().map(|t| (t / RANKINE).cbrt()).sum::<f64>() / (n as f64 * sg)
            }
        };
        if !(8.0..=14.0).contains(&watson) {
            return Err(Error::input(format!(
                "these boiling points and density make a Watson factor of {watson:.2}, and oils have 8 to 14"
            )));
        }
        let cut = |t: f64| {
            let cut = Cut::new(t, Density::Watson(watson).at(t), None)?;
            Ok((cut.sg / cut.molar_mass, cut))
        };
        boiling.into_iter().map(cut).collect()
    }

    /// Equal masses of a heavy end.
    fn heavy_end(&self) -> Result<Vec<(f64, Cut)>> {
        // In g/mol, as the correlations are.
        let mean = 1e3
            * self
                .mass(self.molar_mass)?
                .expect("asked for only where given");
        let least = self.lightest.map_or(90.0, |m| 1e3 * m.0);
        let shape = self.shape.unwrap_or(1.0);
        if !(70.0..mean).contains(&least) {
            return Err(Error::input(format!(
                "the lightest molar mass, {least:.1} g/mol, must be from 70 to below the mean, {mean:.1}"
            )));
        }
        if !(0.3..=10.0).contains(&shape) {
            return Err(Error::input(format!("a shape of {shape}: it is 0.3 to 10")));
        }
        let Density::Gravity(sg) = self.density()? else {
            return Err(Error::input(
                "a heavy end needs its \"specific-gravity\" or \"api\"",
            ));
        };
        let n = self.cuts.unwrap_or(5);
        let scale = (mean - least) / shape;
        // Up to `x` (in scales above the least): the moles, and the mass over the mean molar mass.
        let below = |x: f64| {
            let moles = gamma_share(shape, x);
            (
                moles,
                (least * moles + shape * scale * gamma_share(shape + 1.0, x)) / mean,
            )
        };
        let mut ends = vec![(0.0, 0.0)];
        for i in 1..n {
            let share = i as f64 / n as f64;
            let x = root("a cut's end", 0.0, 100.0 * (shape + 1.0), 1e-12, |x| {
                Ok(below(x).1 - share)
            })?;
            ends.push(below(x));
        }
        ends.push((1.0, 1.0));
        let parts: Vec<(f64, f64)> = ends
            .windows(2)
            .map(|w| {
                let moles = w[1].0 - w[0].0;
                (moles, mean * (w[1].1 - w[0].1) / moles)
            })
            .collect();
        let gravity = |c: f64, m: f64| 0.2855 + c * (m - 66.0).powf(0.13);
        let volume = |c: f64| {
            parts
                .iter()
                .map(|(x, m)| x * m / gravity(c, *m))
                .sum::<f64>()
        };
        let c = root("the density of the cuts", 0.1, 0.6, 1e-13, |c| {
            Ok(sg * volume(c) / mean - 1.0)
        })
        .map_err(|_| Error::input(format!("no heavy end has a specific gravity of {sg:.4}")))?;
        let cut = |(moles, m): (f64, f64)| {
            let sg = gravity(c, m);
            let boiling = 1928.3
                - 1.695e5
                    * m.powf(-0.035_22)
                    * sg.powf(3.266)
                    * (-4.922e-3 * m - 4.7685 * sg + 3.462e-3 * m * sg).exp();
            Ok((moles, Cut::new(boiling * RANKINE, sg, Some(m * 1e-3))?))
        };
        parts.into_iter().map(cut).collect()
    }
}

#[derive(Clone, Copy)]
enum Density {
    Gravity(f64),
    Watson(f64),
}

impl Density {
    /// The specific gravity of what boils at `t`.
    fn at(self, t: f64) -> f64 {
        match self {
            Density::Gravity(sg) => sg,
            Density::Watson(k) => (t / RANKINE).cbrt() / k,
        }
    }
}

/// A cut by its normal boiling point (K) and specific gravity.
struct Cut {
    tb: f64,
    sg: f64,
    molar_mass: f64,
}

impl Cut {
    fn new(tb: f64, sg: f64, molar_mass: Option<f64>) -> Result<Self> {
        if !BOILING.contains(&tb) {
            return Err(Error::OutOfRange(format!(
                "a cut would boil at {tb:.0} K, and the correlations hold from {:.0} to {:.0} K",
                BOILING.start(),
                BOILING.end()
            )));
        }
        let watson = (tb / RANKINE).cbrt() / sg;
        if !(8.0..=14.0).contains(&watson) {
            return Err(Error::OutOfRange(format!(
                "a cut that boils at {tb:.0} K with a specific gravity of {sg:.3} is no oil: its Watson factor is \
                 {watson:.2}, not 8 to 14"
            )));
        }
        let molar_mass = molar_mass.unwrap_or_else(|| {
            42.965e-3
                * (2.097e-4 * tb - 7.787_12 * sg + 2.084_76e-3 * tb * sg).exp()
                * tb.powf(1.260_07)
                * sg.powf(4.983_08)
        });
        Ok(Cut { tb, sg, molar_mass })
    }

    fn compound(&self, name: String, part: Part) -> Result<Compound> {
        let Cut { tb, sg, molar_mass } = *self;
        let r = tb / RANKINE;
        let tc = RANKINE
            * (341.7 + 811.0 * sg + (0.4244 + 0.1174 * sg) * r + (0.4669 - 3.2623 * sg) * 1e5 / r);
        let pc =
            (8.3634 - 0.0566 / sg - (0.242_44 + 2.2898 / sg + 0.118_57 / (sg * sg)) * 1e-3 * r
                + (1.4685 + 3.648 / sg + 0.472_27 / (sg * sg)) * 1e-7 * r * r
                - (0.420_19 + 1.6977 / (sg * sg)) * 1e-10 * r.powi(3))
            .exp()
                * 6_894.757_293_168;
        let at = tb / tc;
        // ln(p/pc) = simple(T/Tc) + ω other(T/Tc)
        let simple = 5.927_14 - 6.096_48 / at - 1.288_62 * at.ln() + 0.169_347 * at.powi(6);
        let other = 15.2518 - 15.6875 / at - 13.4721 * at.ln() + 0.435_77 * at.powi(6);
        let omega = ((crate::P_REF / pc).ln() - simple) / other;
        if !(at < 0.98 && (0.0..2.0).contains(&omega) && pc > 1.5 * crate::P_REF) {
            return Err(Error::OutOfRange(format!(
                "nothing in an oil boils at {tb:.0} K with a specific gravity of {sg:.3}"
            )));
        }
        let pressure = Form::Exponential([
            pc.ln() + 5.927_14 + 15.2518 * omega + (1.288_62 + 13.4721 * omega) * tc.ln(),
            -(6.096_48 + 15.6875 * omega) * tc,
            -(1.288_62 + 13.4721 * omega),
            (0.169_347 + 0.435_77 * omega) / tc.powi(6),
            6.0,
        ]);
        // Rackett's equation through the density at 60 °F.
        let packed = pc / (R * tc);
        let exponent = 1.0 + (1.0 - T_STANDARD / tc).powf(2.0 / 7.0);
        let z = (packed / (sg * WATER / molar_mass)).powf(1.0 / exponent);
        // Octacosane is the heaviest that the correlations were compared with.
        let extrapolated = (tb > 705.0).then_some("extrapolated: it boils above 705 K");
        Ok(Compound {
            name,
            molar_mass,
            doubtful: extrapolated.into_iter().collect(),
            tc,
            pc,
            vc: (0.291 - 0.08 * omega) * R * tc / pc,
            omega,
            tb: Some(tb),
            vapor_pressure: Some(Curve::new(pressure, 0.3 * tc, tc)),
            cp_gas: Some(heat_capacity(r.cbrt() / sg, omega, molar_mass)),
            liquid_density: Some(Curve::new(
                Form::Rackett([packed, z, tc, 2.0 / 7.0]),
                0.3 * tc,
                tc,
            )),
            oil: Some(part),
            ..Compound::default()
        })
    }
}

/// The ideal gas's by Kesler and Lee, from the Watson factor and the acentric factor.
fn heat_capacity(k: f64, omega: f64, molar_mass: f64) -> Curve {
    let plain = [
        -1.417_79 + 0.118_28 * k,
        -(6.997_24 - 8.693_26 * k + 0.277_15 * k * k) * 1e-4,
        -2.2582e-6,
    ];
    let naphthenic = [
        1.092_23 - 2.482_45 * omega,
        -(3.434 - 7.14 * omega) * 1e-3,
        -(7.2661 - 9.2561 * omega) * 1e-7,
    ];
    // Paraffins (from K = 12.8 up) and the most aromatic (below 10) go without.
    let much = if (10.0..12.8).contains(&k) {
        ((12.8 - k) * (10.0 - k) / (10.0 * omega)).powi(2)
    } else {
        0.0
    };
    // From kJ/(kg K).
    let c = [0, 1, 2].map(|i| 1e3 * molar_mass * (plain[i] - much * naphthenic[i]));
    Curve::new(Form::Polynomial([c[0], c[1], c[2], 0.0, 0.0]), 255.0, 922.0)
}

/// How a laboratory's curve becomes one of true boiling points: `[steps down from 50 %, steps up]`, each step to the next of
/// 30, 10 and 0 % or 70, 90 and 100 % is `a Δ^b`, in °F. The middle is `a T^b`.
struct Conversion {
    middle: [f64; 2],
    down: [[f64; 2]; 3],
    up: [[f64; 2]; 3],
    by_mass: bool,
}

const D86: Conversion = Conversion {
    middle: [0.871_80, 1.0258],
    down: [[3.0305, 0.800_76], [4.9004, 0.716_44], [7.4012, 0.602_44]],
    up: [[2.5282, 0.820_02], [3.0419, 0.754_97], [0.117_98, 1.6606]],
    by_mass: false,
};

/// For this one the last steps are to 5 and to 95 %.
const D2887: Conversion = Conversion {
    middle: [1.0, 1.0],
    down: [[0.053_42, 1.6988], [0.011_903, 2.0253], [0.157_79, 1.4296]],
    up: [[0.198_61, 1.3975], [0.315_31, 1.2938], [0.974_76, 0.8723]],
    by_mass: true,
};

fn convert(points: &[(f64, Temperature)], how: &Conversion) -> Result<Distillation> {
    let given = Distillation::new(points)?;
    let (first, last) = (points[0].0, points[points.len() - 1].0);
    if first > 10.0 || last < 90.0 {
        return Err(Error::input(
            "this distillation is needed from 10 % or less to 90 % or more",
        ));
    }
    let fahrenheit = |percent: f64| given.at(percent / 100.0) / RANKINE - 459.67;
    let ends = if how.by_mass {
        [5.0, 95.0]
    } else {
        [0.0, 100.0]
    };
    let middle = fahrenheit(50.0);
    if middle <= 0.0 {
        return Err(Error::OutOfRange(
            "the middle boils too low for this method".into(),
        ));
    }
    let mut out = vec![(50.0, how.middle[0] * middle.powf(how.middle[1]))];
    for (steps, at, sign) in [
        (how.down, [50.0, 30.0, 10.0, ends[0]], -1.0),
        (how.up, [50.0, 70.0, 90.0, ends[1]], 1.0),
    ] {
        let mut t = out.iter().find(|p| p.0 == 50.0).expect("put there first").1;
        for (step, [a, b]) in at.windows(2).zip(steps) {
            if step[1] < first || step[1] > last {
                break;
            }
            t += sign * a * (fahrenheit(step[1]) - fahrenheit(step[0])).abs().powf(b);
            out.push((step[1], t));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    let kelvin = out
        .into_iter()
        .map(|(v, t)| (v, Temperature((t + 459.67) * RANKINE)));
    Distillation::new(&kelvin.collect::<Vec<_>>())
}

/// Temperature against the share that has boiled off: a smooth curve through the points that never turns back, and beyond
/// them straight on against the normal distribution's quantiles.
struct Distillation {
    v: Vec<f64>,
    t: Vec<f64>,
    slope: Vec<f64>,
}

impl Distillation {
    fn new(points: &[(f64, Temperature)]) -> Result<Self> {
        let rising = points
            .windows(2)
            .all(|w| w[0].0 < w[1].0 && w[0].1.0 < w[1].1.0);
        let inside = points
            .iter()
            .all(|(v, t)| (0.0..=100.0).contains(v) && t.0 > 0.0);
        if points.len() < 3 || !rising || !inside {
            return Err(Error::input(
                "a distillation is three points or more, [percent, temperature], both rising",
            ));
        }
        let (v, t): (Vec<f64>, Vec<f64>) = points.iter().map(|(v, t)| (v / 100.0, t.0)).unzip();
        let n = v.len();
        if v[n - 1] - v[0] < 0.4 {
            return Err(Error::input("a distillation must cover 40 % or more"));
        }
        // Slopes by the harmonic mean, so that the curve never falls.
        let steps: Vec<f64> = (1..n)
            .map(|i| (t[i] - t[i - 1]) / (v[i] - v[i - 1]))
            .collect();
        let slope = (0..n)
            .map(|i| match i {
                0 => steps[0],
                i if i == n - 1 => steps[n - 2],
                i => {
                    let (a, b) = (v[i] - v[i - 1], v[i + 1] - v[i]);
                    3.0 * (a + b) / ((2.0 * b + a) / steps[i - 1] + (b + 2.0 * a) / steps[i])
                }
            })
            .collect();
        Ok(Distillation { v, t, slope })
    }

    fn at(&self, v: f64) -> f64 {
        let (n, z) = (self.v.len(), |v: f64| {
            normal_quantile(v.clamp(0.005, 0.995))
        });
        let beyond = |end: usize, inner: usize| {
            let (a, b) = (z(self.v[end]), z(self.v[inner]));
            self.t[end] + (self.t[end] - self.t[inner]) / (a - b) * (z(v) - a)
        };
        if v <= self.v[0] {
            return beyond(0, 1);
        }
        if v >= self.v[n - 1] {
            return beyond(n - 1, n - 2);
        }
        let i = self.v.partition_point(|x| *x <= v) - 1;
        let h = self.v[i + 1] - self.v[i];
        let u = (v - self.v[i]) / h;
        let w = 1.0 - u;
        self.t[i] * w * w * (1.0 + 2.0 * u)
            + self.t[i + 1] * u * u * (1.0 + 2.0 * w)
            + h * u * w * (self.slope[i] * w - self.slope[i + 1] * u)
    }
}

/// Where the normal distribution has a share `p` below it (Abramowitz and Stegun 26.2.23; within 4.5e-4 of
/// Python's `statistics.NormalDist` at 50 000 shares).
fn normal_quantile(p: f64) -> f64 {
    let t = (-2.0 * p.min(1.0 - p).ln()).sqrt();
    let z = t
        - (2.515_517 + t * (0.802_853 + t * 0.010_328))
            / (1.0 + t * (1.432_788 + t * (0.189_269 + t * 0.001_308)));
    z.copysign(p - 0.5)
}

/// The share of a gamma distribution of shape `a` below `x`: `x^a e^−x Σ xᵏ/Γ(a+k+1)`.
fn gamma_share(a: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let (mut term, mut sum, mut k) = (1.0 / a, 1.0 / a, a);
    while term > 1e-17 * sum {
        k += 1.0;
        term *= x / k;
        sum += term;
    }
    (sum.ln() + a * x.ln() - x - ln_gamma(a)).exp().min(1.0)
}

/// Stirling's series, from far enough up.
fn ln_gamma(mut x: f64) -> f64 {
    let mut below = 0.0;
    while x < 12.0 {
        below += x.ln();
        x += 1.0;
    }
    let y = 1.0 / (x * x);
    (x - 0.5) * x.ln() - x
        + 0.5 * std::f64::consts::TAU.ln()
        + (1.0 / 12.0 - y * (1.0 / 360.0 - y * (1.0 / 1260.0 - y / 1680.0))) / x
        - below
}

/// What `name` stands for among `compounds`: one of them, or all the cuts of an oil with their shares, of the moles or of the
/// mass. Nothing for a name that isn't there.
pub(crate) fn meant(compounds: &[Compound], name: &str, by_mass: bool) -> Vec<(usize, f64)> {
    if let Some(i) = compounds.iter().position(|c| c.name == name) {
        return vec![(i, 1.0)];
    }
    let mut cuts: Vec<(usize, f64)> = compounds
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let part = c.oil.as_ref().filter(|p| p.oil == name)?;
            Some((i, part.share * if by_mass { c.molar_mass } else { 1.0 }))
        })
        .collect();
    let sum: f64 = cuts.iter().map(|c| c.1).sum();
    cuts.iter_mut().for_each(|c| c.1 /= sum);
    cuts
}

/// The oils among `compounds` and what they were cut into, in SI, for a result. `None` without any.
pub fn to_json(compounds: &[Compound]) -> Option<Value> {
    let mut oils = Map::new();
    for c in compounds {
        let Some(part) = &c.oil else { continue };
        let cut = json!({
            "name": c.name, "share": part.share, "specific_gravity": part.specific_gravity, "tb": c.tb,
            "molar_mass": c.molar_mass, "tc": c.tc, "pc": c.pc, "omega": c.omega,
        });
        let cuts = oils.entry(part.oil.clone()).or_insert_with(|| json!([]));
        cuts.as_array_mut().expect("made just above").push(cut);
    }
    (!oils.is_empty()).then(|| oils.into())
}
