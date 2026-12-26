//! A second look at the subject's edges, at the photo's own size.
//!
//! What is thin in a large photo, a spoke or a strand of hair, is gone from the 1024 × 1024 pixels the network sees of
//! it. So the network looks again at pieces of the photo that are not made smaller. A piece alone can mistake what the
//! subject is, so the first look, at the whole photo, guides what is kept: near an edge it found, all the pieces say;
//! further out, only what hangs together with the subject it was sure of, as a spoke it missed does with its wheel.
use crate::refine::{blur, line};
use crate::resize;
use fast_image_resize::PixelType;
use rayon::prelude::*;

/// Side of the network's picture and, in the photo's pixels, of a piece.
pub const PIECE: usize = 1024;
/// The most from one piece to the next, so that they overlap by a quarter or more.
const STEP: usize = 768;
/// How far from an edge of the first mask the pieces are believed whatever they say, in the first look's pixels.
const REACH: usize = 16;
/// Side of the squares in which a thing is followed, in the photo's pixels: gaps narrower than this don't part it.
const LINK: usize = 4;

/// A part of the photo: its left and top, its width and height.
pub type Place = [usize; 4];

pub struct Pieces {
    width: usize,
    height: usize,
    whole: Vec<f32>,
    sum: Vec<f32>,
    weight: Vec<f32>,
}

/// The mask after a closer look, and how unsure the network is around each of its pixels, 0 to 1.
pub struct Close {
    width: usize,
    height: usize,
    mask: Vec<f32>,
    unsure: Vec<f32>,
}

impl Pieces {
    /// Look closer at the edges of `whole`, the first look's mask, [`PIECE`] on a side, of a `width` × `height` photo.
    pub fn new(whole: Vec<f32>, width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            whole,
            sum: vec![0.; width * height],
            weight: vec![0.; width * height],
        }
    }

    /// The pieces with an edge in them: evenly spread, none beyond the photo's rim.
    pub fn places(&self) -> Vec<Place> {
        let starts = |n: usize| {
            let (room, side) = (n.saturating_sub(PIECE), n.min(PIECE));
            let steps = room.div_ceil(STEP);
            (0..=steps).map(move |i| ((i * room).checked_div(steps).unwrap_or(0), side))
        };
        let edge = |&[x, y, w, h]: &Place| {
            let seen =
                |from: usize, to: usize, n: usize| from * PIECE / n..(to * PIECE).div_ceil(n);
            let columns = seen(x, x + w, self.width);
            let inside = seen(y, y + h, self.height)
                .flat_map(|row| &self.whole[row * PIECE..][columns.clone()]);
            let (least, most) = inside.fold((1f32, 0f32), |(a, b), &m| (a.min(m), b.max(m)));
            most > 0.1 && least < 0.9
        };
        starts(self.height)
            .flat_map(|(y, h)| starts(self.width).map(move |(x, w)| [x, y, w, h]))
            .filter(edge)
            .collect()
    }

    /// Take in the mask of a piece, [`PIECE`] on a side. It counts for less towards its rim, where it saw less around.
    pub fn add(&mut self, [x, y, w, h]: Place, mask: &[f32]) {
        let ramp = |i: usize, n: usize| ((i.min(n - 1 - i) as f32 + 0.5) / (n as f32 / 4.)).min(1.);
        for row in 0..h {
            let at = (y + row) * self.width + x;
            let sums = self.sum[at..].iter_mut().zip(&mut self.weight[at..]);
            let mask = line(mask, (PIECE, PIECE), row, (w, h));
            for (column, (m, (sum, weight))) in mask.iter().zip(sums).enumerate() {
                let u = ramp(row, h) * ramp(column, w);
                *sum += u * m;
                *weight += u;
            }
        }
    }

    pub fn finish(self) -> Close {
        let (width, height, whole) = (self.width, self.height, self.whole);
        let wide = |plane: &[f32], y| line(plane, (PIECE, PIECE), y, (width, height));
        let mut seen = self.sum;
        seen.par_chunks_mut(width)
            .zip(self.weight.par_chunks(width))
            .enumerate()
            .for_each(|(y, (seen, weight))| {
                for ((m, weight), first) in seen.iter_mut().zip(weight).zip(wide(&whole, y)) {
                    *m = if *weight > 0. { *m / weight } else { first };
                }
            });
        let mut near = whole.clone();
        blur(&mut near, PIECE, PIECE, REACH);
        for u in &mut near {
            // Nothing where all around agrees, everything where a fortieth of it doesn't.
            *u = ((4. * *u * (1. - *u) - 0.02) / 0.08).clamp(0., 1.);
        }
        let joined = joined(&seen, width, |y| wide(&whole, y));
        let mut unsure = self.weight;
        seen.par_chunks_mut(width)
            .zip(unsure.par_chunks_mut(width))
            .enumerate()
            .for_each(|(y, (mask, unsure))| {
                let joined = &joined[y / LINK * width.div_ceil(LINK)..];
                let guide = wide(&whole, y).into_iter().zip(wide(&near, y));
                for (x, (m, (first, near))) in mask.iter_mut().zip(guide).enumerate() {
                    let believed = first + (*m - first) * near;
                    let kept = if first < 0.5 && joined[x / LINK] {
                        m.max(believed)
                    } else {
                        believed
                    };
                    // The last 2% at each end is doubt, not see-through subject.
                    *m = ((kept - 0.02) / 0.96).clamp(0., 1.);
                    unsure[x] = *m * (1. - *m);
                }
            });
        blur(&mut unsure, width, height, 4);
        for u in &mut unsure {
            *u = (6. * *u).min(1.);
        }
        Close {
            width,
            height,
            mask: seen,
            unsure,
        }
    }
}

/// Which squares of [`LINK`] pixels hold something of `mask` that hangs together with what `first`, row by row, is
/// sure is subject.
fn joined(mask: &[f32], width: usize, first: impl Fn(usize) -> Vec<f32>) -> Vec<bool> {
    let (w, h) = (width.div_ceil(LINK), (mask.len() / width).div_ceil(LINK));
    let (mut some, mut joined) = (vec![false; w * h], vec![false; w * h]);
    for (y, row) in mask.chunks(width).enumerate() {
        for (x, (m, first)) in row.iter().zip(first(y)).enumerate() {
            let at = y / LINK * w + x / LINK;
            some[at] |= *m > 0.1;
            joined[at] |= first > 0.5;
        }
    }
    let mut from: Vec<usize> = (0..w * h).filter(|&at| joined[at] && some[at]).collect();
    while let Some(at) = from.pop() {
        let (x, y) = (at % w, at / w);
        for y in y.saturating_sub(1)..(y + 2).min(h) {
            for x in x.saturating_sub(1)..(x + 2).min(w) {
                let next = y * w + x;
                if some[next] && !joined[next] {
                    joined[next] = true;
                    from.push(next);
                }
            }
        }
    }
    joined
}

impl Close {
    pub fn longest(&self) -> usize {
        self.width.max(self.height)
    }

    /// The mask averaged to a square of [`PIECE`].
    pub fn small(&self) -> Vec<f32> {
        let sample = |v: &f32| v.to_ne_bytes();
        let bytes: Vec<u8> = self.mask.iter().flat_map(sample).collect();
        let size = (self.width, self.height);
        let small = resize(&bytes, PixelType::F32, size, (PIECE, PIECE));
        let sample = |v: &[u8; 4]| f32::from_ne_bytes(*v);
        small.as_chunks::<4>().0.iter().map(sample).collect()
    }

    /// Row `y` of a `width` × `height` picture: the mask, and how unsure it is.
    pub fn row(&self, y: usize, size: (usize, usize)) -> Vec<(f32, f32)> {
        let read = |plane| line(plane, (self.width, self.height), y, size);
        read(&self.mask)
            .into_iter()
            .zip(read(&self.unsure))
            .collect()
    }
}
