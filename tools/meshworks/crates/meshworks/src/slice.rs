//! A model cut into layers: each layer's outline, taken halfway up the layer.
use crate::mesh::{Mesh, Topology};
use crate::plane::{Boxes, Point, Rect, Region, STEP, sides, solid};
use crate::{Error, Options};
use rayon::prelude::*;
use std::ops::Range;

/// The most layers a check looks at.
const MAX_LAYERS: usize = 100_000;
/// The most times triangles may cross layers, all added up.
const MAX_CROSSINGS: u64 = 1_000_000_000;
/// Layers are cut in batches of at most this many, and of this many crossings.
const BATCH_LAYERS: usize = 256;
const BATCH_CROSSINGS: u64 = 3_000_000;
/// Open outlines in one layer that are matched end to end; with more, each is closed on itself.
const MOST_MATCHED: usize = 256;
/// The most times the outlines of layers may cross one another, for the layers in memory at once: every crossing is a
/// corner of what comes out, and a few thousand crossed bars have millions.
pub(crate) const MOST_TANGLED: usize = 2_000_000;
/// Sides looked at together when crossings are counted, and the most pairs of such runs in one layer.
const RUN: usize = 16;
const MOST_RUNS: usize = 1_000_000;
const NONE: u32 = u32::MAX;

pub(crate) struct Slicer<'a> {
    mesh: &'a Mesh,
    topology: &'a Topology,
    /// How many planes lie at or below each vertex: a vertex is above plane i when its level is over i. So a vertex on
    /// a plane is above it, for every triangle alike, and a flat face at the height of a plane is never half cut.
    levels: Vec<u32>,
    /// Triangles that cross each layer.
    crossings: Vec<u32>,
    first: f64,
    height: f64,
    pub layers: usize,
}

/// The outlines of one layer as cut, closed, and how often they cross one another.
pub(crate) struct Outlines {
    lines: Vec<Vec<Point>>,
    pub crossings: usize,
    guessed: bool,
}

/// One layer as a solid shape, and whether it had to be closed by guessing.
pub(crate) struct Layer {
    pub region: Region,
    pub guessed: bool,
}

impl<'a> Slicer<'a> {
    pub fn new(
        mesh: &'a Mesh,
        topology: &'a Topology,
        options: &Options,
    ) -> Result<Slicer<'a>, Error> {
        let (first, height) = (options.first_layer, options.layer_height);
        let tall = mesh.bounds.size()[2];
        if (tall - first) / height > MAX_LAYERS as f64 {
            return Err(Error::TooManyLayers);
        }
        let mut slicer = Slicer {
            mesh,
            topology,
            levels: Vec::new(),
            crossings: Vec::new(),
            first,
            height,
            layers: 0,
        };
        slicer.layers = slicer.planes_to(tall) as usize;
        let bed = mesh.bounds.min[2];
        slicer.levels = mesh
            .vertices
            .par_iter()
            .map(|v| slicer.planes_to(v[2] - bed))
            .collect();
        let mut change = vec![0i64; slicer.layers + 1];
        let mut total = 0;
        for t in &mesh.triangles {
            let span = slicer.span(t);
            total += span.len() as u64;
            change[span.start as usize] += 1;
            change[span.end as usize] -= 1;
        }
        if total > MAX_CROSSINGS {
            return Err(Error::TooManyCrossings);
        }
        let mut now = 0;
        slicer.crossings = change[..slicer.layers]
            .iter()
            .map(|c| {
                now += c;
                now as u32
            })
            .collect();
        Ok(slicer)
    }

    /// The height above the bed of the bottom of a layer (and so of the top of the one below).
    pub fn bottom(&self, layer: usize) -> f64 {
        match layer {
            0 => 0.0,
            i => self.first + (i - 1) as f64 * self.height,
        }
    }

    /// Where a layer is cut: halfway up it.
    pub fn plane(&self, layer: usize) -> f64 {
        (self.bottom(layer) + self.bottom(layer + 1)) / 2.0
    }

    /// How many planes lie at or below a height.
    fn planes_to(&self, z: f64) -> u32 {
        let mut n = ((z - self.first) / self.height + 1.5).max(0.0) as usize;
        while n > 0 && self.plane(n - 1) > z {
            n -= 1;
        }
        while self.plane(n) <= z {
            n += 1;
        }
        n as u32
    }

    fn span(&self, t: &[u32; 3]) -> Range<u32> {
        let l = t.map(|v| self.levels[v as usize]);
        l[0].min(l[1]).min(l[2])..l[0].max(l[1]).max(l[2])
    }

    /// The layers in batches that fit in memory.
    pub fn batches(&self) -> Vec<Range<usize>> {
        let mut batches = Vec::new();
        let (mut start, mut sum) = (0, 0);
        for (i, &n) in self.crossings.iter().enumerate() {
            if i > start && (sum + u64::from(n) > BATCH_CROSSINGS || i - start == BATCH_LAYERS) {
                batches.push(start..i);
                (start, sum) = (i, 0);
            }
            sum += u64::from(n);
        }
        if start < self.layers {
            batches.push(start..self.layers);
        }
        batches
    }

    /// Cut the layers of a batch.
    pub fn cut(&self, batch: Range<usize>) -> Result<Vec<Outlines>, Error> {
        let mut starts = vec![0usize; batch.len() + 1];
        for (i, layer) in batch.clone().enumerate() {
            starts[i + 1] = starts[i] + self.crossings[layer] as usize;
        }
        let mut next = starts.clone();
        let mut members = vec![0u32; starts[batch.len()]];
        for (t, tri) in self.mesh.triangles.iter().enumerate() {
            let span = self.span(tri);
            let from = (span.start as usize).max(batch.start);
            for layer in from..(span.end as usize).min(batch.end) {
                let at = &mut next[layer - batch.start];
                members[*at] = t as u32;
                *at += 1;
            }
        }
        (0..batch.len())
            .into_par_iter()
            .map(|i| self.layer(batch.start + i, &members[starts[i]..starts[i + 1]]))
            .collect()
    }

    /// Where an edge crosses a plane, on the grid. Both its triangles get the same point.
    fn cross(&self, edge: u32, plane: f64) -> Point {
        let [a, b] = self.topology.ends[edge as usize].map(|v| self.mesh.vertices[v as usize]);
        let bounds = &self.mesh.bounds;
        let share = ((plane - (a[2] - bounds.min[2])) / (b[2] - a[2])).clamp(0.0, 1.0);
        let at = |k: usize| {
            let middle = (bounds.min[k] + bounds.max[k]) / 2.0;
            ((a[k] + share * (b[k] - a[k]) - middle) / STEP).round() as i32
        };
        Point::new(at(0), at(1))
    }

    /// The triangles that cross the first layer.
    pub fn first_layer(&self) -> impl Iterator<Item = u32> + '_ {
        let all = self.mesh.triangles.iter().enumerate();
        all.filter(|(_, tri)| self.span(tri).contains(&0))
            .map(|(t, _)| t as u32)
    }

    /// The outlines that some of the triangles leave in a layer.
    pub fn layer(&self, layer: usize, members: &[u32]) -> Result<Outlines, Error> {
        // Each triangle leaves one piece of outline, from the side that goes down through the plane to the side that
        // comes up, which keeps the solid on its left when the triangle faces out.
        let pieces: Vec<[u32; 2]> = members
            .iter()
            .map(|&t| {
                let v = self.mesh.triangles[t as usize];
                let up = v.map(|v| self.levels[v as usize] as usize > layer);
                let mut piece = [NONE; 2];
                for k in 0..3 {
                    match (up[k], up[(k + 1) % 3]) {
                        (true, false) => piece[0] = self.topology.edges[t as usize][k],
                        (false, true) => piece[1] = self.topology.edges[t as usize][k],
                        _ => {}
                    }
                }
                if self.topology.turned[t as usize] {
                    piece.reverse();
                }
                piece
            })
            .collect();
        let plane = self.plane(layer);
        let point = |edge| self.cross(edge, plane);

        // Every end of a piece (piece * 2, + 1 for its far end) and the end it goes on at, on the same edge.
        let mut ends: Vec<(u32, u32)> = pieces
            .iter()
            .enumerate()
            .flat_map(|(i, p)| [(p[0], i as u32 * 2), (p[1], i as u32 * 2 + 1)])
            .collect();
        ends.sort_unstable();
        let mut partner = vec![NONE; ends.len()];
        let mut pair = |a: u32, b: u32| {
            partner[a as usize] = b;
            partner[b as usize] = a;
        };
        for group in ends.chunk_by(|a, b| a.0 == b.0) {
            if let [(_, a), (_, b)] = group {
                pair(*a, *b);
                continue;
            }
            let side = |s: u32| group.iter().map(|e| e.1).filter(move |e| e & 1 == s);
            let (mut near, mut far) = (side(0), side(1));
            let mut left = None;
            loop {
                match (near.next(), far.next()) {
                    (Some(a), Some(b)) => pair(a, b),
                    // Triangles that disagree on which side is out: join them the wrong way round.
                    (Some(a), None) | (None, Some(a)) => match left.take() {
                        Some(b) => pair(a, b),
                        None => left = Some(a),
                    },
                    (None, None) => break,
                }
            }
        }

        let mut used = vec![false; pieces.len()];
        let mut closed: Vec<Vec<Point>> = Vec::new();
        let mut open: Vec<Vec<Point>> = Vec::new();
        // Open outlines first, from an end that nothing goes on from; then what is left goes round.
        let loose = (0..ends.len() as u32).filter(|&e| partner[e as usize] == NONE);
        for start in loose.chain((0..pieces.len() as u32).map(|i| i * 2)) {
            if used[(start / 2) as usize] {
                continue;
            }
            let mut line = Vec::new();
            let (mut forward, mut backward) = (0.0, 0.0);
            let mut at = start;
            let whole = loop {
                let piece = pieces[(at / 2) as usize];
                used[(at / 2) as usize] = true;
                let (from, to) = (
                    point(piece[(at & 1) as usize]),
                    point(piece[(at & 1 ^ 1) as usize]),
                );
                line.push(from);
                let long = f64::from(to.x - from.x).hypot(f64::from(to.y - from.y));
                *(if at & 1 == 0 {
                    &mut forward
                } else {
                    &mut backward
                }) += long;
                let next = partner[(at ^ 1) as usize];
                if next == NONE {
                    line.push(to);
                    break false;
                }
                if used[(next / 2) as usize] {
                    break true;
                }
                at = next;
            };
            // Most of the triangles say which way round it goes.
            if backward > forward {
                line.reverse();
            }
            if whole { &mut closed } else { &mut open }.push(line);
        }
        let guessed = !open.is_empty();
        closed.extend(close(open));
        Ok(Outlines {
            crossings: crossings(&closed).ok_or(Error::TooTangled)?,
            lines: closed,
            guessed,
        })
    }
}

impl Outlines {
    pub fn fill(self) -> Layer {
        Layer {
            region: Region::new(solid(&self.lines)).without_slits(),
            guessed: self.guessed,
        }
    }
}

/// How often outlines cross one another and themselves; None when that is too often.
fn crossings(lines: &[Vec<Point>]) -> Option<usize> {
    let all: Vec<(Point, Point)> = lines.iter().flat_map(|l| sides(l)).collect();
    let runs: Vec<&[(Point, Point)]> = all.chunks(RUN).collect();
    let around = |run: &&[(Point, Point)]| {
        let mut r = Rect::EMPTY;
        run.iter().for_each(|s| {
            r.add(s.0);
            r.add(s.1);
        });
        r
    };
    let boxes = Boxes::new(runs.iter().map(around).collect());
    let (mut looked, mut found) = (0, 0);
    for (i, run) in runs.iter().enumerate() {
        for j in boxes.near(boxes.each[i], 0).filter(|&j| j >= i) {
            looked += 1;
            if looked > MOST_RUNS || found > MOST_TANGLED {
                return None;
            }
            let pairs = run.iter().flat_map(|a| runs[j].iter().map(move |b| (a, b)));
            let n = pairs.filter(|(a, b)| cross(**a, **b)).count();
            // Within one run every pair is met twice.
            found += if i == j { n / 2 } else { n };
        }
    }
    (found <= MOST_TANGLED).then_some(found)
}

/// Whether two sides cross, each with its ends on either side of the other.
fn cross((a, b): (Point, Point), (c, d): (Point, Point)) -> bool {
    let side = |a: Point, b: Point, p: Point| {
        let [ax, ay, bx, by, px, py] = [a.x, a.y, b.x, b.y, p.x, p.y].map(i64::from);
        ((bx - ax) * (py - ay) - (by - ay) * (px - ax)).signum()
    };
    side(a, b, c) * side(a, b, d) < 0 && side(c, d, a) * side(c, d, b) < 0
}

/// Join open outlines end to start, the nearest first, until each closes.
fn close(mut lines: Vec<Vec<Point>>) -> Vec<Vec<Point>> {
    if lines.len() > MOST_MATCHED {
        return lines;
    }
    let mut pairs = Vec::new();
    for (i, a) in lines.iter().enumerate() {
        for (j, b) in lines.iter().enumerate() {
            let (end, start) = (a[a.len() - 1], b[0]);
            let far = f64::from(end.x - start.x).hypot(f64::from(end.y - start.y));
            pairs.push((far, i, j));
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    let n = lines.len();
    let (mut next, mut taken) = (vec![usize::MAX; n], vec![false; n]);
    for (_, i, j) in pairs {
        if next[i] == usize::MAX && !taken[j] {
            next[i] = j;
            taken[j] = true;
        }
    }
    let mut closed = Vec::new();
    for i in 0..n {
        let mut line = std::mem::take(&mut lines[i]);
        let mut at = next[i];
        while !line.is_empty() && at != i {
            line.append(&mut lines[at]);
            at = next[at];
        }
        if !line.is_empty() {
            closed.push(line);
        }
    }
    closed
}
