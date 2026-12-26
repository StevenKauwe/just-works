//! A second look at the subject's edges, closer up.
//!
//! What is thin in a large photo, a spoke or a strand of hair, is gone from the 1024 × 1024 pixels the network sees of
//! it. So the photo is squeezed to twice that side, and the network sees it again in overlapping pieces of 1024 × 1024.
//! A piece alone can mistake what the subject is, so what the first look, at the whole photo, was sure of stands: the
//! pieces only say what is near its edges.
use crate::Size;
use crate::refine::{blur, stretch};

/// Side of the picture the pieces are cut from.
pub const SIDE: usize = Size::Fine.side();
/// Side of a piece, and how far from one to the next: every place but the picture's rim is seen by two or four.
pub const PIECE: usize = Size::Full.side();
const STEP: usize = PIECE / 2;
/// How far from an edge of the first mask the pieces are believed, in the first look's pixels.
const REACH: usize = 16;

pub struct Pieces {
    whole: Vec<f32>,
    /// How far the pieces are believed at each pixel, 0 to 1.
    near: Vec<f32>,
    sum: Vec<f32>,
    weight: Vec<f32>,
}

impl Pieces {
    /// Look closer at the edges of `whole`, the first look's mask, [`PIECE`] on a side.
    pub fn new(whole: &[f32]) -> Self {
        let mut near = whole.to_vec();
        blur(&mut near, PIECE, PIECE, REACH);
        for u in &mut near {
            // Nothing where all around agrees, everything where a fortieth of it doesn't.
            *u = ((4. * *u * (1. - *u) - 0.02) / 0.08).clamp(0., 1.);
        }
        Self {
            whole: stretch(whole, PIECE, SIDE, SIDE),
            near: stretch(&near, PIECE, SIDE, SIDE),
            sum: vec![0.; SIDE * SIDE],
            weight: vec![0.; SIDE * SIDE],
        }
    }

    /// The left and top of each piece with an edge in it.
    pub fn places(&self) -> Vec<(usize, usize)> {
        let steps = || (0..=SIDE - PIECE).step_by(STEP);
        let edge = |&(x, y): &(usize, usize)| {
            (y..y + PIECE).any(|y| self.near[y * SIDE + x..][..PIECE].iter().any(|&n| n > 0.))
        };
        steps()
            .flat_map(|y| steps().map(move |x| (x, y)))
            .filter(edge)
            .collect()
    }

    /// Take in the mask of the piece at `x`, `y`. It counts for less towards its rim, where it saw less around.
    pub fn add(&mut self, (x, y): (usize, usize), mask: &[f32]) {
        let ramp = |i: usize| ((i.min(PIECE - 1 - i) as f32 + 0.5) / STEP as f32).min(1.);
        for (row, mask) in mask.as_chunks::<PIECE>().0.iter().enumerate() {
            let at = (y + row) * SIDE + x;
            let sums = self.sum[at..].iter_mut().zip(&mut self.weight[at..]);
            for (column, (m, (sum, weight))) in mask.iter().zip(sums).enumerate() {
                let w = ramp(row) * ramp(column);
                *sum += w * m;
                *weight += w;
            }
        }
    }

    /// The mask, [`SIDE`] on a side.
    pub fn finish(self) -> Vec<f32> {
        let seen = self.sum.iter().zip(&self.weight).zip(&self.near);
        let mut mask = self.whole;
        for (m, ((sum, weight), near)) in mask.iter_mut().zip(seen) {
            if *near > 0. {
                *m += (sum / weight - *m) * near;
            }
        }
        mask
    }
}
