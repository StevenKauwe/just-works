use std::{
    f64::consts::{FRAC_PI_2, PI},
    ops::Range,
};

use crate::{
    Brushstroke, Error, StrokeWidth, check_number, check_points, check_width,
    color::weights,
    expand::{Names, stroke_limit},
    region::Polygon,
    schema::{Clump, Color, Edge, FieldSource, Fill, Generator, Outline, Scatter, Stream},
};

const MAX_CELLS: u128 = 4_000_000;

impl Stream {
    pub fn expand(
        &self,
        names: &mut Names<'_>,
        path: &str,
        remaining: usize,
        out: &mut Vec<Brushstroke>,
    ) -> Result<(), Error> {
        check_points(&self.path, 2, &format!("{path}.path"))?;
        check_width(self.width, &format!("{path}.width"))?;
        if !(1..=512).contains(&self.count) {
            return Err(Error::at(
                &format!("{path}.count"),
                "expected 1 to 512 touches",
            ));
        }
        if !(self.length > 0. && self.length <= 1200.) {
            return Err(Error::at(
                &format!("{path}.length"),
                "length must be greater than 0 and at most 1200 px",
            ));
        }
        if self.fade.is_some_and(|fade| fade < 0. || !fade.is_finite()) {
            return Err(Error::at(
                &format!("{path}.fade"),
                "expected a finite nonnegative distance",
            ));
        }
        if self.count > remaining {
            return Err(stroke_limit(path));
        }
        let brush = names.brush(self.brush.as_deref(), &self.fields, self.fields.bend, path)?;
        let color = names.colors.color(&self.color, &format!("{path}.color"))?;
        let alt = self
            .alt
            .as_ref()
            .map(|c| names.colors.color(c, &format!("{path}.alt")))
            .transpose()?
            .unwrap_or(color);
        let clip = self
            .clip
            .as_ref()
            .map(|r| names.region(r, &format!("{path}.clip")))
            .transpose()?;
        let start = out.len();
        out.extend((0..self.count).map(|k| Brushstroke {
            seed: h(self.seed, k as i64, 0, 0),
            path: Vec::new(),
            width: StrokeWidth::Even(self.width),
            color,
            alt,
            carry: None,
            brush,
            clip: clip.clone(),
        }));
        self.slide(&mut out[start..], self.phase, f64::from(brush.opacity));
        Ok(())
    }

    pub fn slide(&self, strokes: &mut [Brushstroke], phase: f64, opacity: f64) {
        let mut lengths = Vec::with_capacity(self.path.len());
        let mut total = 0.;
        lengths.push(total);
        for pair in self.path.windows(2) {
            let [x, y] = pair[0].map(f64::from);
            total += (f64::from(pair[1][0]) - x).hypot(f64::from(pair[1][1]) - y);
            lengths.push(total);
        }
        let at = |s: f64| {
            let i = lengths.partition_point(|&end| end < s);
            if i == 0 {
                return self.path[0];
            }
            if s >= total {
                return self.path[self.path.len() - 1];
            }
            if lengths[i] == lengths[i - 1] {
                return self.path[i];
            }
            let u = (s - lengths[i - 1]) / (lengths[i] - lengths[i - 1]);
            std::array::from_fn(|j| {
                let a = f64::from(self.path[i - 1][j]);
                (a + (f64::from(self.path[i][j]) - a) * u) as f32
            })
        };
        let phase = phase - phase.floor();
        let steps = ((self.length * 0.5).ceil() as usize).max(1);
        let fade = self.fade.unwrap_or(self.length);
        for (k, stroke) in strokes.iter_mut().enumerate() {
            let u = k as f64 / self.count as f64 + phase;
            let centre = (u - u.floor()) * total;
            let start = (centre - self.length * 0.5).max(0.);
            let end = (centre + self.length * 0.5).min(total);
            stroke.path = (0..=steps)
                .map(|i| at(start + (end - start) * (i as f64 / steps as f64)))
                .collect();
            let x = if fade == 0. {
                1.
            } else {
                (centre.min(total - centre) / fade).clamp(0., 1.)
            };
            stroke.brush.opacity = (opacity * (x * x * (3. - 2. * x))) as f32;
        }
    }
}

// The engine's h32 finalizer. All products in h are modulo 2^32; signed cell
// coordinates contribute their low 32 bits. Each channel has its own final mix.
fn h32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

fn h(seed: u32, i: i64, j: i64, k: u32) -> u32 {
    let along = h32(seed ^ (i as u32).wrapping_mul(0x9E37_79B1));
    let across = h32(along ^ (j as u32).wrapping_mul(0x85EB_CA6B));
    h32(across ^ k.wrapping_mul(0xC2B2_AE35))
}

struct OutlineEdge {
    start: [f64; 2],
    delta: [f64; 2],
    length_squared: f64,
    doubled_axis: [f64; 2],
}

impl OutlineEdge {
    fn new(a: [f32; 2], b: [f32; 2]) -> Option<Self> {
        let start = a.map(f64::from);
        let dx = f64::from(b[0]) - start[0];
        let dy = f64::from(b[1]) - start[1];
        let length_squared = dx * dx + dy * dy;
        // A repeated vertex has no edge direction.
        (length_squared > 0.).then(|| Self {
            start,
            delta: [dx, dy],
            length_squared,
            doubled_axis: [
                (dx * dx - dy * dy) / length_squared,
                2. * dx * dy / length_squared,
            ],
        })
    }

    fn distance_squared(&self, [x, y]: [f64; 2]) -> f64 {
        let (x, y) = (x - self.start[0], y - self.start[1]);
        let [dx, dy] = self.delta;
        let t = ((x * dx + y * dy) / self.length_squared).clamp(0., 1.);
        (x - t * dx).powi(2) + (y - t * dy).powi(2)
    }
}

enum Direction {
    Fixed(f64),
    Flow {
        base: f64,
        anchors: Vec<([f64; 2], [f64; 2])>,
    },
    Around {
        center: [f64; 2],
        squash: f64,
    },
    Radial {
        center: [f64; 2],
        squash: f64,
    },
    Outline {
        edges: Vec<OutlineEdge>,
        offset: f64,
    },
}

impl Direction {
    fn new(g: &Generator, points: &[[f32; 2]], path: &str) -> Result<Self, Error> {
        if let Some(field) = &g.field {
            let path = format!("{path}.field");
            if g.angle.is_some() || g.flow.is_some() {
                return Err(Error::at(&path, "field excludes angle and flow"));
            }
            check_number(
                field.squash,
                field.squash > 0.,
                &format!("{path}.squash"),
                "squash must be finite and positive",
            )?;
            let squash = f64::from(field.squash);
            let center = |p: [f32; 2], key: &str| {
                if p.iter().all(|v| v.is_finite()) {
                    Ok(p.map(f64::from))
                } else {
                    Err(Error::at(
                        &format!("{path}.{key}"),
                        "expected a finite centre point",
                    ))
                }
            };
            return Ok(match field.source {
                FieldSource::Around(p) => Self::Around {
                    center: center(p, "around")?,
                    squash,
                },
                FieldSource::Radial(p) => Self::Radial {
                    center: center(p, "radial")?,
                    squash,
                },
                FieldSource::Outline(mode) => Self::Outline {
                    edges: points
                        .iter()
                        .zip(points.iter().cycle().skip(1))
                        .filter_map(|(&a, &b)| OutlineEdge::new(a, b))
                        .collect(),
                    offset: if mode == Outline::Across {
                        FRAC_PI_2
                    } else {
                        0.
                    },
                },
            });
        }
        if let Some(flow) = &g.flow {
            if g.angle.is_some() || flow.is_empty() {
                return Err(Error::at(
                    &format!("{path}.flow"),
                    "flow needs anchors and excludes angle",
                ));
            }
            let mut anchors = Vec::with_capacity(flow.len());
            let mut sum = [0.; 2];
            for (i, &[x, y, angle]) in flow.iter().enumerate() {
                if ![x, y, angle].iter().all(|v| v.is_finite()) {
                    return Err(Error::at(
                        &format!("{path}.flow[{i}]"),
                        "expected a finite anchor",
                    ));
                }
                let (sin, cos) = (2. * f64::from(angle).rem_euclid(180.).to_radians()).sin_cos();
                anchors.push(([f64::from(x), f64::from(y)], [cos, sin]));
                sum[0] += cos;
                sum[1] += sin;
            }
            Ok(Self::Flow {
                base: sum[1].atan2(sum[0]) * 0.5,
                anchors,
            })
        } else {
            let angle = g.angle.unwrap_or(0.);
            check_number(
                angle,
                true,
                &format!("{path}.angle"),
                "angle must be finite",
            )?;
            Ok(Self::Fixed(f64::from(angle).rem_euclid(360.).to_radians()))
        }
    }

    fn base(&self) -> f64 {
        match self {
            Self::Fixed(base) | Self::Flow { base, .. } => *base,
            _ => 0.,
        }
    }

    fn at(&self, p @ [x, y]: [f64; 2]) -> f64 {
        match self {
            Self::Fixed(angle) => *angle,
            Self::Flow { anchors, .. } => {
                let mut sum = [0.; 2];
                let mut coincident = [0.; 2];
                let mut on_anchor = false;
                for &([ax, ay], [cos, sin]) in anchors {
                    let d2 = (x - ax).powi(2) + (y - ay).powi(2);
                    if d2 == 0. {
                        on_anchor = true;
                        coincident[0] += cos;
                        coincident[1] += sin;
                    } else {
                        sum[0] += cos / d2;
                        sum[1] += sin / d2;
                    }
                }
                let [cos, sin] = if on_anchor { coincident } else { sum };
                sin.atan2(cos) * 0.5
            }
            Self::Around { center, .. } | Self::Radial { center, .. } if p == *center => 0.,
            Self::Around {
                center: [cx, cy],
                squash,
            } => (squash * (x - cx)).atan2(-(y - cy) / squash),
            Self::Radial {
                center: [cx, cy],
                squash,
            } => ((y - cy) / squash.powi(2)).atan2(x - cx),
            Self::Outline { edges, offset } => {
                let mut sum = [0.; 2];
                for edge in edges {
                    let weight = 1. / (edge.distance_squared(p) + 1.);
                    sum[0] += weight * edge.doubled_axis[0];
                    sum[1] += weight * edge.doubled_axis[1];
                }
                sum[1].atan2(sum[0]) * 0.5 + offset
            }
        }
    }

    fn trace(
        &self,
        center: [f64; 2],
        length: f64,
        width: f32,
        jitter: f64,
        wobble: f64,
    ) -> Vec<[f32; 2]> {
        let half = length * 0.5;
        let n = (half / f64::from(width)).ceil().clamp(1., 4.) as usize;
        let step = half / n as f64;
        let axis = |p| {
            let (sin, cos) = (self.at(p) + jitter).sin_cos();
            [cos, sin]
        };
        let offset = |[x, y]: [f64; 2], [dx, dy]: [f64; 2], w: f64| {
            [(x - dy * w) as f32, (y + dx * w) as f32]
        };
        let center_axis = axis(center);
        let mut points = vec![[0.; 2]; 2 * n + 1];
        points[n] = offset(center, center_axis, wobble);
        for sign in [-1., 1.] {
            let mut p = center;
            let mut advance = center_axis.map(|v| sign * v);
            let mut heading = advance;
            for k in 1..=n {
                let index = if sign < 0. { n - k } else { n + k };
                let midpoint = [
                    p[0] + 0.5 * step * heading[0],
                    p[1] + 0.5 * step * heading[1],
                ];
                // Orient both RK2 samples against the preceding full step.
                advance = aligned(axis(midpoint), advance);
                p = [p[0] + step * advance[0], p[1] + step * advance[1]];
                points[index] = p.map(|v| v as f32);
                if k < n {
                    heading = aligned(axis(p), advance);
                    if wobble != 0. {
                        let t = index as f64 / (2 * n) as f64;
                        // Both halves use the normal in drawing order. Integrate from the unshifted p.
                        points[index] = offset(p, heading, sign * wobble * (PI * t).sin());
                    }
                }
            }
        }
        points
    }
}

fn aligned(axis: [f64; 2], previous: [f64; 2]) -> [f64; 2] {
    if axis[0] * previous[0] + axis[1] * previous[1] < 0. {
        axis.map(|v| -v)
    } else {
        axis
    }
}

struct WeightedColors(Vec<(f64, [f32; 3])>);

impl WeightedColors {
    fn new(entries: &[(Color, f64)], names: &mut Names<'_>, path: &str) -> Result<Self, Error> {
        let (scale, _) = weights(entries, path)?;
        let mut end = 0.;
        let mut colors = Vec::with_capacity(entries.len());
        for (i, (color, weight)) in entries.iter().enumerate() {
            end += weight / scale;
            colors.push((end, names.colors.color(color, &format!("{path}[{i}][0]"))?));
        }
        Ok(Self(colors))
    }

    fn pick(&self, unit: f64) -> [f32; 3] {
        let (last, preceding) = self.0.split_last().expect("validated nonempty colors");
        let pick = unit * last.0;
        self.0[preceding.partition_point(|(end, _)| *end <= pick)].1
    }
}

struct Place {
    at: [f64; 2],
    colors: WeightedColors,
    end: f64,
}

// |p-a|² - |p-b|², factored so a shared axis cancels even very far from the places.
fn distance_difference([x, y]: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[0] - a[0]) * ((x - a[0]) + (x - b[0])) + (b[1] - a[1]) * ((y - a[1]) + (y - b[1]))
}

fn place_weights(places: &mut [Place], center: [f64; 2], reach_squared: f64) -> f64 {
    let mut nearest = places[0].at;
    for place in &places[1..] {
        if distance_difference(center, place.at, nearest) < 0. {
            nearest = place.at;
        }
    }
    let mut total = 0.;
    for place in places {
        let delta = distance_difference(center, place.at, nearest).max(0.);
        total += (-delta / reach_squared).exp();
        place.end = total;
    }
    total
}

enum GeneratorColors {
    Fixed(WeightedColors),
    ByPlace {
        reach_squared: f64,
        places: Vec<Place>,
    },
}

impl GeneratorColors {
    fn new(g: &Generator, names: &mut Names<'_>, path: &str) -> Result<Self, Error> {
        match (&g.color, &g.colors, &g.colors_by) {
            (Some(c), None, None) => Ok(Self::Fixed(WeightedColors(vec![(
                1.,
                names.colors.color(c, &format!("{path}.color"))?,
            )]))),
            (None, Some(entries), None) => Ok(Self::Fixed(WeightedColors::new(
                entries,
                names,
                &format!("{path}.colors"),
            )?)),
            (None, None, Some(plan)) => {
                let path = format!("{path}.colors_by");
                check_number(
                    plan.reach,
                    plan.reach > 0.,
                    &format!("{path}.reach"),
                    "reach must be finite and positive",
                )?;
                if plan.places.is_empty() {
                    return Err(Error::at(
                        &format!("{path}.places"),
                        "expected at least one place",
                    ));
                }
                let mut places = Vec::with_capacity(plan.places.len());
                for (i, place) in plan.places.iter().enumerate() {
                    let path = format!("{path}.places[{i}]");
                    if !place.at.iter().all(|v| v.is_finite()) {
                        return Err(Error::at(
                            &format!("{path}.at"),
                            "coordinates must be finite",
                        ));
                    }
                    let colors =
                        WeightedColors::new(&place.colors, names, &format!("{path}.colors"))?;
                    places.push(Place {
                        at: place.at.map(f64::from),
                        colors,
                        end: 0.,
                    });
                }
                Ok(Self::ByPlace {
                    reach_squared: f64::from(plan.reach).powi(2),
                    places,
                })
            }
            _ => Err(Error::at(
                &format!("{path}.colors"),
                "supply exactly one of color, colors and colors_by",
            )),
        }
    }

    fn pick(&mut self, center: [f64; 2], unit: f64) -> [f32; 3] {
        match self {
            Self::Fixed(colors) => colors.pick(unit),
            Self::ByPlace {
                reach_squared,
                places,
            } => {
                let total = place_weights(places, center, *reach_squared);
                let pick = unit * total;
                let i = places.partition_point(|p| p.end <= pick);
                let start = if i == 0 { 0. } else { places[i - 1].end };
                // Each place occupies one interval in the concatenated colour list.
                // Reuse the same pick at its relative position within that interval.
                places[i]
                    .colors
                    .pick((pick - start) / (places[i].end - start))
            }
        }
    }
}

fn indices(min: f64, max: f64, step: f64, offset: f64, path: &str) -> Result<Range<i64>, Error> {
    let start = (min / step - offset).floor();
    let end = (max / step - offset).ceil();
    if start < i64::MIN as f64 || end >= -(i64::MIN as f64) {
        return Err(Error::at(path, "cell indices exceed the integer range"));
    }
    Ok(start as i64..end as i64)
}

fn count(range: &Range<i64>) -> u128 {
    (i128::from(range.end) - i128::from(range.start)) as u128
}

fn cell_ranges(
    polygon: &Polygon,
    margin: f64,
    (sin, cos): (f64, f64),
    step: [f64; 2],
    odd_shift: f64,
    path: &str,
) -> Result<(Range<i64>, [Range<i64>; 2]), Error> {
    // Project the four corners, keeping the lattice fixed at the canvas origin.
    // A lost edge or scatter can keep a centre outside the polygon wherever feather has coverage.
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for x in [
        f64::from(polygon.min[0]) - margin,
        f64::from(polygon.max[0]) + margin,
    ] {
        for y in [
            f64::from(polygon.min[1]) - margin,
            f64::from(polygon.max[1]) + margin,
        ] {
            let projected = [x * cos + y * sin, -x * sin + y * cos];
            for k in 0..2 {
                min[k] = min[k].min(projected[k]);
                max[k] = max[k].max(projected[k]);
            }
        }
    }
    let rows = indices(min[1], max[1], step[1], 0., path)?;
    let first = indices(min[0], max[0], step[0], 0., path)?;
    let second = indices(min[0], max[0], step[0], odd_shift, path)?;
    let height = count(&rows);
    let even_rows = height / 2 + u128::from(height % 2 == 1 && rows.start % 2 == 0);
    let cells = even_rows * count(&first) + (height - even_rows) * count(&second);
    if cells > MAX_CELLS {
        return Err(Error::at(path, "generator exceeds 4000000 cells examined"));
    }
    Ok((rows, [first, second]))
}

fn between([low, high]: [f32; 2], fraction: f64) -> f64 {
    f64::from(low) + (f64::from(high) - f64::from(low)) * fraction
}

// Quantiles of c at 0.05, 0.10, ..., 0.95 from 12,582,912 offline samples.
// For each seed (1, 37, 2026, 0x12345678) and size (17.5, 60, 128 px), sample
// [128*(i+unit(1)), 128*(j+unit(2))] for -512 <= i,j < 512, with unit(k) = (h(0,i,j,k) >> 8) / 16777216.
// Sort the pooled samples, interpolate at rank p*(N-1), and round to six decimals.
// The measured median was 0.499908273774. Use 0.5 by symmetry.
const CLUMP_QUANTILES: [f64; 19] = [
    0.224386, 0.275352, 0.313552, 0.345924, 0.375055, // 0.05 to 0.25
    0.402042, 0.427554, 0.452097, 0.476110, 0.500000, // 0.30 to 0.50
    0.523672, 0.547732, 0.572324, 0.597853, 0.624808, // 0.55 to 0.75
    0.653873, 0.686346, 0.724490, 0.775477, // 0.80 to 0.95
];

fn clump_quantile(p: f64) -> f64 {
    let index = (20. * p - 1.).clamp(0., (CLUMP_QUANTILES.len() - 1) as f64);
    let low = CLUMP_QUANTILES[index.floor() as usize];
    let high = CLUMP_QUANTILES[index.ceil() as usize];
    low + (high - low) * index.fract()
}

impl Clump {
    fn multiplier(&self, seed: u32, center: [f64; 2]) -> f64 {
        fn smooth(t: f64) -> f64 {
            t * t * (3. - 2. * t)
        }
        let octave = |size: f64, channel| {
            let [(i, fx), (j, fy)] = center.map(|p| {
                let g = p / size;
                let base = g.floor();
                // The hash uses only the low 32 bits, even when a tiny size puts the lattice index beyond i64.
                ((base % 4_294_967_296.) as i64, smooth(g - base))
            });
            let value = |i, j| f64::from(h(seed ^ 0x6C75_6D70, i, j, channel) >> 8) / 16_777_216.;
            let lerp = |a, b, t| a + (b - a) * t;
            let top = lerp(value(i, j), value(i + 1, j), fx);
            let bottom = lerp(value(i, j + 1), value(i + 1, j + 1), fx);
            lerp(top, bottom, fy)
        };
        let size = f64::from(self.size);
        let c = (octave(size, 21) + 0.35 * octave(size / 2.1, 22)) / 1.35;
        let t = match self.coverage {
            None | Some(0.5) => (c - 0.42) / (0.58 - 0.42),
            Some(p) => {
                let q = clump_quantile(1. - f64::from(p));
                let (lo, hi) = (q - 0.08, q + 0.08);
                (c - lo) / (hi - lo)
            }
        };
        let amount = f64::from(self.amount);
        1. - amount + amount * smooth(t.clamp(0., 1.))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Layout<'a> {
    Fill(&'a Fill),
    Scatter(&'a Scatter),
}

impl Layout<'_> {
    pub fn expand(
        self,
        names: &mut Names<'_>,
        path: &str,
        remaining: usize,
        out: &mut Vec<Brushstroke>,
    ) -> Result<(), Error> {
        let width_jitter_path = format!("{path}.width_jitter");
        let (g, brush, step, stagger) = match self {
            Self::Fill(f) => {
                check_width(f.width, &format!("{path}.width"))?;
                check_number(
                    f.width_jitter,
                    (0.0..=0.9).contains(&f.width_jitter),
                    &width_jitter_path,
                    "width_jitter must be 0 to 0.9",
                )?;
                let length = f.length.unwrap_or(4. * f.width);
                let spacing = f.spacing.unwrap_or(0.75 * f.width);
                check_number(
                    length,
                    length > 0.,
                    &format!("{path}.length"),
                    "length must be positive",
                )?;
                check_number(
                    spacing,
                    spacing > 0.,
                    &format!("{path}.spacing"),
                    "spacing must be positive",
                )?;
                check_number(
                    f.length_jitter,
                    (0.0..=1.0).contains(&f.length_jitter),
                    &format!("{path}.length_jitter"),
                    "length_jitter must be 0 to 1",
                )?;
                check_number(
                    f.wobble,
                    f.wobble >= 0.,
                    &format!("{path}.wobble"),
                    "wobble must be nonnegative",
                )?;
                let brush =
                    names.brush(f.generator.brush.as_deref(), &f.fields, f.fields.bend, path)?;
                (
                    &f.generator,
                    brush,
                    [f64::from(length), f64::from(spacing)],
                    true,
                )
            }
            Self::Scatter(s) => {
                check_number(
                    s.spacing,
                    s.spacing > 0.,
                    &format!("{path}.spacing"),
                    "spacing must be positive",
                )?;
                for &w in &s.size {
                    check_width(w, &format!("{path}.size"))?;
                }
                if s.size[0] > s.size[1] {
                    return Err(Error::at(&format!("{path}.size"), "expected [min, max]"));
                }
                if !(s.aspect[0] > 0. && s.aspect[0] <= s.aspect[1] && s.aspect[1].is_finite()) {
                    return Err(Error::at(
                        &format!("{path}.aspect"),
                        "expected a positive [min, max]",
                    ));
                }
                if let Some([lo, hi]) = s.fields.bend
                    && !(-2. <= lo && lo <= hi && hi <= 2.)
                {
                    return Err(Error::at(
                        &format!("{path}.bend"),
                        "expected [min, max] within -2 to 2",
                    ));
                }
                check_number(
                    s.density,
                    (0.0..=1.0).contains(&s.density),
                    &format!("{path}.density"),
                    "density must be 0 to 1",
                )?;
                if let Some(clump) = &s.clump {
                    check_number(
                        clump.size,
                        clump.size > 0.,
                        &format!("{path}.clump.size"),
                        "clump size must be positive",
                    )?;
                    check_number(
                        clump.amount,
                        (0.0..=1.0).contains(&clump.amount),
                        &format!("{path}.clump.amount"),
                        "clump amount must be 0 to 1",
                    )?;
                    if let Some(p) = clump.coverage {
                        check_number(
                            p,
                            (0.05..=0.95).contains(&p),
                            &format!("{path}.clump.coverage"),
                            "clump coverage must be 0.05 to 0.95",
                        )?;
                    }
                }
                check_number(
                    s.size_bias,
                    s.size_bias > 0. && s.size_bias <= 10.,
                    &format!("{path}.size_bias"),
                    "size_bias must be positive and at most 10",
                )?;
                let brush = names.brush(s.generator.brush.as_deref(), &s.fields, None, path)?;
                (&s.generator, brush, [f64::from(s.spacing); 2], false)
            }
        };
        let region = names.region(&g.region, &format!("{path}.region"))?;
        let polygon = Polygon::new(&region);
        let kept_edge = matches!(self, Self::Fill(f) if f.edge == Edge::Kept);
        let clip = g.clip.unwrap_or(kept_edge).then_some(&region);
        let mut colors = GeneratorColors::new(g, names, path)?;
        let alt = g
            .alt
            .as_ref()
            .map(|c| names.colors.color(c, &format!("{path}.alt")))
            .transpose()?;
        let direction = Direction::new(g, &region.outline(), path)?;
        check_number(
            g.angle_jitter,
            g.angle_jitter >= 0.,
            &format!("{path}.angle_jitter"),
            "angle_jitter must be nonnegative",
        )?;
        let angle_jitter = f64::from(g.angle_jitter).to_radians();

        let (sin, cos) = if stagger {
            direction.base().sin_cos()
        } else {
            (0., 1.)
        };
        let margin = if kept_edge {
            0.
        } else {
            f64::from(region.feather)
        };
        let odd_shift = if stagger { 0.5 } else { 0. };
        let (rows, columns) = cell_ranges(&polygon, margin, (sin, cos), step, odd_shift, path)?;
        if columns.iter().all(Range::is_empty)
            || matches!(self, Self::Scatter(s) if s.density == 0.)
        {
            return Ok(());
        }
        let jitter = if stagger { [0.25, 0.15] } else { [0.5, 0.5] };
        let mut kept = Vec::new();
        for j in rows {
            let odd = j % 2 != 0;
            let row_offset = if odd { odd_shift } else { 0. };
            for i in columns[usize::from(odd)].clone() {
                let unit = |k| f64::from(h(g.seed, i, j, k) >> 8) / 16_777_216.;
                let signed = |k| 2. * unit(k) - 1.;
                let u = (i as f64 + 0.5 + row_offset + signed(1) * jitter[0]) * step[0];
                let v = (j as f64 + 0.5 + signed(2) * jitter[1]) * step[1];
                let center = [u * cos - v * sin, u * sin + v * cos];
                let coverage = polygon.coverage(center.map(|v| v as f32));
                match self {
                    Self::Fill(_) if !kept_edge => {
                        let keep = unit(31) < f64::from(coverage);
                        if !keep {
                            continue;
                        }
                    }
                    Self::Fill(_) if coverage < 0.5 => continue,
                    Self::Scatter(s) => {
                        let mut probability = f64::from(s.density) * f64::from(coverage);
                        if let Some(clump) = &s.clump
                            && clump.amount > 0.
                        {
                            probability *= clump.multiplier(g.seed, center);
                        }
                        if unit(8) >= probability {
                            continue;
                        }
                    }
                    _ => {}
                }
                if kept.len() == remaining {
                    return Err(stroke_limit(path));
                }
                let jitter_angle = signed(3) * angle_jitter;
                let mut brush = brush;
                let (width, length, wobble) = match self {
                    Self::Fill(f) => {
                        let mut width = f.width;
                        if f.width_jitter != 0. {
                            width = (f64::from(width)
                                * (1. + signed(30) * f64::from(f.width_jitter)))
                                as f32;
                            check_width(width, &width_jitter_path)?;
                        }
                        (
                            width,
                            step[0] * (1. + signed(4) * f64::from(f.length_jitter)),
                            Some(signed(5) * f64::from(f.wobble)),
                        )
                    }
                    Self::Scatter(s) => {
                        let u = unit(4);
                        let fraction = if s.size_bias == 1. {
                            u
                        } else {
                            u.powf(f64::from(s.size_bias))
                        };
                        let width = between(s.size, fraction) as f32;
                        if let Some(range) = s.fields.bend {
                            brush.bend = between(range, unit(6)) as f32;
                        }
                        (width, f64::from(width) * between(s.aspect, unit(5)), None)
                    }
                };
                let points = if g.follow {
                    direction.trace(center, length, width, jitter_angle, wobble.unwrap_or(0.))
                } else {
                    let (dy, dx) = (direction.at(center) + jitter_angle).sin_cos();
                    let point = |along: f64, across: f64| {
                        [
                            (center[0] + dx * along - dy * across) as f32,
                            (center[1] + dy * along + dx * across) as f32,
                        ]
                    };
                    let mut points = Vec::with_capacity(if stagger { 3 } else { 2 });
                    points.push(point(-length * 0.5, 0.));
                    if let Some(offset) = wobble {
                        points.push(point(0., offset));
                    }
                    points.push(point(length * 0.5, 0.));
                    points
                };
                if !points.iter().flatten().all(|v| v.is_finite()) {
                    return Err(Error::at(
                        path,
                        "generated path exceeds finite canvas coordinates",
                    ));
                }
                let color = colors.pick(center, unit(7));
                let stroke = Brushstroke {
                    seed: h(g.seed, i, j, 0),
                    path: points,
                    width: StrokeWidth::Even(width),
                    color,
                    alt: alt.unwrap_or(color),
                    carry: None,
                    brush,
                    clip: clip.cloned(),
                };
                kept.push(((h(g.seed, i, j, 99), i, j), stroke));
            }
        }
        kept.sort_unstable_by_key(|(order, _)| *order);
        out.extend(kept.into_iter().map(|(_, stroke)| stroke));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collinear_place_weights_depend_only_on_height() {
        let heights = [-30., 4., 39.];
        let mut places = heights.map(|y| Place {
            at: [13., y],
            colors: WeightedColors(vec![(1., [0.; 3])]),
            end: 0.,
        });
        for y in [-100., -30., -13., 4., 21.5, 100.] {
            let vertical = heights.map(|at| (-((y - at) / 30_f64).powi(2)).exp());
            let expected = vertical.map(|w| w / vertical.iter().sum::<f64>());
            let mut weights_at = |x| {
                let total = place_weights(&mut places, [x, y], 30_f64.powi(2));
                let mut start = 0.;
                places.each_ref().map(|p| {
                    let weight = (p.end - start) / total;
                    start = p.end;
                    weight
                })
            };
            let on_line = weights_at(13.);
            for (a, b) in on_line.into_iter().zip(expected) {
                assert!((a - b).abs() <= 1e-12);
            }
            for x in [-487., 1e30] {
                for (a, b) in weights_at(x).into_iter().zip(on_line) {
                    assert!(
                        (a - b).abs() <= 1e-12,
                        "at y={y}: weight {a} at x={x}, {b} on the line"
                    );
                }
            }
        }
    }
}
