//! Every layer against the one below it: what starts in mid-air, what hangs too far, what spans a gap, and what is
//! too thin; and the same thing going on from layer to layer told once.
use crate::mesh::{Mesh, Sets, Topology};
use crate::plane::{
    Boxes, Point, Rect, Region, STEP, Shape, Sides, area, both, exact, from_side, grown, holds,
    inside, minus, sides, steps,
};
use crate::report::{Bounds, Finding, Kind, Severity};
use crate::slice::{Layer, MOST_TANGLED, Slicer};
use crate::{Error, Options};
use rayon::prelude::*;
use std::sync::Arc;

/// How much further than the angle allows still counts as within it (mm): rounding and the flat sides of round
/// parts.
const SLACK: f64 = 0.005;
/// Scan lines across one piece, at most.
const MOST_LINES: usize = 512;
/// How often the lines at one angle may cross what is there, about: with more sides to it there are fewer lines.
const MOST_CUTS: f64 = 300_000.0;
/// How far past its end a scan line looks for what holds it up (mm).
const TOUCH: f64 = 0.01;
/// Two sides that close in on each other at this angle or more (degrees) make a corner or a tip, not a wall: what is
/// narrower than a line is then short, and only blunts it.
const TAPER: f64 = 8.0;
/// As steep as four times as far out as up is as good as a ceiling.
const CEILING: f64 = 4.0;

/// What the layers say.
pub(crate) struct Layers {
    pub count: usize,
    pub guessed: usize,
    pub bed_area: f64,
    pub findings: Vec<Finding>,
}

/// One thing wrong in one layer.
struct Piece {
    kind: Kind,
    shape: Shape,
    rect: Rect,
    area: f64,
    reach: f64,
    span: f64,
    width: f64,
    /// The rise over which it reaches that far, for its angle.
    rise: f64,
    /// The shape of the layer it belongs to.
    part: usize,
}

/// One layer compared with the one below.
struct Step {
    /// The outline is exactly the one below: nothing new hangs, and what is thin goes on.
    same: bool,
    /// Which shapes rest on which shapes of the layer below.
    links: Vec<(usize, usize)>,
    parts: usize,
    pieces: Vec<Arc<Piece>>,
}

pub(crate) fn check(mesh: &Mesh, topology: &Topology, options: &Options) -> Result<Layers, Error> {
    let slicer = Slicer::new(mesh, topology, options)?;
    let mut below: Option<Region> = None;
    let mut tracks = Tracks::new(options);
    let (mut guessed, mut bed_area) = (0, 0.0);
    for batch in slicer.batches() {
        let mut start = batch.start;
        let mut outlines = slicer.cut(batch)?;
        // Few enough at a time that what the outlines cut one another into fits in memory.
        while !outlines.is_empty() {
            let mut tangled = 0;
            let fits = outlines.iter().take_while(|o| {
                tangled += o.crossings;
                tangled <= MOST_TANGLED
            });
            let rest = outlines.split_off(fits.count().max(1));
            let layers: Vec<Layer> = outlines.into_par_iter().map(|o| o.fill()).collect();
            outlines = rest;
            guessed += layers.iter().filter(|l| l.guessed).count();
            if start == 0 {
                bed_area = layers[0].region.area();
            }
            let steps: Vec<Step> = layers
                .par_iter()
                .enumerate()
                .map(|(i, layer)| {
                    let under = match i {
                        0 => below.as_ref(),
                        i => Some(&layers[i - 1].region),
                    };
                    let i = start + i;
                    let rise = match i {
                        0 => 0.0,
                        i => slicer.plane(i) - slicer.plane(i - 1),
                    };
                    compare(&layer.region, under, rise, options)
                })
                .collect();
            for step in steps {
                tracks.add(start, step);
                start += 1;
            }
            below = layers.into_iter().last().map(|l| l.region);
        }
    }
    let findings = tracks.finish(mesh, &slicer);
    Ok(Layers {
        count: slicer.layers,
        guessed,
        bed_area,
        findings,
    })
}

fn compare(now: &Region, below: Option<&Region>, rise: f64, options: &Options) -> Step {
    let mut step = Step {
        same: false,
        links: Vec::new(),
        parts: now.shapes.len(),
        pieces: Vec::new(),
    };
    let Some(below) = below else {
        step.pieces = thin(now, options);
        return step;
    };
    if now.shapes == below.shapes {
        step.same = true;
        return step;
    }
    step.pieces = thin(now, options);
    for shared in both(&now.shapes, &below.shapes) {
        let p = inside(&shared);
        if let (Some(a), Some(b)) = (now.holding(p), below.holding(p)) {
            step.links.push((a, b));
        }
    }
    step.links.sort_unstable();
    step.links.dedup();
    let resting = |i: usize| {
        let from = step.links.partition_point(|l| l.0 < i);
        step.links[from..]
            .iter()
            .take_while(move |l| l.0 == i)
            .map(|l| l.1)
    };
    let mut standing = Vec::new();
    for (i, shape) in now.shapes.iter().enumerate() {
        if resting(i).next().is_some() {
            standing.push(shape.clone());
        } else {
            step.pieces.push(Arc::new(Piece {
                kind: Kind::Island,
                rect: Rect::of(&shape[0]),
                area: area(shape),
                shape: shape.clone(),
                reach: 0.0,
                span: 0.0,
                width: 0.0,
                rise,
                part: i,
            }));
        }
    }
    let over = minus(&standing, &below.shapes);
    if over.is_empty() {
        return step;
    }
    let allowed = steps(rise * options.overhang.to_radians().tan() + SLACK);
    let beyond = minus(&over, &grown(&below.shapes, allowed));
    if beyond.is_empty() {
        return step;
    }
    // What hangs too far, together with the edge that is still within the angle: the whole of what is over nothing.
    let hanging = Region::new(both(&over, &grown(&beyond, allowed + 5)));
    let mut wanted: Vec<usize> = beyond
        .iter()
        .filter_map(|b| hanging.holding(inside(b)))
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    let found: Vec<Vec<Arc<Piece>>> = wanted
        .into_par_iter()
        .filter_map(|i| {
            let shape = &hanging.shapes[i];
            let part = now.holding(inside(shape))?;
            let under: Vec<usize> = resting(part).collect();
            let about = About::new(shape, (now, part), (below, &under), allowed, options);
            let pieces = about.hang().into_iter();
            Some(
                pieces
                    .map(|p| Arc::new(Piece { rise, part, ..p }))
                    .collect(),
            )
        })
        .collect();
    step.pieces.extend(found.into_iter().flatten());
    step
}

/// What is narrower than a line.
fn thin(now: &Region, options: &Options) -> Vec<Arc<Piece>> {
    // Two thousandths of a millimetre under half a line, so that a wall of exactly one line passes.
    let half = steps(options.line_width / 2.0) - 20;
    // Grown back a little further than it was shrunk, so that rounding leaves no slivers.
    let printed = grown(&grown(&now.shapes, -half), half + 50);
    minus(&now.shapes, &printed)
        .into_par_iter()
        .filter_map(|shape| {
            let part = now.holding(inside(&shape))?;
            Some(Arc::new(Piece {
                kind: Kind::Thin,
                rect: Rect::of(&shape[0]),
                area: area(&shape),
                reach: 0.0,
                span: 0.0,
                width: narrowest(now, part, &shape, options)?,
                rise: 0.0,
                part,
                shape,
            }))
        })
        .collect()
}

/// How wide the wall is where it is narrowest (mm), looking straight across it from its sides beside `piece`. None
/// where there is no wall, but a corner.
fn narrowest(now: &Region, part: usize, piece: &Shape, options: &Options) -> Option<f64> {
    let line = options.line_width / STEP;
    let all = &now.sides;
    let own = |i: &usize| all.of[*i].0 as usize == part;
    let mut least = f64::INFINITY;
    for (a, b) in piece.iter().flat_map(|l| sides(l)) {
        let (a, b) = (exact(a), exact(b));
        let n = ((b[0] - a[0]).hypot(b[1] - a[1]) / (line / 4.0)).ceil();
        let n = (n as usize).clamp(1, MOST_LINES);
        for k in 0..n {
            let share = (k as f64 + 0.5) / n as f64;
            let p = [0, 1].map(|k| a[k] + share * (b[k] - a[k]));
            // The side of the part this is on, if it is on one.
            let mut at = Rect::EMPTY;
            at.add(Point::new(p[0].round() as i32, p[1].round() as i32));
            let on = all
                .boxes
                .near(at, 3)
                .filter(own)
                .map(|i| (from_side(p, all.each[i]), i))
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let Some((_, from)) = on.filter(|o| o.0 <= 9.0) else {
                continue;
            };
            // Straight in: the part is on the left of its sides.
            let left = |i: usize| {
                let (a, b) = all.each[i];
                let (x, y) = (f64::from(b.x - a.x), f64::from(b.y - a.y));
                let long = x.hypot(y);
                [-y / long, x / long]
            };
            let ahead = left(from);
            let end = [0, 1].map(|k| p[k] + ahead[k] * line);
            at.add(Point::new(end[0].round() as i32, end[1].round() as i32));
            let hit = all
                .boxes
                .near(at, 1)
                .filter(|&i| own(&i) && i != from)
                .filter_map(|i| {
                    let (a, b) = all.each[i];
                    let (a, b) = (exact(a), exact(b));
                    // Along the ray and across it.
                    let [a, b] = [a, b].map(|q| Scan::turned(ahead, [q[0] - p[0], q[1] - p[1]]));
                    if (a[1] > 0.0) == (b[1] > 0.0) {
                        return None;
                    }
                    let far = a[0] - a[1] * (b[0] - a[0]) / (b[1] - a[1]);
                    (far > 0.0 && far < line).then_some((far, i))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let Some((far, to)) = hit else {
                continue;
            };
            let across = left(to);
            let facing = -(ahead[0] * across[0] + ahead[1] * across[1]);
            if facing <= 0.7 {
                continue; // It does not face it: no wall.
            }
            // Whether they close in on each other going on along the outline from here, or going back.
            let onward = ahead[1] * across[0] - ahead[0] * across[1] < 0.0;
            if !is_corner(all, from, to, far, facing.min(1.0).acos(), onward) {
                least = least.min(far);
            }
        }
    }
    least.is_finite().then_some(least * STEP)
}

/// Whether two sides, `far` apart, close in on each other and meet about where two straight ones would.
fn is_corner(all: &Sides, from: usize, to: usize, far: f64, angle: f64, onward: bool) -> bool {
    let (_, first, count) = all.of[from];
    if angle < TAPER.to_radians() || all.of[to].1 != first {
        return false;
    }
    // The way round the outline from one to the other, the two themselves left out.
    let (from, to) = (from as u32 - first, to as u32 - first);
    let (mut at, end) = if onward { (from, to) } else { (to, from) };
    let within = 1.5 * far * (1.0 + 1.0 / angle.cos()) / angle.tan();
    let mut sum = 0.0;
    loop {
        at = (at + 1) % count;
        if at == end {
            return true;
        }
        let (a, b) = all.each[(first + at) as usize];
        sum += f64::from(b.x - a.x).hypot(f64::from(b.y - a.y));
        if sum > within {
            return false;
        }
    }
}

/// A scan line's stretch over nothing, in steps along it.
struct Stretch {
    line: usize,
    from: f64,
    to: f64,
    /// How far apart what holds its two ends is, when both ends are held.
    gap: Option<f64>,
}

/// Lines at one angle across a piece.
struct Scan {
    turn: [f64; 2],
    start: f64,
    spacing: f64,
    lines: usize,
    stretches: Vec<Stretch>,
}

impl Scan {
    /// Along the lines, and across them.
    fn turned([c, s]: [f64; 2], [x, y]: [f64; 2]) -> [f64; 2] {
        [x * c + y * s, y * c - x * s]
    }

    fn new(angle: f64, about: &About) -> Scan {
        let turn = [angle.cos(), angle.sin()];
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in &about.piece[0] {
            let across = Scan::turned(turn, exact(*p))[1];
            low = low.min(across);
            high = high.max(across);
        }
        let wide = high - low;
        let lines = (wide * STEP / about.options.line_width).ceil() as usize;
        let most = (MOST_CUTS * wide / about.length) as usize;
        let lines = lines.clamp(1, most.clamp(16, MOST_LINES));
        let mut scan = Scan {
            turn,
            start: low,
            spacing: wide / lines as f64,
            lines,
            stretches: Vec::new(),
        };
        let pieces = scan.cuts(about.piece.iter().flat_map(|l| sides(l)));
        let parts = scan.cuts(about.part.iter().copied());
        let unders = scan.cuts(about.under.iter().copied());
        let touch = TOUCH / STEP;
        // The last place before one where what stands there ends, or begins; and the first after it.
        let last = |cuts: &[(f64, bool)], begins, before: f64| {
            let cuts = cuts[..cuts.partition_point(|c| c.0 <= before)].iter();
            cuts.rev().find(|c| c.1 == begins).map(|c| c.0)
        };
        let first = |cuts: &[(f64, bool)], begins, after: f64| {
            let mut cuts = cuts[cuts.partition_point(|c| c.0 < after)..].iter();
            cuts.find(|c| c.1 == begins).map(|c| c.0)
        };
        for line in 0..lines {
            for &[(from, _), (to, _)] in pieces[line].as_chunks::<2>().0 {
                if to - from < touch / 10.0 {
                    continue;
                }
                let middle = (from + to) / 2.0;
                let begins = last(&parts[line], true, middle).unwrap_or(f64::NEG_INFINITY);
                let ends = first(&parts[line], false, middle).unwrap_or(f64::INFINITY);
                let left = last(&unders[line], false, from + touch);
                let right = first(&unders[line], true, to - touch);
                let gap = left
                    .zip(right)
                    .filter(|&(l, r)| l > begins + touch && r < ends - touch)
                    .map(|(l, r)| r - l);
                scan.stretches.push(Stretch {
                    line,
                    from,
                    to,
                    gap,
                });
            }
        }
        scan
    }

    /// Where the lines cross some sides: for each line, the places in order, and whether what the side is of begins
    /// there or ends.
    fn cuts(&self, all: impl Iterator<Item = (Point, Point)>) -> Vec<Vec<(f64, bool)>> {
        let mut cuts = vec![Vec::new(); self.lines];
        let line = |across: f64| (across - self.start) / self.spacing - 0.5;
        for (a, b) in all {
            let (a, b) = (
                Scan::turned(self.turn, exact(a)),
                Scan::turned(self.turn, exact(b)),
            );
            let (la, lb) = (line(a[1]), line(b[1]));
            // Lines strictly above the lower end, up to the higher: a corner on a line counts once.
            let first = (la.min(lb).floor() + 1.0).max(0.0) as usize;
            let last = la.max(lb).floor();
            if last < 0.0 {
                continue;
            }
            for (i, cuts) in cuts
                .iter_mut()
                .enumerate()
                .take(last as usize + 1)
                .skip(first)
            {
                let share = (i as f64 - la) / (lb - la);
                // Shapes lie on the left of their sides.
                cuts.push((a[0] + share * (b[0] - a[0]), lb < la));
            }
        }
        cuts.iter_mut()
            .for_each(|c| c.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))));
        cuts
    }

    /// The stretches of a line.
    fn on(&self, line: usize) -> &[Stretch] {
        let from = self.stretches.partition_point(|s| s.line < line);
        let to = self.stretches.partition_point(|s| s.line <= line);
        &self.stretches[from..to]
    }

    fn area(&self, of: impl Fn(&Stretch) -> bool) -> f64 {
        let long: f64 = self
            .stretches
            .iter()
            .filter(|s| of(s))
            .map(|s| s.to - s.from)
            .sum();
        long * self.spacing * STEP * STEP
    }

    /// A place along a line, `up` (0 to 1) of the way through its width, back in steps.
    fn place(&self, line: usize, up: f64, along: f64) -> [f64; 2] {
        let across = self.start + (line as f64 + up) * self.spacing;
        let [c, s] = self.turn;
        [along * c - across * s, along * s + across * c]
    }

    /// The held stretch a place is on.
    fn held(&self, p: [f64; 2]) -> Option<&Stretch> {
        let [along, across] = Scan::turned(self.turn, p);
        let line = (((across - self.start) / self.spacing) as usize).min(self.lines - 1);
        let on = self.on(line);
        let next = on.partition_point(|s| s.to + 1.0 < along);
        on.get(next)
            .filter(|s| s.gap.is_some() && s.from - 1.0 <= along)
    }

    /// A band no wider than two lines holds nothing, unless it is all there is.
    fn drop_slivers(&mut self, whole: f64, options: &Options) {
        if self.area(|s| s.gap.is_some()) >= 0.9 * whole {
            return;
        }
        let mut held = vec![false; self.lines];
        for s in self.stretches.iter().filter(|s| s.gap.is_some()) {
            held[s.line] = true;
        }
        for run in held.chunk_by_mut(|a, b| a == b) {
            if run.len() as f64 * self.spacing * STEP < 2.0 * options.line_width {
                run.fill(false);
            }
        }
        for s in self.stretches.iter_mut().filter(|s| !held[s.line]) {
            s.gap = None;
        }
    }
}

/// A piece over nothing, and what matters of the layers around it.
struct About<'a> {
    piece: &'a Shape,
    below: &'a Region,
    /// The shapes below that the piece's part stands on.
    stands: &'a [usize],
    /// The sides near the piece, of its part and of what that stands on.
    part: Vec<(Point, Point)>,
    under: Vec<(Point, Point)>,
    /// How long all these sides are together.
    length: f64,
    allowed: i32,
    options: &'a Options,
}

impl<'a> About<'a> {
    fn new(
        piece: &'a Shape,
        (now, part): (&Region, usize),
        (below, stands): (&'a Region, &'a [usize]),
        allowed: i32,
        options: &'a Options,
    ) -> About<'a> {
        // The piece ends where the part does, or what is below begins, or no farther from that than the angle allows.
        let gap = allowed.saturating_mul(2).max(steps(options.line_width));
        let near = |region: &Region, want: &dyn Fn(usize) -> bool| -> Vec<(Point, Point)> {
            let all = &region.sides;
            let near = all.boxes.near(Rect::of(&piece[0]), gap);
            near.filter(|&i| want(all.of[i].0 as usize))
                .map(|i| all.each[i])
                .collect()
        };
        let part = near(now, &|i| i == part);
        let under = near(below, &|i| stands.contains(&i));
        let own = piece.iter().flat_map(|l| sides(l));
        let length = own
            .chain(part.iter().chain(&under).copied())
            .map(|(a, b)| f64::from(b.x - a.x).hypot(f64::from(b.y - a.y)))
            .sum();
        About {
            piece,
            below,
            stands,
            part,
            under,
            length,
            allowed,
            options,
        }
    }

    /// The ways to lay lines over a piece: every 15 degrees from its longest side, and along and across its other long
    /// sides.
    fn ways(&self) -> Vec<f64> {
        let mut longest: Vec<(f64, f64)> = self
            .piece
            .iter()
            .flat_map(|l| sides(l))
            .map(|(a, b)| (f64::from(b.x - a.x), f64::from(b.y - a.y)))
            .map(|(x, y)| (x.hypot(y), y.atan2(x).to_degrees().rem_euclid(180.0)))
            .collect();
        longest.sort_by(|a, b| b.0.total_cmp(&a.0));
        let first = longest.first().map_or(0.0, |l| l.1);
        let mut ways: Vec<f64> = (0..12)
            .map(|i| (first + f64::from(i) * 15.0) % 180.0)
            .collect();
        for (_, angle) in longest.into_iter().take(12) {
            for angle in [angle, (angle + 90.0) % 180.0] {
                let apart = |a: &f64| (a - angle).abs().min(180.0 - (a - angle).abs());
                if ways.len() < 20 && ways.iter().all(|a| apart(a) > 0.5) {
                    ways.push(angle);
                }
            }
        }
        ways
    }

    /// How far a place is from what is below, squared.
    fn to_below(&self, p: [f64; 2]) -> f64 {
        self.below.sides.boxes.nearest(p, |i| {
            match self.stands.contains(&(self.below.sides.of[i].0 as usize)) {
                true => from_side(p, self.below.sides.each[i]),
                false => f64::INFINITY,
            }
        })
    }

    /// How wide the gap is where a bridge's line is: as long as the line, or as the widest circle that fits there, if
    /// that is less. Where grooves cross, a line may run on slantwise, but no place is far from what holds it up. A
    /// circle that would only slip out at an open side says nothing.
    fn across(&self, line: ([f64; 2], [f64; 2]), gap: f64, over: impl Fn([f64; 2]) -> bool) -> f64 {
        let ([a, b], [c, d]) = line;
        let mut at = [(a + c) / 2.0, (b + d) / 2.0];
        let mut far = self.to_below(at);
        let mut stride = gap / 8.0;
        while stride > 5.0 {
            let around = (0..16).map(|i| {
                let (y, x) = (f64::from(i) * std::f64::consts::TAU / 16.0).sin_cos();
                [at[0] + x * stride, at[1] + y * stride]
            });
            let best = around
                .map(|p| (self.to_below(p), p))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            match best {
                Some((d, p)) if d.sqrt() > far.sqrt() + stride / 100.0 => (far, at) = (d, p),
                _ => stride /= 2.0,
            }
            if 4.0 * far >= gap * gap || !over(at) {
                return gap;
            }
        }
        2.0 * far.sqrt()
    }

    /// Sort a piece over nothing into what spans a gap between two sides and what only sticks out. Every place is judged
    /// by itself: by the shortest line through it that is held at both ends, whichever way that runs.
    fn hang(&self) -> Vec<Piece> {
        let (piece, options) = (self.piece, self.options);
        let whole = area(piece);
        let scans: Vec<Scan> = self
            .ways()
            .into_iter()
            .map(|angle| {
                let mut scan = Scan::new(angle.to_radians(), self);
                scan.drop_slivers(whole, options);
                scan
            })
            .collect();
        let held = |p: [f64; 2]| {
            let on = scans
                .iter()
                .enumerate()
                .filter_map(|(i, s)| Some((i, s.held(p)?)));
            on.min_by(|a, b| a.1.gap.partial_cmp(&b.1.gap).expect("a gap is a number"))
        };

        // The places: along the lines of the first scan, a line width apart.
        let first = &scans[0];
        let places: Vec<(&Stretch, f64, f64)> = first
            .stretches
            .iter()
            .flat_map(|s| {
                let long = s.to - s.from;
                let n = ((long * STEP / options.line_width).ceil() as usize).clamp(1, MOST_LINES);
                let step = long / n as f64;
                (0..n).map(move |i| (s, s.from + step * i as f64, step))
            })
            .collect();
        let middle =
            |&(s, from, step): &(&Stretch, f64, f64)| first.place(s.line, 0.5, from + step / 2.0);
        let on: Vec<_> = places.par_iter().map(|p| held(middle(p))).collect();

        let rect = Rect::of(&piece[0]);
        let blank = |kind| Piece {
            kind,
            shape: piece.clone(),
            rect,
            area: whole,
            reach: 0.0,
            span: 0.0,
            width: 0.0,
            rise: 0.0,
            part: 0,
        };
        // What part of the piece is held, or is not: its area and its box.
        let part = |kind, bridged: bool| {
            let mut p = blank(kind);
            if on.iter().all(|o| o.is_some() == bridged) {
                return p;
            }
            let (mut all, mut some) = (0.0, 0.0);
            p.rect = Rect::EMPTY;
            for (&(s, from, step), on) in places.iter().zip(&on) {
                all += step;
                if on.is_some() != bridged {
                    continue;
                }
                some += step;
                for (up, along) in [
                    (0.0, from),
                    (1.0, from),
                    (0.0, from + step),
                    (1.0, from + step),
                ] {
                    let [x, y] = first.place(s.line, up, along);
                    p.rect.add(Point::new(
                        (x.round() as i32).clamp(rect.min[0], rect.max[0]),
                        (y.round() as i32).clamp(rect.min[1], rect.max[1]),
                    ));
                }
            }
            p.area = whole * some / all;
            p
        };

        let mut found = Vec::new();
        // The lines the bridge is made of, the longest first.
        let mut lines: Vec<(usize, &Stretch)> = on.iter().flatten().copied().collect();
        lines.sort_by(|a, b| {
            let gaps = b.1.gap.partial_cmp(&a.1.gap).expect("a gap is a number");
            let lines = (a.0, a.1.line).cmp(&(b.0, b.1.line));
            gaps.then(lines).then(a.1.from.total_cmp(&b.1.from))
        });
        lines.dedup_by_key(|l| (l.0, l.1.line, l.1.from.to_bits()));
        if !lines.is_empty() {
            let mut p = part(Kind::Bridge, true);
            let mut span = 0.0f64;
            for &(i, s) in &lines {
                let gap = s.gap.unwrap_or(0.0);
                if gap <= span {
                    break;
                }
                let ends = [s.from, s.to].map(|along| scans[i].place(s.line, 0.5, along));
                span = span.max(self.across((ends[0], ends[1]), gap, |p| held(p).is_some()));
            }
            p.span = span * STEP;
            found.push(p);
        }

        let mut over = part(Kind::Overhang, false);
        if on.iter().all(Option::is_some) && !lines.is_empty() {
            return found;
        }
        if !found.is_empty() && over.area <= options.line_width * options.line_width {
            return found;
        }
        // What holds it up: the sides of what is below, and those of the bridge's lines.
        let bridge: Vec<(Point, Point)> = lines
            .iter()
            .flat_map(|&(i, s)| {
                [0.0, 1.0].map(|up| {
                    let [a, b] = [s.from, s.to].map(|along| {
                        let [x, y] = scans[i].place(s.line, up, along);
                        Point::new(x.round() as i32, y.round() as i32)
                    });
                    (a, b)
                })
            })
            .collect();
        let boxes = Boxes::new(bridge.iter().map(|&(a, b)| Rect::of(&[a, b])).collect());
        let from_held = |p: [f64; 2]| {
            let from_bridge = boxes.nearest(p, |i| from_side(p, bridge[i]));
            self.to_below(p).min(from_bridge)
        };
        // The farthest place from that: along the lines, and at the corners.
        let mut out: Vec<[f64; 2]> = Vec::new();
        for (&(s, from, step), _) in places.iter().zip(&on).filter(|(_, on)| on.is_none()) {
            out.extend([0.0, 0.5, 1.0].map(|i| first.place(s.line, 0.5, from + step * i)));
        }
        out.extend(piece.iter().flatten().map(|p| exact(*p)));
        let farthest = out
            .into_par_iter()
            .filter(|&p| held(p).is_none())
            .map(|p| (from_held(p), p))
            .filter(|f| f.0.is_finite())
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let (mut reach, mut at) = farthest.unwrap_or((0.0, [0.0; 2]));
        // Far out, the farthest place may lie between the lines: walk there, in ever smaller steps along the lines and
        // across them, which is also along most edges.
        let far = 2.0 * options.line_width / STEP;
        let [c, s] = first.turn;
        let mut stride = first.spacing.max(options.line_width / STEP);
        while reach > far * far && stride > 10.0 {
            let better = [[c, s], [-s, c], [-c, -s], [s, -c]]
                .map(|[x, y]| [at[0] + x * stride, at[1] + y * stride])
                .into_iter()
                .map(|p| (from_held(p), p))
                .find(|&(d, p)| d > reach && holds(piece, p) && held(p).is_none());
            match better {
                Some(better) => (reach, at) = better,
                None => stride /= 2.0,
            }
        }
        // The rim of a bridge that is within the angle is fine by itself; the lines tell its edge to half their spacing.
        if !found.is_empty() && reach.sqrt() <= f64::from(self.allowed) + first.spacing / 2.0 {
            return found;
        }
        over.reach = reach.sqrt() * STEP;
        found.push(over);
        found
    }
}

/// One finding growing layer by layer.
struct Track {
    kind: Kind,
    layers: [usize; 2],
    rect: Rect,
    area: f64,
    reach: f64,
    angle: f64,
    span: f64,
    /// Width times area, to average.
    width: f64,
    /// What it is in its lowest layer and in the newest.
    ends: [Slice; 2],
    /// The largest area in one layer.
    largest: f64,
    /// How far it reaches out in the layers where it is all but a ceiling, the newest left out.
    steep: f64,
    float: Option<u32>,
}

/// The findings so far, and which parts of the newest layer hang in the air.
struct Tracks<'a> {
    options: &'a Options,
    tracks: Vec<Track>,
    /// Findings that turned out to be one.
    one: Sets,
    /// The pieces of the newest layers, each with its finding.
    recent: Vec<Recent>,
    /// For each shape of the newest layer, the group of islands it grew from; none when it stands on the bed.
    floating: Vec<Option<u32>>,
    groups: Sets,
    /// For each group of islands, the layer in which it meets something that stands.
    joined: Vec<Option<usize>>,
}

struct Recent {
    layer: usize,
    boxes: Boxes,
    pieces: Vec<(u32, Arc<Piece>)>,
}

impl Tracks<'_> {
    fn new(options: &Options) -> Tracks<'_> {
        Tracks {
            options,
            tracks: Vec::new(),
            one: Sets::new(0),
            recent: Vec::new(),
            floating: Vec::new(),
            groups: Sets::new(0),
            joined: Vec::new(),
        }
    }

    fn add(&mut self, layer: usize, step: Step) {
        // A finding goes on if it does so within two layers.
        self.recent.retain(|r| r.layer + 2 >= layer);
        let mut pieces: Vec<(u32, Arc<Piece>)> = Vec::new();
        if step.same {
            let below = self.recent.iter().find(|r| r.layer + 1 == layer);
            let thin = below
                .into_iter()
                .flat_map(|r| &r.pieces)
                .filter(|p| p.1.kind == Kind::Thin);
            pieces.extend(thin.cloned());
            for (track, piece) in &pieces {
                self.tracks[*track as usize].add(layer, piece);
            }
        } else {
            self.follow_islands(layer, &step);
            for piece in step.pieces {
                let track = self.track(layer, &piece);
                pieces.push((track, piece));
            }
        }
        if !pieces.is_empty() {
            self.recent.push(Recent {
                layer,
                boxes: Boxes::new(pieces.iter().map(|p| p.1.rect).collect()),
                pieces,
            });
        }
    }

    /// Carry what floats up one layer.
    fn follow_islands(&mut self, layer: usize, step: &Step) {
        let mut now: Vec<Option<u32>> = vec![None; step.parts];
        if layer > 0 {
            let mut links = step.links.iter().peekable();
            for (part, now) in now.iter_mut().enumerate() {
                let (mut stands, mut group, mut rests) = (false, None, false);
                while let Some(&&(_, below)) = links.peek().filter(|l| l.0 == part) {
                    links.next();
                    rests = true;
                    match self.floating[below] {
                        None => stands = true,
                        Some(g) => {
                            group = Some(match group {
                                None => self.groups.find(g),
                                Some(old) => {
                                    let (old, g) = (self.groups.find(old), self.groups.find(g));
                                    let joined = [old, g].map(|g| self.joined[g as usize]);
                                    let root = self.groups.union(old, g);
                                    self.joined[root as usize] = match joined {
                                        [Some(a), Some(b)] => Some(a.min(b)),
                                        [a, b] => a.or(b),
                                    };
                                    root
                                }
                            });
                        }
                    }
                }
                if !rests {
                    group = Some(self.groups.push());
                    self.joined.push(None);
                }
                if let (true, Some(g)) = (stands, group) {
                    self.joined[g as usize].get_or_insert(layer);
                }
                *now = if stands { None } else { group };
            }
        }
        self.floating = now;
    }

    /// The finding a piece goes on from, or a new one.
    fn track(&mut self, layer: usize, piece: &Arc<Piece>) -> u32 {
        let gap = steps(self.options.line_width);
        let mut found: Vec<u32> = Vec::new();
        for r in &self.recent {
            for i in r.boxes.near(piece.rect, gap) {
                let (track, old) = &r.pieces[i];
                // What flares out from an island belongs to it.
                let track = self.one.find(*track);
                let kind = self.tracks[track as usize].kind;
                let fits =
                    kind == piece.kind || (kind == Kind::Island && piece.kind == Kind::Overhang);
                if fits
                    && piece.kind != Kind::Island
                    && !found.contains(&track)
                    && touch(&piece.shape, &old.shape, gap)
                {
                    found.push(track);
                }
            }
        }
        // An island first, so that it is what the whole is called.
        found.sort_by_key(|&t| (self.tracks[t as usize].kind != Kind::Island, t));
        let track = match found.first() {
            Some(&first) => first,
            None => {
                let float = (piece.kind == Kind::Island).then(|| self.floating[piece.part]);
                self.tracks
                    .push(Track::new(layer, piece.kind, float.flatten()));
                self.one.push()
            }
        };
        for &other in found.iter().skip(1) {
            self.one.union(track, other);
            let other = std::mem::replace(
                &mut self.tracks[other as usize],
                Track::new(layer, piece.kind, None),
            );
            self.tracks[track as usize].join(other);
        }
        self.tracks[track as usize].add(layer, piece);
        track
    }

    fn finish(mut self, mesh: &Mesh, slicer: &Slicer) -> Vec<Finding> {
        let line = self.options.line_width;
        let (bounds, tall) = (mesh.bounds, mesh.bounds.size()[2]);
        let mut findings = Vec::new();
        for (i, t) in self.tracks.iter().enumerate() {
            if self.one.find(i as u32) != i as u32 {
                continue;
            }
            let height = [
                slicer.bottom(t.layers[0]),
                slicer.bottom(t.layers[1] + 1).min(tall),
            ];
            let side =
                |k: usize, c: i32| (bounds.min[k] + bounds.max[k]) / 2.0 + f64::from(c) * STEP;
            let place = Bounds {
                min: [
                    side(0, t.rect.min[0]),
                    side(1, t.rect.min[1]),
                    bounds.min[2] + height[0],
                ],
                max: [
                    side(0, t.rect.max[0]),
                    side(1, t.rect.max[1]),
                    bounds.min[2] + height[1],
                ],
            };
            let width = t.width / t.area;
            let [low, high] = t.ends;
            // A ridge or a tip: narrower than a line in one layer only, or ever narrower going up or down.
            let tapers = match high.layer - low.layer {
                0 => low.layer > 0,
                _ => {
                    let tall = slicer.plane(high.layer) - slicer.plane(low.layer);
                    let change = (low.width / low.area - high.width / high.area).abs();
                    change > 2.0 * (TAPER / 2.0).to_radians().tan() * tall
                }
            };
            let severity = match t.kind {
                Kind::Island => Severity::Error,
                // Two lines side by side with nothing under either, in one layer or, all but level, in a few.
                Kind::Overhang if t.reach.max(t.steep + high.steep) > 2.0 * line => Severity::Error,
                Kind::Overhang if t.area < line * line => continue,
                Kind::Bridge if t.span > 2.0 * self.options.bridge => Severity::Error,
                Kind::Bridge if t.span > self.options.bridge => Severity::Warning,
                Kind::Bridge if t.span <= 2.0 * line => continue,
                Kind::Bridge => Severity::Note,
                // The tip of a point is no wall.
                Kind::Thin if place.size().iter().all(|&s| s < 2.0 * line) => continue,
                Kind::Thin if tapers => Severity::Note,
                Kind::Thin if width < line / 2.0 => Severity::Error,
                _ => Severity::Warning,
            };
            let mut f = Finding::new(t.kind, severity, place, bounds.min[2]);
            f.height = height;
            f.area = Some(if t.kind == Kind::Thin {
                t.largest
            } else {
                t.area
            });
            match t.kind {
                Kind::Overhang => (f.reach, f.angle) = (Some(t.reach), Some(t.angle)),
                Kind::Bridge => f.span = Some(t.span),
                Kind::Thin => f.width = Some(width),
                _ => {
                    let group = t.float.map(|g| self.groups.find(g));
                    f.joins_at = group
                        .and_then(|g| self.joined[g as usize])
                        .map(|l| slicer.bottom(l));
                }
            }
            findings.push(f);
        }
        if slicer.layers == 0 {
            let mut f = Finding::new(Kind::Thin, Severity::Error, bounds, bounds.min[2]);
            f.width = Some(tall);
            findings.push(f);
        }
        findings
    }
}

/// What a finding is in one layer.
#[derive(Clone, Copy)]
struct Slice {
    layer: usize,
    area: f64,
    /// Width times area.
    width: f64,
    steep: f64,
}

impl Slice {
    fn new(layer: usize) -> Slice {
        Slice {
            layer,
            area: 0.0,
            width: 0.0,
            steep: 0.0,
        }
    }
    fn join(&mut self, other: Slice) {
        self.area += other.area;
        self.width += other.width;
        self.steep = self.steep.max(other.steep);
    }
}

impl Track {
    fn new(layer: usize, kind: Kind, float: Option<u32>) -> Track {
        Track {
            kind,
            layers: [layer; 2],
            rect: Rect::EMPTY,
            area: 0.0,
            reach: 0.0,
            angle: 0.0,
            span: 0.0,
            width: 0.0,
            ends: [Slice::new(layer); 2],
            largest: 0.0,
            steep: 0.0,
            float,
        }
    }

    fn add(&mut self, layer: usize, piece: &Piece) {
        self.layers[1] = layer;
        self.widen(&piece.rect);
        self.area += piece.area;
        self.reach = self.reach.max(piece.reach);
        if piece.kind == Kind::Overhang {
            self.angle = self.angle.max(piece.reach.atan2(piece.rise).to_degrees());
        }
        self.span = self.span.max(piece.span);
        self.width += piece.width * piece.area;
        if self.ends[1].layer != layer {
            self.steep += self.ends[1].steep;
            self.ends[1] = Slice::new(layer);
        }
        let mut slice = Slice::new(layer);
        (slice.area, slice.width) = (piece.area, piece.width * piece.area);
        if piece.reach > CEILING * piece.rise {
            slice.steep = piece.reach;
        }
        for end in &mut self.ends {
            if end.layer == layer {
                end.join(slice);
            }
        }
        self.largest = self.largest.max(self.ends[1].area);
    }

    fn join(&mut self, other: Track) {
        self.layers = [
            self.layers[0].min(other.layers[0]),
            self.layers[1].max(other.layers[1]),
        ];
        self.widen(&other.rect);
        self.area += other.area;
        self.reach = self.reach.max(other.reach);
        self.angle = self.angle.max(other.angle);
        self.span = self.span.max(other.span);
        self.width += other.width;
        self.steep = self.steep.max(other.steep);
        for (k, theirs) in other.ends.into_iter().enumerate() {
            let ours = &mut self.ends[k];
            if ours.layer == theirs.layer {
                ours.join(theirs);
            } else if (theirs.layer < ours.layer) == (k == 0) {
                *ours = theirs;
            }
        }
        self.largest = self.largest.max(other.largest).max(self.ends[1].area);
    }

    fn widen(&mut self, by: &Rect) {
        for k in 0..2 {
            self.rect.min[k] = self.rect.min[k].min(by.min[k]);
            self.rect.max[k] = self.rect.max[k].max(by.max[k]);
        }
    }
}

/// Whether two shapes come within `gap` of each other.
fn touch(a: &Shape, b: &Shape, gap: i32) -> bool {
    let near = f64::from(gap) * f64::from(gap);
    let reaches = |a: &Shape, b: &Shape| {
        a.iter().flatten().any(|p| {
            let p = exact(*p);
            b.iter()
                .flat_map(|l| sides(l))
                .any(|s| from_side(p, s) <= near)
        }) || holds(b, inside(a))
    };
    reaches(a, b) || reaches(b, a)
}
