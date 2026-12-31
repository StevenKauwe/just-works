//! Coarser and coarser copies of a part, for a multigrid solver.
//!
//! Neighbouring nodes are taken together, and each such clump moves and turns as a stiff body: six numbers (three
//! movements, three turns). How a clump's movement fades into its neighbours' is smoothed by one step of the part's own
//! stiffness. That is "smoothed aggregation" (Vaněk, Mandel and Brezina, 1996). Copies whose nodes only move, and don't
//! turn, are far too stiff for walls thinner than their boxes, and the solver then needs hundreds of steps.
use crate::grid::{Grid, NONE};
use rayon::prelude::*;

/// Once a copy has no more clumps than this, it is solved outright.
const FEW: usize = 130;
/// The nodes along each side of a clump.
const WIDE: u32 = 3;
/// A clump of fewer nodes joins one beside it: it could turn without moving anything.
const SMALL: u32 = 4;

/// Rows of small blocks of `size[0]` by `size[1]` numbers, only those that aren't zero.
pub struct Sparse {
    pub size: [usize; 2],
    /// Where each row's blocks begin, and the end.
    pub start: Vec<u32>,
    pub column: Vec<u32>,
    pub blocks: Vec<f32>,
}

impl Sparse {
    pub fn rows(&self) -> usize {
        self.start.len() - 1
    }

    /// `y` = this times `x`.
    pub fn times(&self, x: &[f32], y: &mut [f32]) {
        match self.size {
            [3, 6] => self.product::<3, 6>(x, y),
            [6, 3] => self.product::<6, 3>(x, y),
            _ => self.product::<6, 6>(x, y),
        }
    }

    fn product<const R: usize, const C: usize>(&self, x: &[f32], y: &mut [f32]) {
        let (x, blocks) = (x.as_chunks::<C>().0, self.blocks.as_chunks::<C>().0);
        y.as_chunks_mut::<R>()
            .0
            .par_iter_mut()
            .enumerate()
            .with_min_len(256)
            .for_each(|(i, y)| {
                let mut sum = [0f32; R];
                for n in self.start[i] as usize..self.start[i + 1] as usize {
                    let x = &x[self.column[n] as usize];
                    for (sum, row) in sum.iter_mut().zip(&blocks[n * R..]) {
                        *sum += row.iter().zip(x).map(|(a, b)| a * b).sum::<f32>();
                    }
                }
                *y = sum;
            });
    }
}

/// One copy.
pub struct Level {
    /// The force on each clump from the movements of those around it.
    pub ties: Sparse,
    /// The inverse of each clump's own part of that.
    pub own: Vec<f32>,
    /// Movements here to those on the finer level, and forces there to those here.
    pub up: Sparse,
    pub down: Sparse,
}

pub struct Levels {
    pub levels: Vec<Level>,
    /// The inverse of the last level's matrix.
    pub last: Vec<f32>,
}

type Block<const R: usize, const C: usize> = [[f64; C]; R];
type Row<const R: usize, const C: usize> = Vec<(u32, Block<R, C>)>;

/// `to` += `scale` × `a` × `b`.
#[inline(always)]
fn add<const R: usize, const M: usize, const C: usize>(
    to: &mut Block<R, C>,
    scale: f64,
    a: &Block<R, M>,
    b: &Block<M, C>,
) {
    for (to, a) in to.iter_mut().zip(a) {
        // Summed apart from `to`, so that it stays in registers.
        let mut sum = [0.0; C];
        for (a, b) in a.iter().zip(b) {
            for c in 0..C {
                sum[c] += a * b[c];
            }
        }
        for c in 0..C {
            to[c] += scale * sum[c];
        }
    }
}

/// The block in a column of a row, made if there is none.
fn at<const R: usize, const C: usize>(row: &mut Row<R, C>, column: u32) -> &mut Block<R, C> {
    let n = row
        .iter()
        .position(|(c, _)| *c == column)
        .unwrap_or_else(|| {
            row.push((column, [[0.0; C]; R]));
            row.len() - 1
        });
    &mut row[n].1
}

fn single<const R: usize, const C: usize>(rows: &[Row<R, C>]) -> Sparse {
    let mut start = vec![0u32];
    let mut column = Vec::new();
    let mut blocks = Vec::new();
    for row in rows {
        for (c, block) in row {
            column.push(*c);
            blocks.extend(block.iter().flatten().map(|v| *v as f32));
        }
        start.push(column.len() as u32);
    }
    Sparse {
        size: [R, C],
        start,
        column,
        blocks,
    }
}

fn flipped<const R: usize, const C: usize>(rows: &[Row<R, C>], columns: usize) -> Vec<Row<C, R>> {
    let mut out: Vec<Row<C, R>> = vec![Vec::new(); columns];
    for (i, row) in rows.iter().enumerate() {
        for (c, block) in row {
            out[*c as usize].push((
                i as u32,
                std::array::from_fn(|c| std::array::from_fn(|r| block[r][c])),
            ));
        }
    }
    out
}

/// The inverse of a node's own block; a direction it can't be pushed in stays out of it.
pub fn invert<const R: usize>(block: &Block<R, R>) -> Block<R, R> {
    let inverse = crate::dense::loose(block.concat(), R, 1e-9);
    std::array::from_fn(|i| std::array::from_fn(|j| inverse[i * R + j]))
}

/// The highest value of `own` × `matrix`, a little over: by the power method, for a matrix given by its rows.
fn highest<const R: usize>(rows: &[Row<R, R>], own: &[Block<R, R>]) -> f64 {
    let mut x: Vec<[f64; R]> = (0..rows.len())
        .map(|i| std::array::from_fn(|k| ((i * R + k) * 7919 % 1009) as f64 / 1009.0 - 0.5))
        .collect();
    let mut found = 1.0;
    for _ in 0..12 {
        let y: Vec<[f64; R]> = rows
            .par_iter()
            .zip(own)
            .with_min_len(64)
            .map(|(row, own)| {
                let mut f = [0.0; R];
                for (j, block) in row {
                    for (f, line) in f.iter_mut().zip(block) {
                        *f += line
                            .iter()
                            .zip(&x[*j as usize])
                            .map(|(a, b)| a * b)
                            .sum::<f64>();
                    }
                }
                own.map(|line| line.iter().zip(&f).map(|(a, b)| a * b).sum())
            })
            .collect();
        let long = |v: &[[f64; R]]| v.iter().flatten().map(|v| v * v).sum::<f64>().sqrt();
        let scale = long(&y).max(1e-300);
        found = scale / long(&x).max(1e-300);
        x = y.iter().map(|v| v.map(|v| v / scale)).collect();
    }
    found * 1.1
}

/// Which clump each node goes to, and how many there are: those in the same cube of `WIDE` to a side that hang
/// together inside it, so that two walls close to each other stay apart.
fn clumps(place: &[[u32; 3]], beside: impl Fn(usize, &mut Vec<u32>)) -> (Vec<u32>, usize) {
    let cube = |n: usize| place[n].map(|c| c / WIDE);
    let mut clump = vec![NONE; place.len()];
    let mut sizes: Vec<u32> = Vec::new();
    let (mut next, mut near) = (Vec::new(), Vec::new());
    for first in 0..place.len() {
        if clump[first] != NONE {
            continue;
        }
        let own = sizes.len() as u32;
        sizes.push(0);
        clump[first] = own;
        next.push(first as u32);
        while let Some(n) = next.pop() {
            sizes[own as usize] += 1;
            near.clear();
            beside(n as usize, &mut near);
            for &m in &near {
                if clump[m as usize] == NONE && cube(m as usize) == cube(first) {
                    clump[m as usize] = own;
                    next.push(m);
                }
            }
        }
    }
    // Small ones join the largest beside them.
    let mut joins: Vec<u32> = (0..sizes.len() as u32).collect();
    for n in 0..place.len() {
        let own = clump[n] as usize;
        if sizes[own] >= SMALL {
            continue;
        }
        near.clear();
        beside(n, &mut near);
        for &m in &near {
            let other = clump[m as usize];
            if sizes[other as usize] >= SMALL && sizes[other as usize] > sizes[joins[own] as usize]
            {
                joins[own] = other;
            }
        }
    }
    let mut number = vec![NONE; sizes.len()];
    let mut count = 0;
    for c in &mut clump {
        let to = &mut number[joins[*c as usize] as usize];
        if *to == NONE {
            *to = count;
            count += 1;
        }
        *c = *to;
    }
    (clump, count as usize)
}

/// Movement at `from` its middle when a body turns by one about each axis.
fn turning(from: [f64; 3]) -> Block<3, 3> {
    let [x, y, z] = from;
    [[0.0, z, -y], [-z, 0.0, x], [y, -x, 0.0]]
}

/// A level's nodes: the cube each is in, where it is (mm), and the length its turns are measured by.
struct Nodes {
    place: Vec<[u32; 3]>,
    middle: Vec<[f64; 3]>,
    length: f64,
}

/// The clumps' matrix and the ways up and down, from the matrix rows of the level above.
struct Coarser<const R: usize> {
    nodes: Nodes,
    rows: Vec<Row<6, 6>>,
    up: Vec<Row<R, 6>>,
    down: Vec<Row<6, R>>,
}

fn coarser<const R: usize>(
    nodes: &Nodes,
    row: impl Fn(usize, &mut Row<R, R>) + Sync,
    own: &[Block<R, R>],
    highest: f64,
    beside: impl Fn(usize, &mut Vec<u32>),
    free: impl Fn(usize) -> [f64; R] + Sync,
) -> Coarser<R> {
    let (clump, count) = clumps(&nodes.place, beside);
    let mut place = vec![[0u32; 3]; count];
    let mut middle = vec![[0f64; 3]; count];
    let mut size = vec![0f64; count];
    for (n, &c) in clump.iter().enumerate() {
        let c = c as usize;
        place[c] = nodes.place[n].map(|p| p / WIDE);
        (0..3).for_each(|k| middle[c][k] += nodes.middle[n][k]);
        size[c] += 1.0;
    }
    middle
        .iter_mut()
        .zip(&size)
        .for_each(|(m, s)| m.iter_mut().for_each(|m| *m /= s));
    let length = nodes.length * f64::from(WIDE);
    // How a node moves with its clump, as a stiff body.
    let stiff: Vec<Block<R, 6>> = (0..clump.len())
        .into_par_iter()
        .map(|n| {
            let c = clump[n] as usize;
            let turn = turning(std::array::from_fn(|k| nodes.middle[n][k] - middle[c][k]));
            let free = free(n);
            std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    free[i]
                        * match (i < 3, j < 3) {
                            (true, true) => f64::from(u8::from(i == j)),
                            (true, false) => turn[i][j - 3] / length,
                            (false, true) => 0.0,
                            (false, false) => f64::from(u8::from(i == j)) * nodes.length / length,
                        }
                })
            })
        })
        .collect();
    let relax = 4.0 / 3.0 / highest;
    let up: Vec<Row<R, 6>> = (0..clump.len())
        .into_par_iter()
        .with_min_len(64)
        .map_init(Vec::new, |line, n| {
            line.clear();
            row(n, line);
            let mut force: Row<R, 6> = Vec::with_capacity(8);
            for (j, block) in line.iter() {
                add(
                    at(&mut force, clump[*j as usize]),
                    1.0,
                    block,
                    &stiff[*j as usize],
                );
            }
            let mut out: Row<R, 6> = vec![(clump[n], stiff[n])];
            for (c, force) in &force {
                add(at(&mut out, *c), -relax, &own[n], force);
            }
            out
        })
        .collect();
    let force: Vec<Row<R, 6>> = (0..clump.len())
        .into_par_iter()
        .with_min_len(64)
        .map_init(
            Default::default,
            |(line, out): &mut (Row<R, R>, Row<R, 6>), n| {
                line.clear();
                row(n, line);
                out.clear();
                for (j, block) in line.iter() {
                    for (c, up) in &up[*j as usize] {
                        add(at(out, *c), 1.0, block, up);
                    }
                }
                // A row of its own size: room to spare here, over all the nodes, would be hundreds of megabytes.
                out.to_vec()
            },
        )
        .collect();
    let down = flipped(&up, count);
    let rows = down
        .par_iter()
        .with_min_len(16)
        .map_init(Vec::new, |out: &mut Row<6, 6>, down| {
            out.clear();
            for (n, down) in down {
                for (c, force) in &force[*n as usize] {
                    add(at(out, *c), 1.0, down, force);
                }
            }
            out.to_vec()
        })
        .collect();
    Coarser {
        nodes: Nodes {
            place,
            middle,
            length,
        },
        rows,
        up,
        down,
    }
}

/// What the finest level is made of.
pub struct Finest<'a> {
    pub grid: &'a Grid,
    pub size: [f64; 3],
    pub free: &'a [f32],
    /// The inverse of each node's own block, and the highest value of those times the matrix.
    pub own: &'a [Block<3, 3>],
    pub highest: f64,
}

impl Levels {
    /// `row` lists the blocks of a node of the finest level.
    pub fn new(finest: &Finest<'_>, row: impl Fn(usize, &mut Row<3, 3>) + Sync) -> Levels {
        let grid = finest.grid;
        let nodes = Nodes {
            place: grid.nodes.clone(),
            middle: grid
                .nodes
                .iter()
                .map(|n| std::array::from_fn(|k| f64::from(n[k]) * finest.size[k]))
                .collect(),
            length: finest.size.iter().copied().fold(0.0, f64::max),
        };
        let beside = |n: usize, to: &mut Vec<u32>| {
            for &e in grid.around[n].iter().filter(|e| **e != NONE) {
                to.extend(grid.corners[e as usize]);
            }
        };
        let free = |n: usize| std::array::from_fn(|k| f64::from(finest.free[n * 3 + k]));
        let first = coarser(&nodes, row, finest.own, finest.highest, beside, free);
        let mut levels = Vec::new();
        let (mut nodes, mut rows) = (first.nodes, first.rows);
        let (mut up, mut down) = (single(&first.up), single(&first.down));
        loop {
            let count = rows.len();
            let own: Vec<Block<6, 6>> = rows
                .par_iter()
                .enumerate()
                .map(|(n, row)| {
                    row.iter()
                        .find(|(c, _)| *c as usize == n)
                        .map_or([[0.0; 6]; 6], |(_, block)| invert(block))
                })
                .collect();
            levels.push(Level {
                ties: single(&rows),
                own: own.iter().flatten().flatten().map(|v| *v as f32).collect(),
                up,
                down,
            });
            if count > FEW {
                let row = |n: usize, to: &mut Row<6, 6>| to.extend_from_slice(&rows[n]);
                let beside =
                    |n: usize, to: &mut Vec<u32>| to.extend(rows[n].iter().map(|(c, _)| *c));
                let next = coarser(&nodes, row, &own, highest(&rows, &own), beside, |_| {
                    [1.0; 6]
                });
                // One that hardly gets smaller is no use.
                if next.rows.len() * 10 < count * 9 {
                    (up, down) = (single(&next.up), single(&next.down));
                    (nodes, rows) = (next.nodes, next.rows);
                    continue;
                }
            }
            let n = count * 6;
            let mut all = vec![0.0; n * n];
            for (i, row) in rows.iter().enumerate() {
                for (j, block) in row {
                    for (r, line) in block.iter().enumerate() {
                        all[(i * 6 + r) * n + *j as usize * 6..][..6].copy_from_slice(line);
                    }
                }
            }
            let last = crate::dense::loose(all, n, 1e-11)
                .into_iter()
                .map(|v| v as f32)
                .collect();
            return Levels { levels, last };
        }
    }
}
