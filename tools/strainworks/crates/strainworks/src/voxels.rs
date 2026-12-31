//! A model as a block of equal boxes, each some share full of plastic.
use crate::Error;
use crate::fill::{self, Columns, Fill, Pattern};
use rayon::prelude::*;

/// Lines through each box, along x and along y, that measure how full it is.
const LINES: usize = 3;
/// A box less full than this is left out.
const LEAST: f32 = 0.08;
/// The most boxes in the block around a model, empty ones included.
const MOST: f64 = 4e8;

pub struct Voxels {
    pub origin: [f64; 3],
    /// The size of a box: near what was asked for, and a whole number of them fits the model along each axis.
    pub size: [f64; 3],
    pub dims: [usize; 3],
    /// Where the boxes with plastic in them are, by z, then y, then x, and how full each is, from 0 to 1.
    pub at: Vec<[u32; 3]>,
    pub full: Vec<f32>,
    /// How much of each is as stiff as solid plastic, and how much as infill with a pattern.
    pub stiff: Vec<[f32; 2]>,
    /// How stiff infill is next to solid plastic, about.
    soft: f32,
    /// A box whose `kind` is less than this is infill, not wall or skin.
    pub wall: f32,
}

pub fn bounds(triangles: &[[[f64; 3]; 3]]) -> ([f64; 3], [f64; 3]) {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for p in triangles.iter().flatten() {
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    (min, max)
}

impl Voxels {
    /// Cut a model into boxes about `cell` mm a side. Shells that overlap are one solid.
    pub fn new(triangles: &[[[f64; 3]; 3]], cell: f64, fill: &Fill) -> Result<Voxels, Error> {
        let (origin, max) = bounds(triangles);
        let extent: [f64; 3] = std::array::from_fn(|k| max[k] - origin[k]);
        if extent.iter().any(|&e| e.is_nan() || e <= 1e-6) {
            return Err(Error::new("the model is flat: there is nothing inside it"));
        }
        let counts = extent.map(|e| (e / cell).round().max(1.0));
        if counts.iter().product::<f64>() > MOST {
            return Err(Error::new(format!(
                "cells of {cell} mm are too small for a model this big: use larger ones"
            )));
        }
        let dims = counts.map(|c| c as usize);
        let size: [f64; 3] = std::array::from_fn(|k| extent[k] / counts[k]);
        let [nx, ny, nz] = dims;

        // The triangles that each row of boxes meets, looking down.
        let mut rows: Vec<Vec<u32>> = vec![Vec::new(); ny];
        for (t, tri) in triangles.iter().enumerate() {
            let y = tri.map(|p| (p[1] - origin[1]) / size[1]);
            let low = y.iter().copied().fold(f64::INFINITY, f64::min).max(0.0) as usize;
            let high = y.iter().copied().fold(0.0, f64::max) as usize;
            for row in &mut rows[low.min(ny - 1)..=high.min(ny - 1)] {
                row.push(t as u32);
            }
        }
        type Row = (Vec<([u32; 3], f32)>, Vec<Vec<[f64; 2]>>);
        let filled: Vec<Row> = rows
            .par_iter()
            .enumerate()
            .map(|(j, row)| {
                let mut full = vec![0f32; nx * nz];
                let mut hits: Vec<Vec<(f64, i32)>> = vec![Vec::new(); nx * LINES];
                let mut spans: Vec<Vec<[f64; 2]>> = Vec::with_capacity(nx * LINES * LINES);
                for line in 0..LINES {
                    let y = origin[1] + (j as f64 + place(line)) * size[1];
                    for &t in row {
                        cross(&triangles[t as usize], y, |from, to, sign| {
                            let step = size[0] / LINES as f64;
                            // The lines whose x lies from the one crossing to the other.
                            let index =
                                |x: f64| ((x - origin[0]) / step - OFF).ceil().max(0.0) as usize;
                            let (first, end) = (index(from[0]), index(to[0]));
                            for (i, hit) in hits.iter_mut().enumerate().take(end).skip(first) {
                                let x = origin[0] + (i as f64 + OFF) * step;
                                let s = (x - from[0]) / (to[0] - from[0]);
                                hit.push((from[1] + s * (to[1] - from[1]), sign));
                            }
                        });
                    }
                    for (i, hit) in hits.iter_mut().enumerate() {
                        hit.sort_by(|a, b| a.0.total_cmp(&b.0));
                        let mut inside = 0;
                        let mut own: Vec<[f64; 2]> = Vec::new();
                        for pair in 0..hit.len().saturating_sub(1) {
                            inside += hit[pair].1;
                            if inside == 0 {
                                continue;
                            }
                            let [from, to] = [hit[pair].0, hit[pair + 1].0]
                                .map(|z| ((z - origin[2]) / size[2]).clamp(0.0, nz as f64));
                            match own.last_mut() {
                                Some(last) if last[1] == from => last[1] = to,
                                _ => own.push([from, to]),
                            }
                            for k in from as usize..(to.ceil() as usize).min(nz) {
                                let part = (to.min(k as f64 + 1.0) - from.max(k as f64)).max(0.0);
                                full[k * nx + i / LINES] += part as f32;
                            }
                        }
                        hit.clear();
                        spans.push(own);
                    }
                }
                let boxes = full
                    .iter()
                    .enumerate()
                    .filter_map(|(n, &f)| {
                        let f = (f / (LINES * LINES) as f32).min(1.0);
                        // What misses full by a rounding is full.
                        let f = if f > 0.9999 { 1.0 } else { f };
                        (f >= LEAST).then_some(([(n % nx) as u32, j as u32, (n / nx) as u32], f))
                    })
                    .collect();
                (boxes, spans)
            })
            .collect();
        let (boxes, spans): (Vec<_>, Vec<_>) = filled.into_iter().unzip();
        let mut all: Vec<([u32; 3], f32)> = boxes.into_iter().flatten().collect();
        all.par_sort_unstable_by_key(|([i, j, k], _)| (*k, *j, *i));
        if all.is_empty() {
            return Err(Error::new(
                "there is nothing inside this model: is its surface closed?",
            ));
        }
        let (at, full): (Vec<[u32; 3]>, Vec<f32>) = all.into_iter().unzip();
        let mut voxels = Voxels {
            origin,
            size,
            dims,
            at,
            stiff: full.iter().map(|&f| [f, 0.0]).collect(),
            full,
            soft: 0.0,
            wall: 0.0,
        };
        if fill.infill < 1.0 {
            let columns = Columns {
                count: [nx * LINES, ny * LINES],
                step: [size[0] / LINES as f64, size[1] / LINES as f64],
                spans: spans.into_iter().flatten().collect(),
            };
            voxels.stiff = fill::parts(&voxels, &columns, fill);
            voxels.soft = fill.stiffness() as f32;
            if fill.pattern == Pattern::Gyroid {
                // As soft every way: it needs no stiffness of its own.
                for [sound, soft] in &mut voxels.stiff {
                    *sound += *soft * voxels.soft;
                    *soft = 0.0;
                }
            }
            if fill.pattern == Pattern::AdaptiveCubic {
                let parts = fill::adaptive(&voxels, fill);
                for ([sound, soft], part) in voxels.stiff.iter_mut().zip(parts) {
                    let [solid, own] = fill.thinner(part).map(|v| v as f32);
                    *sound += *soft * solid;
                    *soft *= own;
                }
            }
            voxels.wall = fill.wall(size) as f32;
        }
        Ok(voxels)
    }

    /// How solid the plastic in a box is: 1 in a wall, the infill's stiffness inside it.
    pub fn kind(&self, e: usize) -> f32 {
        let [sound, soft] = self.stiff[e];
        (sound + soft * self.soft) / self.full[e]
    }
}

/// Lines lie off the middle by a hair, so that they miss corners and edges drawn at round numbers.
const OFF: f64 = 0.500_137_1;

fn place(line: usize) -> f64 {
    (line as f64 + OFF) / LINES as f64
}

/// Where a triangle, seen from above, is crossed by the line at `y`: from (x, z) to (x, z), left to right, and whether
/// it faces down (1) or up (-1): a line going up enters at the one and leaves at the other.
fn cross(tri: &[[f64; 3]; 3], y: f64, mut found: impl FnMut([f64; 2], [f64; 2], i32)) {
    let (mut rising, mut falling) = (None, None);
    for n in 0..3 {
        let (a, b) = (tri[n], tri[(n + 1) % 3]);
        if (a[1] <= y) == (b[1] <= y) {
            continue;
        }
        // From the lower end, so that the triangle on the other side of this edge gets the same place.
        let (low, high) = if a[1] <= y { (a, b) } else { (b, a) };
        let s = (y - low[1]) / (high[1] - low[1]);
        let at = [
            low[0] + s * (high[0] - low[0]),
            low[2] + s * (high[2] - low[2]),
        ];
        *(if a[1] <= y { &mut rising } else { &mut falling }) = Some(at);
    }
    if let (Some(up), Some(down)) = (rising, falling) {
        if up[0] < down[0] {
            found(up, down, 1);
        } else if down[0] < up[0] {
            found(down, up, -1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parts::block;

    #[test]
    fn a_block_is_full_and_a_cavity_and_an_overlap_count_once() {
        let mut part = block([1.0, 2.0, 3.0], [11.0, 6.0, 5.0]);
        let v = Voxels::new(&part, 0.7, &Fill::SOLID).unwrap();
        assert_eq!(v.at.len(), v.dims.iter().product::<usize>());
        assert!(
            v.full.iter().all(|&f| f == 1.0),
            "a box lined up with the grid is full"
        );
        // Another over half of it changes nothing.
        part.extend(block([1.0, 2.0, 3.0], [6.0, 6.0, 5.0]));
        let twice = Voxels::new(&part, 0.7, &Fill::SOLID).unwrap();
        assert_eq!(v.full, twice.full);
        // A hole inside: the same block, turned inside out.
        let hole = block([3.0, 3.0, 3.5], [9.0, 5.0, 4.5])
            .into_iter()
            .map(|[a, b, c]| [a, c, b]);
        let mut hollow = block([1.0, 2.0, 3.0], [11.0, 6.0, 5.0]);
        hollow.extend(hole);
        let v = Voxels::new(&hollow, 0.25, &Fill::SOLID).unwrap();
        let volume = v.full.iter().map(|&f| f as f64).sum::<f64>() * v.size.iter().product::<f64>();
        assert!((volume - (80.0 - 12.0)).abs() < 0.2, "{volume}");
    }
}
