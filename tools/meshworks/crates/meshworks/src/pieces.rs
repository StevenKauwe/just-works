//! The separate pieces of a model: what holds together, and for each piece whether the printer has room for it, whether
//! it holds on to the bed, and whether it keeps clear of the others.
use crate::Options;
use crate::mesh::{Mesh, Sets, Topology, cross, dot, norm, sub};
use crate::plane::{Region, STEP, exact, sides};
use crate::report::{Bounds, Finding, Kind, Severity};
use crate::slice::Slicer;
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

type P = [f64; 3];

/// Shells no farther apart than this (mm) are one piece: a little more than the slits that are closed in a layer.
const TOUCH: f64 = 0.005;
/// The most pairs of triangles that are measured, before the question is left open.
const MOST_PAIRS: u64 = 300_000_000;
/// Triangles of one shell that are looked at in one go.
const RUN: usize = 1_000;
/// How hard the nozzle may push sideways at the top of a piece (N), and the pull on what sticks to the bed (N/mm²) from
/// which it may come loose, and from which it will.
const PUSH: f64 = 1.0;
const MAY: f64 = 1.0;
const WILL: f64 = 10.0;

/// How many pieces there are, None when that is too much to work out, and what is wrong with them.
pub(crate) fn check(
    mesh: &Mesh,
    topology: &Topology,
    slicer: &Slicer,
    options: &Options,
) -> (Option<usize>, Vec<Finding>) {
    let Some((of, count, close)) = pieces(mesh, topology, options.gap) else {
        let all = vec![0; topology.shells.len()];
        return (None, fit(mesh, topology, &all, 1, options));
    };
    let mut findings = fit(mesh, topology, &of, count, options);
    findings.extend(feet(mesh, topology, &of, count, slicer));
    for Close { apart, at } in close.into_values() {
        let mut f = Finding::new(Kind::Gap, Severity::Warning, at, mesh.bounds.min[2]);
        f.gap = Some(apart);
        findings.push(f);
    }
    (Some(count), findings)
}

/// How close two shells or pieces come, and where they are closer than they should be.
#[derive(Clone, Copy)]
struct Close {
    apart: f64,
    at: Bounds,
}

impl Close {
    fn join(&mut self, other: &Close) {
        self.apart = self.apart.min(other.apart);
        self.at.add(other.at.min);
        self.at.add(other.at.max);
    }
}

type Closest = BTreeMap<(u32, u32), Close>;

/// The piece each shell belongs to, how many there are, and which of them come closer than `gap`.
fn pieces(mesh: &Mesh, topology: &Topology, gap: f64) -> Option<(Vec<u32>, usize, Closest)> {
    let shells = &topology.shells;
    let within = topology.within.as_ref()?;
    let mut sets = Sets::new(shells.len());
    // A hollow is part of what is around it, and so is a solid inside a solid.
    for (i, around) in within.iter().enumerate() {
        if let Some(around) = around {
            sets.union(*around, i as u32);
        }
    }
    let close = closest(mesh, topology, gap.max(TOUCH))?;
    for (&(a, b), _) in close.iter().filter(|c| c.1.apart <= TOUCH) {
        sets.union(a, b);
    }
    let mut number = BTreeMap::new();
    let of: Vec<u32> = (0..shells.len() as u32)
        .map(|i| {
            let next = number.len() as u32;
            *number.entry(sets.find(i)).or_insert(next)
        })
        .collect();
    let mut between = Closest::new();
    for ((a, b), close) in close {
        let (a, b) = (of[a as usize], of[b as usize]);
        if a != b && close.apart < gap {
            between
                .entry((a.min(b), a.max(b)))
                .and_modify(|c| c.join(&close))
                .or_insert(close);
        }
    }
    Some((of, number.len(), between))
}

/// The pairs of shells that come within `gap` of each other.
fn closest(mesh: &Mesh, topology: &Topology, gap: f64) -> Option<Closest> {
    let shells = &topology.shells;
    let mut by_x: Vec<usize> = (0..shells.len()).collect();
    by_x.sort_by(|&a, &b| shells[a].min[0].total_cmp(&shells[b].min[0]));
    let mut wanted = vec![false; shells.len()];
    for (at, &a) in by_x.iter().enumerate() {
        for &b in &by_x[at + 1..] {
            if shells[b].min[0] > shells[a].max[0] + gap {
                break;
            }
            if shells[a].near(&shells[b], gap) {
                (wanted[a], wanted[b]) = (true, true);
            }
        }
    }
    let each: Vec<Leaf> = (0..mesh.triangles.len())
        .into_par_iter()
        .filter(|&t| wanted[topology.shell[t] as usize])
        .map(|t| {
            let corners = mesh.corners(&mesh.triangles[t]);
            let mut bounds = Bounds::EMPTY;
            corners.into_iter().for_each(|p| bounds.add(p));
            Leaf {
                shell: topology.shell[t],
                corners,
                bounds,
            }
        })
        .collect();
    if each.is_empty() {
        return Some(Closest::new());
    }
    let tree = Tree::new(each);
    // Shell by shell: once two are known to touch, how close they come elsewhere says nothing.
    let mut order: Vec<&Leaf> = tree.each.iter().collect();
    order.sort_by_key(|l| l.shell);
    let runs: Vec<&[&Leaf]> = order
        .chunk_by(|a, b| a.shell == b.shell)
        .flat_map(|run| run.chunks(RUN))
        .collect();
    let looked = AtomicU64::new(0);
    let found = runs
        .into_par_iter()
        .map(|run| {
            let mut found = Closest::new();
            for a in run {
                if looked.load(Ordering::Relaxed) > MOST_PAIRS {
                    break;
                }
                let mut pairs = 0;
                tree.near(a, gap, |b| {
                    pairs += 1;
                    let known = found.get(&(a.shell, b.shell));
                    if known.is_some_and(|c| c.apart <= TOUCH) {
                        return;
                    }
                    let apart = apart(&a.corners, &b.corners);
                    if apart <= gap {
                        // Where both are, or all but.
                        let mut at = Bounds::EMPTY;
                        at.add([0, 1, 2].map(|k| a.bounds.min[k].max(b.bounds.min[k])));
                        at.add([0, 1, 2].map(|k| a.bounds.max[k].min(b.bounds.max[k])));
                        let close = Close { apart, at };
                        found
                            .entry((a.shell, b.shell))
                            .and_modify(|c| c.join(&close))
                            .or_insert(close);
                    }
                });
                looked.fetch_add(pairs, Ordering::Relaxed);
            }
            found
        })
        .reduce(Closest::new, |mut all, some| {
            for (pair, close) in some {
                all.entry(pair)
                    .and_modify(|c| c.join(&close))
                    .or_insert(close);
            }
            all
        });
    (looked.into_inner() <= MOST_PAIRS).then_some(found)
}

/// A triangle, and the shell it is of.
struct Leaf {
    shell: u32,
    corners: [P; 3],
    bounds: Bounds,
}

/// Triangles in a tree of boxes. The children of node i are 2i + 1 and 2i + 2, each with half of its triangles.
struct Tree {
    each: Vec<Leaf>,
    nodes: Vec<Node>,
}

#[derive(Clone, Copy)]
struct Node {
    bounds: Bounds,
    /// The highest shell in it: pairs are looked for from the lower of the two.
    highest: u32,
}

/// Triangles under a node that is not divided further, at most.
const LEAF: usize = 4;

impl Tree {
    fn new(mut each: Vec<Leaf>) -> Tree {
        let mut nodes = Vec::new();
        Tree::build(&mut each, 0, &mut nodes);
        Tree { each, nodes }
    }

    fn build(each: &mut [Leaf], node: usize, nodes: &mut Vec<Node>) {
        let mut all = Node {
            bounds: Bounds::EMPTY,
            highest: 0,
        };
        for leaf in each.iter() {
            all.bounds.add(leaf.bounds.min);
            all.bounds.add(leaf.bounds.max);
            all.highest = all.highest.max(leaf.shell);
        }
        if nodes.len() <= node {
            nodes.resize(node + 1, all);
        }
        nodes[node] = all;
        if each.len() <= LEAF {
            return;
        }
        let size = all.bounds.size();
        let k = (0..3)
            .max_by(|&a, &b| size[a].total_cmp(&size[b]))
            .unwrap_or(0);
        let half = each.len() / 2;
        let middle = |l: &Leaf| l.bounds.min[k] + l.bounds.max[k];
        each.select_nth_unstable_by(half, |a, b| middle(a).total_cmp(&middle(b)));
        let (low, high) = each.split_at_mut(half);
        Tree::build(low, node * 2 + 1, nodes);
        Tree::build(high, node * 2 + 2, nodes);
    }

    /// Hand over the triangles of higher shells whose boxes come within `gap` of one.
    fn near(&self, of: &Leaf, gap: f64, mut look: impl FnMut(&Leaf)) {
        let mut left = vec![(0, 0, self.each.len())];
        while let Some((node, from, to)) = left.pop() {
            let here = &self.nodes[node];
            if here.highest <= of.shell || !here.bounds.near(&of.bounds, gap) {
                continue;
            }
            if to - from <= LEAF {
                let leaves = self.each[from..to].iter();
                leaves
                    .filter(|l| l.shell > of.shell && l.bounds.near(&of.bounds, gap))
                    .for_each(&mut look);
            } else {
                let half = from + (to - from) / 2;
                left.push((node * 2 + 1, from, half));
                left.push((node * 2 + 2, half, to));
            }
        }
    }
}

/// How far two triangles are from each other.
fn apart(a: &[P; 3], b: &[P; 3]) -> f64 {
    let mut least = f64::INFINITY;
    for (a, b) in [(a, b), (b, a)] {
        for k in 0..3 {
            if pierces(a[k], a[(k + 1) % 3], b) {
                return 0.0;
            }
            if let Some(far) = to_face(a[k], b) {
                least = least.min(far);
            }
        }
    }
    for i in 0..3 {
        for j in 0..3 {
            least = least.min(between([a[i], a[(i + 1) % 3]], [b[j], b[(j + 1) % 3]]));
        }
    }
    least
}

/// Whether a point, already in the plane of a triangle or seen square to it, is within its sides.
fn within(p: P, t: &[P; 3], n: P) -> bool {
    (0..3).all(|k| dot(cross(sub(t[(k + 1) % 3], t[k]), sub(p, t[k])), n) >= 0.0)
}

/// Whether a line from one point to another goes through a triangle.
fn pierces(from: P, to: P, t: &[P; 3]) -> bool {
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let (a, b) = (dot(sub(from, t[0]), n), dot(sub(to, t[0]), n));
    if (a > 0.0) == (b > 0.0) || a == b {
        return false;
    }
    let share = a / (a - b);
    within([0, 1, 2].map(|k| from[k] + share * (to[k] - from[k])), t, n)
}

/// How far a point is from a triangle, where it lies square over it.
fn to_face(p: P, t: &[P; 3]) -> Option<f64> {
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let long = norm(n);
    (long > 0.0 && within(p, t, n)).then(|| dot(sub(p, t[0]), n).abs() / long)
}

/// How far two straight lines, each from one point to another, are from each other.
fn between([a, b]: [P; 2], [c, d]: [P; 2]) -> f64 {
    let (u, v, w) = (sub(b, a), sub(d, c), sub(a, c));
    let (uu, vv, uv) = (dot(u, u), dot(v, v), dot(u, v));
    let (uw, vw) = (dot(u, w), dot(v, w));
    // The nearest places on the endless lines, then brought back to where the lines are.
    let flat = uu * vv - uv * uv;
    let mut s = match flat > 1e-12 * uu * vv {
        true => ((uv * vw - vv * uw) / flat).clamp(0.0, 1.0),
        false => 0.0,
    };
    let share = |over: f64, under: f64| if under > 0.0 { over / under } else { 0.0 };
    let mut t = share(uv * s + vw, vv);
    if !(0.0..=1.0).contains(&t) {
        t = t.clamp(0.0, 1.0);
        s = share(uv * t - uw, uu).clamp(0.0, 1.0);
    }
    norm([0, 1, 2].map(|k| w[k] + s * u[k] - t * v[k]))
}

/// What the printer has no room for.
fn fit(
    mesh: &Mesh,
    topology: &Topology,
    of: &[u32],
    count: usize,
    options: &Options,
) -> Vec<Finding> {
    let room = [options.bed_width, options.bed_depth, options.max_height];
    if fits_straight(mesh.bounds.size(), room) {
        return Vec::new();
    }
    let finding = |severity, bounds| Finding::new(Kind::Fit, severity, bounds, mesh.bounds.min[2]);
    let mut bounds = vec![Bounds::EMPTY; count];
    let mut points: Vec<Vec<[f64; 2]>> = vec![Vec::new(); count];
    for (t, shell) in mesh.triangles.iter().zip(&topology.shell) {
        let piece = of[*shell as usize] as usize;
        for p in mesh.corners(t) {
            bounds[piece].add(p);
            points[piece].push([p[0], p[1]]);
        }
    }
    let hulls: Vec<Vec<[f64; 2]>> = points.into_par_iter().map(hull).collect();
    let too_big: Vec<Finding> = bounds
        .iter()
        .zip(&hulls)
        .filter(|(b, hull)| {
            !fits_straight(b.size(), room) && turn(hull, b.size()[2], room).is_none()
        })
        .map(|(b, _)| finding(Severity::Error, *b))
        .collect();
    if !too_big.is_empty() {
        return too_big;
    }
    let all = hull(hulls.concat());
    let turn = turn(&all, mesh.bounds.size()[2], room);
    let mut f = finding(
        match turn {
            Some(_) => Severity::Note,
            None => Severity::Warning,
        },
        mesh.bounds,
    );
    f.turn = turn;
    vec![f]
}

/// A little room for rounding (mm).
const ROUNDING: f64 = 1e-3;

fn fits_straight(size: P, room: P) -> bool {
    (0..3).all(|k| size[k] <= room[k] + ROUNDING)
}

/// By how many degrees to turn something on the bed, seen from above, so that it fits: the smallest turn, or None.
fn turn(hull: &[[f64; 2]], tall: f64, room: P) -> Option<f64> {
    if tall > room[2] + ROUNDING {
        return None;
    }
    // Every half degree, and every way that lays one of its sides along the bed's: where it is narrowest.
    let along = hull.iter().zip(hull.iter().cycle().skip(1));
    let laid = along.flat_map(|(a, b)| {
        let angle = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
        [-angle, 90.0 - angle]
    });
    let mut ways: Vec<f64> = (0..360)
        .map(|i| f64::from(i) / 2.0)
        .chain(laid)
        .map(|a| (a + 90.0).rem_euclid(180.0) - 90.0)
        .collect();
    ways.sort_by(|a, b| a.abs().total_cmp(&b.abs()).then(b.total_cmp(a)));
    ways.into_iter().find(|a| {
        let (s, c) = a.to_radians().sin_cos();
        let mut b = Bounds::EMPTY;
        for [x, y] in hull {
            b.add([x * c - y * s, x * s + y * c, 0.0]);
        }
        fits_straight(b.size(), room)
    })
}

/// The corners of the tightest outline around some points that bends one way only.
fn hull(mut points: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    points.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let half = |points: &mut dyn Iterator<Item = &[f64; 2]>| {
        let mut out: Vec<[f64; 2]> = Vec::new();
        for &p in points {
            while let [.., a, b] = out[..] {
                if (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) > 0.0 {
                    break;
                }
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut out = half(&mut points.iter());
    out.extend(half(&mut points.iter().rev()));
    out
}

/// The pieces that stand on the bed and may be knocked off it: tall ones on a small or a narrow foot.
fn feet(
    mesh: &Mesh,
    topology: &Topology,
    of: &[u32],
    count: usize,
    slicer: &Slicer,
) -> Vec<Finding> {
    if slicer.layers == 0 {
        return Vec::new();
    }
    let mut bounds = vec![Bounds::EMPTY; count];
    for (shell, piece) in topology.shells.iter().zip(of) {
        bounds[*piece as usize].add(shell.min);
        bounds[*piece as usize].add(shell.max);
    }
    let mut members = vec![Vec::new(); count];
    for t in slicer.first_layer() {
        members[of[topology.shell[t as usize] as usize] as usize].push(t);
    }
    members
        .into_par_iter()
        .zip(bounds)
        .filter(|m| !m.0.is_empty())
        .filter_map(|(members, bounds)| {
            // What is too tangled to cut stops the check where the layers are compared.
            let foot = slicer.layer(0, &members).ok()?.fill().region;
            let (area, wide) = foothold(&foot)?;
            let tall = bounds.max[2] - mesh.bounds.min[2];
            // As a beam the size of the foot, held at the bed and pushed at the top.
            let pull = PUSH * tall * 6.0 / (area * wide);
            let severity = match pull {
                p if p > WILL => Severity::Error,
                p if p > MAY => Severity::Warning,
                _ => return None,
            };
            let mut f = Finding::new(Kind::Bed, severity, bounds, mesh.bounds.min[2]);
            f.area = Some(area);
            Some(f)
        })
        .collect()
}

/// The area of what stands on the bed (mm²), and how wide a rectangle of that area is that resists being bent off it as
/// well as this does the way it is weakest (mm). Feet that stand apart are wide together.
fn foothold(foot: &Region) -> Option<(f64, f64)> {
    let lines = || foot.shapes.iter().flatten().flat_map(|l| sides(l));
    let from = exact(lines().next()?.0);
    // The area, and its first and second moments, added up over the triangles from one point to every side.
    let (mut area, mut mx, mut my) = (0.0, 0.0, 0.0);
    let (mut xx, mut yy, mut xy) = (0.0, 0.0, 0.0);
    for (a, b) in lines() {
        let [[ax, ay], [bx, by]] = [a, b].map(|p| {
            let p = exact(p);
            [0, 1].map(|k| (p[k] - from[k]) * STEP)
        });
        let twice = ax * by - bx * ay;
        area += twice / 2.0;
        mx += twice * (ax + bx) / 6.0;
        my += twice * (ay + by) / 6.0;
        xx += twice * (ax * ax + ax * bx + bx * bx) / 12.0;
        yy += twice * (ay * ay + ay * by + by * by) / 12.0;
        xy += twice * (2.0 * ax * ay + ax * by + bx * ay + 2.0 * bx * by) / 24.0;
    }
    if area <= 0.0 {
        return None;
    }
    // Around its middle, and the least over all ways to bend it.
    let (xx, yy, xy) = (
        xx - mx * mx / area,
        yy - my * my / area,
        xy - mx * my / area,
    );
    let least = (xx + yy) / 2.0 - ((xx - yy) / 2.0).hypot(xy);
    Some((area, (12.0 * least.max(0.0) / area).sqrt()))
}
