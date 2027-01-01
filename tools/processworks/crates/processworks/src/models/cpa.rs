//! Cubic plus association: Soave, Redlich and Kwong's equation with constants fitted to each compound's vapour
//! pressure and liquid density, and hydrogen bonds from Wertheim's theory (Kontogeorgis et al., Ind. Eng. Chem. Res.
//! 35 (1996) 4310) with the simplified contact value of Kontogeorgis et al., Fluid Phase Equilibria 158-160 (1999)
//! 201. Made for water, alcohols and glycols with hydrocarbons.

use super::association::{Association, Bonding, Scheme, Work};
use super::density::{Range, density};
use super::helmholtz::Derivatives;
use super::reduced::Reduced;
use super::{Model, Phase, Props, Want};
use crate::dual::Dual;
use crate::{Compound, Error, R, Result, interactions};
use std::cell::RefCell;

/// The constants of one compound. The critical temperature is the compound's own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parameters {
    /// Attraction at the critical temperature, Pa m⁶/mol².
    pub a: f64,
    /// Volume of the molecules, m³/mol.
    pub b: f64,
    /// How the attraction falls with temperature.
    pub c: f64,
    pub bonding: Option<Bonding>,
}

#[derive(Debug, Clone)]
pub struct Cpa {
    compounds: Vec<Compound>,
    parameters: Vec<Parameters>,
    /// `1 − kᵢⱼ`, row by row.
    mix: Vec<f64>,
    /// Bonds set for a pair: `(i, j, energy, volume)`.
    cross: Vec<(usize, usize, f64, f64)>,
    association: Association,
}

/// The mixture variables: the density of molecules, `B/V`, and `D/(R T V²)`.
const VARIABLES: usize = 3;
const DENSITY: usize = 0;
const PACKING: usize = 1;
const ATTRACTION: usize = 2;

#[derive(Default)]
struct Scratch {
    /// `√a` and its derivative by temperature.
    root: Vec<f64>,
    root_t: Vec<f64>,
    rho: Vec<f64>,
    reduced: Reduced<VARIABLES>,
    association: Work,
    derivatives: Derivatives,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

impl Cpa {
    /// The model for `compounds` with published constants and interactions. A compound that doesn't bond with itself and
    /// isn't in the published lists has constants fitted to its vapour pressure and density here ([`interactions::cpa`]).
    pub fn new(compounds: Vec<Compound>) -> Result<Self> {
        let found = compounds
            .iter()
            .map(|c| {
                published(&c.cas).ok_or_else(|| Error::Missing {
                    compound: c.name.clone(),
                    what: "CPA parameters",
                })
            })
            .collect::<Result<_>>()?;
        let cas: Vec<String> = compounds.iter().map(|c| c.cas.clone()).collect();
        let mut model = Self::with(compounds, found)?;
        for (i, a) in cas.iter().enumerate() {
            for (j, b) in cas.iter().enumerate() {
                if let Some((.., k)) = INTERACTIONS.iter().find(|r| r.0 == a && r.1 == b) {
                    model.set_interaction(i, j, *k);
                }
                if let Some((.., bond)) = SOLVATION.iter().find(|r| r.0 == a && r.1 == b) {
                    model.set_bond(i, j, bond[0], bond[1]);
                }
            }
        }
        Ok(model)
    }

    /// The model with constants of your own, and every interaction zero.
    pub fn with(compounds: Vec<Compound>, parameters: Vec<Parameters>) -> Result<Self> {
        if compounds.is_empty() || compounds.len() != parameters.len() {
            return Err(Error::input(format!(
                "CPA parameters for {} of {} compounds",
                parameters.len(),
                compounds.len()
            )));
        }
        for (c, p) in compounds.iter().zip(&parameters) {
            let bonding = p.bonding.map_or([0.0; 2], |b| [b.energy, b.volume]);
            let positive = [p.a, p.b, c.tc];
            if positive.iter().any(|v| !(v.is_finite() && *v > 0.0))
                || !p.c.is_finite()
                || bonding.iter().any(|v| !(v.is_finite() && *v >= 0.0))
            {
                return Err(Error::input(format!(
                    "the constants of {} for CPA: a ({}), b ({}) and the critical temperature ({} K) must be more than \
                     0, c ({}) a number, and a bond's energy and volume ({}, {}) not less than 0",
                    c.name, p.a, p.b, c.tc, p.c, bonding[0], bonding[1]
                )));
            }
        }
        let n = compounds.len();
        let mut model = Cpa {
            mix: vec![1.0; n * n],
            cross: Vec::new(),
            association: Association::default(),
            compounds,
            parameters,
        };
        model.bond();
        Ok(model)
    }

    /// Set the interaction `kᵢⱼ` of a pair.
    pub fn set_interaction(&mut self, i: usize, j: usize, k: f64) {
        let n = self.compounds.len();
        if i != j {
            self.mix[i * n + j] = 1.0 - k;
            self.mix[j * n + i] = 1.0 - k;
        }
    }

    /// Set the energy (over `R`, K) and the relative volume of the bonds between two compounds, instead of the mean of
    /// their own. Both need sites that fit.
    pub fn set_bond(&mut self, i: usize, j: usize, energy: f64, volume: f64) {
        self.cross.push((i, j, energy, volume));
        self.bond();
    }

    fn bond(&mut self) {
        let bonding: Vec<_> = self.parameters.iter().map(|p| p.bonding).collect();
        self.association = Association::new(&bonding, &self.cross, |i, j| {
            0.5 * (self.parameters[i].b + self.parameters[j].b)
        });
    }
}

/// `Φ` of the cubic equation without `−(D/RT V²) ln(1 + B/V)/(B/V)`: the molecules' own volume.
#[inline(always)]
fn repulsion<const N: usize>(density: Dual<N>, packing: Dual<N>) -> Dual<N> {
    let over = 1.0 / (1.0 - packing.v);
    density * packing.chain((-packing.v).ln_1p(), -over, -over * over) * -1.0
}

/// `−ln(1 + B/V)/(B/V)`
#[inline(always)]
fn attraction<const N: usize>(packing: Dual<N>) -> Dual<N> {
    let y = packing.v;
    let over = 1.0 / (1.0 + y);
    let f = y.ln_1p() / y;
    let f1 = (over - f) / y;
    let f2 = -(over * over + 2.0 * f1) / y;
    packing.chain(-f, -f1, -f2)
}

/// The contact value, `1/(1 − 1.9 B/4V)`.
#[inline(always)]
fn contact<const N: usize>(packing: Dual<N>) -> Dual<N> {
    (packing * -0.475 + 1.0).recip()
}

impl Model for Cpa {
    fn name(&self) -> &str {
        "cpa"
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
        debug_assert_eq!(x.len(), self.compounds.len());
        SCRATCH.with_borrow_mut(|s| {
            s.root.clear();
            s.root_t.clear();
            for (c, p) in self.compounds.iter().zip(&self.parameters) {
                let r = (t / c.tc).sqrt();
                let root = 1.0 + p.c * (1.0 - r);
                // Far above the critical point Soave's form would turn back up through zero: hold it there.
                let (root, slope) = if root <= 1e-6 {
                    (1e-6, 0.0)
                } else {
                    (root, -0.5 * p.c / (r * c.tc))
                };
                s.root.push(p.a.sqrt() * root);
                s.root_t.push(p.a.sqrt() * slope);
            }
            self.association.prepare(t, &mut s.association);
            let Some((rho, found)) = self.density(t, p, x, phase, s) else {
                return Err(Error::OutOfRange(format!(
                    "CPA has no volume at {t:.2} K and {p:.4e} Pa"
                )));
            };
            s.rho.clear();
            s.rho.extend(x.iter().map(|x| x * rho));
            if !self.reduce(t, rho, want, s) {
                return Err(Error::no_convergence("the hydrogen bonds", f64::NAN));
            }
            s.reduced.finish(&s.rho, 1.0, want, &mut s.derivatives);
            out.volume = 1.0 / rho;
            out.root = Some(found);
            s.derivatives.fill(t, p, out.volume, want, out);
            Ok(())
        })
    }
}

impl Cpa {
    fn density(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        phase: Phase,
        s: &mut Scratch,
    ) -> Option<(f64, Phase)> {
        let n = x.len();
        let (mut b, mut d) = (0.0, 0.0);
        for i in 0..n {
            b += x[i] * self.parameters[i].b;
            for j in 0..n {
                d += x[i] * x[j] * s.root[i] * s.root[j] * self.mix[i * n + j];
            }
        }
        d /= R * t;
        let work = &mut s.association;
        let isotherm = |rho: f64| {
            let density = Dual::<1>::variable(0, rho);
            let packing = density * b;
            let mut phi = repulsion(density, packing) + density * density * attraction(packing) * d;
            if !self.association.is_empty() {
                let g = contact(packing);
                phi = phi + self.association.along(rho, x, |_, _| g, work);
            }
            (rho + rho * phi.d[0] - phi.v, 1.0 + rho * phi.h[0][0])
        };
        let range = Range {
            liquid: 0.7 / b,
            most: 1.0 / b,
            critical: 0.26 / b,
        };
        density(p / (R * t), range, phase, isotherm)
    }

    /// Fill `s.reduced` at the densities `s.rho`, which add up to `total`.
    fn reduce(&self, t: f64, total: f64, want: Want, s: &mut Scratch) -> bool {
        let n = s.rho.len();
        let (rho, out) = (&s.rho, &mut s.reduced);
        out.clear(n);
        let rt = R * t;
        let (mut b, mut d) = (0.0, 0.0);
        for i in 0..n {
            let (mut sum, mut sum_t) = (0.0, 0.0);
            for (j, rho) in rho.iter().enumerate() {
                let weight = rho * self.mix[i * n + j];
                sum += weight * s.root[j];
                sum_t += weight * s.root_t[j];
            }
            let d_n = 2.0 * s.root[i] * sum / rt;
            let d_nt = 2.0 * (s.root[i] * sum_t + s.root_t[i] * sum) / rt - d_n / t;
            b += rho[i] * self.parameters[i].b;
            d += 0.5 * rho[i] * d_n;
            out.y_t[ATTRACTION] += 0.5 * rho[i] * d_nt;
            out.y_n.push([1.0, self.parameters[i].b, d_n]);
            out.y_nt.push([0.0, 0.0, d_nt]);
        }
        out.add(
            [DENSITY, PACKING],
            &repulsion(Dual::variable(0, total), Dual::variable(1, b)),
        );
        let factor = attraction(Dual::<1>::variable(0, b));
        out.add_times([PACKING], &factor, ATTRACTION, d);
        for i in 0..n {
            for j in 0..n {
                out.nn[i * n + j] +=
                    2.0 * factor.v * s.root[i] * s.root[j] * self.mix[i * n + j] / rt;
            }
        }
        if self.association.is_empty() {
            return true;
        }
        let g = contact(Dual::<3>::variable(1, b));
        self.association.add(
            rho,
            [DENSITY, PACKING],
            |_, _| g,
            want > Want::Fugacity,
            out,
            &mut s.association,
        )
    }
}

/// The published constants, else for a compound that doesn't bond with itself those fitted to its curves here.
fn published(cas: &str) -> Option<Parameters> {
    let plain = PLAIN.iter().find(|r| r.0 == cas).map(|r| (r.1, None));
    let bonding = || {
        BONDING.iter().find(|r| r.0 == cas).map(|r| {
            let [energy, volume] = r.3;
            let bonding = Bonding {
                scheme: r.1,
                energy: energy / R,
                volume: volume * 1e-3,
            };
            (r.2, Some(bonding))
        })
    };
    let fitted = || interactions::cpa(cas).map(|constants| (constants, None));
    let ([a, b, c], bonding) = plain.or_else(bonding).or_else(fitted)?;
    Some(Parameters {
        a,
        b: b * 1e-3,
        c,
        bonding,
    })
}

// The constants are those in Kontogeorgis and Folas, Thermodynamic Models for Industrial Applications (Wiley 2010),
// taken from the parameter files of Clapeyron.jl (MIT) and thermopack (Apache-2.0).

/// `a` (Pa m⁶/mol²), `b` (dm³/mol) and `c` of compounds without hydrogen bonds.
const PLAIN: &[(&str, [f64; 3])] = &[
    ("74-82-8", [0.232038, 0.0291, 0.44718]),    // methane
    ("74-84-0", [0.550926, 0.0429, 0.58463]),    // ethane
    ("74-98-6", [0.911875, 0.057834, 0.6307]),   // propane
    ("106-97-8", [1.314274, 0.072081, 0.70771]), // butane
    ("109-66-0", [1.8198, 0.091008, 0.79858]),   // pentane
    ("110-54-3", [2.3681, 0.10789, 0.8313]),     // hexane
    ("142-82-5", [2.9178, 0.12535, 0.9137]),     // heptane
    ("111-65-9", [3.4875, 0.14244, 0.99415]),    // octane
    ("111-84-2", [4.125061, 0.16035, 1.04628]),  // nonane
    ("124-18-5", [4.7389, 0.17865, 1.13243]),    // decane
    ("71-43-2", [1.7876, 0.074987, 0.75766]),    // benzene
    ("108-88-3", [2.3375, 0.09214, 0.80372]),    // toluene
    ("110-82-7", [2.1257, 0.09038, 0.74265]),    // cyclohexane
    ("108-87-2", [2.6449, 0.10871, 0.77664]),    // methylcyclohexane
    ("96-14-0", [2.3043, 0.10631, 0.79961]),     // 3-methylpentane
    ("106-99-0", [1.1747, 0.064613, 0.69706]),   // 1,3-butadiene
    ("115-11-7", [1.2236, 0.069072, 0.71721]),   // isobutene
    ("7727-37-9", [0.137334, 0.02605, 0.49855]), // nitrogen
];

/// The same with the energy (J/mol) and the relative volume (thousandths) of the bond.
#[rustfmt::skip]
#[allow(clippy::type_complexity)]
const BONDING: &[(&str, Scheme, [f64; 3], [f64; 2])] = &[
    ("7732-18-5", Scheme::FourC, [0.12277, 0.014515, 0.67359], [16655.0, 69.2]), // water
    ("67-56-1", Scheme::TwoB, [0.40531, 0.030978, 0.43102], [24591.0, 16.1]), // methanol
    ("64-17-5", Scheme::TwoB, [0.86716, 0.04911, 0.7369], [21532.0, 8.0]), // ethanol
    ("71-23-8", Scheme::TwoB, [1.19102, 0.0641, 0.9171], [21000.0, 8.1]), // 1-propanol
    ("67-63-0", Scheme::TwoB, [1.06019, 0.0641, 0.9468], [21000.0, 9.1]), // 2-propanol
    ("71-36-3", Scheme::TwoB, [1.56949, 0.0797, 0.9784], [21000.0, 8.2]), // 1-butanol
    ("71-41-0", Scheme::TwoB, [2.27576, 0.0974, 0.9358], [21000.0, 3.6]), // 1-pentanol
    ("111-87-5", Scheme::TwoB, [4.15822, 0.1485, 1.1486], [26759.0, 0.14]), // 1-octanol
    ("74-89-5", Scheme::TwoB, [0.54886, 0.0361, 0.6044], [11466.0, 33.7]), // methylamine
    ("75-04-7", Scheme::TwoB, [0.90567, 0.0531, 0.7382], [9317.5, 43.0]), // ethylamine
    ("107-21-1", Scheme::FourC, [1.0819, 0.0514, 0.6744], [19752.0, 14.1]), // ethylene glycol
    ("111-46-6", Scheme::FourC, [2.6408, 0.0921, 0.7991], [19684.0, 6.4]), // diethylene glycol
    ("112-27-6", Scheme::FourC, [3.9126, 0.1321, 1.1692], [14337.0, 18.8]), // triethylene glycol
    ("64-18-6", Scheme::OneA, [0.56336, 0.03, 0.3338], [41917.0, 15.5]), // formic acid
    ("64-19-7", Scheme::OneA, [0.91196, 0.0468, 0.4644], [40323.0, 4.5]), // acetic acid
    ("79-09-4", Scheme::OneA, [1.32676, 0.0641, 0.6891], [39975.0, 2.1]), // propionic acid
    ("124-38-9", Scheme::Acceptor, [0.350789609, 0.0272, 0.7602], [0.0, 0.0]), // carbon dioxide
];

/// Attraction between compounds.
const INTERACTIONS: &[(&str, &str, f64)] = &[
    ("7732-18-5", "74-98-6", 0.1135),   // water, propane
    ("7732-18-5", "106-97-8", 0.0875),  // water, butane
    ("7732-18-5", "109-66-0", 0.0615),  // water, pentane
    ("7732-18-5", "110-54-3", 0.0355),  // water, hexane
    ("7732-18-5", "142-82-5", 0.0095),  // water, heptane
    ("7732-18-5", "111-65-9", -0.0165), // water, octane
    ("7732-18-5", "124-18-5", -0.0685), // water, decane
    ("7732-18-5", "67-56-1", -0.09),    // water, methanol
    ("7732-18-5", "64-17-5", -0.11),    // water, ethanol
    // Fitted here to where the solutions freeze: the bonds alone would have the glycols part from water. Against CoolProp 7's
    // brine MEG and figure 1 of MEGlobal's guide to diethylene glycol they are within 0.4 K up to 20 %, 0.8 K at 30 % and
    // 3 K at 40 %, by mass.
    ("7732-18-5", "107-21-1", -0.08),  // water, ethylene glycol
    ("7732-18-5", "111-46-6", -0.125), // water, diethylene glycol
    ("67-56-1", "74-98-6", 0.059),     // methanol, propane
    ("7732-18-5", "124-38-9", 0.1145), // water, carbon dioxide
];

/// Bonds of a compound that doesn't bond with itself: energy over `R` (K) and relative volume. They give the solubility
/// of carbon dioxide in water to about a third only: too low at 298 K, too high at 323 K.
const SOLVATION: &[(&str, &str, [f64; 2])] = &[
    ("7732-18-5", "124-38-9", [1001.6281727958225, 0.1836]), // water, carbon dioxide
];
