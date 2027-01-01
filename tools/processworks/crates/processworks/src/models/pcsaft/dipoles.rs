//! The attraction of dipoles in PC-SAFT (Gross and Vrabec, AIChE J. 52 (2006) 1194): a pair and a triplet term, put
//! together as a Padé approximant.

use super::{DIPOLES, Parameters, VARIABLES};
use crate::dual::Dual;
use crate::models::reduced::Reduced;
use std::f64::consts::PI;

/// One debye² over `k`, in K Å³ (10⁻⁴⁹ J m³).
const DEBYE: f64 = 1e-19 / 1.380_649e-23;

#[derive(Debug, Clone, Default)]
pub struct Dipoles {
    /// The compounds that have one, with `μ²/(k m)` in K Å³.
    polar: Vec<(usize, f64)>,
    /// How many compounds there are.
    all: usize,
    pairs: Vec<Pair>,
    triplets: Vec<Triplet>,
}

#[derive(Debug, Clone)]
struct Pair {
    of: [usize; 2],
    /// Everything but densities, temperature and packing.
    scale: f64,
    /// `εᵢⱼ/k`
    energy: f64,
    /// The integral's powers of the packing fraction, and what `εᵢⱼ/(k T)` adds to them.
    powers: [f64; 5],
    hot: [f64; 5],
}

#[derive(Debug, Clone)]
struct Triplet {
    of: [usize; 3],
    scale: f64,
    powers: [f64; 4],
}

/// The integral's constants for chains of `m` spheres.
fn powers<const N: usize>(m: f64, c: &[[f64; 3]; N]) -> [f64; N] {
    let one = (m - 1.0) / m;
    let two = one * (m - 2.0) / m;
    c.map(|c| c[0] + one * c[1] + two * c[2])
}

impl Dipoles {
    pub fn new(parameters: &[Parameters]) -> Self {
        let polar: Vec<(usize, f64)> = parameters
            .iter()
            .enumerate()
            .filter(|(_, p)| p.dipole > 0.0)
            .map(|(i, p)| (i, DEBYE * p.dipole * p.dipole / p.segments))
            .collect();
        let size = |i: usize| parameters[i].segments.min(2.0);
        let between = |i: usize, j: usize| 0.5 * (parameters[i].diameter + parameters[j].diameter);
        let mut pairs = Vec::new();
        let mut triplets = Vec::new();
        for (a, &(i, mu_i)) in polar.iter().enumerate() {
            for (b, &(j, mu_j)) in polar.iter().enumerate().skip(a) {
                let m = (size(i) * size(j)).sqrt();
                let times = if i == j { 1.0 } else { 2.0 };
                pairs.push(Pair {
                    of: [i, j],
                    scale: -PI * times * mu_i * mu_j / between(i, j).powi(3),
                    energy: 0.0,
                    powers: powers(m, &A),
                    hot: powers(m, &B),
                });
                for &(k, mu_k) in polar.iter().skip(b) {
                    let m = (size(i) * size(j) * size(k)).cbrt();
                    let times = match (i == j, j == k) {
                        (true, true) => 1.0,
                        (false, false) => 6.0,
                        _ => 3.0,
                    };
                    let apart = between(i, j) * between(i, k) * between(j, k);
                    triplets.push(Triplet {
                        of: [i, j, k],
                        scale: -4.0 / 3.0 * PI * PI * times * mu_i * mu_j * mu_k / apart,
                        powers: powers(m, &C),
                    });
                }
            }
        }
        Dipoles {
            polar,
            all: parameters.len(),
            pairs,
            triplets,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.polar.is_empty()
    }

    pub fn set_energy(&mut self, i: usize, j: usize, energy: f64) {
        for pair in &mut self.pairs {
            if pair.of == [i, j] || pair.of == [j, i] {
                pair.energy = energy;
            }
        }
    }

    /// `Φ` along an isotherm at the composition `x`.
    pub fn along(&self, t: f64, x: &[f64], density: Dual<1>, packing: Dual<1>) -> Dual<1> {
        let mut two = Dual::constant(0.0);
        for pair in &self.pairs {
            let [i, j] = pair.of;
            let j2 = pair.integral(t, packing);
            two = two + j2 * (pair.scale / (t * t) * x[i] * x[j]);
        }
        if two.v == 0.0 {
            return two;
        }
        let mut three = Dual::constant(0.0);
        for triplet in &self.triplets {
            let [i, j, k] = triplet.of;
            let j3 = packing.polynomial(&triplet.powers);
            three = three + j3 * (triplet.scale / t.powi(3) * x[i] * x[j] * x[k]);
        }
        // ρ² a² / (a − ρ b)
        let square = density * density;
        square * two * two * (two - three * density).recip()
    }

    /// Add `Φ` and its derivatives. The derivatives of the packing fraction must be in `out` already.
    pub fn add(&self, t: f64, rho: &[f64], packing: f64, out: &mut Reduced<VARIABLES>) {
        let n = self.all;
        // Both terms by packing fraction and temperature, and beside that by each density and by two of them.
        let zero = Dual::<2>::constant(0.0);
        let mut sums = [zero; 2];
        let mut by_n = vec![[zero; 2]; n];
        let mut by_nn = vec![[0.0; 2]; n * n];
        let eta = Dual::<2>::variable(0, packing);
        let over_t = Dual::<2>::variable(1, t).recip();
        for pair in &self.pairs {
            let [i, j] = pair.of;
            let j2 =
                eta.polynomial(&pair.powers) + eta.polynomial(&pair.hot) * over_t * pair.energy;
            let f = j2 * over_t * over_t * pair.scale;
            sums[0] = sums[0] + f * (rho[i] * rho[j]);
            by_n[i][0] = by_n[i][0] + f * rho[j];
            by_n[j][0] = by_n[j][0] + f * rho[i];
            by_nn[i * n + j][0] += f.v;
            by_nn[j * n + i][0] += f.v;
        }
        for triplet in &self.triplets {
            let [i, j, k] = triplet.of;
            let f = eta.polynomial(&triplet.powers) * over_t * over_t * over_t * triplet.scale;
            sums[1] = sums[1] + f * (rho[i] * rho[j] * rho[k]);
            for (a, b, c) in [(i, j, k), (j, k, i), (k, i, j)] {
                by_n[a][1] = by_n[a][1] + f * (rho[b] * rho[c]);
                by_nn[a * n + b][1] += f.v * rho[c];
                by_nn[b * n + a][1] += f.v * rho[c];
            }
        }

        // Φ = Φ₂/(1 − Φ₃/Φ₂). With no dipoles there to speak of, it is Φ₂.
        let mut phi = Dual::<2>::constant(sums[0].v);
        phi.d = [1.0, 0.0];
        if sums[0].v != 0.0 {
            let q = sums[1].v / sums[0].v;
            let s = 1.0 / (1.0 - q);
            phi.v = sums[0].v * s;
            phi.d = [(1.0 - 2.0 * q) * s * s, s * s];
            let bend = 2.0 * s * s * s / sums[0].v;
            phi.h = [[q * q * bend, -q * bend], [-q * bend, bend]];
        }
        out.add(DIPOLES, &phi);
        for (k, at) in DIPOLES.into_iter().enumerate() {
            let f = phi.d[k];
            let sum = &sums[k];
            out.y_t[at] = sum.d[1] + sum.d[0] * out.y_t[3];
            out.phi.h[3][3] += f * sum.h[0][0];
            out.yt[3] += f * sum.h[0][1];
            for i in 0..n {
                let own = &by_n[i][k];
                out.y_n[i][at] = own.v + sum.d[0] * out.y_n[i][3];
                out.y_nt[i][at] = own.d[1] + sum.d[0] * out.y_nt[i][3];
                out.ny[i][3] += f * own.d[0];
                for j in 0..n {
                    out.nn[i * n + j] += f * by_nn[i * n + j][k];
                }
            }
        }
    }
}

impl Pair {
    fn integral(&self, t: f64, packing: Dual<1>) -> Dual<1> {
        let hot = self.energy / t;
        packing.polynomial(&std::array::from_fn::<f64, 5, _>(|k| {
            self.powers[k] + hot * self.hot[k]
        }))
    }
}

/// The constants of the two integrals (Gross and Vrabec 2006, table 1).
const A: [[f64; 3]; 5] = [
    [0.304_350_380_64, 0.953_464_059_73, -1.161_008_027_73],
    [-0.135_858_777_07, -1.839_638_319_20, 4.525_860_673_20],
    [1.449_332_851_54, 2.013_118_011_80, 0.975_122_238_53],
    [0.355_697_692_52, -7.372_495_766_67, -12.281_037_771_3],
    [-2.065_330_845_41, 8.237_413_453_33, 5.939_757_474_20],
];
const B: [[f64; 3]; 5] = [
    [0.218_793_856_27, -0.587_316_411_93, 3.486_957_558_00],
    [-1.189_643_073_57, 1.248_913_170_47, -14.915_973_934_7],
    [1.162_688_856_92, -0.508_527_973_92, 15.372_021_860_0],
    [0.0; 3],
    [0.0; 3],
];
const C: [[f64; 3]; 4] = [
    [-0.064_677_352_52, -0.952_087_583_51, -0.626_097_923_33],
    [0.197_588_183_47, 2.992_425_752_22, 1.292_468_581_89],
    [-0.808_756_194_58, -2.380_263_564_89, 1.654_278_309_00],
    [0.690_284_904_92, -0.270_126_097_86, -3.439_674_363_78],
];
