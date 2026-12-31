//! The movements that balance a force: conjugate gradients, with multigrid to spread what is far apart quickly. The
//! same steps run here on every core and in `gpu.rs` on a graphics card.
use crate::Error;
use crate::element::Element;
use crate::grid::{Grid, NONE};
use crate::levels::{Finest, Levels, invert};
use rayon::prelude::*;

/// The numbers in the matrix of a box: 24 by 24.
const FULL: usize = 576;
/// The most steps of conjugate gradients; a part that needs more hangs by a thread.
pub const MOST: usize = 600;
/// Steps of the smoother before and after each visit to a coarser level.
pub const SMOOTH: usize = 3;
/// The smoother works on the upper part of what a grid can do, from this share of the highest.
pub const LOWEST: f32 = 0.12;

/// A turned part, ready to solve. Vectors hold x, y and z of each node in turn.
pub struct Problem<'a> {
    pub grid: &'a Grid,
    /// How much of each box is solid plastic, and how much is infill.
    pub stiff: Vec<[f32; 2]>,
    /// The matrix of a solid box that isn't turned, and that of one all of infill.
    pub k: [[f32; FULL]; 2],
    /// How each box is turned, row by row.
    pub turns: Vec<[f32; 9]>,
    /// 1 where a node is free to move, 0 where it is held.
    pub free: &'a [f32],
    pub levels: Levels,
    /// The inverse of each node's own 3 by 3 on the finest level.
    pub own: Vec<f32>,
    /// For each level but the last, the highest value the smoother has to deal with.
    pub highest: Vec<f32>,
}

impl<'a> Problem<'a> {
    pub fn new(
        grid: &'a Grid,
        stiff: &[[f32; 2]],
        element: &Element,
        turns: &[[f64; 9]],
        free: &'a [f32],
    ) -> Problem<'a> {
        let both = [&element.k, &element.infill];
        let k = both.map(|k| std::array::from_fn(|n| k[n / 24][n % 24] as f32));
        // The block that ties corner `c` of a box to corner `d`: turned from the box's own frame.
        let block = |e: usize, c: usize, d: usize| -> [[f64; 3]; 3] {
            let (t, stiff) = (&turns[e], stiff[e].map(f64::from));
            let half: [[f64; 3]; 3] = std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    (0..3)
                        .map(|m| {
                            let (r, c) = (c * 3 + m, d * 3 + j);
                            t[i * 3 + m] * (stiff[0] * both[0][r][c] + stiff[1] * both[1][r][c])
                        })
                        .sum()
                })
            });
            std::array::from_fn(|i| {
                std::array::from_fn(|j| (0..3).map(|m| half[i][m] * t[j * 3 + m]).sum::<f64>())
            })
        };
        let row = |n: usize, to: &mut Vec<(u32, [[f64; 3]; 3])>| {
            for (c, &e) in grid.around[n]
                .iter()
                .enumerate()
                .filter(|(_, e)| **e != NONE)
            {
                for (d, &m) in grid.corners[e as usize].iter().enumerate() {
                    if free[n * 3] == 0.0 || free[m as usize * 3] == 0.0 {
                        continue;
                    }
                    let block = block(e as usize, c, d);
                    match to.iter_mut().find(|(column, _)| *column == m) {
                        Some((_, sum)) => {
                            sum.iter_mut()
                                .flatten()
                                .zip(block.iter().flatten())
                                .for_each(|(s, b)| *s += b);
                        }
                        None => to.push((m, block)),
                    }
                }
            }
        };
        let own: Vec<[[f64; 3]; 3]> = (0..grid.nodes.len())
            .into_par_iter()
            .with_min_len(512)
            .map(|n| {
                let mut sum = [[0.0; 3]; 3];
                for (c, &e) in grid.around[n]
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| **e != NONE)
                {
                    let block = block(e as usize, c, c);
                    sum.iter_mut()
                        .flatten()
                        .zip(block.iter().flatten())
                        .for_each(|(s, b)| *s += b);
                }
                invert(&sum)
            })
            .collect();
        let mut problem = Problem {
            grid,
            stiff: stiff.to_vec(),
            k,
            turns: turns.par_iter().map(|t| t.map(|c| c as f32)).collect(),
            free,
            levels: Levels {
                levels: Vec::new(),
                last: Vec::new(),
            },
            own: own.iter().flatten().flatten().map(|v| *v as f32).collect(),
            highest: Vec::new(),
        };
        problem.highest.push(problem.highest(0));
        let finest = Finest {
            grid,
            size: element.size,
            free,
            own: &own,
            highest: f64::from(problem.highest[0]),
        };
        problem.levels = Levels::new(&finest, row);
        for l in 1..problem.levels.levels.len() {
            problem.highest.push(problem.highest(l));
        }
        problem
    }

    /// The highest value of a level's matrix over its nodes' own parts, a little over: from a few steps of the power
    /// method.
    fn highest(&self, level: usize) -> f32 {
        let n = if level == 0 {
            self.own.len() / 3
        } else {
            self.levels.levels[level - 1].own.len() / 6
        };
        // Any uneven start will do.
        let mut x: Vec<f32> = (0..n)
            .map(|i| ((i * 7919 % 1009) as f32 / 1009.0) - 0.5)
            .collect();
        let (mut y, mut z) = (vec![0f32; n], vec![0f32; n]);
        let mut found = 1.0;
        for _ in 0..12 {
            self.force(level, &x, &mut y);
            self.own(level, &y, &mut z);
            found = dot(&z, &z).sqrt() / dot(&x, &x).sqrt().max(1e-30);
            let scale = 1.0 / dot(&z, &z).sqrt().max(1e-30) as f32;
            x.par_iter_mut()
                .zip(&z)
                .with_min_len(LONG)
                .for_each(|(x, z)| *x = z * scale);
        }
        found as f32 * 1.15
    }

    fn own(&self, level: usize, r: &[f32], z: &mut [f32]) {
        fn times<const R: usize>(own: &[f32], r: &[f32], z: &mut [f32]) {
            let own = own.as_chunks::<R>().0;
            z.as_chunks_mut::<R>()
                .0
                .par_iter_mut()
                .zip(r.as_chunks::<R>().0)
                .enumerate()
                .with_min_len(LONG / 3)
                .for_each(|(n, (z, r))| {
                    for (z, row) in z.iter_mut().zip(&own[n * R..]) {
                        *z = row.iter().zip(r).map(|(a, b)| a * b).sum();
                    }
                });
        }
        match level {
            0 => times::<3>(&self.own, r, z),
            _ => times::<6>(&self.levels.levels[level - 1].own, r, z),
        }
    }

    /// The force that goes with movements, on a level: 0 is the finest.
    fn force(&self, level: usize, x: &[f32], y: &mut [f32]) {
        if level > 0 {
            return self.levels.levels[level - 1].ties.times(x, y);
        }
        let (grid, free, k) = (self.grid, self.free, &self.k);
        let mut each = vec![[0f32; 24]; grid.corners.len()];
        each.par_iter_mut()
            .enumerate()
            .with_min_len(512)
            .for_each(|(e, out)| {
                let turn = &self.turns[e];
                let mut u = [0f32; 24];
                let at = |c: usize| {
                    let n = grid.corners[e][c] as usize * 3;
                    [
                        x[n] * free[n],
                        x[n + 1] * free[n + 1],
                        x[n + 2] * free[n + 2],
                    ]
                };
                // From the first corner's movement: a long thin part moves far with little strain, and in single
                // precision the forces would drown in the rounding of movements that cancel.
                let first = at(0);
                for c in 0..8 {
                    let v = at(c);
                    let v = [v[0] - first[0], v[1] - first[1], v[2] - first[2]];
                    for i in 0..3 {
                        u[c * 3 + i] = turn[i] * v[0] + turn[3 + i] * v[1] + turn[6 + i] * v[2];
                    }
                }
                // The matrix is its own mirror image: a row is as good as a column, and quicker to add up side by side.
                let mut f = [0f32; 24];
                for (k, stiff) in k.iter().zip(self.stiff[e]) {
                    if stiff == 0.0 {
                        continue;
                    }
                    for (row, u) in k.as_chunks::<24>().0.iter().zip(u) {
                        for i in 0..24 {
                            f[i] += row[i] * (stiff * u);
                        }
                    }
                }
                let corners = out.as_chunks_mut::<3>().0.iter_mut();
                for (out, f) in corners.zip(f.as_chunks::<3>().0) {
                    for i in 0..3 {
                        out[i] =
                            turn[i * 3] * f[0] + turn[i * 3 + 1] * f[1] + turn[i * 3 + 2] * f[2];
                    }
                }
            });
        y.par_chunks_exact_mut(3)
            .enumerate()
            .with_min_len(1024)
            .for_each(|(n, y)| {
                let mut sum = [0f32; 3];
                for (c, &e) in grid.around[n]
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| **e != NONE)
                {
                    let f = &each[e as usize][c * 3..][..3];
                    (0..3).for_each(|k| sum[k] += f[k]);
                }
                (0..3).for_each(|k| y[k] = sum[k] * free[n * 3 + k]);
            });
    }

    /// Chebyshev smoothing: improves `x` where `r` is what is left to balance; `r` is brought up to date.
    fn smooth(&self, level: usize, x: &mut [f32], r: &mut [f32]) {
        let n = x.len();
        let (mut d, mut z, mut f) = (vec![0f32; n], vec![0f32; n], vec![0f32; n]);
        for (keep, add) in chebyshev(self.highest[level]) {
            self.own(level, r, &mut z);
            d.par_iter_mut()
                .zip(&z)
                .with_min_len(LONG)
                .for_each(|(d, z)| *d = keep * *d + add * z);
            self.force(level, &d, &mut f);
            axpy(x, 1.0, &d);
            axpy(r, -1.0, &f);
        }
    }

    /// One round through the levels: roughly the movements that balance `b`.
    fn round(&self, level: usize, b: &[f32]) -> Vec<f32> {
        if level == self.levels.levels.len() {
            let n = b.len();
            return self
                .levels
                .last
                .par_chunks_exact(n)
                .map(|row| row.iter().zip(b).map(|(a, b)| a * b).sum())
                .collect();
        }
        let mut x = vec![0f32; b.len()];
        let mut r = b.to_vec();
        self.smooth(level, &mut x, &mut r);
        let next = &self.levels.levels[level];
        let mut down = vec![0f32; next.down.rows() * 6];
        next.down.times(&r, &mut down);
        let up = self.round(level + 1, &down);
        let mut moved = vec![0f32; b.len()];
        next.up.times(&up, &mut moved);
        let mut f = vec![0f32; b.len()];
        self.force(level, &moved, &mut f);
        axpy(&mut x, 1.0, &moved);
        axpy(&mut r, -1.0, &f);
        self.smooth(level, &mut x, &mut r);
        x
    }

    /// Solve for the movements under `b`, until the energy of what is wrong with them is `tolerance` squared of
    /// theirs (as near as the levels can tell).
    pub fn solve(&self, b: &[f32], tolerance: f64) -> Result<Vec<f32>, Error> {
        let mut x = vec![0f32; b.len()];
        let mut r = b.to_vec();
        let mut p: Vec<f32> = Vec::new();
        let mut f = vec![0f32; b.len()];
        let (mut first, mut before) = (0.0, 0.0);
        for step in 0..MOST {
            let z = self.round(0, &r);
            let now = dot(&r, &z);
            if step == 0 {
                first = now;
                p = z;
            } else {
                let keep = (now / before) as f32;
                p.par_iter_mut()
                    .zip(&z)
                    .with_min_len(LONG)
                    .for_each(|(p, z)| *p = z + keep * *p);
            }
            if now.is_nan() {
                break;
            }
            if now <= tolerance * tolerance * first {
                return Ok(x);
            }
            before = now;
            self.force(0, &p, &mut f);
            let along = (now / dot(&p, &f)) as f32;
            axpy(&mut x, along, &p);
            axpy(&mut r, -along, &f);
        }
        Err(stuck())
    }
}

pub fn stuck() -> Error {
    Error::new(
        "the solver could not settle: the part may hang together by a thread, or be held by too little. Try smaller \
         cells, or hold more of it",
    )
}

/// For each step of the smoother: how much of the last step to keep, and how much of the new one to add.
pub fn chebyshev(highest: f32) -> [(f32, f32); SMOOTH] {
    let (middle, half) = (
        highest * (1.0 + LOWEST) / 2.0,
        highest * (1.0 - LOWEST) / 2.0,
    );
    let sigma = middle / half;
    let mut rho = 1.0 / sigma;
    std::array::from_fn(|n| {
        if n == 0 {
            return (0.0, 1.0 / middle);
        }
        let next = 1.0 / (2.0 * sigma - rho);
        let step = (next * rho, 2.0 * next / half);
        rho = next;
        step
    })
}

/// Vectors shorter than this aren't worth sharing between cores.
const LONG: usize = 8192;

fn axpy(y: &mut [f32], a: f32, x: &[f32]) {
    y.par_iter_mut()
        .zip(x)
        .with_min_len(LONG)
        .for_each(|(y, x)| *y += a * x);
}

fn dot(a: &[f32], b: &[f32]) -> f64 {
    a.par_chunks(LONG)
        .zip(b.par_chunks(LONG))
        .map(|(a, b)| {
            a.iter()
                .zip(b)
                .map(|(a, b)| f64::from(*a) * f64::from(*b))
                .sum::<f64>()
        })
        // Added up in order, so that the same part gives the same answer every time.
        .collect::<Vec<f64>>()
        .iter()
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fill, Material};

    /// Each coarser copy is the one above it seen through the way up: its force is that of the movements taken up,
    /// taken back down. A block of boxes held at one end, large enough for two copies.
    #[test]
    fn coarser_copies_push_back_as_the_part_does() {
        let boxes: Vec<[u32; 3]> = (0..6)
            .flat_map(|z| (0..24).flat_map(move |y| (0..24).map(move |x| [x, y, z])))
            .collect();
        let grid = Grid::new(&boxes);
        let free: Vec<f32> = grid
            .nodes
            .iter()
            .flat_map(|n| [if n[0] == 0 { 0.0 } else { 1.0 }; 3])
            .collect();
        let element = Element::new(&Material::named("pla").unwrap(), [1.0; 3], &Fill::default());
        let stiff = vec![[0.4, 0.6]; boxes.len()];
        let straight = [[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]];
        let turns = straight.repeat(boxes.len());
        let problem = Problem::new(&grid, &stiff, &element, &turns, &free);
        let levels = &problem.levels.levels;
        assert!(levels.len() >= 2, "{} levels", levels.len());
        for (l, level) in levels.iter().enumerate() {
            let n = level.ties.rows() * 6;
            let x: Vec<f32> = (0..n)
                .map(|i| (i * 7919 % 1009) as f32 / 1009.0 - 0.5)
                .collect();
            let mut got = vec![0f32; n];
            level.ties.times(&x, &mut got);
            let mut up = vec![0f32; level.up.rows() * level.up.size[0]];
            level.up.times(&x, &mut up);
            let mut force = vec![0f32; up.len()];
            problem.force(l, &up, &mut force);
            let mut want = vec![0f32; n];
            level.down.times(&force, &mut want);
            let most = want.iter().fold(0f32, |m, v| m.max(v.abs()));
            let apart = (got.iter().zip(&want)).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
            // Single precision: measured 4e-7 of the largest.
            assert!(apart <= 1e-5 * most, "level {l}: {apart} of {most}");
        }
    }
}
