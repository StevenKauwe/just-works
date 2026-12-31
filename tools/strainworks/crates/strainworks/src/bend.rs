//! A part held somewhere and pushed somewhere else: how far it goes, how hard that is, and what the plastic has to
//! take.
//!
//! Plastic parts bend far, so a straight-line answer is not enough. Each box of the model is let turn with the part,
//! and is stiff in its own turned frame (the "corotational" method): right for thin parts that bend by any angle, as
//! long as the plastic itself is not stretched by more than some 10%.
use crate::breaks::{self, Breaks};
use crate::element::{Element, PLACES, side};
use crate::fill::Fill;
use crate::gpu::{Gpu, Loaded};
use crate::grid::{Grid, NONE};
use crate::parts::Triangle;
use crate::region::{Region, unit};
use crate::solve::Problem;
use crate::voxels::{Voxels, bounds};
use crate::{Choice, Error, Material, Ran};
use jw_device::Pick;
use rayon::prelude::*;
use serde::Serialize;

/// How a part is held and pushed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Case {
    /// Where it is held fast: everything in any of these places stays where it is.
    pub hold: Vec<Region>,
    /// Where it is pushed (or pulled).
    pub push: Region,
    /// Which way. The way stays the same however the part turns.
    pub toward: [f64; 3],
    pub by: Push,
    /// What is inside it.
    pub fill: Fill,
}

/// How hard, or how far.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Push {
    /// With a force in newtons (a kilogram weighs 9.8 N).
    Newtons(f64),
    /// Until the pushed place has moved so many millimetres that way.
    Millimetres(f64),
}

/// How to work it out.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Options {
    /// The size of the boxes the part is cut into, in mm. Left out, it is chosen to make about `cells` of them.
    pub cell: Option<f64>,
    pub cells: usize,
    /// Work it out a second time with coarser boxes, to say how far the answer can be trusted.
    pub compare: bool,
    /// Push a coarser copy on until it breaks, for `breaks`.
    pub breaks: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            cell: None,
            cells: 150_000,
            compare: true,
            breaks: true,
        }
    }
}

/// Whether the plastic can take it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// It springs back, time after time.
    SpringsBack,
    /// It survives a few times, but may not come all the way back.
    Once,
    /// It is likely to stay bent, turn white or crack.
    TooMuch,
}

impl Verdict {
    /// From what a strain is as a share of what the plastic takes `often` and `once`.
    pub(crate) fn of(often: f64, once: f64) -> Verdict {
        match () {
            () if often <= 1.0 => Verdict::SpringsBack,
            () if once <= 1.0 => Verdict::Once,
            () => Verdict::TooMuch,
        }
    }
}

/// The most the plastic is stretched, one way, and where.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stretch {
    /// 0.01 is 1% longer.
    pub strain: f64,
    /// Where, on the part as it is at rest.
    pub at: [f64; 3],
    /// What the material takes again and again, and once.
    pub often: f64,
    pub once: f64,
}

/// What happens to the part.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    /// How much of the push asked for this is under: 1, or less when the plastic gives way so long before the whole of
    /// it that going on would say nothing.
    pub share: f64,
    /// The force on the pushed place, in newtons.
    pub force: f64,
    /// How far that place moves the way it is pushed, in mm.
    pub moved: f64,
    /// Force over movement, N/mm.
    pub stiffness: f64,
    /// How far the part moves where it moves most, in mm.
    pub farthest: f64,
    /// How far any of it turns, in degrees.
    pub turned: f64,
    /// The most it is stretched along any direction.
    pub stretched: Stretch,
    /// The most its layers are pulled apart, with what slides them over one another counted as the pull that is as hard
    /// on the bond between them.
    pub layers: Stretch,
    pub verdict: Verdict,
    /// How many times the push could grow before the plastic has all it takes once, if it all grew in step.
    pub margin: f64,
    /// Where it breaks at last, for a plastic whose `strain_break` is known. Past what it takes once a plastic gives, and
    /// the part goes on holding for a while, bent for good.
    pub breaks: Option<Breaks>,
    /// How far `force` over `moved` and the strain change when the boxes are a third larger: 0.05 is 5%.
    pub doubt: Option<Doubt>,
    pub cells: usize,
    pub cell: [f64; 3],
    /// Rounds in which the part was let settle.
    pub rounds: usize,
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Doubt {
    pub stiffness: f64,
    pub strain: f64,
}

/// A bent part: the report, and its shape to draw.
pub struct Bent {
    pub report: Report,
    pub device: Ran,
    drawn: Drawn,
}

/// What there is to draw of a part.
pub(crate) struct Drawn {
    pub voxels: Voxels,
    pub grid: Grid,
    /// How each node moves.
    pub moved: Vec<f64>,
    /// The share of each node, to colour it by: when it is bent, the strain around it next to what the material takes
    /// once.
    pub share: Vec<f32>,
}

/// Triangles to draw: nine numbers each, and for every corner a share of what the plastic takes once.
pub struct Shape {
    pub positions: Vec<f32>,
    pub share: Vec<f32>,
}

/// The movements of the free nodes that balance the push.
struct Settled {
    moved: Vec<f64>,
    force: f64,
    rounds: usize,
    /// How much of the push this is under: less than 1 when the plastic gave way long before the whole of it.
    share: f64,
}

pub(crate) struct Model {
    pub voxels: Voxels,
    pub grid: Grid,
    /// 1 for each direction a node is free in.
    pub free: Vec<f32>,
    /// One newton of push, shared out over the nodes.
    pub push: Vec<f64>,
    dropped: usize,
}

pub(crate) async fn bend(
    triangles: &[Triangle],
    material: &Material,
    case: &Case,
    options: &Options,
    device: Choice,
) -> Result<Bent, Error> {
    material.check()?;
    case.fill.check()?;
    let toward = unit(case.toward).ok_or_else(|| Error::new("the push needs a direction"))?;
    let (Push::Newtons(by) | Push::Millimetres(by)) = case.by;
    if !(by.is_finite() && by > 0.0) {
        return Err(Error::new(
            "the push must be more than 0 (turn its direction round instead)",
        ));
    }
    let cell = options.size(triangles)?;
    let model = Model::new(triangles, case, toward, cell)?;
    let mut runner = Runner::open(device, model.voxels.at.len() as f64).await?;
    let element = Element::new(material, model.voxels.size, &case.fill);
    let settled = settle(&model, &element, material, case.by, &mut runner).await?;
    let mut bent = tell(model, &element, material, settled, runner.ran());
    if options.compare {
        let again = async {
            let model = Model::new(triangles, case, toward, cell * 4.0 / 3.0)?;
            let element = Element::new(material, model.voxels.size, &case.fill);
            let settled = settle(&model, &element, material, case.by, &mut runner).await?;
            Ok::<_, Error>(tell(model, &element, material, settled, runner.ran()).report)
        };
        match again.await {
            Ok(other) => {
                let apart = |a: f64, b: f64| ((a - b) / a).abs();
                let fine = &bent.report;
                bent.report.doubt = Some(Doubt {
                    stiffness: apart(fine.stiffness, other.stiffness),
                    strain: apart(fine.stretched.strain, other.stretched.strain),
                });
            }
            Err(_) => bent.report.notes.push("It could not be compared with a coarser copy: the cells are too large for the part's thinnest places.".into()),
        }
        if bent.report.doubt.is_some_and(|d| d.stiffness > 0.1) {
            bent.report.notes.push("The force still changes with the size of the cells: use smaller ones for a surer answer.".into());
        } else if bent.report.doubt.is_some_and(|d| d.strain > 0.15) {
            bent.report.notes.push("The strain still changes with the size of the cells. At a sharp inside corner it has no true value and only grows as they shrink: round the corner, or use smaller cells.".into());
        }
    }
    if let (true, Some(most)) = (options.breaks, material.strain_break) {
        let model = Model::new(triangles, case, toward, cell * COARSE)?;
        let element = Element::new(material, model.voxels.size, &case.fill);
        bent.report.breaks = breaks::find(&model, &element, material, most, &mut runner).await?;
    }
    Ok(bent)
}

/// How much larger the boxes are in the copy that is pushed until it breaks. When all of a section gives, small places
/// in it matter less, and it takes many more rounds.
const COARSE: f64 = 1.6;

impl Model {
    fn new(
        triangles: &[Triangle],
        case: &Case,
        toward: [f64; 3],
        cell: f64,
    ) -> Result<Model, Error> {
        let mut voxels = Voxels::new(triangles, cell, &case.fill)?;
        let (min, max) = bounds(triangles);
        let slack = voxels.size.map(|s| s * 0.01);
        let place = |v: &Voxels, n: [u32; 3]| -> [f64; 3] {
            std::array::from_fn(|k| v.origin[k] + f64::from(n[k]) * v.size[k])
        };
        let mut grid = Grid::new(&voxels.at);
        let held = |v: &Voxels, g: &Grid| -> Vec<bool> {
            g.nodes
                .par_iter()
                .map(|n| {
                    case.hold
                        .iter()
                        .any(|r| r.has(place(v, *n), min, max, slack))
                })
                .collect()
        };
        let mut still = held(&voxels, &grid);
        // Pieces that nothing holds would fly off: leave them out.
        let piece = pieces(&grid);
        let kept = holds(&grid, &voxels, &piece, &still);
        if !kept.contains(&true) {
            return Err(Error::new(if still.contains(&true) {
                "the part is held at too small a place: it could still spin. Hold more of it"
            } else {
                "nothing of the part is where it should be held"
            }));
        }
        let mut dropped = 0;
        if kept.contains(&false) {
            let keep: Vec<bool> = grid
                .corners
                .iter()
                .map(|c| kept[piece[c[0] as usize] as usize])
                .collect();
            dropped = keep.iter().filter(|k| !**k).count();
            let mut each = keep.iter();
            voxels.at.retain(|_| *each.next().expect("one for each"));
            let mut each = keep.iter();
            voxels.full.retain(|_| *each.next().expect("one for each"));
            let mut each = keep.iter();
            voxels.stiff.retain(|_| *each.next().expect("one for each"));
            grid = Grid::new(&voxels.at);
            still = held(&voxels, &grid);
        }
        let pushed: Vec<bool> = grid
            .nodes
            .par_iter()
            .zip(&still)
            .map(|(n, still)| !still && case.push.has(place(&voxels, *n), min, max, slack))
            .collect();
        let mut push = vec![0f64; grid.nodes.len() * 3];
        let mut all = 0.0;
        for (n, _) in pushed.iter().enumerate().filter(|(_, p)| **p) {
            let weight: f64 = grid.around[n]
                .iter()
                .filter(|e| **e != NONE)
                .map(|&e| f64::from(voxels.full[e as usize]))
                .sum();
            all += weight;
            (0..3).for_each(|k| push[n * 3 + k] = weight * toward[k]);
        }
        if all == 0.0 {
            return Err(Error::new(if dropped > 0 {
                "the place to push is on a piece that nothing holds, or on nothing at all"
            } else {
                "nothing of the part is where it should be pushed, or all of that is held"
            }));
        }
        push.iter_mut().for_each(|p| *p /= all);
        let free = still
            .iter()
            .flat_map(|s| [if *s { 0.0 } else { 1.0 }; 3])
            .collect();
        Ok(Model {
            voxels,
            grid,
            free,
            push,
            dropped,
        })
    }
}

/// Which piece each node belongs to, numbered from 0.
pub(crate) fn pieces(grid: &Grid) -> Vec<u32> {
    let mut piece = vec![NONE; grid.nodes.len()];
    let mut count = 0;
    let mut next = Vec::new();
    for start in 0..piece.len() {
        if piece[start] != NONE {
            continue;
        }
        piece[start] = count;
        next.push(start as u32);
        while let Some(n) = next.pop() {
            for &e in grid.around[n as usize].iter().filter(|e| **e != NONE) {
                for &m in &grid.corners[e as usize] {
                    if piece[m as usize] == NONE {
                        piece[m as usize] = count;
                        next.push(m);
                    }
                }
            }
        }
        count += 1;
    }
    piece
}

/// Which pieces can't move as a whole: held at three places or more that aren't in one line.
fn holds(grid: &Grid, voxels: &Voxels, piece: &[u32], still: &[bool]) -> Vec<bool> {
    let count = piece.iter().max().map_or(0, |m| *m as usize + 1);
    // For each piece its first held node, a direction to another, and whether a third is off that line.
    type Point = [f64; 3];
    let mut seen: Vec<(Option<Point>, Option<Point>, bool)> = vec![(None, None, false); count];
    for (n, _) in still.iter().enumerate().filter(|(_, s)| **s) {
        let p: Point = std::array::from_fn(|k| f64::from(grid.nodes[n][k]) * voxels.size[k]);
        let (first, line, enough) = &mut seen[piece[n] as usize];
        let Some(first) = first else {
            *first = Some(p);
            continue;
        };
        let d: [f64; 3] = std::array::from_fn(|k| p[k] - first[k]);
        let Some(line) = line else {
            *line = Some(d);
            continue;
        };
        let off: f64 = (0..3)
            .map(|k| {
                (line[(k + 1) % 3] * d[(k + 2) % 3] - line[(k + 2) % 3] * d[(k + 1) % 3]).powi(2)
            })
            .sum();
        *enough |= off > 1e-12;
    }
    seen.into_iter().map(|s| s.2).collect()
}

/// Solves on the GPU or the CPU.
pub(crate) struct Runner {
    choice: Choice,
    /// The GPU, or why there is none.
    gpu: Result<Gpu, String>,
}

/// A problem, and its copy on the GPU if that is where it is solved.
pub(crate) struct Ready<'a> {
    problem: Problem<'a>,
    loaded: Option<Loaded>,
}

impl Runner {
    pub async fn open(choice: Choice, cells: f64) -> Result<Runner, Error> {
        let gpu = match choice {
            Choice::Auto if cells < GPU_CELLS => Err(format!(
                "so small a part is quicker on the CPU: under {GPU_CELLS} cells"
            )),
            _ => match choice.pick().await.map_err(Error::new)? {
                Pick::Cpu(why) => Err(why),
                Pick::Gpu(adapter) => match Gpu::open(adapter).await {
                    Ok(gpu) => Ok(gpu),
                    Err(e) => Err(choice.fall_back(e).map_err(Error::new)?),
                },
            },
        };
        Ok(Runner { choice, gpu })
    }

    /// The GPU failed: go on without it, or give up if it was asked for.
    fn drop_gpu(&mut self, error: Error) -> Result<(), Error> {
        self.gpu = Err(self.choice.fall_back(error).map_err(Error::new)?);
        Ok(())
    }

    pub fn ready<'a>(&mut self, problem: Problem<'a>) -> Result<Ready<'a>, Error> {
        let mut loaded = None;
        if let Ok(gpu) = &self.gpu {
            match gpu.load(&problem) {
                Ok(l) => loaded = Some(l),
                Err(e) => self.drop_gpu(e)?,
            }
        }
        Ok(Ready { problem, loaded })
    }

    fn turn(&self, ready: &mut Ready<'_>, turns: Vec<[f32; 9]>) {
        ready.problem.turns = turns;
        if let (Ok(gpu), Some(loaded)) = (&self.gpu, &ready.loaded) {
            gpu.turn(loaded, &ready.problem);
        }
    }

    /// The boxes are only so stiff now. The coarser copies stay as they were: they only lead the way to the answer.
    pub fn soften(&self, ready: &mut Ready<'_>, stiff: &[[f32; 2]]) {
        ready.problem.stiff.copy_from_slice(stiff);
        if let (Ok(gpu), Some(loaded)) = (&self.gpu, &ready.loaded) {
            gpu.turn(loaded, &ready.problem);
        }
    }

    pub async fn solve(
        &mut self,
        ready: &Ready<'_>,
        b: &[f32],
        tolerance: f64,
    ) -> Result<Vec<f32>, Error> {
        if let (Ok(gpu), Some(loaded)) = (&self.gpu, &ready.loaded) {
            match gpu.solve(loaded, b, tolerance).await {
                Ok(x) => return Ok(x),
                Err(e) => self.drop_gpu(e)?,
            }
        }
        ready.problem.solve(b, tolerance)
    }

    pub fn ran(&self) -> Ran {
        match &self.gpu {
            Ok(gpu) => gpu.ran.clone(),
            Err(why) => Ran::cpu(rayon::current_num_threads(), why.clone()),
        }
    }
}

/// `auto` leaves parts of fewer cells than this to the CPU.
const GPU_CELLS: f64 = 10_000.0;

pub(crate) type Turn = [f64; 9];
pub(crate) const STRAIGHT: Turn = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// How a box is turned by the movements of its corners: the turn nearest to what is done to its middle.
fn turn_of(u: &[f64; 24], size: [f64; 3]) -> Turn {
    let mut f = STRAIGHT;
    for a in 0..8 {
        for i in 0..3 {
            for j in 0..3 {
                f[i * 3 + j] += u[a * 3 + i] * side(a, j) / (4.0 * size[j]);
            }
        }
    }
    // Newton's way to the nearest turn: the mean of a matrix and its inverse the other way round, over and over.
    for _ in 0..30 {
        let c = |i: usize, j: usize| {
            let (a, b, c, d) = ((i + 1) % 3, (i + 2) % 3, (j + 1) % 3, (j + 2) % 3);
            f[a * 3 + c] * f[b * 3 + d] - f[a * 3 + d] * f[b * 3 + c]
        };
        let det = f[0] * c(0, 0) + f[1] * c(0, 1) + f[2] * c(0, 2);
        if det <= 0.02 {
            // Turned inside out on the way to the answer: no turn to speak of.
            return STRAIGHT;
        }
        let next: Turn = std::array::from_fn(|n| (f[n] + c(n / 3, n % 3) / det) / 2.0);
        let change = (0..9).map(|n| (next[n] - f[n]).abs()).fold(0.0, f64::max);
        f = next;
        if change < 1e-13 {
            break;
        }
    }
    f
}

pub(crate) fn gather(corners: &[u32; 8], u: &[f64]) -> [f64; 24] {
    std::array::from_fn(|i| u[corners[i / 3] as usize * 3 + i % 3])
}

/// What is left of a box's movements once its turn is taken out, in its own frame.
pub(crate) fn own(u: &[f64; 24], turn: &Turn, size: [f64; 3]) -> [f64; 24] {
    let mean: [f64; 3] = std::array::from_fn(|k| (0..8).map(|a| u[a * 3 + k]).sum::<f64>() / 8.0);
    let mut out = [0.0; 24];
    for a in 0..8 {
        let rest: [f64; 3] = std::array::from_fn(|k| side(a, k) * size[k] / 2.0);
        // turn' (rest + u) - rest, with the difference of turn and none taken first: it is small when they are.
        for i in 0..3 {
            out[a * 3 + i] = (0..3)
                .map(|k| {
                    let one = if i == k { 1.0 } else { 0.0 };
                    turn[k * 3 + i] * (u[a * 3 + k] - mean[k]) + (turn[k * 3 + i] - one) * rest[k]
                })
                .sum();
        }
    }
    out
}

pub(crate) fn turns(model: &Model, u: &[f64]) -> Vec<Turn> {
    model
        .grid
        .corners
        .par_iter()
        .with_min_len(512)
        .map(|c| turn_of(&gather(c, u), model.voxels.size))
        .collect()
}

/// The force that holds the part in a shape, at each node.
pub(crate) fn holding(
    model: &Model,
    element: &Element,
    stiff: &[[f32; 2]],
    u: &[f64],
    turns: &[Turn],
) -> Vec<f64> {
    let each: Vec<[f64; 24]> = model
        .grid
        .corners
        .par_iter()
        .zip(turns)
        .zip(stiff)
        .with_min_len(512)
        .map(|((corners, turn), stiff)| {
            let d = own(&gather(corners, u), turn, element.size);
            let mut f = [0.0; 24];
            for (k, stiff) in [&element.k, &element.infill].into_iter().zip(stiff) {
                if *stiff == 0.0 {
                    continue;
                }
                for (row, d) in k.iter().zip(d) {
                    (0..24).for_each(|i| f[i] += f64::from(*stiff) * row[i] * d);
                }
            }
            std::array::from_fn(|i| (0..3).map(|m| turn[i % 3 * 3 + m] * f[i / 3 * 3 + m]).sum())
        })
        .collect();
    model
        .grid
        .around
        .par_iter()
        .with_min_len(1024)
        .flat_map_iter(|around| {
            let mut sum = [0.0; 3];
            for (c, &e) in around.iter().enumerate().filter(|(_, e)| **e != NONE) {
                (0..3).for_each(|k| sum[k] += each[e as usize][c * 3 + k]);
            }
            sum
        })
        .collect()
}

pub(crate) fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.par_chunks(8192)
        .zip(b.par_chunks(8192))
        .map(|(a, b)| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>())
        .collect::<Vec<f64>>()
        .iter()
        .sum()
}

pub(crate) fn largest(u: &[f64]) -> f64 {
    u.par_chunks_exact(3)
        .map(|u| u.iter().map(|c| c * c).sum::<f64>())
        .reduce(|| 0.0, f64::max)
        .sqrt()
}

/// Settled when a round moves nothing by more than this share of the farthest.
const CLOSE: f64 = 3e-4;
/// Stretched so many times beyond what the plastic takes once, the part is broken, and is bent no further.
const BROKEN: f64 = 3.0;
/// Rounds to wait for that.
const ROUNDS: usize = 40;
/// A box may turn this far (radians, about) before the solver's coarser copies are made anew.
const STALE: f64 = 0.12;
/// What of the push one step may turn the part by, in radians.
const STEP: f64 = 0.7;

/// Let the part settle under the push, in steps when it is a long way.
async fn settle(
    model: &Model,
    element: &Element,
    material: &Material,
    by: Push,
    runner: &mut Runner,
) -> Result<Settled, Error> {
    let mut steps = 0;
    let mut rounds = 0;
    loop {
        let tried = attempt(
            model,
            element,
            material,
            by,
            runner,
            &mut steps,
            &mut rounds,
        );
        match tried.await? {
            Some(settled) => return Ok(settled),
            None if steps >= 32 => {
                return Err(Error::new(
                    "the part does not come to rest under this push: it folds, snaps over or slips away. Try a \
                     smaller push",
                ));
            }
            None => steps *= 3,
        }
    }
}

async fn attempt(
    model: &Model,
    element: &Element,
    material: &Material,
    by: Push,
    runner: &mut Runner,
    steps: &mut usize,
    rounds: &mut usize,
) -> Result<Option<Settled>, Error> {
    let (voxels, grid) = (&model.voxels, &model.grid);
    let small = |v: &[f64], free: &[f32]| -> Vec<f32> {
        v.par_iter()
            .zip(free)
            .with_min_len(8192)
            .map(|(v, f)| *v as f32 * f)
            .collect()
    };
    let single =
        |t: &[Turn]| -> Vec<[f32; 9]> { t.par_iter().map(|t| t.map(|c| c as f32)).collect() };
    let mut u = vec![0f64; grid.nodes.len() * 3];
    let mut now = vec![STRAIGHT; grid.corners.len()];
    let mut force = 0.0;
    let mut built = now.clone();
    let build = |turns: &[Turn]| Problem::new(grid, &voxels.stiff, element, turns, &model.free);
    let mut ready = runner.ready(build(&now))?;
    let push = small(&model.push, &model.free);
    // The movements under one newton.
    let mut soft: Vec<f32> = runner.solve(&ready, &push, 1e-4).await?;
    let along = |v: &[f32]| -> f64 {
        v.par_chunks(8192)
            .zip(model.push.par_chunks(8192))
            .map(|(a, b)| a.iter().zip(b).map(|(a, b)| f64::from(*a) * b).sum::<f64>())
            .collect::<Vec<f64>>()
            .iter()
            .sum()
    };
    // How far would it turn, and how hard would it be stretched, if it went on as it begins?
    let scale = match by {
        Push::Newtons(f) => f,
        Push::Millimetres(d) => d / along(&soft),
    };
    let begun: Vec<f64> = soft.par_iter().map(|s| f64::from(*s) * scale).collect();
    let used =
        |u: &[f64], turns: &[Turn]| used_once(&strains(model, element, u, turns), voxels, material);
    let hard = used(&begun, &now);
    if *steps == 0 {
        let far = grid
            .corners
            .par_iter()
            .map(|c| {
                let u = gather(c, &begun);
                let slope = |i: usize, j: usize| {
                    (0..8).map(|a| u[a * 3 + i] * side(a, j)).sum::<f64>() / (4.0 * element.size[j])
                };
                (0..3)
                    .map(|k| (slope(k, (k + 1) % 3) - slope((k + 1) % 3, k)).abs() / 2.0)
                    .fold(0.0, f64::max)
            })
            .reduce(|| 0.0, f64::max);
        *steps = ((far / STEP).ceil() as usize).clamp(1, 12);
    }
    let stride = 1.0 / *steps as f64;
    let mut done = 0.0;
    while done < 1.0 {
        // A push far beyond the plastic is come at from below, to find where it gives way.
        let share = match done {
            0.0 => stride.min(1.0 / hard),
            _ => f64::min(done * 2.0, done + stride),
        };
        let share = if share > 1.0 - 1e-9 { 1.0 } else { share };
        let mut past: Vec<(Vec<f64>, Vec<f64>)> = Vec::new();
        let mut settled = false;
        let mut best = f64::INFINITY;
        for round in 0..ROUNDS {
            *rounds += 1;
            // Turned further than the solver's coarser copies can stand?
            let stale = now
                .par_iter()
                .zip(&built)
                .map(|(a, b)| (0..9).map(|n| (a[n] - b[n]).abs()).fold(0.0, f64::max))
                .reduce(|| 0.0, f64::max);
            if stale > STALE {
                built.clone_from(&now);
                ready = runner.ready(build(&now))?;
                soft = runner.solve(&ready, &push, 1e-4).await?;
            } else {
                runner.turn(&mut ready, single(&now));
            }
            if let Push::Newtons(f) = by {
                force = f * share;
            }
            let held = holding(model, element, &voxels.stiff, &u, &now);
            let left: Vec<f64> = model
                .push
                .par_iter()
                .zip(&held)
                .map(|(p, h)| p * force - h)
                .collect();
            let change = runner
                .solve(&ready, &small(&left, &model.free), 1e-3)
                .await?;
            let more = match by {
                Push::Newtons(_) => 0.0,
                Push::Millimetres(d) => {
                    (d * share - dot(&u, &model.push) - along(&change)) / along(&soft)
                }
            };
            force += more;
            let change: Vec<f64> = change
                .par_iter()
                .zip(&soft)
                .map(|(c, s)| f64::from(*c) + more * f64::from(*s))
                .collect();
            let moves = largest(&change);
            let next = mixed(&u, &change, &mut past);
            u = next;
            now = turns(model, &u);
            let far = largest(&u);
            if !far.is_finite() {
                return Ok(None);
            }
            // On the way to the whole push, nearly is near enough.
            let close = if share == 1.0 { CLOSE } else { CLOSE * 100.0 };
            if moves <= close * far {
                settled = true;
                break;
            }
            best = best.min(moves);
            if round > 12 && moves > best * 50.0 {
                return Ok(None);
            }
        }
        if !settled {
            return Ok(None);
        }
        done = share;
        if done < 1.0 && used(&u, &now) > BROKEN {
            break;
        }
    }
    Ok(Some(Settled {
        moved: u,
        force,
        rounds: *rounds,
        share: done,
    }))
}

/// Rounds remembered to guess the next from.
const MEMORY: usize = 8;

/// The next shape to try, from this one and the change a round makes to it: a mix of the last few rounds in which the
/// changes nearly cancel (Anderson's method). Plain rounds alone go astray when a thin part bends far.
fn mixed(u: &[f64], change: &[f64], past: &mut Vec<(Vec<f64>, Vec<f64>)>) -> Vec<f64> {
    if past.len() == MEMORY {
        past.remove(0);
    }
    let mut next: Vec<f64> = u.par_iter().zip(change).map(|(u, c)| u + c).collect();
    let n = past.len();
    if n > 0 {
        let apart: Vec<Vec<f64>> = past
            .iter()
            .map(|(_, c)| change.par_iter().zip(c).map(|(a, b)| a - b).collect())
            .collect();
        let mut square = vec![0.0; n * n];
        for i in 0..n {
            for j in 0..=i {
                square[i * n + j] = dot(&apart[i], &apart[j]);
                square[j * n + i] = square[i * n + j];
            }
        }
        for i in 0..n {
            square[i * n + i] *= 1.0 + 1e-9;
        }
        let right: Vec<f64> = apart.iter().map(|a| dot(a, change)).collect();
        if let Some(inverse) = crate::dense::inverse(square, n) {
            for i in 0..n {
                let share: f64 = (0..n).map(|j| inverse[i * n + j] * right[j]).sum();
                let (was, did) = &past[i];
                next.par_iter_mut()
                    .enumerate()
                    .with_min_len(8192)
                    .for_each(|(k, next)| {
                        *next -= share * ((u[k] + change[k]) - (was[k] + did[k]));
                    });
            }
        }
    }
    past.push((u.to_vec(), change.to_vec()));
    next
}

/// The largest of the three main strains.
fn main_strain(e: &[f64; 6]) -> f64 {
    let [xx, yy, zz] = [e[0], e[1], e[2]];
    let [xy, yz, zx] = [e[3] / 2.0, e[4] / 2.0, e[5] / 2.0];
    let mean = (xx + yy + zz) / 3.0;
    let off = xy * xy + yz * yz + zx * zx;
    let p = (((xx - mean).powi(2) + (yy - mean).powi(2) + (zz - mean).powi(2) + 2.0 * off) / 6.0)
        .sqrt();
    if p < 1e-15 {
        return mean;
    }
    let [a, b, c] = [xx - mean, yy - mean, zz - mean].map(|v| v / p);
    let [d, e, f] = [xy / p, yz / p, zx / p];
    let half = (a * (b * c - e * e) - d * (d * c - e * f) + f * (d * e - b * f)) / 2.0;
    mean + 2.0 * p * (half.clamp(-1.0, 1.0).acos() / 3.0).cos()
}

/// Boxes less full than this have no say in the most strain: they are only shavings.
const HEARD: f32 = 0.4;

/// Whether the part breaks when a box does. Infill may crack and the walls and skins around it still hold: pulled bars
/// with 25% infill were measured to break when their walls do.
pub(crate) fn counts(voxels: &Voxels, e: usize) -> bool {
    voxels.kind(e) >= voxels.wall
}

/// Whether a box is a shaving, or the skin over a full one, which is read from that.
fn thin(model: &Model, e: usize) -> bool {
    let full = |e: usize| model.voxels.full[e] == 1.0;
    let below = |place| across(model, e, place).is_some_and(full);
    model.voxels.full[e] < HEARD || !full(e) && (0..PLACES.len()).any(below)
}

/// The box on the other side of a face.
fn across(model: &Model, e: usize, place: usize) -> Option<usize> {
    beside(&model.grid, e, PLACES[place].map(|p| p as i32))
}

/// How far beyond the middle of a box, towards a face, the plastic ends, in halves of a box: 1 is at the face. It goes
/// on into a part-full box over a full one, and ends short of the far face of a part-full one.
fn reach(model: &Model, e: usize, place: usize) -> f64 {
    let full = &model.voxels.full;
    match across(model, e, place) {
        _ if full[e] < 1.0 => (2.0 * f64::from(full[e]) - 1.0).max(0.0),
        Some(other) if full[other] < 1.0 => 1.0 + 2.0 * f64::from(full[other]),
        _ => 1.0,
    }
}

/// The strain at each of `PLACES` in a box.
type Faces = [[f32; 6]; 6];

/// For each box the most it is stretched any way, and the most its layers are pulled apart or slid over one another,
/// each with the face it is at.
///
/// A smooth surface is cut into steps by the boxes, and the strain jumps up and down at each. So what counts at a face
/// is the mean over the boxes beside it on the same side, the nearest most. Each counts only with the one opposite, so
/// that a strain that grows towards an edge is not averaged away.
pub(crate) fn strains(
    model: &Model,
    element: &Element,
    u: &[f64],
    turns: &[Turn],
) -> Vec<[(f64, usize); 2]> {
    let (voxels, grid) = (&model.voxels, &model.grid);
    let each: Vec<Faces> = grid
        .corners
        .par_iter()
        .zip(turns)
        .enumerate()
        .map(|(e, (corners, turn))| {
            let d = own(&gather(corners, u), turn, element.size);
            let middle: [f64; 6] = std::array::from_fn(|r| {
                [0, 1]
                    .iter()
                    .map(|&p| dot(&element.strain[p][r], &d))
                    .sum::<f64>()
                    / 2.0
            });
            std::array::from_fn(|place| {
                std::array::from_fn(|r| {
                    let there = dot(&element.strain[place][r], &d);
                    (middle[r] + reach(model, e, place) * (there - middle[r])) as f32
                })
            })
        })
        .collect();
    // How solid the plastic in a box is: walls and infill are stretched each in their own way.
    let kind = |e: usize| voxels.kind(e);
    (0..each.len())
        .into_par_iter()
        .with_min_len(512)
        .map(|e| {
            let mut most = [(0.0, 0); 2];
            if thin(model, e) {
                return most;
            }
            for place in 0..PLACES.len() {
                let (a, b) = ((place / 2 + 1) % 3, (place / 2 + 2) % 3);
                let (mut sum, mut all) = ([0.0; 6], 0.0);
                for n in 0..9 {
                    let mut to = [0; 3];
                    (to[a], to[b]) = (n % 3 - 1, n / 3 - 1);
                    // Where the surface steps down, on from the box below.
                    let mut under = [0; 3];
                    under[place / 2] = if place % 2 == 0 { 1 } else { -1 };
                    let alike = |to: [i32; 3]| {
                        beside(grid, e, to)
                            .or_else(|| beside(grid, e, std::array::from_fn(|k| to[k] + under[k])))
                            .filter(|other| (0.5..2.0).contains(&(kind(*other) / kind(e))))
                    };
                    let (Some(other), Some(_)) = (alike(to), alike(to.map(|t: i32| -t))) else {
                        continue;
                    };
                    let weight = f64::from(
                        voxels.full[other] * [4.0, 2.0, 1.0][(to[a].abs() + to[b].abs()) as usize],
                    );
                    all += weight;
                    (0..6).for_each(|r| sum[r] += weight * f64::from(each[other][place][r]));
                }
                let strain = sum.map(|s| s / all);
                let slid = element.slide * (strain[4] * strain[4] + strain[5] * strain[5]);
                let apart = (strain[2].max(0.0).powi(2) + slid).sqrt();
                for (most, value) in most.iter_mut().zip([main_strain(&strain), apart]) {
                    if value > most.0 {
                        *most = (value, place);
                    }
                }
            }
            most
        })
        .collect()
}

/// The box so many boxes from another along each axis (-1, 0 or 1), if there is one.
fn beside(grid: &Grid, e: usize, to: [i32; 3]) -> Option<usize> {
    // They share a corner: on the far side of the one is on the near side of the other.
    let corner = |sign: i32| {
        (0..3)
            .filter(|k| to[*k] == sign)
            .map(|k| 1 << k)
            .sum::<usize>()
    };
    let shared = grid.corners[e][corner(1)] as usize;
    let other = grid.around[shared][corner(-1)];
    (other != NONE).then_some(other as usize)
}

/// The most strain as a share of what the material takes once.
fn used_once(each: &[[(f64, usize); 2]], voxels: &Voxels, material: &Material) -> f64 {
    let once = material.strain_once;
    each.par_iter()
        .enumerate()
        .filter(|(e, _)| counts(voxels, *e))
        .map(|(_, [any, up])| (any.0 / once.along).max(up.0 / once.across))
        .reduce(|| 0.0, f64::max)
}

fn tell(
    model: Model,
    element: &Element,
    material: &Material,
    settled: Settled,
    device: Ran,
) -> Bent {
    let Model {
        voxels,
        grid,
        push,
        dropped,
        ..
    } = &model;
    let now = turns(&model, &settled.moved);
    let each = strains(&model, element, &settled.moved, &now);
    let most = |which: usize, often: f64, once: f64| {
        let mut top = (0.0, 0, 0);
        for (e, m) in each.iter().enumerate().filter(|(e, _)| counts(voxels, *e)) {
            if m[which].0 > top.0 {
                top = (m[which].0, e, m[which].1);
            }
        }
        let reach = reach(&model, top.1, top.2);
        let at = std::array::from_fn(|k| {
            voxels.origin[k]
                + (f64::from(voxels.at[top.1][k]) + 0.5 + PLACES[top.2][k] * reach / 2.0)
                    * voxels.size[k]
        });
        Stretch {
            strain: top.0,
            at,
            often,
            once,
        }
    };
    let (often, once) = (material.strain_often, material.strain_once);
    let stretched = most(0, often.along, once.along);
    let layers = most(1, often.across, once.across);
    let part = |of: fn(&Stretch) -> f64| of(&stretched).max(of(&layers));
    let (use_often, use_once) = (part(|s| s.strain / s.often), part(|s| s.strain / s.once));
    let share = grid
        .around
        .par_iter()
        .map(|around| {
            let (mut sum, mut weight) = (0.0, 0.0);
            for &e in around.iter().filter(|e| **e != NONE) {
                let [any, up] = each[e as usize];
                let full = f64::from(voxels.full[e as usize]);
                if any.0 == 0.0 {
                    continue;
                }
                sum += full * (any.0 / once.along).max(up.0 / once.across);
                weight += full;
            }
            if weight > 0.0 {
                (sum / weight) as f32
            } else {
                0.0
            }
        })
        .collect();
    let moved = dot(&settled.moved, push);
    let turned = now
        .par_iter()
        .map(|t| ((t[0] + t[4] + t[8] - 1.0) / 2.0).clamp(-1.0, 1.0).acos())
        .reduce(|| 0.0, f64::max)
        .to_degrees();
    let mut notes = Vec::new();
    if *dropped > 0 {
        notes.push(format!(
            "{dropped} cells belong to pieces that nothing holds, and were left out: parts that only touch or push \
             on each other are not joined."
        ));
    }
    let core = (each.par_iter().enumerate())
        .filter(|(e, _)| !counts(voxels, *e))
        .map(|(_, [any, up])| (any.0 / once.along).max(up.0 / once.across))
        .reduce(|| 0.0, f64::max);
    if core > 1.0 && core > use_once {
        notes.push(format!(
            "The infill gives way first, from about {:.0}% of this push: the walls may still hold, but use more of it, or \
             thicker walls, to be sure.",
            100.0 / core
        ));
    }
    if settled.share < 1.0 {
        notes.push(format!(
            "The plastic gives way long before the whole push: this is with {:.2}% of it.",
            settled.share * 100.0
        ));
    } else if stretched.strain > 0.1 {
        notes.push("The plastic is stretched by more than 10%: it is softer there than reckoned here, so the force is less.".into());
    } else if use_once > 1.0 {
        notes.push("Past this strain the plastic gives way: the real part is softer than reckoned here, and stays bent.".into());
    }
    let report = Report {
        share: settled.share,
        force: settled.force,
        moved,
        stiffness: settled.force / moved,
        farthest: largest(&settled.moved),
        turned,
        verdict: Verdict::of(use_often, use_once),
        margin: 1.0 / use_once,
        breaks: None,
        stretched,
        layers,
        doubt: None,
        cells: voxels.at.len(),
        cell: voxels.size,
        rounds: settled.rounds,
        notes,
    };
    let Model { voxels, grid, .. } = model;
    Bent {
        report,
        device,
        drawn: Drawn {
            voxels,
            grid,
            moved: settled.moved,
            share,
        },
    }
}

impl Bent {
    /// The part to draw, with its movements made `scale` times as large (1 is what happens, 0 is at rest). Long
    /// triangles are split, so that they can bend.
    pub fn shape(&self, triangles: &[Triangle], scale: f64) -> Shape {
        self.drawn.shape(triangles, scale)
    }
}

impl Options {
    /// How large the boxes of a model are to be.
    pub(crate) fn size(&self, triangles: &[Triangle]) -> Result<f64, Error> {
        match self.cell {
            Some(cell) if cell.is_finite() && cell > 0.0 => Ok(cell),
            Some(_) => Err(Error::new("the size of a cell must be more than 0")),
            None => {
                // Overlapping shells count twice here: a little coarser, no more.
                let volume = crate::parts::volume(triangles);
                Ok((volume / self.cells.max(1) as f64).cbrt().max(0.02))
            }
        }
    }
}

impl Drawn {
    pub fn shape(&self, triangles: &[Triangle], scale: f64) -> Shape {
        let v = &self.voxels;
        let size = v.size.iter().copied().fold(0.0, f64::max);
        let extent = (0..3)
            .map(|k| (v.dims[k] as f64 * v.size[k]).powi(2))
            .sum::<f64>()
            .sqrt();
        let long = (size * 2.0).max(extent / 120.0);
        let each: Vec<(Vec<f32>, Vec<f32>)> = triangles
            .par_iter()
            .with_min_len(64)
            .map(|t| {
                let (mut at, mut share) = (Vec::new(), Vec::new());
                split(*t, long, &mut |t| {
                    for p in t {
                        let (moved, s) = self.at(p);
                        at.extend((0..3).map(|k| (p[k] + scale * moved[k]) as f32));
                        share.push(s);
                    }
                });
                (at, share)
            })
            .collect();
        let (mut positions, mut share) = (Vec::new(), Vec::new());
        for (p, s) in each {
            positions.extend(p);
            share.extend(s);
        }
        Shape { positions, share }
    }

    /// How a place on the part moves, and the strain around it.
    fn at(&self, p: [f64; 3]) -> ([f64; 3], f32) {
        let v = &self.voxels;
        let g: [f64; 3] = std::array::from_fn(|k| (p[k] - v.origin[k]) / v.size[k]);
        let here: [i64; 3] =
            std::array::from_fn(|k| (g[k].floor() as i64).clamp(0, v.dims[k] as i64 - 1));
        let find = |at: [i64; 3]| {
            let want = (at[2], at[1], at[0]);
            v.at.binary_search_by_key(&want, |b| (b[2].into(), b[1].into(), b[0].into()))
                .ok()
        };
        // A shaving that was left out moves with the box beside it.
        let found = find(here).or_else(|| {
            let mut near: Vec<(f64, usize)> = Vec::new();
            for n in 0..27 {
                let at = [
                    here[0] + n % 3 - 1,
                    here[1] + n / 3 % 3 - 1,
                    here[2] + n / 9 - 1,
                ];
                if let Some(e) = find(at) {
                    let far = (0..3).map(|k| (g[k] - at[k] as f64 - 0.5).powi(2)).sum();
                    near.push((far, e));
                }
            }
            near.into_iter()
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|n| n.1)
        });
        let Some(e) = found else {
            return ([0.0; 3], 0.0);
        };
        let (mut moved, mut share) = ([0.0; 3], 0.0);
        for (c, &n) in self.grid.corners[e].iter().enumerate() {
            let weight: f64 = (0..3)
                .map(|k| {
                    let s = g[k] - f64::from(v.at[e][k]);
                    if side(c, k) > 0.0 { s } else { 1.0 - s }
                })
                .product();
            (0..3).for_each(|k| moved[k] += weight * self.moved[n as usize * 3 + k]);
            share += weight as f32 * self.share[n as usize];
        }
        (moved, share.max(0.0))
    }
}

/// Split a triangle until no side is longer than `long`. Whether a side is split depends on that side alone, so
/// neighbours still meet.
fn split(t: Triangle, long: f64, out: &mut impl FnMut(Triangle)) {
    let middle = |a: [f64; 3], b: [f64; 3]| -> Option<[f64; 3]> {
        let far: f64 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
        (far > long * long).then(|| std::array::from_fn(|k| (a[k] + b[k]) / 2.0))
    };
    // Turn it so that the split sides come first.
    let cuts = [middle(t[0], t[1]), middle(t[1], t[2]), middle(t[2], t[0])];
    let first = match cuts.map(|c| c.is_some()) {
        [false, false, false] => return out(t),
        [true, true, true] | [true, false, false] | [true, true, false] => 0,
        [false, true, _] => 1,
        [_, false, true] => 2,
    };
    let [a, b, c] = std::array::from_fn(|k| t[(first + k) % 3]);
    let [ab, bc, ca] = std::array::from_fn(|k| cuts[(first + k) % 3]);
    match (ab, bc, ca) {
        (Some(p), None, _) => {
            split([a, p, c], long, out);
            split([p, b, c], long, out);
        }
        (Some(p), Some(q), None) => {
            split([p, b, q], long, out);
            split([a, p, q], long, out);
            split([a, q, c], long, out);
        }
        (Some(p), Some(q), Some(r)) => {
            for t in [[a, p, r], [p, b, q], [r, q, c], [p, q, r]] {
                split(t, long, out);
            }
        }
        (None, ..) => out([a, b, c]),
    }
}
