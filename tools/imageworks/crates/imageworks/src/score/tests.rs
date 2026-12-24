//! The metric written out plainly in 64 bits, every map of every scale, to hold the fast one against.
use super::*;

struct Plain {
    planes: [Vec<f64>; 3],
    w: usize,
    h: usize,
}

impl Plain {
    fn new(rgb: &[u8], w: usize, h: usize) -> Self {
        let linear = |v: u8| {
            let v = f64::from(v) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let planes =
            std::array::from_fn(|c| rgb.iter().skip(c).step_by(3).map(|&v| linear(v)).collect());
        Self { planes, w, h }
    }
    fn halve(&self) -> Self {
        let (w, h) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let planes = self.planes.each_ref().map(|p| {
            let at = |x: usize, y: usize| p[y.min(self.h - 1) * self.w + x.min(self.w - 1)];
            (0..w * h)
                .map(|i| (2 * (i % w), 2 * (i / w)))
                .map(|(x, y)| (at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1)) / 4.)
                .collect()
        });
        Self { planes, w, h }
    }
    fn colour(&self) -> [Vec<f64>; 3] {
        const BIAS: f64 = 0.003_793_073_4;
        let mut out = [(); 3].map(|()| Vec::new());
        for i in 0..self.w * self.h {
            let [r, g, b] = self.planes.each_ref().map(|p| p[i]);
            let cone = |k: [f64; 3]| (k[0] * r + k[1] * g + k[2] * b + BIAS).cbrt() - BIAS.cbrt();
            let long = cone([0.3, 0.622, 0.078]);
            let medium = cone([0.23, 0.692, 0.078]);
            let short = cone([0.243_422_69, 0.204_767_45, 0.551_809_86]);
            let y = (long + medium) / 2.;
            out[0].push((long - medium) / 2. * 14. + 0.42);
            out[1].push(y + 0.01);
            out[2].push(short - y + 0.55);
        }
        out
    }
}

fn blur(p: &[f64], w: usize, h: usize) -> Vec<f64> {
    let pass = |p: &[f64], step: (usize, usize)| -> Vec<f64> {
        (0..w * h)
            .map(|i| {
                (0..RING)
                    .filter_map(|k| {
                        let x = (i % w + k * step.0).checked_sub(REACH * step.0)?;
                        let y = (i / w + k * step.1).checked_sub(REACH * step.1)?;
                        let tap = f64::from(TAPS[k.abs_diff(REACH)]);
                        (x < w && y < h).then(|| tap * p[y * w + x])
                    })
                    .sum()
            })
            .collect()
    };
    pass(&pass(p, (1, 0)), (0, 1))
}

fn plain(a: &[u8], b: &[u8], w: usize, h: usize) -> f64 {
    let (mut a, mut b) = (Plain::new(a, w, h), Plain::new(b, w, h));
    let mut scales: Vec<[[f64; 6]; 3]> = Vec::new();
    for scale in 0..SCALES {
        if a.w < 8 || a.h < 8 {
            break;
        }
        if scale > 0 {
            (a, b) = (a.halve(), b.halve());
        }
        let (w, h) = (a.w, a.h);
        let (one, two) = (a.colour(), b.colour());
        scales.push(std::array::from_fn(|c| {
            let (a, b) = (&one[c], &two[c]);
            let mean = |f: &dyn Fn(f64, f64) -> f64| {
                let product: Vec<f64> = a.iter().zip(b).map(|(&a, &b)| f(a, b)).collect();
                blur(&product, w, h)
            };
            let (ma, mb) = (mean(&|a, _| a), mean(&|_, b| b));
            let (aa, bb, ab) = (
                mean(&|a, _| a * a),
                mean(&|_, b| b * b),
                mean(&|a, b| a * b),
            );
            let mut sums = [0.; 6];
            for i in 0..w * h {
                let similar = (1. - (ma[i] - mb[i]).powi(2))
                    * (2. * (ab[i] - ma[i] * mb[i]) + 0.0009)
                    / (aa[i] - ma[i].powi(2) + bb[i] - mb[i].powi(2) + 0.0009);
                let edge = (1. + (b[i] - mb[i]).abs()) / (1. + (a[i] - ma[i]).abs()) - 1.;
                let maps = [(1. - similar).max(0.), edge.max(0.), (-edge).max(0.)];
                for (m, v) in maps.into_iter().enumerate() {
                    sums[m] += v / (w * h) as f64;
                    sums[m + 3] += v.powi(4) / (w * h) as f64;
                }
            }
            for v in &mut sums[3..] {
                *v = v.powf(0.25);
            }
            sums
        }));
    }
    let errors = (0..3).flat_map(|c| scales.iter().flat_map(move |s| s[c]));
    curve(WEIGHTS.iter().zip(errors).map(|(w, e)| w * e).sum())
}

/// A smooth picture with some texture and one hard edge.
fn picture(w: usize, h: usize) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let wave = (x as f64 / 9.).sin() * (y as f64 / 7.).cos() * 60.;
            let grain = (i * 7919 % 31) as f64 * f64::from(u8::from(x > w / 2));
            let v = 110. + wave + grain;
            [v, v * 0.8 + (x * 40 / w) as f64, 200. - v / 2.].map(|v| v as u8)
        })
        .collect()
}

fn damage(rgb: &[u8], by: i32) -> Vec<u8> {
    let noise = |i: usize| (i * 2_654_435_761 % 65_537) as i32 % (2 * by + 1) - by;
    rgb.iter()
        .enumerate()
        .map(|(i, &v)| (i32::from(v) + noise(i)).clamp(0, 255) as u8)
        .collect()
}

#[test]
fn as_plain() {
    let mut worst: f64 = 0.;
    for (w, h) in [(8, 8), (9, 31), (64, 64), (15, 200), (257, 131), (400, 300)] {
        let a = picture(w, h);
        for by in [1, 3, 10, 40, 120] {
            let b = damage(&a, by);
            let fast = Original::new(&a, w, h).score(&b);
            let slow = plain(&a, &b, w, h);
            worst = worst.max((fast - slow).abs());
        }
    }
    // Measured: 0.0018.
    assert!(worst < 0.01, "{worst}");
}
