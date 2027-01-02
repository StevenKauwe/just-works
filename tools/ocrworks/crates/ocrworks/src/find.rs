//! Where the text is. The detection network marks the middle of every line of text; each mark becomes the tightest
//! rectangle around it, at whatever angle, grown back to the height of its letters.
use crate::{Error, Image, run};
use rayon::prelude::*;
use rten::Model;
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};

/// The network's input has this many pixels at most along its longer side; a larger image is shrunk to it. Made-up
/// letter pages at 300 dots per inch, 8 to 12 point, were read as well from 1400 as from all of their 3300 pixels.
const LONGEST: f32 = 2400.0;
/// The network halves its input five times.
const STEP: f32 = 32.0;
/// How the network's publisher trained it to be read: the mean and spread of each channel (blue, green, red), how sure a
/// pixel and a whole mark must be, and how far to grow a mark.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const SPREAD: [f32; 3] = [0.229, 0.224, 0.225];
const SURE_PIXEL: f32 = 0.2;
const SURE_MARK: f32 = 0.4;
const GROW: f64 = 1.4;
/// A mark thinner than this many pixels is a speck.
const THINNEST: f64 = 3.0;

pub(crate) type Point = (f64, f64);

/// A rectangle at any angle, in image pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Slab {
    pub centre: Point,
    /// The direction its text reads in, of length 1; what is up in it is a quarter turn to the left.
    pub along: Point,
    pub width: f64,
    pub height: f64,
}

impl Slab {
    /// The point `x` from its left edge and `y` from its top one.
    pub fn at(&self, x: f64, y: f64) -> Point {
        let (x, y) = (x - self.width / 2.0, y - self.height / 2.0);
        let (ax, ay) = self.along;
        (
            self.centre.0 + x * ax - y * ay,
            self.centre.1 + x * ay + y * ax,
        )
    }

    /// The same place read after this many quarter turns clockwise.
    pub fn turned(self, quarters: usize) -> Slab {
        (0..quarters % 4).fold(self, |s, _| Slab {
            along: (-s.along.1, s.along.0),
            width: s.height,
            height: s.width,
            ..s
        })
    }
}

/// Every piece of text the network finds: with its longer side along, and reading to the right or else down.
pub(crate) fn find(network: &Model, image: &Image) -> Result<Vec<Slab>, Error> {
    let (w, h) = (image.width as f32, image.height as f32);
    let scale = (LONGEST / w.max(h)).min(1.0);
    let side = |n: f32| ((n * scale / STEP).round().max(1.0) * STEP) as usize;
    let (w, h) = (side(w), side(h));
    let input = prepare(image, w, h);
    let out: NdTensor<f32, 4> = run(network, input)?;
    let [_, _, high, wide] = out.shape();
    let out = out.to_vec();
    let scale = (
        f64::from(image.width) / wide as f64,
        f64::from(image.height) / high as f64,
    );
    Ok(marks(&out, wide)
        .into_iter()
        .filter_map(|mark| slab(&mark, scale))
        .collect())
}

/// The image at `w` × `h`, each pixel the mean of what it covers, as the network takes it.
fn prepare(image: &Image, w: usize, h: usize) -> Tensor<f32> {
    let step = (
        f64::from(image.width) / w as f64,
        f64::from(image.height) / h as f64,
    );
    let mut rows = vec![[0f32; 3]; w * h];
    rows.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, pixel) in row.iter_mut().enumerate() {
            *pixel = image.mean(
                (x as f64 * step.0, y as f64 * step.1),
                (step.0, 0.0),
                (0.0, step.1),
            );
        }
    });
    let data: Vec<f32> = (0..3)
        .flat_map(|c| {
            rows.iter()
                .map(move |rgb| (rgb[2 - c] / 255.0 - MEAN[c]) / SPREAD[c])
        })
        .collect();
    Tensor::from_data(&[1, 3, h, w], data)
}

/// Pixels that touch and are all likely text.
struct Mark {
    /// Each row of it, with the first and last column it has there.
    rows: Vec<(usize, usize, usize)>,
    /// The mean of its pixels.
    sure: f32,
}

fn marks(likely: &[f32], width: usize) -> Vec<Mark> {
    let height = likely.len() / width;
    let mut left: Vec<bool> = likely.iter().map(|&p| p > SURE_PIXEL).collect();
    let mut found = Vec::new();
    let mut next = Vec::new();
    for start in 0..left.len() {
        if !std::mem::take(&mut left[start]) {
            continue;
        }
        next.push(start);
        let first = start / width;
        // The first pixel met of a mark is in its top row.
        let mut rows: Vec<(usize, usize)> = Vec::new();
        let (mut sum, mut count) = (0f64, 0u32);
        while let Some(at) = next.pop() {
            let (x, y) = (at % width, at / width);
            if rows.len() <= y - first {
                rows.resize(y - first + 1, (usize::MAX, 0));
            }
            let row = &mut rows[y - first];
            *row = (row.0.min(x), row.1.max(x));
            sum += f64::from(likely[at]);
            count += 1;
            for y in y.saturating_sub(1)..(y + 2).min(height) {
                for x in x.saturating_sub(1)..(x + 2).min(width) {
                    if std::mem::take(&mut left[y * width + x]) {
                        next.push(y * width + x);
                    }
                }
            }
        }
        found.push(Mark {
            rows: rows
                .into_iter()
                .enumerate()
                .map(|(i, (a, b))| (first + i, a, b))
                .collect(),
            sure: (sum / f64::from(count)) as f32,
        });
    }
    found
}

fn slab(mark: &Mark, scale: (f64, f64)) -> Option<Slab> {
    if mark.sure < SURE_MARK {
        return None;
    }
    let mut slab = tightest(&mark.rows);
    if slab.width.min(slab.height) < THINNEST {
        return None;
    }
    let grow = GROW * slab.width * slab.height / (slab.width + slab.height);
    slab.width += grow;
    slab.height += grow;
    if slab.height > slab.width {
        slab = slab.turned(1);
    }
    // To the right, or straight down.
    if slab.along.0 < -1e-9 || (slab.along.0 < 1e-9 && slab.along.1 < 0.0) {
        slab = slab.turned(2);
    }
    // Both scales are nearly the same: they differ by the rounding to whole steps.
    let along = (slab.along.0 * scale.0, slab.along.1 * scale.1);
    let long = along.0.hypot(along.1);
    let across = (slab.along.1 * scale.0).hypot(slab.along.0 * scale.1);
    Some(Slab {
        centre: (slab.centre.0 * scale.0, slab.centre.1 * scale.1),
        along: (along.0 / long, along.1 / long),
        width: slab.width * long,
        height: slab.height * across,
    })
}

/// The smallest rectangle around the pixels of a mark: one of its sides lies along a side of their convex hull.
/// (`min_area_rect` in rten-imageproc 0.28 loses most of the height of a long, thin mark.)
fn tightest(rows: &[(usize, usize, usize)]) -> Slab {
    let hull = hull(rows);
    let sides = hull.iter().zip(hull.iter().cycle().skip(1));
    sides
        .map(|(&a, &b)| {
            let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
            let long = dx.hypot(dy);
            let (ax, ay) = (dx / long, dy / long);
            let (mut low, mut high) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
            for &(x, y) in &hull {
                let (x, y) = (x as f64, y as f64);
                let (s, t) = (x * ax + y * ay, y * ax - x * ay);
                low = (low.0.min(s), low.1.min(t));
                high = (high.0.max(s), high.1.max(t));
            }
            let (s, t) = ((low.0 + high.0) / 2.0, (low.1 + high.1) / 2.0);
            Slab {
                centre: (s * ax - t * ay, s * ay + t * ax),
                along: (ax, ay),
                width: high.0 - low.0,
                height: high.1 - low.1,
            }
        })
        .min_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)))
        .expect("a mark has pixels, so its hull has sides")
}

/// The convex hull of the corners of a mark's pixels (Andrew's monotone chain, in whole numbers).
fn hull(rows: &[(usize, usize, usize)]) -> Vec<(i64, i64)> {
    let mut corners: Vec<(i64, i64)> = rows
        .iter()
        .flat_map(|&(y, a, b)| {
            let (y, a, b) = (y as i64, a as i64, b as i64 + 1);
            [(a, y), (b, y), (a, y + 1), (b, y + 1)]
        })
        .collect();
    corners.sort_unstable();
    corners.dedup();
    let mut hull: Vec<(i64, i64)> = Vec::new();
    for back in [false, true] {
        let start = hull.len();
        for i in 0..corners.len() {
            let c = corners[if back { corners.len() - 1 - i } else { i }];
            while let [.., a, b] = hull[start..]
                && (b.0 - a.0) * (c.1 - a.1) <= (b.1 - a.1) * (c.0 - a.0)
            {
                hull.pop();
            }
            hull.push(c);
        }
        hull.pop();
    }
    hull
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of pixels along a slanted bar.
    fn bar(slope: f64, long: usize, thick: usize) -> Vec<(usize, usize, usize)> {
        let mut rows = std::collections::BTreeMap::new();
        for x in 0..long {
            let top = (x as f64 * slope) as usize;
            for y in top..top + thick {
                let row = rows.entry(y).or_insert((x, x));
                *row = (row.0.min(x), row.1.max(x));
            }
        }
        rows.into_iter().map(|(y, (a, b))| (y, a, b)).collect()
    }

    #[test]
    fn the_tightest_rectangle_keeps_a_long_thin_mark_whole() {
        let level = tightest(&bar(0.0, 1200, 12));
        assert_eq!(
            (level.width.max(level.height), level.width.min(level.height)),
            (1200.0, 12.0)
        );
        assert_eq!(level.centre, (600.0, 6.0));
        let tilted = tightest(&bar(0.05, 1200, 12));
        let (long, thin) = (
            tilted.width.max(tilted.height),
            tilted.width.min(tilted.height),
        );
        assert!(
            (long - 1202.0).abs() < 3.0 && (thin - 12.5).abs() < 1.0,
            "{tilted:?}"
        );
        // A mark with one thick spot, as where two descenders meet.
        let mut bumpy = bar(0.0, 1200, 11);
        bumpy.push((11, 300, 320));
        assert_eq!(tightest(&bumpy).height.min(tightest(&bumpy).width), 12.0);
    }

    #[test]
    fn marks_are_pixels_that_touch() {
        let (x, o) = (0.9, 0.0);
        #[rustfmt::skip]
        let found = marks(&[
            x, o, o, o, x,
            o, x, o, o, x,
            o, o, o, 0.3, o,
            x, o, o, o, o,
        ], 5);
        let rows: Vec<_> = found.iter().map(|m| m.rows.clone()).collect();
        assert_eq!(
            rows,
            [
                vec![(0, 0, 0), (1, 1, 1)],
                vec![(0, 4, 4), (1, 4, 4), (2, 3, 3)],
                vec![(3, 0, 0)]
            ]
        );
        assert!((found[1].sure - 0.7).abs() < 1e-6);
        assert!(marks(&[0.1; 20], 5).is_empty());
    }

    #[test]
    fn a_slab_turns_and_places_points() {
        let slab = Slab {
            centre: (50.0, 20.0),
            along: (1.0, 0.0),
            width: 40.0,
            height: 10.0,
        };
        assert_eq!(slab.at(0.0, 0.0), (30.0, 15.0));
        assert_eq!(slab.at(40.0, 10.0), (70.0, 25.0));
        // Text that reads downwards starts at the top right.
        let down = slab.turned(1);
        assert_eq!((down.width, down.height), (10.0, 40.0));
        assert_eq!(down.at(0.0, 0.0), (70.0, 15.0));
        assert_eq!(slab.turned(4), slab);
    }

    #[test]
    fn a_tall_mark_reads_down_and_a_wide_one_right() {
        let mark = |rows| Mark { rows, sure: 0.9 };
        let wide = slab(&mark(bar(0.0, 100, 10)), (2.0, 2.0)).unwrap();
        assert_eq!(wide.along, (1.0, 0.0));
        assert_eq!(wide.centre, (100.0, 10.0));
        let grown = 1.4 * 1000.0 / 110.0;
        assert!((wide.height - 2.0 * (10.0 + grown)).abs() < 1e-9);
        let tall = slab(&mark((0..100).map(|y| (y, 5, 14)).collect()), (1.0, 1.0)).unwrap();
        assert!((tall.along.1 - 1.0).abs() < 1e-9, "{tall:?}");
        assert!(tall.width > tall.height);
        assert!(slab(&mark(bar(0.0, 100, 2)), (1.0, 1.0)).is_none());
    }
}
