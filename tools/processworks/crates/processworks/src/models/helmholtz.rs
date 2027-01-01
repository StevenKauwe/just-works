//! From a residual Helmholtz energy to [`Props`]: the same few lines for every model written as `A(T, V, n)`
//! (Michelsen and Mollerup, *Thermodynamic Models*, chapter 2).

use super::{Props, Want};
use crate::R;

/// The derivatives of `F = Aʳ/(RT)` for one mole at `t` and `v`. `A` is measured against the ideal gas at the same
/// temperature, volume and amounts.
#[derive(Debug, Clone, Default)]
pub struct Derivatives {
    /// `∂F/∂V`, `∂²F/∂V²`, `∂²F/∂T∂V`
    pub v: f64,
    pub vv: f64,
    pub tv: f64,
    /// `∂F/∂nᵢ`, `∂²F/∂nᵢ∂V`, `∂²F/∂nᵢ∂T`
    pub n: Vec<f64>,
    pub nv: Vec<f64>,
    pub nt: Vec<f64>,
    /// `∂²F/∂nᵢ∂nⱼ`, row by row.
    pub nn: Vec<f64>,
}

impl Derivatives {
    /// Pressure and its derivative by volume.
    pub fn pressure(&self, t: f64, v: f64) -> (f64, f64) {
        (
            R * t * (1.0 / v - self.v),
            -R * t * (self.vv + 1.0 / (v * v)),
        )
    }

    /// Fill everything in `out` but the volume and the root, at the pressure `p` that `v` solves.
    pub fn fill(&self, t: f64, p: f64, v: f64, want: Want, out: &mut Props) {
        let rt = R * t;
        let ln_z = (p * v / rt).ln();
        out.ln_phi.clear();
        out.ln_phi.extend(self.n.iter().map(|f| f - ln_z));
        if want < Want::Slopes {
            return;
        }
        let p_v = self.pressure(t, v).1;
        let p_t = p / t - rt * self.tv;
        // Partial molar volumes: −(∂p/∂nᵢ)/(∂p/∂V).
        let p_n = |i: usize| rt * (1.0 / v - self.nv[i]);
        out.dt.clear();
        out.dp.clear();
        for i in 0..self.n.len() {
            let partial = -p_n(i) / p_v;
            out.dt.push(self.nt[i] + 1.0 / t - partial * p_t / rt);
            out.dp.push(partial / rt - 1.0 / p);
        }
        if want < Want::Hessian {
            return;
        }
        let n = self.n.len();
        out.dn.clear();
        for i in 0..n {
            for j in 0..n {
                out.dn
                    .push(self.nn[i * n + j] + 1.0 + p_n(i) * p_n(j) / (rt * p_v));
            }
        }
    }
}
