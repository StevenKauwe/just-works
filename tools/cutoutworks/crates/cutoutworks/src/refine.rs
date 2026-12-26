//! From the network's small mask to a mask and clean colours at the picture's own size.
//!
//! The network sees 1024 × 1024 pixels at a time, so its mask knows where the subject is but not where each hair runs.
//! Around an edge the full picture's own pixels say more: with the subject's colour near by and the background's, how
//! far a pixel lies from one to the other is how much of it is subject. That holds only where the two are plain and
//! clearly apart, so it is trusted as far as they are, and elsewhere the network's mask stands.
//!
//! A pixel on the edge also holds some of the old background's colour, which would show as a halo on a new one. The
//! subject's own colour there is estimated from the subject's and the background's colours around it (the blur-fusion
//! estimate of Forte and Pitié, "Approximate Fast Foreground Colour Estimation", 2021).
use crate::resize;
use fast_image_resize::PixelType;
use rayon::prelude::*;

/// The longest side the filters work at; their results are read between cells for a larger picture.
const GRID: usize = 1024;
/// How wide a band around the mask's edges is looked at again, as a part of the grid's longest side: eight of the
/// network's pixels at 1024, four at 512.
const BAND: f32 = 1. / 128.;
/// How far around a pixel to look for what is surely subject and surely background, as a part of the same.
const NEAR: f32 = 24. / 1024.;
/// And how far to look, at a fiftieth of the weight, for a strand with nothing sure beside it: a hair is the colour of
/// the head it grows from.
const FAR: f32 = 160. / 1024.;

/// What the full picture's pixels need, at one cell of the grid.
type Cell = [f32; 15];
// Where in a cell: the network's own mask, how close an edge of it is, the colours of what is surely subject and
// surely background near by, how much those vary, and the colours to clean an edge pixel with.
const MASK: usize = 0;
const EDGE: usize = 1;
const SPREAD: usize = 2;
const SURE: usize = 3;
const SURE_NOT: usize = 6;
const SUBJECT: usize = 9;
const BEHIND: usize = 12;

pub struct Grid {
    width: usize,
    height: usize,
    cells: Vec<Cell>,
}

impl Grid {
    /// Fit the filters to `rgb` and the network's `mask` (a square of `side`, 0 to 1).
    pub fn new(rgb: &[u8], width: usize, height: usize, mask: &[f32], side: usize) -> Self {
        let longest = width.max(height);
        let fit = |n: usize| {
            if longest <= GRID {
                n
            } else {
                (n * GRID).div_ceil(longest)
            }
        };
        let (w, h) = (fit(width), fit(height));
        let small = resize(rgb, PixelType::U8x3, (width, height), (w, h));
        let colour: [Vec<f32>; 3] = std::array::from_fn(|c| {
            small[c..]
                .iter()
                .step_by(3)
                .map(|&v| v as f32 / 255.)
                .collect()
        });
        let mask: Vec<f32> = (0..h)
            .flat_map(|y| line(mask, (side, side), y, (w, h)))
            .collect();
        let reach = |part: f32| ((w.max(h) as f32 * part).round() as usize).max(1);

        let mut around = mask.clone();
        blur(&mut around, w, h, reach(BAND));
        let mut cells = vec![[0.; 15]; w * h];
        for (cell, (mask, u)) in cells.iter_mut().zip(mask.iter().zip(&around)) {
            cell[MASK] = *mask;
            cell[EDGE] = ((4. * u * (1. - u) - 0.05) / 0.3).clamp(0., 1.);
        }
        let sure = |a: f32| ((a - 0.8) / 0.15).clamp(0., 1.);
        for (at, weight) in [
            (SURE, mask.iter().map(|&a| sure(a)).collect::<Vec<f32>>()),
            (SURE_NOT, mask.iter().map(|&a| sure(1. - a)).collect()),
        ] {
            let (average, spread) = plainness(&colour, &weight, w, h, [reach(NEAR), reach(FAR)]);
            for (i, cell) in cells.iter_mut().enumerate() {
                for c in 0..3 {
                    cell[at + c] = average[c][i];
                }
                cell[SPREAD] += spread[i];
            }
        }
        let alpha: Vec<f32> = cells
            .iter()
            .enumerate()
            .map(|(i, cell)| alpha(cell, [colour[0][i], colour[1][i], colour[2][i]]))
            .collect();

        // Far first, so that every pixel has some of both colours to look at, then near.
        let (far, near) = (reach(0.09), reach(0.006));
        let (subject, behind) = surroundings(&colour, &colour, &alpha, w, h, far);
        let clean: [Vec<f32>; 3] = std::array::from_fn(|c| {
            (0..w * h)
                .map(|i| unmix(colour[c][i], alpha[i], subject[c][i], behind[c][i]))
                .collect()
        });
        let (subject, behind) = surroundings(&clean, &behind, &alpha, w, h, near);

        for (i, cell) in cells.iter_mut().enumerate() {
            for c in 0..3 {
                cell[SUBJECT + c] = subject[c][i];
                cell[BEHIND + c] = behind[c][i];
            }
        }
        Self {
            width: w,
            height: h,
            cells,
        }
    }

    /// The mask and the subject's own colour for row `y` of the full picture (`rgb` is that row): `each` is given a
    /// pixel's column, its mask from 0 to 1 and its colour. With a `closer` look the mask is that one's, and the grid's
    /// as far as that is unsure.
    pub fn row(
        &self,
        rgb: &[u8],
        y: usize,
        height: usize,
        closer: Option<&[(f32, f32)]>,
        mut each: impl FnMut(usize, f32, [f32; 3]),
    ) {
        let width = rgb.len() / 3;
        let (top, bottom, down) = between(y, height, self.height);
        let cells = |row: usize| &self.cells[row * self.width..][..self.width];
        let row: Vec<Cell> = cells(top)
            .iter()
            .zip(cells(bottom))
            .map(|(a, b)| mix(a, b, down))
            .collect();
        for (x, pixel) in rgb.as_chunks::<3>().0.iter().enumerate() {
            let (left, right, along) = between(x, width, self.width);
            let cell = mix(&row[left], &row[right], along);
            let pixel = pixel.map(|v| v as f32 / 255.);
            let mut a = alpha(&cell, pixel);
            if let Some(closer) = closer {
                let (mask, unsure) = closer[x];
                a = mask + (a - mask) * unsure;
            }
            let colour = std::array::from_fn(|c| {
                if a >= 1. {
                    pixel[c]
                } else {
                    unmix(pixel[c], a, cell[SUBJECT + c], cell[BEHIND + c])
                }
            });
            each(x, a, colour);
        }
    }
}

fn mix(a: &Cell, b: &Cell, t: f32) -> Cell {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Pixel `i` of `n` on a line of `cells`: the cells on either side of it and how far it is from the first.
fn between(i: usize, n: usize, cells: usize) -> (usize, usize, f32) {
    let at = ((i as f32 + 0.5) * cells as f32 / n as f32 - 0.5).clamp(0., (cells - 1) as f32);
    let first = at as usize;
    (first, (first + 1).min(cells - 1), at - first as f32)
}

/// A pixel's mask: the network's, or near an edge how far its colour is from the background's towards the subject's.
/// The last 2% at each end is rounding and doubt, not see-through subject.
fn alpha(cell: &Cell, pixel: [f32; 3]) -> f32 {
    let mask = cell[MASK];
    let from = |at: usize, c: usize| pixel[c] - cell[at + c];
    let apart: [f32; 3] = std::array::from_fn(|c| cell[SURE + c] - cell[SURE_NOT + c]);
    let distance: f32 = apart.iter().map(|d| d * d).sum();
    let along: f32 = (0..3).map(|c| from(SURE_NOT, c) * apart[c]).sum();
    let solved = (along / (distance + 1e-6)).clamp(0., 1.);
    // How far the pixel's colour is from any mix of the two.
    let off: f32 = (0..3)
        .map(|c| (from(SURE_NOT, c) - solved * apart[c]).powi(2))
        .sum();
    // The weights were chosen on drawn pictures, whose true mask is known, and checked on photos.
    let trust = distance / (distance + 4. * cell[SPREAD] + 6. * off + 4e-3);
    let trust = ((trust - 0.3) / 0.5).clamp(0., 1.) * cell[EDGE];
    ((mask + (solved - mask) * trust - 0.02) / 0.96).clamp(0., 1.)
}

/// The subject's own colour in a pixel that is `alpha` subject, given the colours around it.
fn unmix(pixel: f32, alpha: f32, subject: f32, behind: f32) -> f32 {
    (subject + alpha * (pixel - alpha * subject - (1. - alpha) * behind)).clamp(0., 1.)
}

/// The average colours of the subject and of the background within `reach` of each cell.
fn surroundings(
    subject: &[Vec<f32>; 3],
    behind: &[Vec<f32>; 3],
    alpha: &[f32],
    w: usize,
    h: usize,
    reach: usize,
) -> ([Vec<f32>; 3], [Vec<f32>; 3]) {
    let average = |colour: &[Vec<f32>; 3], weight: &(dyn Fn(f32) -> f32 + Sync)| {
        let mut total: Vec<f32> = alpha.iter().map(|&a| weight(a)).collect();
        blur(&mut total, w, h, reach);
        std::array::from_fn(|c| {
            let mut sum: Vec<f32> = colour[c]
                .iter()
                .zip(alpha)
                .map(|(v, &a)| v * weight(a))
                .collect();
            blur(&mut sum, w, h, reach);
            for (v, t) in sum.iter_mut().zip(&total) {
                *v /= t + 1e-5;
            }
            sum
        })
    };
    (average(subject, &|a| a), average(behind, &|a| 1. - a))
}

/// The average colour around each cell, by `weight`, and how much the colours there vary around it: far more than
/// colours can differ where there is next to nothing to average. `reach` is how far around, near and far.
fn plainness(
    colour: &[Vec<f32>; 3],
    weight: &[f32],
    w: usize,
    h: usize,
    [near, far]: [usize; 2],
) -> ([Vec<f32>; 3], Vec<f32>) {
    let average = |value: &dyn Fn(usize) -> f32| {
        let mut sum: Vec<f32> = weight
            .iter()
            .enumerate()
            .map(|(i, t)| t * value(i))
            .collect();
        let mut wide = sum.clone();
        rayon::join(|| blur(&mut sum, w, h, near), || blur(&mut wide, w, h, far));
        for (v, wide) in sum.iter_mut().zip(&wide) {
            *v += wide / 50.;
        }
        sum
    };
    let total = average(&|_| 1.);
    let mut means: [Vec<f32>; 3] = std::array::from_fn(|c| average(&|i| colour[c][i]));
    let mut spread = average(&|i| colour.iter().map(|plane| plane[i] * plane[i]).sum());
    for (i, t) in total.iter().enumerate() {
        for mean in &mut means {
            mean[i] /= t + 1e-9;
        }
        let square: f32 = means.iter().map(|mean| mean[i] * mean[i]).sum();
        spread[i] = if *t > 1e-4 {
            (spread[i] / (t + 1e-9) - square).max(0.)
        } else {
            1e3
        };
    }
    (means, spread)
}

/// Row `y` of a plane stretched `from` one size `to` another, read between its values.
pub fn line(plane: &[f32], from: (usize, usize), y: usize, to: (usize, usize)) -> Vec<f32> {
    let (top, bottom, down) = between(y, to.1, from.1);
    let read = |x: usize| {
        let (left, right, along) = between(x, to.0, from.0);
        let across = |row: usize| {
            let (a, b) = (plane[row * from.0 + left], plane[row * from.0 + right]);
            a + (b - a) * along
        };
        across(top) + (across(bottom) - across(top)) * down
    };
    (0..to.0).map(read).collect()
}

/// Replace each value with the average of those within `reach` cells of it each way, leaving out what is past the
/// edges.
pub fn blur(plane: &mut Vec<f32>, w: usize, h: usize, reach: usize) {
    for (w, h) in [(w, h), (h, w)] {
        plane.par_chunks_exact_mut(w).for_each(|row| {
            let source = row.to_vec();
            let mut sum: f64 = source[..reach.min(w)].iter().map(|&v| f64::from(v)).sum();
            let mut count = reach.min(w);
            for (x, average) in row.iter_mut().enumerate() {
                if let Some(&v) = source.get(x + reach) {
                    sum += f64::from(v);
                    count += 1;
                }
                if let Some(gone) = x.checked_sub(reach + 1) {
                    sum -= f64::from(source[gone]);
                    count -= 1;
                }
                *average = (sum / count as f64) as f32;
            }
        });
        let mut turned = vec![0.; plane.len()];
        turned
            .par_chunks_exact_mut(h)
            .enumerate()
            .for_each(|(x, column)| {
                for (y, v) in column.iter_mut().enumerate() {
                    *v = plane[y * w + x];
                }
            });
        *plane = turned;
    }
}
