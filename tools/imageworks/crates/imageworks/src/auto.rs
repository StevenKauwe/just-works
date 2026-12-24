//! The search for a quality that looks just close enough to the original.
use crate::score::Original;
use crate::{Judged, jpeg, webp};

#[cfg(test)]
mod tests;

/// A picture an encoder can code at any quality, and show as a decoder would without writing the file.
pub(crate) trait Codec {
    type Coded;
    /// The quality an average photo needs for each score, as (score, quality) pairs from 0 to 100.
    const USUAL: &[(f64, f64)];
    fn code(&self, quality: u8) -> Self::Coded;
    fn decoded(&self, coded: &mut Self::Coded) -> Vec<u8>;
}

impl Codec for jpeg::Picture<'_> {
    type Coded = jpeg::Coded;
    const USUAL: &[(f64, f64)] = &[
        (0., 11.),
        (30., 21.),
        (40., 26.),
        (50., 33.),
        (60., 46.),
        (70., 67.),
        (80., 84.),
        (85., 91.),
        (90., 96.),
        (100., 100.),
    ];
    fn code(&self, quality: u8) -> Self::Coded {
        self.code(quality)
    }
    fn decoded(&self, coded: &mut Self::Coded) -> Vec<u8> {
        self.decoded(coded)
    }
}

impl<'a> Codec for &'a webp::Picture<'_> {
    type Coded = crate::vp8::encode::Coding<'a>;
    const USUAL: &[(f64, f64)] = &[
        (0., 1.),
        (30., 12.),
        (40., 16.),
        (50., 23.),
        (60., 43.),
        (70., 68.),
        (80., 84.),
        (85., 91.),
        (90., 100.),
        (100., 100.),
    ];
    fn code(&self, quality: u8) -> Self::Coded {
        webp::Picture::code(self, quality, true)
    }
    fn decoded(&self, coded: &mut Self::Coded) -> Vec<u8> {
        webp::Picture::decoded(self, coded)
    }
}

/// Tries after which the search halves what is left instead of trusting the curve.
const TRUSTED: usize = 5;

/// The qualities to climb through on a calm picture. Under 20 they are closer together: there JPEG's coarse steps
/// for a block's mean hit or miss a flat colour by luck.
const CLIMB: [u8; 16] = [1, 2, 3, 5, 6, 8, 10, 12, 20, 30, 45, 60, 70, 80, 90, 100];

/// Code at a quality whose score against `original` reaches `target`, while the quality below it misses. If nothing
/// tried reaches it, the answer is 100, and says so.
///
/// On most pictures the score rises with quality, which makes that the lowest quality that will do. Faint grain on a
/// flat colour is the exception: a low quality smooths it away, which looks closer than the clumsy copy a middling
/// one makes. So a calm picture is climbed from the bottom to the first quality on the way that reaches the target.
pub(crate) fn search<C: Codec>(
    codec: &C,
    original: &Original,
    target: f64,
) -> (C::Coded, u8, Judged) {
    let usual = |score: f64| {
        let score = score.clamp(0., 100.);
        let i = C::USUAL.iter().position(|p| score <= p.0).unwrap().max(1);
        let ((a, x), (b, y)) = (C::USUAL[i - 1], C::USUAL[i]);
        x + (y - x) * (score - a) / (b - a)
    };
    // The best known miss as (quality, score), and the best known hit.
    let mut low: Option<(u8, f64)> = None;
    let mut high: Option<(C::Coded, u8, f64)> = None;
    let calm = original.calm();
    for tried in 0.. {
        // How much more quality than usual this picture needs, as the known scores show it.
        let over = |(q, score): (u8, f64)| f64::from(q) - usual(score);
        let top = high.as_ref().map(|h| (h.1, h.2));
        let bottom = low.map_or(0, |l| l.0);
        let reach = if tried > 2 {
            f64::from(1 << tried.min(7)) / 2.
        } else {
            0.
        };
        let guess = match (low, top) {
            (_, None) if calm => f64::from(*CLIMB.iter().find(|&&q| q > bottom).unwrap()),
            (Some(l), Some(h)) if tried < TRUSTED => {
                let part = (target - l.1) / (h.1 - l.1);
                usual(target) + over(l) + part * (over(h) - over(l))
            }
            (Some(_), Some(h)) => f64::from(bottom + h.0) / 2.,
            // With nothing on the other side yet, step further each time.
            (Some(known), None) => usual(target) + over(known) + reach,
            (None, Some(known)) => usual(target) + over(known) - reach,
            (None, None) => usual(target),
        };
        let most = top.map_or(100, |h| h.0 - 1);
        let next = guess.round().clamp(f64::from(bottom + 1), f64::from(most)) as u8;
        let mut coded = codec.code(next);
        let score = original.score(&codec.decoded(&mut coded));
        if score >= target {
            high = Some((coded, next, score));
        } else if next == 100 {
            return (coded, 100, Judged { target, score });
        } else {
            low = Some((next, score));
        }
        let bottom = low.map_or(0, |l| l.0);
        if let Some((coded, quality, score)) = high.take_if(|h| h.1 == bottom + 1) {
            return (coded, quality, Judged { target, score });
        }
    }
    unreachable!("every try leaves fewer qualities between the miss and the hit")
}
