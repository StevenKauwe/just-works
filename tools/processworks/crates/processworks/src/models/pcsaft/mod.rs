//! PC-SAFT: molecules as chains of spheres that attract each other (Gross and Sadowski, Ind. Eng. Chem. Res. 40
//! (2001) 1244), form hydrogen bonds (the same, 41 (2002) 5510) and carry dipoles (Gross and Vrabec, AIChE J. 52
//! (2006) 1194). It describes gases, liquids and the critical region of small molecules and polymers alike with
//! three constants per compound, five with hydrogen bonds.

mod dipoles;
mod parameters;

use super::association::{Association, Bonding, Work};
use super::density::{Range, density};
use super::helmholtz::Derivatives;
use super::reduced::Reduced;
use super::{Model, Phase, Props, Want};
use crate::dual::Dual;
use crate::{Compound, Error, R, Result, interactions};
use dipoles::Dipoles;
use std::cell::RefCell;
use std::f64::consts::{FRAC_PI_6, PI};

/// Molecules per Å³ in one mol/m³.
const PER_MOLAR: f64 = 6.022_140_76e-7;

/// The constants of one compound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parameters {
    /// Spheres in a chain.
    pub segments: f64,
    /// Their diameter, Å.
    pub diameter: f64,
    /// The depth of their attraction over `k`, K.
    pub energy: f64,
    /// The dipole moment, debye.
    pub dipole: f64,
    pub bonding: Option<Bonding>,
}

#[derive(Debug, Clone)]
pub struct PcSaft {
    compounds: Vec<Compound>,
    parameters: Vec<Parameters>,
    /// `mᵢ mⱼ σᵢⱼ³ εᵢⱼ` and `mᵢ mⱼ σᵢⱼ³ εᵢⱼ²`, row by row.
    attraction: [Vec<f64>; 2],
    association: Association,
    dipoles: Dipoles,
}

/// The mixture variables: `ζ₀` to `ζ₃` (the packing fraction), the density of molecules, the two sums of attraction,
/// and the two terms of the dipoles.
const VARIABLES: usize = 9;
const DENSITY: usize = 4;
const ATTRACTION: [usize; 2] = [5, 6];
const DIPOLES: [usize; 2] = [7, 8];

#[derive(Default)]
struct Scratch {
    /// The spheres' diameters at the temperature, and their derivatives by it.
    d: Vec<f64>,
    d_t: Vec<f64>,
    rho: Vec<f64>,
    reduced: Reduced<VARIABLES>,
    association: Work,
    derivatives: Derivatives,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

impl PcSaft {
    /// The model for `compounds` with the constants of Esper et al. (Ind. Eng. Chem. Res. 62 (2023) 15300) and the
    /// interactions and bonds between compounds that Rehner et al. (Int. J. Thermophys. 44 (2023) 179) fitted to them.
    /// A compound that isn't there has those of the papers above. Those papers have a tenth of the interactions and no
    /// bonds with an acetone or an ester, so they don't come first even for mixtures of their compounds: acetone and
    /// methanol would boil 10 K too low, and a trace of a third compound would move that to where it should be.
    pub fn new(compounds: Vec<Compound>) -> Result<Self> {
        let recent: Vec<_> = compounds
            .iter()
            .map(|c| interactions::saft(&c.cas))
            .collect();
        let classic = compounds.iter().map(|c| parameters::of(&c.cas));
        let found = compounds.iter().zip(&recent).zip(classic);
        let found = found.map(|((c, recent), classic)| {
            recent.or(classic).ok_or_else(|| Error::Missing {
                compound: c.name.clone(),
                what: "PC-SAFT parameters",
            })
        });
        let found = found.collect::<Result<_>>()?;
        let fitted: Vec<_> = pairs(compounds.len())
            .filter(|(i, j)| recent[*i].is_some() && recent[*j].is_some())
            .filter_map(|(i, j)| {
                let pair = interactions::saft_pair(&compounds[i].cas, &compounds[j].cas)?;
                Some((i, j, pair))
            })
            .collect();
        let bonds: Vec<_> = fitted
            .iter()
            .filter_map(|(i, j, pair)| {
                let (volume, energy) = pair.bond?;
                Some((*i, *j, energy, volume))
            })
            .collect();
        let mut model = Self::assemble(compounds, found, &bonds)?;
        for (i, j, pair) in fitted {
            model.set_interaction(i, j, pair.k);
        }
        Ok(model)
    }

    /// The model with the constants and interactions of the papers of 2001, 2002 and 2006 only.
    pub fn classic(compounds: Vec<Compound>) -> Result<Self> {
        let found = compounds.iter().map(|c| {
            parameters::of(&c.cas).ok_or_else(|| Error::Missing {
                compound: c.name.clone(),
                what: "PC-SAFT parameters",
            })
        });
        let found = found.collect::<Result<_>>()?;
        let mut model = Self::with(compounds, found)?;
        for (i, j) in pairs(model.compounds.len()) {
            let (a, b) = (&model.compounds[i].cas, &model.compounds[j].cas);
            let k = parameters::interaction(a, b);
            model.set_interaction(i, j, k);
        }
        Ok(model)
    }

    /// The model with constants of your own, and every interaction zero.
    pub fn with(compounds: Vec<Compound>, parameters: Vec<Parameters>) -> Result<Self> {
        Self::assemble(compounds, parameters, &[])
    }

    /// The same with bonds set for pairs: `(i, j, energy, volume)`.
    fn assemble(
        compounds: Vec<Compound>,
        parameters: Vec<Parameters>,
        bonds: &[(usize, usize, f64, f64)],
    ) -> Result<Self> {
        if compounds.is_empty() || compounds.len() != parameters.len() {
            return Err(Error::input(format!(
                "PC-SAFT parameters for {} of {} compounds",
                parameters.len(),
                compounds.len()
            )));
        }
        for (c, p) in compounds.iter().zip(&parameters) {
            let bonding = p.bonding.map_or([0.0; 2], |b| [b.energy, b.volume]);
            let positive = [p.segments, p.diameter, p.energy];
            if positive.iter().any(|v| !(v.is_finite() && *v > 0.0))
                || !(p.dipole.is_finite() && p.dipole >= 0.0)
                || bonding.iter().any(|v| !(v.is_finite() && *v >= 0.0))
            {
                return Err(Error::input(format!(
                    "the constants of {} for PC-SAFT: segments ({}), diameter ({}) and energy ({}) must be more than 0, \
                     and the dipole ({}) and a bond's energy and volume ({}, {}) not less than 0",
                    c.name, p.segments, p.diameter, p.energy, p.dipole, bonding[0], bonding[1]
                )));
            }
        }
        let bonding: Vec<_> = parameters.iter().map(|p| p.bonding).collect();
        let association = Association::new(&bonding, bonds, |i, j| {
            (parameters[i].diameter * parameters[j].diameter).powf(1.5)
        });
        let n = compounds.len();
        let mut model = PcSaft {
            attraction: [vec![0.0; n * n], vec![0.0; n * n]],
            association,
            dipoles: Dipoles::new(&parameters),
            compounds,
            parameters,
        };
        for i in 0..n {
            for j in 0..=i {
                model.set_interaction(i, j, 0.0);
            }
        }
        Ok(model)
    }

    /// Set the interaction `kᵢⱼ` of a pair: how much weaker its attraction is than the geometric mean.
    pub fn set_interaction(&mut self, i: usize, j: usize, k: f64) {
        let (a, b) = (&self.parameters[i], &self.parameters[j]);
        let k = if i == j { 0.0 } else { k };
        let energy = (a.energy * b.energy).sqrt() * (1.0 - k);
        let size = a.segments * b.segments * (0.5 * (a.diameter + b.diameter)).powi(3);
        let n = self.compounds.len();
        for at in [i * n + j, j * n + i] {
            self.attraction[0][at] = size * energy;
            self.attraction[1][at] = size * energy * energy;
        }
        self.dipoles.set_energy(i, j, energy);
    }
}

/// Every pair of `n` compounds once.
fn pairs(n: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..n).flat_map(|i| (0..i).map(move |j| (i, j)))
}

/// `Φ` of the spheres before they are chains (Boublík; Mansoori et al.), from `ζ₀` to `ζ₃`.
#[inline(always)]
fn spheres<const N: usize>(z: [Dual<N>; 4]) -> Dual<N> {
    let free = (z[3] * -1.0 + 1.0).recip();
    let ln = free.ln() * -1.0;
    // 1/(ζ₃ (1−ζ₃)²) + ln(1−ζ₃)/ζ₃², whose two parts cancel as ζ₃ goes to zero: use its series there.
    let last = if z[3].v < 0.01 {
        z[3].polynomial(&std::array::from_fn::<f64, 9, _>(|k| {
            let k = k as f64 + 2.0;
            k - 1.0 / k
        }))
    } else {
        let over = z[3].recip();
        over * (free * free + over * ln)
    };
    (z[1] * z[2] * free * 3.0 + z[2] * z[2] * z[2] * last + z[0] * ln * -1.0) * (1.0 / FRAC_PI_6)
}

/// The contact value of spheres: `reach` is `dᵢ dⱼ/(dᵢ + dⱼ) ζ₂`.
#[inline(always)]
fn contact<const N: usize>(reach: Dual<N>, packing: Dual<N>) -> Dual<N> {
    let free = (packing * -1.0 + 1.0).recip();
    let u = reach * free;
    free * (u * (u * 2.0 + 3.0) + 1.0)
}

/// What the two sums of attraction are multiplied by, for chains of `m` spheres on average.
#[inline(always)]
fn dispersion<const N: usize>(m: Dual<N>, packing: Dual<N>) -> [Dual<N>; 2] {
    let over = m.recip();
    let f1 = over * -1.0 + 1.0;
    let f2 = f1 * (over * -2.0 + 1.0);
    let sum = |c: &[[f64; 7]; 3]| {
        packing.polynomial(&c[0]) + f1 * packing.polynomial(&c[1]) + f2 * packing.polynomial(&c[2])
    };
    let free = (packing * -1.0 + 1.0).recip();
    let square = free * free;
    let two = (packing * -1.0 + 2.0).recip();
    let one = packing.polynomial(&[0.0, 8.0, -2.0]) * square * square;
    let other = packing.polynomial(&[0.0, 20.0, -27.0, 12.0, -2.0]) * square * two * two;
    let compressibility = (m * (one - other) + other + 1.0).recip();
    [sum(&I1) * (-2.0 * PI), m * compressibility * sum(&I2) * -PI]
}

impl Model for PcSaft {
    fn name(&self) -> &str {
        "pcsaft"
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
            self.at_temperature(t, s);
            let Some((rho, found)) = self.density(t, p, x, phase, s) else {
                return Err(Error::OutOfRange(format!(
                    "PC-SAFT has no volume at {t:.2} K and {p:.4e} Pa"
                )));
            };
            s.rho.clear();
            s.rho.extend(x.iter().map(|x| x * rho));
            if !self.reduce(t, rho, want, s) {
                return Err(Error::no_convergence("the hydrogen bonds", f64::NAN));
            }
            s.reduced
                .finish(&s.rho, 1.0 / PER_MOLAR, want, &mut s.derivatives);
            let v = PER_MOLAR / rho;
            out.volume = v;
            out.root = Some(found);
            s.derivatives.fill(t, p, v, want, out);
            Ok(())
        })
    }
}

impl PcSaft {
    fn at_temperature(&self, t: f64, s: &mut Scratch) {
        s.d.clear();
        s.d_t.clear();
        for p in &self.parameters {
            let soft = 0.12 * (-3.0 * p.energy / t).exp();
            s.d.push(p.diameter * (1.0 - soft));
            s.d_t.push(-p.diameter * soft * 3.0 * p.energy / (t * t));
        }
        self.association.prepare(t, &mut s.association);
    }

    /// Molecules per Å³ at `p`, and the phase that is.
    fn density(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        phase: Phase,
        s: &mut Scratch,
    ) -> Option<(f64, Phase)> {
        let n = x.len();
        // Every variable at one molecule per Å³.
        let mut z = [0.0; 4];
        let mut attraction = [0.0; 2];
        for i in 0..n {
            let mut term = FRAC_PI_6 * x[i] * self.parameters[i].segments;
            for z in &mut z {
                *z += term;
                term *= s.d[i];
            }
            for (sum, pairs) in attraction.iter_mut().zip(&self.attraction) {
                let row = &pairs[i * n..(i + 1) * n];
                *sum += x[i] * row.iter().zip(x).map(|(a, x)| a * x).sum::<f64>();
            }
        }
        attraction[0] /= t;
        attraction[1] /= t * t;
        let m = Dual::constant(z[0] / FRAC_PI_6);
        let (d, work) = (&s.d, &mut s.association);
        let isotherm = |rho: f64| {
            let line = |per: f64| {
                let mut y = Dual::<1>::variable(0, rho * per);
                y.d[0] = per;
                y
            };
            let zeta = z.map(line);
            let density = line(1.0);
            let square = density * density;
            let [i1, i2] = dispersion(m, zeta[3]);
            let mut phi = spheres(zeta) + square * (i1 * attraction[0] + i2 * attraction[1]);
            for i in 0..n {
                let bonds = x[i] * (self.parameters[i].segments - 1.0);
                if bonds != 0.0 {
                    let g = contact(zeta[2] * (0.5 * d[i]), zeta[3]);
                    phi = phi + density * g.ln() * -bonds;
                }
            }
            if !self.association.is_empty() {
                let g =
                    |i: usize, j: usize| contact(zeta[2] * (d[i] * d[j] / (d[i] + d[j])), zeta[3]);
                phi = phi + self.association.along(rho, x, g, work);
            }
            if !self.dipoles.is_empty() {
                phi = phi + self.dipoles.along(t, x, density, zeta[3]);
            }
            (rho + rho * phi.d[0] - phi.v, 1.0 + rho * phi.h[0][0])
        };
        let range = Range {
            liquid: 0.5 / z[3],
            most: 0.74 / z[3],
            critical: 0.14 / z[3],
        };
        density(p / (R * t) * PER_MOLAR, range, phase, isotherm)
    }

    /// Fill `s.reduced` at the densities `s.rho`, which add up to `total`.
    fn reduce(&self, t: f64, total: f64, want: Want, s: &mut Scratch) -> bool {
        let n = s.rho.len();
        let (rho, out) = (&s.rho, &mut s.reduced);
        out.clear(n);
        let mut y = [0.0; VARIABLES];
        y[DENSITY] = total;
        for i in 0..n {
            let (d, d_t) = (s.d[i], s.d_t[i]);
            let m = FRAC_PI_6 * self.parameters[i].segments;
            let mut by_n = [0.0; VARIABLES];
            let mut by_nt = [0.0; VARIABLES];
            by_n[..4].copy_from_slice(&[m, m * d, m * d * d, m * d * d * d]);
            by_nt[1..4].copy_from_slice(&[m * d_t, 2.0 * m * d * d_t, 3.0 * m * d * d * d_t]);
            by_n[DENSITY] = 1.0;
            for (a, pairs) in ATTRACTION.into_iter().zip(&self.attraction) {
                let power = (a - ATTRACTION[0] + 1) as i32;
                let row = &pairs[i * n..(i + 1) * n];
                let sum: f64 = row.iter().zip(rho).map(|(a, r)| a * r).sum();
                by_n[a] = 2.0 * sum / t.powi(power);
                by_nt[a] = -f64::from(power) / t * by_n[a];
                // Quadratic in the densities.
                y[a] += 0.5 * rho[i] * by_n[a];
                out.y_t[a] += 0.5 * rho[i] * by_nt[a];
            }
            for a in 0..4 {
                y[a] += rho[i] * by_n[a];
                out.y_t[a] += rho[i] * by_nt[a];
            }
            out.y_n.push(by_n);
            out.y_nt.push(by_nt);
        }

        out.add(
            [0, 1, 2, 3],
            &spheres(std::array::from_fn(|a| Dual::variable(a, y[a]))),
        );
        // The mean number of spheres, by ζ₀ and the density of molecules.
        let mut m = Dual::<3>::constant(y[0] / (FRAC_PI_6 * total));
        m.d = [1.0 / (FRAC_PI_6 * total), 0.0, -m.v / total];
        m.h[0][2] = -m.d[0] / total;
        m.h[2][0] = m.h[0][2];
        m.h[2][2] = 2.0 * m.v / (total * total);
        let factors = dispersion(m, Dual::variable(1, y[3]));
        for (k, (a, factor)) in ATTRACTION.into_iter().zip(&factors).enumerate() {
            out.add_times([0, 3, DENSITY], factor, a, y[a]);
            if want > Want::Fugacity {
                let scale = 2.0 * factor.v / t.powi(k as i32 + 1);
                for (nn, pair) in out.nn.iter_mut().zip(&self.attraction[k]) {
                    *nn += scale * pair;
                }
            }
        }

        // Contact values by ζ₂, ζ₃ and temperature.
        let contact = |reach: f64, reach_t: f64| {
            let mut u = Dual::<3>::constant(reach * y[2]);
            u.d = [reach, 0.0, reach_t * y[2]];
            u.h[0][2] = reach_t;
            u.h[2][0] = reach_t;
            contact(u, Dual::variable(1, y[3]))
        };
        for (i, rho) in rho.iter().enumerate() {
            let bonds = self.parameters[i].segments - 1.0;
            if bonds != 0.0 {
                let ln = contact(0.5 * s.d[i], 0.5 * s.d_t[i]).ln();
                out.add_with_t([2, 3], &ln, -bonds * rho);
                out.n[i] -= bonds * ln.v;
                out.nt[i] -= bonds * ln.d[2];
                out.ny[i][2] -= bonds * ln.d[0];
                out.ny[i][3] -= bonds * ln.d[1];
            }
        }
        if !self.dipoles.is_empty() {
            self.dipoles.add(t, rho, y[3], out);
        }
        if self.association.is_empty() {
            return true;
        }
        let (d, d_t) = (&s.d, &s.d_t);
        let between = |i: usize, j: usize| {
            let sum = d[i] + d[j];
            let reach = d[i] * d[j] / sum;
            let (a, b) = (d[j] / sum, d[i] / sum);
            contact(reach, a * a * d_t[i] + b * b * d_t[j])
        };
        self.association.add(
            rho,
            [2, 3],
            between,
            want > Want::Fugacity,
            out,
            &mut s.association,
        )
    }
}

/// The universal constants of the attraction (Gross and Sadowski 2001, table 1): the powers of the packing fraction
/// in the integrals over the first and the second order of the perturbation.
const I1: [[f64; 7]; 3] = [
    [
        0.910_563_144_515_39,
        0.636_128_144_949_91,
        2.686_134_789_139_03,
        -26.547_362_491_488_4,
        97.759_208_783_507_3,
        -159.591_540_865_600,
        91.297_774_083_912_3,
    ],
    [
        -0.308_401_691_827_20,
        0.186_053_115_917_13,
        -2.503_004_725_865_48,
        21.419_793_629_666_8,
        -65.255_885_330_349_2,
        83.318_680_480_885_6,
        -33.746_922_929_732_3,
    ],
    [
        -0.090_614_835_097_67,
        0.452_784_280_639_20,
        0.596_270_072_801_01,
        -1.724_182_913_117_87,
        -4.130_211_253_116_61,
        13.776_631_869_721_1,
        -8.672_847_036_796_46,
    ],
];
const I2: [[f64; 7]; 3] = [
    [
        0.724_094_694_131_65,
        2.238_279_186_093_80,
        -4.002_584_948_463_42,
        -21.003_576_814_846_48,
        26.855_641_362_661_5,
        206.551_338_406_618_8,
        -355.602_356_122_079_47,
    ],
    [
        -0.575_549_807_534_50,
        0.699_509_552_144_36,
        3.892_567_338_953_07,
        -17.215_471_647_772_12,
        192.672_264_465_249_5,
        -161.826_461_648_764_8,
        -165.207_693_455_560_7,
    ],
    [
        0.097_688_311_583_56,
        -0.255_757_498_161_00,
        -9.155_856_152_973_21,
        20.642_075_974_397_24,
        -38.804_430_052_062_85,
        93.626_774_077_014_6,
        -29.666_905_585_147_25,
    ],
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Against every place where a fine grid of densities crosses the pressure.
    #[test]
    fn densities_are_the_ones_a_grid_finds() {
        let sets: [&[&str]; 4] = [
            &["74-82-8", "110-54-3"],
            &["67-56-1", "110-82-7"],
            &["7732-18-5", "67-56-1", "74-98-6"],
            &["67-64-1", "7732-18-5", "124-18-5"],
        ];
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let (mut wrong, mut twice) = (Vec::new(), 0);
        for round in 0..1000 {
            let set = sets[round % sets.len()];
            let parameters = set.iter().map(|c| parameters::of(c).unwrap()).collect();
            let model = PcSaft::with(vec![Compound::default(); set.len()], parameters).unwrap();
            let mut x: Vec<f64> = set.iter().map(|_| random()).collect();
            let sum: f64 = x.iter().sum();
            x.iter_mut().for_each(|x| *x /= sum);
            let t = 90.0 + 600.0 * random();
            let p = (1e3f64.ln() + 11.5 * random()).exp();

            let mut s = Scratch::default();
            model.at_temperature(t, &mut s);
            let packing: f64 = (0..x.len())
                .map(|i| FRAC_PI_6 * x[i] * model.parameters[i].segments * s.d[i].powi(3))
                .sum();
            let mut pressure = |rho: f64| {
                s.rho = x.iter().map(|x| x * rho).collect();
                assert!(model.reduce(t, rho, Want::Slopes, &mut s));
                s.reduced
                    .finish(&s.rho, 1.0 / PER_MOLAR, Want::Slopes, &mut s.derivatives);
                s.derivatives.pressure(t, PER_MOLAR / rho).0
            };
            let mut stable = Vec::new();
            let mut last = (0.0, 0.0);
            for k in 0..=2500 {
                let rho = 0.7 / packing * (-14.0 * (1.0 - f64::from(k) / 2500.0)).exp();
                let now = (rho, pressure(rho));
                if last.1 < p && now.1 >= p {
                    stable.push((last.0, now.0));
                }
                last = now;
            }
            let mut out = Props::default();
            let found = [Phase::Vapor, Phase::Liquid].map(|phase| {
                model
                    .props(t, p, &x, phase, Want::Fugacity, &mut out)
                    .ok()?;
                Some((PER_MOLAR / out.volume, out.root?))
            });
            let what = format!("{set:?} {t} K {p} Pa {x:?}: {found:?}, not {stable:?}");
            let ([Some(vapor), Some(liquid)], [first, .., last]) = (found, &stable[..]) else {
                // One root, or none at all.
                let one = match (found, &stable[..]) {
                    ([None, None], []) => true,
                    ([Some(a), Some(b)], [(lo, hi)]) => {
                        a.1 == b.1 && (a.0 / b.0 - 1.0).abs() < 1e-9 && a.0 > *lo && a.0 < *hi
                    }
                    _ => false,
                };
                if !one {
                    wrong.push(what);
                }
                continue;
            };
            twice += 1;
            let within = |rho: f64, (lo, hi): (f64, f64)| rho > lo && rho < hi;
            if !within(vapor.0, *first)
                || !within(liquid.0, *last)
                || (vapor.1, liquid.1) != (Phase::Vapor, Phase::Liquid)
            {
                wrong.push(what);
            }
        }
        assert!(wrong.is_empty(), "{} wrong\n{wrong:#?}", wrong.len());
        assert!(twice > 100, "{twice}");
    }
}
