//! Synthetic songs with known timing, for tests and the example film: a click on every beat (the bar's first
//! one accented by a low thump) over a part-by-part sound, so the beats, bars and sections are known exactly.

use std::f64::consts::TAU;

use crate::RATE;

/// How a part sounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// A quiet A-minor pad.
    A,
    /// A louder D-major pad with hiss.
    B,
}

impl Part {
    fn pad(self) -> (&'static [f64], f64, f64) {
        match self {
            Part::A => (&[220.0, 261.63, 329.63], 0.05, 0.0),
            Part::B => (&[293.66, 369.99, 440.0, 587.33], 0.12, 0.06),
        }
    }
}

/// Mono samples at [`RATE`]: `parts` back to back, `part_seconds` each, beats every `60 / bpm` s from `offset`, in
/// 4/4. `seed` varies the background noise.
pub fn song(bpm: f64, parts: &[Part], part_seconds: f64, offset: f64, seed: u64) -> Vec<f32> {
    let rate = f64::from(RATE);
    let n = (parts.len() as f64 * part_seconds * rate) as usize;
    let period = 60.0 / bpm;
    let mut noise = Lcg(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / rate;
        let part = parts[((t / part_seconds) as usize).min(parts.len() - 1)];
        let (notes, pad, hiss) = part.pad();
        let mut v: f64 =
            notes.iter().map(|f| (TAU * f * t).sin()).sum::<f64>() * pad / notes.len() as f64 * 2.0;
        v += (hiss + 0.003) * noise.next();
        if t >= offset {
            let k = ((t - offset) / period).floor();
            let dt = t - offset - k * period;
            let downbeat = (k as i64) % 4 == 0;
            // a bright click on every beat
            v += (if downbeat { 0.45 } else { 0.3 })
                * (-dt / 0.008).exp()
                * (TAU * 2500.0 * dt).sin();
            if downbeat {
                // and a kick under the bar's first
                v += 0.6 * (-dt / 0.06).exp() * (TAU * 60.0 * dt).sin();
            }
        }
        out.push(v.clamp(-1.0, 1.0) as f32);
    }
    out
}

/// A tiny deterministic noise source, uniform in -1..1.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    }
}
