//! A strip held at one end and pushed at the other, bending by any amount.
//!
//! Its shape follows one equation (the elastica): how sharply it curves at a place is the push's turning force there
//! over the strip's stiffness. Walking in from the free end, the turning force is known from the part already walked;
//! so the angle of the free end fixes the whole shape, and the right one is that which leaves the held end straight.

/// Places along the strip at which it is worked out.
const PLACES: usize = 400;

pub struct Strip {
    length: f64,
    /// From the held end to the free one: stiffness against bending (N mm²), and half the thickness.
    stiff: Vec<f64>,
    half: Vec<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct Curve {
    /// How far the free end moves sideways.
    pub sideways: f64,
    /// How far it is drawn back.
    #[cfg_attr(not(test), expect(dead_code))]
    pub back: f64,
    /// The most its surface is stretched.
    pub strain: f64,
}

impl Strip {
    /// A strip whose width and thickness go evenly from those at the held end to those at the free one.
    pub fn new(length: f64, width: [f64; 2], thickness: [f64; 2], young: f64) -> Strip {
        let along = |v: [f64; 2], i: usize| v[0] + (v[1] - v[0]) * i as f64 / PLACES as f64;
        Strip {
            length,
            stiff: (0..=PLACES)
                .map(|i| young * along(width, i) * along(thickness, i).powi(3) / 12.0)
                .collect(),
            half: (0..=PLACES).map(|i| along(thickness, i) / 2.0).collect(),
        }
    }

    /// The shape whose free end is at `angle` under `force`, and the angle this gives the held end.
    fn walk(&self, force: f64, angle: f64) -> (f64, Curve) {
        let step = self.length / PLACES as f64;
        let (mut now, mut x, mut y, mut strain) = (angle, 0.0, 0.0, 0.0f64);
        for i in (0..PLACES).rev() {
            let bend = force * x / self.stiff[i + 1];
            let middle = now - 0.5 * step * bend;
            let bend =
                force * (x + 0.5 * step * now.cos()) / (0.5 * (self.stiff[i] + self.stiff[i + 1]));
            x += step * middle.cos();
            y += step * middle.sin();
            now -= step * bend;
            strain = strain.max(force * x / self.stiff[i] * self.half[i]);
        }
        (
            now,
            Curve {
                sideways: y,
                back: self.length - x,
                strain,
            },
        )
    }

    /// The shape under a sideways force on the free end.
    pub fn under(&self, force: f64) -> Curve {
        let angle = root(0.0, std::f64::consts::FRAC_PI_2, |angle| {
            self.walk(force, angle).0
        });
        self.walk(force, angle).1
    }

    /// The force that moves the free end sideways so far, and the shape, or `None` when it can't reach.
    pub fn moved(&self, sideways: f64) -> Option<(f64, Curve)> {
        if sideways >= self.length * 0.9 {
            return None;
        }
        let mut high = self.stiff[0] / self.length.powi(2);
        while self.under(high).sideways < sideways {
            high *= 2.0;
        }
        let force = root(0.0, high, |force| self.under(force).sideways - sideways);
        Some((force, self.under(force)))
    }
}

/// Where a rising function crosses zero between two places: by drawing a line between them again and again, with the
/// end that stays put twice counted half (the "Illinois" rule), which takes some ten tries.
fn root(mut low: f64, mut high: f64, f: impl Fn(f64) -> f64) -> f64 {
    let (mut under, mut over) = (f(low), f(high));
    let wide = high - low;
    let mut last = 0;
    for _ in 0..100 {
        if under >= 0.0 {
            return low;
        }
        if over <= 0.0 || high - low <= 1e-12 * wide {
            return high;
        }
        let middle = low - under * (high - low) / (over - under);
        let value = f(middle);
        if value.abs() <= 1e-13 * wide || value == 0.0 {
            return middle;
        }
        if value < 0.0 {
            (low, under) = (middle, value);
            if last == -1 {
                over /= 2.0;
            }
            last = -1;
        } else {
            (high, over) = (middle, value);
            if last == 1 {
                under /= 2.0;
            }
            last = 1;
        }
    }
    0.5 * (low + high)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a strip bends under four loads, from the published table (Mattiasson 1981).
    #[test]
    fn it_bends_as_the_elastica_table_says() {
        let strip = Strip::new(100.0, [4.0; 2], [4.0; 2], 100.0);
        for (load, sideways, back) in [
            (1.0, 0.30172, 0.05643),
            (2.0, 0.49346, 0.16064),
            (5.0, 0.71379, 0.38763),
            (10.0, 0.81061, 0.55500),
        ] {
            let force = load * strip.stiff[0] / 1e4;
            let c = strip.under(force);
            assert!(
                (c.sideways / 100.0 - sideways).abs() < 2e-5,
                "{load}: {c:?}"
            );
            assert!((c.back / 100.0 - back).abs() < 2e-5, "{load}: {c:?}");
            let (again, _) = strip.moved(c.sideways).unwrap();
            assert!((again / force - 1.0).abs() < 1e-6);
        }
    }

    /// A little bent, a strip that thins to half at its end is worth 1.63 of an even one (from the integral), and an
    /// even one follows the beam formula.
    #[test]
    fn a_thinning_strip_bends_as_its_integral_says() {
        let force = 1e-4;
        let even = Strip::new(20.0, [5.0; 2], [2.0; 2], 2000.0).under(force);
        let stiff = 2000.0 * 5.0 * 8.0 / 12.0;
        assert!((even.sideways / (force * 8000.0 / (3.0 * stiff)) - 1.0).abs() < 1e-4);
        assert!((even.strain / (force * 20.0 / stiff) - 1.0).abs() < 1e-4);
        let thin = Strip::new(20.0, [5.0; 2], [2.0, 1.0], 2000.0).under(force);
        // Three times the integral of s² / (1 - (1 - s) / 2)³ for s from 0 to 1: 24 (ln 2 - 5/8).
        let more = 24.0 * (2f64.ln() - 0.625);
        assert!(
            (thin.sideways / even.sideways / more - 1.0).abs() < 1e-3,
            "{}",
            thin.sideways / even.sideways
        );
    }
}
