//! The triangles of a model, and what can be said about them without slicing.
use crate::Error;
use crate::report::{Bounds, Finding, Kind, MeshFacts, Severity};
use rayon::prelude::*;

/// The most triangles a model may have, counted after every copy a 3MF makes of an object.
pub const MAX_TRIANGLES: usize = 10_000_000;
/// The longest side a model may have, in millimetres.
pub const MAX_SIDE: f64 = 10_000.0;
/// How far from the origin a model may lie, in millimetres.
const MAX_COORDINATE: f64 = 1e6;
const NONE: u32 = u32::MAX;

/// Corners no farther apart than this along each axis (mm) are one: half the grid that layers are cut on. Programs that
/// work a corner out twice differ in the last digits.
const SAME: f64 = 5e-5;

/// A model in millimetres. Corners at the same place are one vertex.
#[derive(Debug)]
pub struct Mesh {
    pub(crate) vertices: Vec<[f64; 3]>,
    /// Triangles with three different corners; the others are only counted.
    pub(crate) triangles: Vec<[u32; 3]>,
    /// The number of triangles in the file, those with two corners in one place included.
    total: usize,
    pub(crate) bounds: Bounds,
}

/// What the edges say: which edge each triangle side is, and the faults found on the way.
pub(crate) struct Topology {
    /// For the side from corner k to corner k + 1 of each triangle, the number of its edge.
    pub edges: Vec<[u32; 3]>,
    /// The two vertices of each edge, the lower number first.
    pub ends: Vec<[u32; 2]>,
    /// The triangles of shells that are inside out: to be taken the other way round.
    pub turned: Vec<bool>,
    /// The shell each triangle is of, and the box around each shell.
    pub shell: Vec<u32>,
    pub shells: Vec<Bounds>,
    /// The shell each one is a hollow or a buried part of, if it is; None with too many shells to say.
    pub within: Option<Vec<Option<u32>>>,
}

impl Mesh {
    /// Build a model from corner positions, three to a triangle.
    pub fn from_corners(corners: Vec<[f64; 3]>) -> Result<Mesh, Error> {
        let total = corners.len() / 3;
        if total > MAX_TRIANGLES {
            return Err(Error::TooManyTriangles(total as u64));
        }
        if total == 0 {
            return Err(Error::Empty);
        }
        let mut bounds = Bounds::EMPTY;
        for (i, p) in corners.iter().enumerate() {
            if !p.iter().all(|c| c.is_finite()) {
                return Err(Error::NotANumber(i / 3 + 1));
            }
            bounds.add(*p);
        }
        let far = |c: &f64| c.abs() > MAX_COORDINATE;
        let size = bounds.size();
        if size.iter().any(|&s| s > MAX_SIDE) || bounds.min.iter().chain(&bounds.max).any(far) {
            return Err(Error::TooBig(size));
        }
        // Sorting, not hashing: the same order whatever the threads do, and no file can make it slow. Along each axis
        // first, where what lies within SAME of the lowest of a few is put where that is.
        let mut places = vec![[0u32; 3]; corners.len()];
        let mut values: [Vec<f64>; 3] = Default::default();
        for (k, values) in values.iter_mut().enumerate() {
            let mut order: Vec<(f64, u32)> = corners
                .par_iter()
                .enumerate()
                // Adding zero turns -0 into 0.
                .map(|(i, p)| (p[k] + 0.0, i as u32))
                .collect();
            order.par_sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            for (value, i) in order {
                if values.last().is_none_or(|last| value - last > SAME) {
                    values.push(value);
                }
                places[i as usize][k] = values.len() as u32 - 1;
            }
        }
        let mut order: Vec<([u32; 3], u32)> = places
            .into_par_iter()
            .enumerate()
            .map(|(i, place)| (place, i as u32))
            .collect();
        order.par_sort_unstable();
        let mut vertices = Vec::new();
        let mut index = vec![0u32; corners.len()];
        let mut last = None;
        for (place, i) in order {
            if last != Some(place) {
                vertices.push([0, 1, 2].map(|k| values[k][place[k] as usize]));
                last = Some(place);
            }
            index[i as usize] = vertices.len() as u32 - 1;
        }
        drop(corners);
        let triangles: Vec<[u32; 3]> = index
            .as_chunks::<3>()
            .0
            .iter()
            .copied()
            .filter(|[a, b, c]| a != b && b != c && c != a)
            .collect();
        Ok(Mesh {
            vertices,
            triangles,
            total,
            bounds,
        })
    }

    /// The corners of a triangle.
    pub(crate) fn corners(&self, t: &[u32; 3]) -> [[f64; 3]; 3] {
        t.map(|v| self.vertices[v as usize])
    }

    /// The corner positions, three to a triangle, for drawing the model.
    pub fn positions(&self) -> Vec<f32> {
        self.triangles
            .iter()
            .flat_map(|t| self.corners(t))
            .flatten()
            .map(|c| c as f32)
            .collect()
    }

    /// Number the edges, and report the facts and the faults of the surface.
    pub(crate) fn inspect(&self) -> (Topology, MeshFacts, Vec<Finding>) {
        // Every triangle side as (its two vertices, which side of which triangle, whether it runs from the higher).
        let mut sides: Vec<(u64, u32)> = self
            .triangles
            .par_iter()
            .enumerate()
            .flat_map_iter(|(t, v)| {
                (0..3).map(move |k| {
                    let (a, b) = (v[k], v[(k + 1) % 3]);
                    let key = (u64::from(a.min(b)) << 32) | u64::from(a.max(b));
                    // MAX_TRIANGLES * 8 fits in 32 bits.
                    (key, (t as u32) << 3 | (k as u32) << 1 | u32::from(a > b))
                })
            })
            .collect();
        sides.par_sort_unstable();

        let mut edges = vec![[0u32; 3]; self.triangles.len()];
        let mut ends = Vec::with_capacity(sides.len() / 2);
        let mut shells = Shells::new(self.triangles.len());
        let mut open = Vec::new();
        // Edges of more than two triangles: those where as many run one way as the other only touch themselves or
        // another shell, and slice the same.
        let (mut touching, mut crowded) = (Vec::new(), Vec::new());
        for group in sides.chunk_by(|a, b| a.0 == b.0) {
            let key = group[0].0;
            let id = ends.len() as u32;
            ends.push([(key >> 32) as u32, key as u32]);
            for &(_, side) in group {
                edges[(side >> 3) as usize][(side >> 1 & 3) as usize] = id;
            }
            if group.len() % 2 == 1 {
                open.push(id);
            }
            if group.len() > 2 {
                let backwards = group.iter().filter(|s| s.1 & 1 == 1).count();
                if backwards * 2 == group.len() {
                    touching.push(id);
                    self.pair_up(group, |a, b| shells.join(a, b, false));
                } else {
                    crowded.push(id);
                }
            }
            if let [(_, a), (_, b)] = group {
                // Two neighbours that agree run along their edge in opposite directions.
                shells.join(a >> 3, b >> 3, a & 1 == b & 1);
            }
        }
        // Triangles at an open edge.
        let at_holes: Vec<u32> = sides
            .chunk_by(|a, b| a.0 == b.0)
            .filter(|group| group.len() % 2 == 1)
            .flatten()
            .map(|s| s.1 >> 3)
            .collect();

        let mut findings = Vec::new();
        for (ids, kind, severity) in [
            (&open, Kind::Hole, Severity::Error),
            (&crowded, Kind::NonManifold, Severity::Warning),
            (&touching, Kind::NonManifold, Severity::Note),
        ] {
            for (bounds, length, count) in self.clusters(ids, &ends) {
                let mut f = Finding::new(kind, severity, bounds, self.bounds.min[2]);
                f.length = Some(length);
                f.edges = Some(count);
                findings.push(f);
            }
        }

        let each: Vec<(f64, f64)> = self
            .triangles
            .par_iter()
            .map(|t| {
                let [a, b, c] = self.corners(t);
                // Around the model's own corner, so that a model far from the origin loses nothing.
                let o = self.bounds.min;
                let volume = dot(sub(a, o), cross(sub(b, o), sub(c, o))) / 6.0;
                (norm(cross(sub(b, a), sub(c, a))) / 2.0, volume)
            })
            .collect();
        let flat = each.iter().filter(|e| e.0 == 0.0).count();

        let shells = shells.finish(self, &each);
        let mut flipped = 0;
        for s in &shells.each {
            if s.flipped > 0 {
                flipped += s.flipped;
                let mut f = Finding::new(
                    Kind::Flipped,
                    Severity::Warning,
                    s.flipped_bounds,
                    self.bounds.min[2],
                );
                f.triangles = Some(s.flipped);
                findings.push(f);
            }
        }
        let (nesting, within) = shells.nesting(self).unzip();
        // A closed shell that lies in the open, inside out. One inside another is a cavity.
        let inside_out: Vec<bool> = match &nesting {
            Some(depth) => {
                let mut closed = vec![true; shells.each.len()];
                for &t in &at_holes {
                    closed[shells.of[t as usize] as usize] = false;
                }
                let each = shells.each.iter().zip(depth).zip(closed);
                each.map(|((s, d), closed)| closed && *d <= 0 && s.volume < 0.0)
                    .collect()
            }
            None => vec![false; shells.each.len()],
        };
        for (s, _) in shells.each.iter().zip(&inside_out).filter(|s| *s.1) {
            let mut f = Finding::new(
                Kind::Flipped,
                Severity::Warning,
                s.bounds,
                self.bounds.min[2],
            );
            f.inside_out = true;
            f.triangles = Some(s.triangles);
            findings.push(f);
        }
        let turned: Vec<bool> = shells.of.iter().map(|&s| inside_out[s as usize]).collect();
        let count = |want: fn(&Shell, i32) -> bool| {
            nesting.as_ref().map(|depth| {
                shells
                    .each
                    .iter()
                    .zip(depth)
                    .filter(|(s, d)| want(s, **d))
                    .count()
            })
        };
        let facts = MeshFacts {
            triangles: self.total,
            vertices: self.vertices.len(),
            bounds: self.bounds,
            size: self.bounds.size(),
            volume: each
                .iter()
                .zip(&turned)
                .map(|(e, turned)| if *turned { -e.1 } else { e.1 })
                .sum(),
            area: each.iter().map(|e| e.0).sum(),
            watertight: open.is_empty() && !self.triangles.is_empty(),
            open_edges: open.len(),
            non_manifold_edges: crowded.len() + touching.len(),
            flipped_triangles: flipped,
            degenerate_triangles: self.total - self.triangles.len() + flat,
            shells: shells.each.len(),
            nested_shells: count(|_, depth| depth != 0),
            cavities: count(|s, depth| depth > 0 && s.volume < 0.0),
            inside_out_shells: nesting
                .as_ref()
                .map(|_| inside_out.iter().filter(|i| **i).count()),
        };
        (
            Topology {
                edges,
                ends,
                turned,
                shells: shells.each.iter().map(|s| s.bounds).collect(),
                shell: shells.of,
                within,
            },
            facts,
            findings,
        )
    }

    /// Which triangles around a crowded edge belong together: going round it, each solid lies between a triangle that
    /// runs one way along the edge and the next that runs the other way.
    fn pair_up(&self, group: &[(u64, u32)], mut join: impl FnMut(u32, u32)) {
        let ends = [group[0].0 >> 32, group[0].0 & 0xffff_ffff];
        let [low, high] = ends.map(|v| self.vertices[v as usize]);
        let along = sub(high, low);
        let mut round: Vec<(i64, bool, u32)> = group
            .iter()
            .map(|&(_, side)| {
                let (t, k) = (side >> 3, (side >> 1 & 3) as usize);
                let third = self.vertices[self.triangles[t as usize][(k + 2) % 3] as usize];
                // Square to the edge; its angle from a direction that is square to it as well.
                let out = cross(along, sub(third, low));
                let axis = match along[0].abs() < along[1].abs().max(along[2].abs()) {
                    true => cross(along, [1.0, 0.0, 0.0]),
                    false => cross(along, [0.0, 1.0, 0.0]),
                };
                let angle = (dot(cross(axis, out), along) / norm(along)).atan2(dot(axis, out));
                // Faces on top of each other are at one angle, whatever the rounding.
                let full = std::f64::consts::TAU;
                let step = (angle.rem_euclid(full) * 1e6).round() as i64;
                (step % (full * 1e6).round() as i64, side & 1 == 1, t)
            })
            .collect();
        // At one angle, the triangle that ends a solid comes before the one that begins the next.
        round.sort_unstable();
        let mut open = Vec::new();
        let mut done = vec![false; round.len()];
        // Twice round, for the solid that lies across the start.
        for (i, again) in [false, true]
            .iter()
            .flat_map(|&a| (0..round.len()).map(move |i| (i, a)))
        {
            if done[i] {
                continue;
            }
            if round[i].1 {
                if !again {
                    open.push(i);
                }
            } else if let Some(begin) = open.pop() {
                join(round[begin].2, round[i].2);
                (done[i], done[begin]) = (true, true);
            }
        }
    }

    /// Edges that touch, together: their box, their length and how many they are.
    fn clusters(&self, ids: &[u32], ends: &[[u32; 2]]) -> Vec<(Bounds, f64, usize)> {
        let mut by_vertex: Vec<(u32, u32)> = ids
            .iter()
            .enumerate()
            .flat_map(|(i, &e)| ends[e as usize].map(|v| (v, i as u32)))
            .collect();
        by_vertex.sort_unstable();
        let mut sets = Sets::new(ids.len());
        for pair in by_vertex.windows(2) {
            if pair[0].0 == pair[1].0 {
                sets.union(pair[0].1, pair[1].1);
            }
        }
        let mut of = vec![NONE; ids.len()];
        let mut found: Vec<(Bounds, f64, usize)> = Vec::new();
        for (i, &e) in ids.iter().enumerate() {
            let root = sets.find(i as u32) as usize;
            if of[root] == NONE {
                of[root] = found.len() as u32;
                found.push((Bounds::EMPTY, 0.0, 0));
            }
            let (bounds, length, count) = &mut found[of[root] as usize];
            let [a, b] = ends[e as usize].map(|v| self.vertices[v as usize]);
            bounds.add(a);
            bounds.add(b);
            *length += norm(sub(b, a));
            *count += 1;
        }
        found
    }
}

/// Disjoint sets, with the path to the root halved on every search.
pub(crate) struct Sets(Vec<u32>);

impl Sets {
    pub fn new(n: usize) -> Sets {
        Sets((0..n as u32).collect())
    }
    pub fn push(&mut self) -> u32 {
        self.0.push(self.0.len() as u32);
        self.0.len() as u32 - 1
    }
    pub fn find(&mut self, mut i: u32) -> u32 {
        while self.0[i as usize] != i {
            self.0[i as usize] = self.0[self.0[i as usize] as usize];
            i = self.0[i as usize];
        }
        i
    }
    /// Join two sets; the root of the first stays the root.
    pub fn union(&mut self, a: u32, b: u32) -> u32 {
        let (a, b) = (self.find(a), self.find(b));
        self.0[b as usize] = a;
        a
    }
}

/// Triangles joined over shared edges, each with whether it faces the other way from its set's root.
struct Shells {
    parent: Vec<u32>,
    turned: Vec<bool>,
    size: Vec<u32>,
}

struct Shell {
    volume: f64,
    bounds: Bounds,
    /// Triangles that face the other way from most of the shell.
    flipped: usize,
    flipped_bounds: Bounds,
    triangles: usize,
    /// Its lowest triangle, by the middle, and three times how high that is: what lies on others' tops and bottoms is
    /// then told apart from what lies outside them.
    sample: (f64, u32),
}

struct Shelled {
    each: Vec<Shell>,
    of: Vec<u32>,
}

impl Shells {
    fn new(n: usize) -> Shells {
        Shells {
            parent: (0..n as u32).collect(),
            turned: vec![false; n],
            size: vec![1; n],
        }
    }
    /// The root of a triangle's set, and whether the triangle faces the other way from it.
    fn find(&mut self, i: u32) -> (u32, bool) {
        let (mut root, mut turned) = (i, false);
        while self.parent[root as usize] != root {
            turned ^= self.turned[root as usize];
            root = self.parent[root as usize];
        }
        // Point everything passed straight at the root.
        let (mut at, mut left) = (i, turned);
        while self.parent[at as usize] != root && at != root {
            let (next, step) = (self.parent[at as usize], self.turned[at as usize]);
            self.parent[at as usize] = root;
            self.turned[at as usize] = left;
            left ^= step;
            at = next;
        }
        (root, turned)
    }
    fn join(&mut self, a: u32, b: u32, disagree: bool) {
        let ((mut a, ta), (mut b, tb)) = (self.find(a), self.find(b));
        if a == b {
            return;
        }
        if self.size[a as usize] < self.size[b as usize] {
            (a, b) = (b, a);
        }
        self.parent[b as usize] = a;
        self.turned[b as usize] = ta ^ tb ^ disagree;
        self.size[a as usize] += self.size[b as usize];
    }
    fn finish(mut self, mesh: &Mesh, each: &[(f64, f64)]) -> Shelled {
        let n = self.parent.len();
        let mut of = vec![NONE; n];
        let mut turned = vec![false; n];
        let mut counts: Vec<usize> = Vec::new();
        let mut number = vec![NONE; n];
        let mut sizes = Vec::new();
        for t in 0..n {
            let (root, flip) = self.find(t as u32);
            if number[root as usize] == NONE {
                number[root as usize] = counts.len() as u32;
                counts.push(0);
                sizes.push(self.size[root as usize] as usize);
            }
            of[t] = number[root as usize];
            turned[t] = flip;
            counts[of[t] as usize] += usize::from(flip);
        }
        let mut shells: Vec<Shell> = counts
            .iter()
            .zip(&sizes)
            .map(|(_, &triangles)| Shell {
                volume: 0.0,
                bounds: Bounds::EMPTY,
                flipped: 0,
                flipped_bounds: Bounds::EMPTY,
                triangles,
                sample: (f64::INFINITY, NONE),
            })
            .collect();
        for t in 0..n {
            let i = of[t] as usize;
            let shell = &mut shells[i];
            shell.volume += each[t].1;
            let height = mesh.corners(&mesh.triangles[t]).iter().map(|p| p[2]).sum();
            if height < shell.sample.0 {
                shell.sample = (height, t as u32);
            }
            let odd = turned[t] == (counts[i] * 2 <= sizes[i]);
            for p in mesh.corners(&mesh.triangles[t]) {
                shell.bounds.add(p);
                if odd {
                    shell.flipped_bounds.add(p);
                }
            }
            shell.flipped += usize::from(odd);
        }
        Shelled { each: shells, of }
    }
}

/// How many shells `nesting` looks at before it leaves the question open.
const MOST_NESTED: usize = 5_000;

impl Shelled {
    /// How many times the other shells wind around each one: 0 for one that lies in the open; and for the others the
    /// tightest of those shells. None with too many shells to say.
    fn nesting(&self, mesh: &Mesh) -> Option<(Vec<i32>, Vec<Option<u32>>)> {
        if self.each.len() == 1 {
            return Some((vec![0], vec![None]));
        }
        if self.each.len() > MOST_NESTED {
            return None;
        }
        // The triangles over each cell of a square grid, so that a ray straight up meets few of them.
        const SIDE: usize = 256;
        let (min, size) = (mesh.bounds.min, mesh.bounds.size());
        let cell = |c: f64, k: usize| {
            (((c - min[k]) / size[k].max(1e-9) * SIDE as f64) as usize).min(SIDE - 1)
        };
        // A triangle that covers much of the grid is kept aside, so that no file can fill every cell with it.
        let mut wide = Vec::new();
        let mut cells: Vec<Vec<u32>> = vec![Vec::new(); SIDE * SIDE];
        for (t, tri) in mesh.triangles.iter().enumerate() {
            let mut b = Bounds::EMPTY;
            mesh.corners(tri).into_iter().for_each(|p| b.add(p));
            let (x, y) = (
                cell(b.min[0], 0)..=cell(b.max[0], 0),
                cell(b.min[1], 1)..=cell(b.max[1], 1),
            );
            if x.clone().count() * y.clone().count() > 64 {
                wide.push(t as u32);
                continue;
            }
            for y in y {
                for x in x.clone() {
                    cells[y * SIDE + x].push(t as u32);
                }
            }
        }
        let depth = |i: usize| {
            let own = &self.each[i];
            let [a, b, c] = mesh.corners(&mesh.triangles[own.sample.1 as usize]);
            // Inside the triangle, off the lines that symmetrical parts are cut along.
            let p: [f64; 3] = std::array::from_fn(|k| 0.213 * a[k] + 0.331 * b[k] + 0.456 * c[k]);
            let mut around: Vec<(u32, i32)> = Vec::new();
            for &t in wide
                .iter()
                .chain(&cells[cell(p[1], 1) * SIDE + cell(p[0], 0)])
            {
                let other = self.of[t as usize];
                if other as usize != i && self.each[other as usize].bounds.holds(&own.bounds) {
                    let turns = above(p, mesh.corners(&mesh.triangles[t as usize]));
                    if turns != 0 {
                        around.push((other, turns));
                    }
                }
            }
            let depth: i32 = around.iter().map(|a| a.1).sum();
            around.sort_unstable();
            let winds = around.chunk_by(|a, b| a.0 == b.0);
            let within = winds
                .filter(|w| depth != 0 && w.iter().map(|a| a.1).sum::<i32>() != 0)
                .map(|w| w[0].0)
                .min_by(|&a, &b| {
                    let size = |i: u32| self.each[i as usize].bounds.size().iter().product::<f64>();
                    size(a).total_cmp(&size(b)).then(a.cmp(&b))
                });
            (depth, within)
        };
        Some((0..self.each.len()).into_par_iter().map(depth).unzip())
    }
}

/// 1 if the triangle lies above the point and faces up, -1 if it faces down, 0 if it is not above it.
fn above(p: [f64; 3], t: [[f64; 3]; 3]) -> i32 {
    let mut winding = 0;
    let turn =
        |a: [f64; 3], b: [f64; 3]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    for k in 0..3 {
        let (a, b) = (t[k], t[(k + 1) % 3]);
        if a[1] <= p[1] && b[1] > p[1] && turn(a, b) > 0.0 {
            winding += 1;
        } else if a[1] > p[1] && b[1] <= p[1] && turn(a, b) < 0.0 {
            winding -= 1;
        }
    }
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    if winding == 0 || n[2] == 0.0 {
        return 0;
    }
    let z = t[0][2] - (n[0] * (p[0] - t[0][0]) + n[1] * (p[1] - t[0][1])) / n[2];
    if z > p[2] { winding } else { 0 }
}

pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(crate) fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}
