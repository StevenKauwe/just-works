//! Flat shapes on a fine grid, and the few questions the layers are asked about them.
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::Overlay;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::angle::Angle;
use i_overlay::i_float::int::point::IntPoint;
use i_overlay::i_shape::int::shape::{IntShape, IntShapes};
use i_overlay::mesh::int::outline::offset::IntOutlineOffset;
use i_overlay::mesh::int::style::{IntLineJoin, IntOutlineStyle};
use rayon::prelude::*;

pub(crate) type Point = IntPoint<i32>;
/// An outline, counterclockwise, and its holes, clockwise.
pub(crate) type Shape = IntShape<i32>;

/// The grid, in millimetres: with sides up to [`crate::MAX_SIDE`], numbers stay far inside i_overlay's range.
pub(crate) const STEP: f64 = 1e-4;
/// How far leaving out points may move an outline (mm). Finely cut round parts have many times the points this needs.
/// Three such outlines are compared at a time, so three of these must stay under the slack that overhangs are given.
const SMOOTH: f64 = 0.0015;
/// Shapes smaller than this (mm²) are what rounding leaves behind.
const SPECK: f64 = 1e-4;
/// Half of the widest slit (steps) that is closed. More than [`SMOOTH`], so that what is apart stays apart.
const SLIT: i32 = 20;

/// Millimetres to grid steps.
pub(crate) fn steps(mm: f64) -> i32 {
    (mm / STEP).round() as i32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect {
    pub min: [i32; 2],
    pub max: [i32; 2],
}

impl Rect {
    pub const EMPTY: Rect = Rect {
        min: [i32::MAX; 2],
        max: [i32::MIN; 2],
    };
    pub fn of(points: &[Point]) -> Rect {
        let mut r = Rect::EMPTY;
        points.iter().for_each(|p| r.add(*p));
        r
    }
    pub fn add(&mut self, p: Point) {
        for (k, c) in [p.x, p.y].into_iter().enumerate() {
            self.min[k] = self.min[k].min(c);
            self.max[k] = self.max[k].max(c);
        }
    }
    /// Whether two boxes come within `gap` of each other.
    pub fn near(&self, other: &Rect, gap: i32) -> bool {
        (0..2).all(|k| self.min[k] <= other.max[k] + gap && other.min[k] <= self.max[k] + gap)
    }
}

/// Boxes in a tree, each node with the box around all under it: to find those near a place without looking at all.
#[derive(Default)]
pub(crate) struct Boxes {
    pub each: Vec<Rect>,
    order: Vec<u32>,
    nodes: Vec<Rect>,
}

/// Boxes under a node that is not divided further, at most.
const LEAF: usize = 8;

impl Boxes {
    pub fn new(each: Vec<Rect>) -> Boxes {
        let mut boxes = Boxes {
            order: (0..each.len() as u32).collect(),
            each,
            nodes: Vec::new(),
        };
        if !boxes.each.is_empty() {
            Boxes::build(&boxes.each, &mut boxes.order, 0, &mut boxes.nodes);
        }
        boxes
    }

    /// The children of node i are 2i + 1 and 2i + 2, each with half of its boxes.
    fn build(each: &[Rect], order: &mut [u32], node: usize, nodes: &mut Vec<Rect>) {
        let mut all = Rect::EMPTY;
        for &i in order.iter() {
            let r = &each[i as usize];
            for k in 0..2 {
                all.min[k] = all.min[k].min(r.min[k]);
                all.max[k] = all.max[k].max(r.max[k]);
            }
        }
        if nodes.len() <= node {
            nodes.resize(node + 1, Rect::EMPTY);
        }
        nodes[node] = all;
        if order.len() <= LEAF {
            return;
        }
        let long = |k: usize| i64::from(all.max[k]) - i64::from(all.min[k]);
        let k = usize::from(long(1) > long(0));
        let half = order.len() / 2;
        order.select_nth_unstable_by_key(half, |&i| {
            let r = &each[i as usize];
            (i64::from(r.min[k]) + i64::from(r.max[k]), i)
        });
        let (low, high) = order.split_at_mut(half);
        Boxes::build(each, low, node * 2 + 1, nodes);
        Boxes::build(each, high, node * 2 + 2, nodes);
    }

    fn root(&self) -> Vec<(usize, usize, usize)> {
        match self.each.len() {
            0 => Vec::new(),
            n => vec![(0, 0, n)],
        }
    }

    /// The boxes that come within `gap` of one.
    pub fn near(&self, of: Rect, gap: i32) -> impl Iterator<Item = usize> + '_ {
        let mut left = self.root();
        let mut leaf = 0..0;
        std::iter::from_fn(move || {
            loop {
                for at in leaf.by_ref() {
                    let i = self.order[at] as usize;
                    if self.each[i].near(&of, gap) {
                        return Some(i);
                    }
                }
                let (node, from, to) = left.pop()?;
                if !self.nodes[node].near(&of, gap) {
                    continue;
                }
                if to - from <= LEAF {
                    leaf = from..to;
                } else {
                    let half = from + (to - from) / 2;
                    left.push((node * 2 + 2, half, to));
                    left.push((node * 2 + 1, from, half));
                }
            }
        })
    }

    /// The least of what `far` says of the boxes, a squared distance from the point to something in the box.
    pub fn nearest(&self, p: [f64; 2], far: impl Fn(usize) -> f64) -> f64 {
        let to_box = |r: &Rect| {
            let gap = |k: usize| {
                (f64::from(r.min[k]) - p[k])
                    .max(p[k] - f64::from(r.max[k]))
                    .max(0.0)
            };
            gap(0) * gap(0) + gap(1) * gap(1)
        };
        let mut best = f64::INFINITY;
        let mut left = self.root();
        while let Some((node, from, to)) = left.pop() {
            if to_box(&self.nodes[node]) >= best {
                continue;
            }
            if to - from <= LEAF {
                for &i in &self.order[from..to] {
                    best = best.min(far(i as usize));
                }
                continue;
            }
            let half = from + (to - from) / 2;
            let (low, high) = ((node * 2 + 1, from, half), (node * 2 + 2, half, to));
            // The nearer one last, so that it is looked at first.
            match to_box(&self.nodes[low.0]) < to_box(&self.nodes[high.0]) {
                true => left.extend([high, low]),
                false => left.extend([low, high]),
            }
        }
        best
    }
}

/// The sides of some shapes, to find those near a place.
#[derive(Default)]
pub(crate) struct Sides {
    pub each: Vec<(Point, Point)>,
    /// The shape each is of, and the first side and the number of sides of its outline.
    pub of: Vec<(u32, u32, u32)>,
    pub boxes: Boxes,
}

impl Sides {
    pub fn new(shapes: &[Shape]) -> Sides {
        let (mut each, mut of) = (Vec::new(), Vec::new());
        for (i, line) in shapes
            .iter()
            .enumerate()
            .flat_map(|(i, s)| s.iter().map(move |l| (i, l)))
        {
            let start = each.len() as u32;
            each.extend(sides(line));
            of.resize(each.len(), (i as u32, start, line.len() as u32));
        }
        let boxes = Boxes::new(each.iter().map(|&(a, b)| Rect::of(&[a, b])).collect());
        Sides { each, of, boxes }
    }
}

/// The separate shapes of one layer, with their boxes.
#[derive(Default)]
pub(crate) struct Region {
    pub shapes: Vec<Shape>,
    pub sides: Sides,
}

impl Region {
    pub fn new(shapes: IntShapes<i32>) -> Region {
        let sides = Sides::new(&shapes);
        Region { shapes, sides }
    }

    /// The shape that holds a point.
    pub fn holding(&self, p: [f64; 2]) -> Option<usize> {
        // The sides to the right of it: it is in the shape that has an odd number of them.
        let row = Rect {
            min: [p[0] as i32, p[1] as i32],
            max: [i32::MAX / 2, p[1] as i32],
        };
        let mut met: Vec<u32> = self
            .sides
            .boxes
            .near(row, 1)
            .filter(|&i| right_of(p, self.sides.each[i]))
            .map(|i| self.sides.of[i].0)
            .collect();
        met.sort_unstable();
        met.chunk_by(|a, b| a == b)
            .find(|same| same.len() % 2 == 1)
            .map(|same| same[0] as usize)
    }

    /// Without the slits that rounding leaves between parts that touch: they would come and go from layer to layer.
    pub fn without_slits(self) -> Region {
        let all = &self.sides;
        let slit = (0..all.each.len()).into_par_iter().any(|i| {
            let (a, b) = all.each[i];
            let [ax, ay] = [f64::from(b.x - a.x), f64::from(b.y - a.y)];
            let (_, start, count) = all.of[i];
            all.boxes.near(Rect::of(&[a, b]), 2 * SLIT).any(|j| {
                let apart = (i as u32).abs_diff(j as u32);
                if j <= i || all.of[j].1 == start && (apart == 1 || apart == count - 1) {
                    return false;
                }
                let (c, d) = all.each[j];
                let [bx, by] = [f64::from(d.x - c.x), f64::from(d.y - c.y)];
                let against = ax * bx + ay * by < -0.99 * ax.hypot(ay) * bx.hypot(by);
                let near = |p, side| from_side(exact(p), side) <= f64::from(4 * SLIT * SLIT);
                against
                    && (near(a, (c, d)) || near(b, (c, d)) || near(c, (a, b)) || near(d, (a, b)))
            })
        });
        match slit {
            true => Region::new(smooth(outset(&outset(&self.shapes, SLIT), -SLIT))),
            false => self,
        }
    }

    pub fn area(&self) -> f64 {
        self.shapes.iter().map(area).sum()
    }
}

/// Outlines wound any way, and over one another, as solid shapes: whatever anything winds around is inside.
pub(crate) fn solid(outlines: &[Vec<Point>]) -> IntShapes<i32> {
    without_specks(smooth(
        Overlay::from_subj(outlines).overlay(OverlayRule::Subject, FillRule::NonZero),
    ))
}

fn smooth(mut shapes: IntShapes<i32>) -> IntShapes<i32> {
    for line in shapes.iter_mut().flatten() {
        *line = fewer(line);
    }
    shapes
}

/// The outline without the points it can do without. From each point kept, the next is the last one so far that every
/// point between lies within [`SMOOTH`] of the way to: one pass, however long the outline.
fn fewer(line: &[Point]) -> Vec<Point> {
    let slack = SMOOTH / STEP;
    let mut kept: Vec<Point> = Vec::new();
    let mut from = 0;
    while from < line.len() {
        let a = line[from];
        kept.push(a);
        // The directions from `a` that pass close enough to all points so far, as turns from the first of them.
        let (mut ahead, mut low, mut high) = (None, f64::NEG_INFINITY, f64::INFINITY);
        let mut farthest = 0.0f64;
        let mut next = from + 1;
        for (i, p) in line.iter().enumerate().skip(from + 1) {
            let (x, y) = (f64::from(p.x - a.x), f64::from(p.y - a.y));
            let far = x.hypot(y);
            let (cos, sin) = *ahead.get_or_insert((x / far, y / far));
            let turn = (y * cos - x * sin).atan2(x * cos + y * sin);
            // Going back towards `a` would cut off how far it went.
            if turn < low || turn > high || far < farthest {
                break;
            }
            next = i;
            farthest = far;
            if far > slack {
                let give = (slack / far).asin();
                (low, high) = (low.max(turn - give), high.min(turn + give));
            }
        }
        from = next;
    }
    kept
}

fn without_specks(mut shapes: IntShapes<i32>) -> IntShapes<i32> {
    shapes.retain(|s| area(s) >= SPECK);
    shapes
}

/// What of `a` is outside `b`.
pub(crate) fn minus(a: &[Shape], b: &[Shape]) -> IntShapes<i32> {
    combine(a, b, OverlayRule::Difference)
}

/// What `a` and `b` share.
pub(crate) fn both(a: &[Shape], b: &[Shape]) -> IntShapes<i32> {
    combine(a, b, OverlayRule::Intersect)
}

fn combine(a: &[Shape], b: &[Shape], rule: OverlayRule) -> IntShapes<i32> {
    without_specks(Overlay::from_subj_and_clip(a, b).overlay(rule, FillRule::NonZero))
}

/// The shapes grown by a distance (shrunk by a negative one), corners kept sharp down to 30 degrees.
pub(crate) fn grown(shapes: &[Shape], by: i32) -> IntShapes<i32> {
    smooth(outset(shapes, by))
}

fn outset(shapes: &[Shape], by: i32) -> IntShapes<i32> {
    let sharpest = Angle::from_radians(std::f64::consts::PI / 6.0).unwrap_or(Angle::ZERO);
    let style = IntOutlineStyle::new(by).line_join(IntLineJoin::Miter(sharpest));
    // It fails only on numbers out of range, which the model's size rules out.
    shapes.outline(&style).unwrap_or_default()
}

/// In mm².
pub(crate) fn area(shape: &Shape) -> f64 {
    let twice: i64 = shape
        .iter()
        .map(|line| {
            sides(line)
                .map(|(a, b)| i64::from(a.x) * i64::from(b.y) - i64::from(b.x) * i64::from(a.y))
                .fold(0, i64::wrapping_add)
        })
        .fold(0, i64::wrapping_add);
    twice as f64 / 2.0 * STEP * STEP
}

/// The sides of a closed line.
pub(crate) fn sides(line: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    let last = line.last().copied();
    line.iter().scan(last, |from, &to| {
        let a = from.replace(to)?;
        Some((a, to))
    })
}

/// Whether a side crosses the line that runs to the right from a point.
fn right_of(p: [f64; 2], (a, b): (Point, Point)) -> bool {
    let [a, b] = [exact(a), exact(b)];
    (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1])
}

pub(crate) fn holds(shape: &Shape, p: [f64; 2]) -> bool {
    let sides = shape.iter().flat_map(|l| sides(l));
    sides.filter(|&s| right_of(p, s)).count() % 2 == 1
}

pub(crate) fn exact(p: Point) -> [f64; 2] {
    [f64::from(p.x), f64::from(p.y)]
}

/// A point well inside a shape.
pub(crate) fn inside(shape: &Shape) -> [f64; 2] {
    let rise = |&(a, b): &(Point, Point)| a.y.abs_diff(b.y);
    let (a, b) = sides(&shape[0])
        .max_by_key(rise)
        .expect("a shape has sides");
    let y = (f64::from(a.y) + f64::from(b.y)) / 2.0;
    let mut cuts: Vec<f64> = shape
        .iter()
        .flat_map(|l| sides(l))
        .map(|(a, b)| [a, b].map(exact))
        .filter(|[a, b]| (a[1] > y) != (b[1] > y))
        .map(|[a, b]| a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]))
        .collect();
    cuts.sort_by(f64::total_cmp);
    let widest = cuts
        .as_chunks::<2>()
        .0
        .iter()
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])));
    widest.map_or([f64::from(a.x), y], |c| [(c[0] + c[1]) / 2.0, y])
}

/// How far a point is from a side, squared, in steps.
pub(crate) fn from_side(p: [f64; 2], (a, b): (Point, Point)) -> f64 {
    let [a, b] = [a, b].map(exact);
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let long = dx * dx + dy * dy;
    let t = match long > 0.0 {
        true => (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / long).clamp(0.0, 1.0),
        false => 0.0,
    };
    let (x, y) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
    x * x + y * y
}
