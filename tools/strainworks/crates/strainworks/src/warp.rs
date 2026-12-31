//! How a print curls once it is off the bed.
//!
//! A line shrinks as it sets, but the bed holds the first layers in place until they have given way to it, and so the
//! layers above come to pull together more than those beneath. While the part is held, that only pulls at the bed. Let
//! go, its corners rise.
//!
//! How much more a layer shrinks for each millimetre it lies higher is the plastic's and the printer's `curl`. It grows
//! up to `EVEN` above the bed, and what lies higher shrinks alike. That rule, and `EVEN`, are from the plates that
//! Armillotta and others (2018) printed and measured: `tests/warp.rs` has them all.
use crate::bend::{Drawn, Runner, STRAIGHT, largest};
use crate::element::{Element, side};
use crate::grid::{Grid, NONE};
use crate::solve::Problem;
use crate::voxels::Voxels;
use crate::{Choice, Error, Fill, Material, Options, Part, Ran, Shape, Triangle};
use rayon::prelude::*;
use serde::Serialize;

/// Above this height, in mm, every layer shrinks alike.
const EVEN: f64 = 4.5;

/// A place on the underside, and how far it is off the table, in mm.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Corner {
    pub at: [f64; 3],
    pub rises: f64,
}

/// How a part curls.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Curled {
    /// How far the underside is off a flat table where it is farthest, in mm.
    pub rises: f64,
    /// The outermost places of the underside, the highest first.
    pub corners: Vec<Corner>,
    /// The material's `curl` that this was reckoned with.
    pub curl: f64,
    pub cells: usize,
    pub cell: [f64; 3],
    pub notes: Vec<String>,
}

/// A curled part: the report, and its shape to draw.
pub struct Warped {
    pub report: Curled,
    pub device: Ran,
    drawn: Drawn,
}

impl Warped {
    /// The part to draw as it lies on a table, curled `scale` times as far as it does. The shares are how far each place
    /// has risen, next to the one that rises most.
    pub fn shape(&self, triangles: &[Triangle], scale: f64) -> Shape {
        self.drawn.shape(triangles, scale)
    }
}

/// The nodes to hold so that each piece neither moves nor turns, and nothing of its curl is hindered: one stays, a
/// second may only come nearer to it, and a third stays level with both.
fn pins(grid: &Grid, piece: &[u32], size: [f64; 3]) -> Vec<f32> {
    let mut free = vec![1.0; grid.nodes.len() * 3];
    for under in undersides(grid, piece) {
        let at = |n: usize| [0, 1].map(|k| f64::from(grid.nodes[n][k]) * size[k]);
        let most = |of: &dyn Fn([f64; 2]) -> f64| {
            let best = under
                .iter()
                .max_by(|a, b| of(at(**a)).total_cmp(&of(at(**b))));
            *best.expect("a piece has an underside")
        };
        let first = most(&|p| -p[0] - p[1]);
        let from = at(first);
        let away = |p: [f64; 2]| [p[0] - from[0], p[1] - from[1]];
        let second = most(&|p| away(p).iter().map(|d| d * d).sum());
        let line = away(at(second));
        let third = most(&|p| (away(p)[0] * line[1] - away(p)[1] * line[0]).abs());
        let across = usize::from(line[0].abs() > line[1].abs());
        for (n, k) in [
            (first, 0),
            (first, 1),
            (first, 2),
            (second, across),
            (second, 2),
            (third, 2),
        ] {
            free[n * 3 + k] = 0.0;
        }
    }
    free
}

/// For each piece the nodes it lies on.
fn undersides(grid: &Grid, piece: &[u32]) -> Vec<Vec<usize>> {
    let count = piece.iter().max().map_or(0, |m| *m as usize + 1);
    let mut lowest = vec![u32::MAX; count];
    for (n, p) in grid.nodes.iter().zip(piece) {
        let low = &mut lowest[*p as usize];
        *low = n[2].min(*low);
    }
    let mut under = vec![Vec::new(); count];
    for (i, (n, p)) in grid.nodes.iter().zip(piece).enumerate() {
        if n[2] == lowest[*p as usize] {
            under[*p as usize].push(i);
        }
    }
    under
}

/// The plane `z = a + bx + cy` nearest to the points.
fn level(points: &[[f64; 3]]) -> Option<[f64; 3]> {
    let mut m = vec![0.0; 9];
    let mut v = [0.0; 3];
    for [x, y, z] in points {
        let row = [1.0, *x, *y];
        for i in 0..3 {
            (0..3).for_each(|j| m[i * 3 + j] += row[i] * row[j]);
            v[i] += row[i] * z;
        }
    }
    let m = crate::dense::inverse(m, 3)?;
    Some(std::array::from_fn(|i| {
        (0..3).map(|j| m[i * 3 + j] * v[j]).sum()
    }))
}

impl Part {
    /// See how it curls once it is off the bed. Of the options only the size of the boxes counts.
    pub async fn warp(
        &self,
        material: &Material,
        fill: &Fill,
        options: &Options,
        device: Choice,
    ) -> Result<Warped, Error> {
        material.check()?;
        fill.check()?;
        let curl = material.curl.ok_or_else(|| {
            Error::new(format!(
                "how much {} curls is not known: print the test bars and measure how far the ends of the lying one rise",
                material.name
            ))
        })?;
        let voxels = Voxels::new(&self.triangles, options.size(&self.triangles)?, fill)?;
        let grid = Grid::new(&voxels.at);
        let size = voxels.size;
        let piece = crate::bend::pieces(&grid);
        let free = pins(&grid, &piece, size);
        let element = Element::new(material, size, fill);
        let mut runner = Runner::open(device, voxels.at.len() as f64).await?;

        // What would hold each box in its shape while it shrinks by so much at each height pulls at its corners.
        let lowest: Vec<u32> = (undersides(&grid, &piece).iter())
            .map(|under| grid.nodes[under[0]][2])
            .collect();
        let each: Vec<[f64; 24]> = (grid.corners.par_iter())
            .zip(&voxels.stiff)
            .map(|(corners, stiff)| {
                let low = lowest[piece[corners[0] as usize] as usize];
                let shrunk: [f64; 24] = std::array::from_fn(|i| {
                    let (a, k) = (i / 3, i % 3);
                    let high = f64::from(grid.nodes[corners[a] as usize][2] - low) * size[2];
                    match k {
                        2 => 0.0,
                        _ => -curl * high.min(EVEN) * side(a, k) * size[k] / 2.0,
                    }
                });
                std::array::from_fn(|i| {
                    let of = |k: &[[f64; 24]; 24]| -> f64 {
                        k[i].iter().zip(&shrunk).map(|(k, s)| k * s).sum()
                    };
                    f64::from(stiff[0]) * of(&element.k) + f64::from(stiff[1]) * of(&element.infill)
                })
            })
            .collect();
        let pull: Vec<f32> = (grid.around.par_iter())
            .enumerate()
            .flat_map_iter(|(n, around)| {
                let sum: [f64; 3] = std::array::from_fn(|k| {
                    (around.iter().enumerate())
                        .filter(|(_, e)| **e != NONE)
                        .map(|(c, &e)| each[e as usize][c * 3 + k])
                        .sum()
                });
                let free = &free[n * 3..][..3];
                std::array::from_fn::<f32, 3, _>(|k| sum[k] as f32 * free[k])
            })
            .collect();
        let still = vec![STRAIGHT; grid.corners.len()];
        let ready = runner.ready(Problem::new(&grid, &voxels.stiff, &element, &still, &free))?;
        let moved = runner.solve(&ready, &pull, 1e-5).await?;
        let mut moved: Vec<f64> = moved.into_iter().map(f64::from).collect();
        drop(ready);

        // Lay each piece on the table.
        let place = |n: usize| -> [f64; 3] {
            std::array::from_fn(|k| voxels.origin[k] + f64::from(grid.nodes[n][k]) * size[k])
        };
        let mut corners: Vec<Corner> = Vec::new();
        let mut tables = Vec::new();
        for under in undersides(&grid, &piece) {
            let points: Vec<[f64; 3]> = (under.iter())
                .map(|&n| [place(n)[0], place(n)[1], moved[n * 3 + 2]])
                .collect();
            let [mut a, b, c] = level(&points).unwrap_or([0.0; 3]);
            let off = |a: f64, [x, y, z]: [f64; 3]| z - a - b * x - c * y;
            a += (points.iter()).fold(f64::INFINITY, |low, p| low.min(off(a, *p)));
            tables.push([a, b, c]);
            // The farthest out in each of eight directions.
            for way in 0..8 {
                let angle = (f64::from(way) * 45.0 + 22.5).to_radians();
                let far = |p: &[f64; 3]| p[0] * angle.cos() + p[1] * angle.sin();
                let best = (0..under.len())
                    .max_by(|a, b| far(&points[*a]).total_cmp(&far(&points[*b])))
                    .expect("a piece has an underside");
                let at = place(under[best]);
                if corners.iter().all(|c| c.at != at) {
                    corners.push(Corner {
                        at,
                        rises: off(a, points[best]),
                    });
                }
            }
            let top = (0..under.len())
                .max_by(|i, j| off(a, points[*i]).total_cmp(&off(a, points[*j])))
                .expect("a piece has an underside");
            let (at, rises) = (place(under[top]), off(a, points[top]));
            if corners.iter().all(|c| c.rises < rises * 0.98) {
                corners.push(Corner { at, rises });
            }
        }
        corners.sort_by(|a, b| b.rises.total_cmp(&a.rises));
        moved
            .par_chunks_exact_mut(3)
            .enumerate()
            .for_each(|(n, moved)| {
                let ([x, y, z], [a, b, c]) = (place(n), tables[piece[n] as usize]);
                // As a stiff body turns, by so little: up here, and to the side by how high it is.
                moved[2] -= a + b * x + c * y;
                moved[0] += b * (z - voxels.origin[2]);
                moved[1] += c * (z - voxels.origin[2]);
            });
        let rises = corners[0].rises;
        let mut notes = Vec::new();
        let long = largest(&[
            voxels.dims[0] as f64 * size[0],
            voxels.dims[1] as f64 * size[1],
            0.0,
        ]);
        if rises > long / 30.0 {
            notes.push(
                "It curls so far that it stiffens itself: the real part curls less than reckoned here."
                    .into(),
            );
        }
        let share = (0..grid.nodes.len())
            .map(|n| (moved[n * 3 + 2] / rises.max(1e-9)) as f32)
            .collect();
        Ok(Warped {
            report: Curled {
                rises,
                corners,
                curl,
                cells: voxels.at.len(),
                cell: size,
                notes,
            },
            device: runner.ran(),
            drawn: Drawn {
                voxels,
                grid,
                moved,
                share,
            },
        })
    }
}
