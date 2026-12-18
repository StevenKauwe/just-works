//! `lint`: where a program breaks a principle in docs/principles.md. It lays the program on the CPU exactly as
//! `render` does and reads the engine's own paint state (which paint is open, its colour, its thickness) before and
//! after each stroke. It writes nothing and changes nothing about how a program renders.

use std::collections::HashMap;

use serde::Serialize;

use crate::{
    Brushstroke, Error, Program, Region, StrokeWidth,
    color::{lab, lightness},
    expand::Resolved,
    figure::Regions,
    region::{Mask, Polygon},
    render::canvas,
};

const PAGE: &str = "docs/principles.md";

/// A light laid wet is this many L* lighter than the open paint under it (Milkmaid: 71 into 33 landed 55; a light at
/// wet 0.35 into an open half-tone about 15 L* darker softens and holds).
const DISSOLVE_GAP: f32 = 20.;
/// Paint counts as open from this openness on.
const OPEN: f32 = 0.5;
/// A stroke is flagged when at least this share of its footprint lies on such paint.
const SHARE: f32 = 1. / 3.;
/// Strokes laid wetter than this are blends meant to mix; the rule is for lights meant to hold (Milkmaid: 0.25).
const HOLD_WET: f32 = 0.4;
/// ... and its light lands at least this many L* below its own colour there.
const LOSS: f32 = 5.;
/// A dissolved light still shows when the finished painting there is within this many L* of how it landed.
const SHOWS: f32 = 3.;
/// A carried colour stepping more than this (CIE76 ΔE) from one piece to the next prints a rung on a broad stroke
/// (probe: rungs plain at 7.8, faint at 3.3, none at 1.6 on a 30 px flat; none at 4.6 on the Loue's 5-10 px posts).
const CARRY_STEP: f32 = 3.;
/// Narrower strokes than this show no rungs.
const CARRY_WIDTH: f32 = 12.;
/// Lights less than this much thicker than the darks are not thick in the light. The thickness probe found six of
/// the eight paintings evenly thick (0.77-1.10) and the plain-at-1:1 difference at about 3x with body 0.6 or more.
const LIGHT_OVER_DARK: f32 = 1.5;
/// A focus less than this much thicker than the rest is not thick at the focus (the same probe).
const FOCUS_OVER_REST: f32 = 1.5;
/// Below this `canvas.body` a difference in thickness barely shows in the relief (the same probe: 4x at body 0.3).
const VISIBLE_BODY: f32 = 0.6;

/// Where to judge the thickness at the focal point: a region of the program, or a box `[x0, y0, x1, y1]`.
#[derive(Clone, Debug)]
pub enum Focus {
    Region(String),
    Box([f32; 4]),
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    /// The rule's short id, such as `light-into-open-dark`.
    pub rule: &'static str,
    /// The principle it breaks: `docs/principles.md#<section>`.
    pub principle: String,
    /// The item (`passes[3].items[12]`), or `program` for a rule about the whole painting.
    pub at: String,
    /// Strokes of the item that break it (0 for a whole-painting rule).
    pub strokes: usize,
    /// A canvas position where it happens.
    pub near: [f32; 2],
    /// What it saw.
    pub message: String,
    /// The fix the principle suggests.
    pub fix: &'static str,
    /// What that fix can cost: every finding is advice, to be checked at 1:1 before and after.
    pub risk: &'static str,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Thickness {
    /// Mean paint thickness in the lightest quarter (by its paint's L*) over the darkest quarter: of the focus when one
    /// is given (a light background is meant to stay thin), else of the whole canvas.
    pub light_over_dark: f32,
    /// Mean thickness inside the focus over outside it, when a focus is given.
    pub focus_over_rest: Option<f32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub findings: Vec<Finding>,
    pub thickness: Thickness,
}

fn finding(
    rule: &'static str,
    section: &str,
    at: String,
    strokes: usize,
    near: [f32; 2],
    message: String,
) -> Finding {
    let (fix, risk) = advice(rule);
    Finding {
        rule,
        principle: format!("{PAGE}#{section}"),
        at,
        strokes,
        near,
        message,
        fix,
        risk,
    }
}

/// Each rule's suggested fix and what it risks, from the Milkmaid demo (journal: lint before and after).
fn advice(rule: &str) -> (&'static str, &'static str) {
    match rule {
        "light-into-open-dark" => (
            "lay the light at wet 0 with `softness` (about a third of its width) for a soft side at full value, or as three strokes: a half-tone into the dark, the light into it at wet about 0.35, a narrow crest at wet 0",
            "the light at wet 0 without softness keeps its value but lands as a hard slab on top of the form (Milkmaid: colour -0.018, value -0.023); a crest reads as a stripe; none of these mends a half-tone keyed too dark",
        ),
        "thickness-inverted" => (
            "raise load in the lights and at the focus (2.5-4; ridged paint divided by clamp(width/40, 0.3, 1.5), level paint with `ridges` 0 as is), keep darks and background at 0.3-0.5",
            "ridged thick paint shows bristle ridges and bright lips, stronger with body: for smooth, fused lights (Vermeer's) lay them with `ridges` 0; look at 1:1",
        ),
        _ => (
            "space a carry stroke's points 1-3 px apart (resample the path)",
            "none known: the stroke's shape stays, only its colour steps get finer",
        ),
    }
}

/// A point of a stroke's footprint: its pixel, how far along the stroke (0 to 1), and whether it is on the centre line.
struct Sample {
    index: usize,
    at: [f32; 2],
    t: f32,
    centre: bool,
}

fn width_at(width: &StrokeWidth, i: usize) -> f32 {
    match width {
        StrokeWidth::Even(w) => *w,
        StrokeWidth::Points(ws) => ws[i.min(ws.len() - 1)],
        StrokeWidth::Nib(n) => n.width,
    }
}

/// Points over the stroke's body: along its path every third of a width (2 to 12 px), on its centre line and
/// three tenths of its width either side, inside the canvas and inside its clip.
fn footprint(stroke: &Brushstroke, mask: Option<&Mask>, size: [usize; 2]) -> Vec<Sample> {
    let path = &stroke.path;
    let total: f32 = path
        .windows(2)
        .map(|s| (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]))
        .sum();
    let mut out = Vec::new();
    let mut walked = 0.;
    for (i, seg) in path.windows(2).enumerate() {
        let [a, b] = [seg[0], seg[1]];
        let len = (b[0] - a[0]).hypot(b[1] - a[1]);
        if len < 0.05 {
            continue;
        }
        let (ux, uy) = ((b[0] - a[0]) / len, (b[1] - a[1]) / len);
        let w = 0.5 * (width_at(&stroke.width, i) + width_at(&stroke.width, i + 1));
        let step = (w / 3.).clamp(2., 12.);
        let n = (len / step).ceil().max(1.) as usize;
        let last = i + 2 == path.len();
        for k in 0..n + usize::from(last) {
            let d = len * k as f32 / n as f32;
            for side in [-0.3, 0., 0.3] {
                let x = a[0] + ux * d - uy * side * w;
                let y = a[1] + uy * d + ux * side * w;
                if x < 0. || y < 0. || x >= size[0] as f32 || y >= size[1] as f32 {
                    continue;
                }
                let (px, py) = (x as usize, y as usize);
                if let Some(m) = mask {
                    let (mx, my) = (px as i32 - m.origin[0], py as i32 - m.origin[1]);
                    let inside = mx >= 0
                        && my >= 0
                        && (mx as usize) < m.size[0]
                        && (my as usize) < m.size[1];
                    if !inside || m.data[my as usize * m.size[0] + mx as usize] < 0.5 {
                        continue;
                    }
                }
                out.push(Sample {
                    index: py * size[0] + px,
                    at: [x, y],
                    t: (walked + d) / total.max(1e-6),
                    centre: side == 0.,
                });
            }
        }
        walked += len;
    }
    out
}

fn color_at(stroke: &Brushstroke, t: f32) -> [f32; 3] {
    match stroke.carry {
        Some(end) => std::array::from_fn(|k| stroke.color[k] + (end[k] - stroke.color[k]) * t),
        None => stroke.color,
    }
}

/// What one rule saw on one item: strokes flagged, where, and the L* it measured.
#[derive(Default)]
struct Tally {
    strokes: usize,
    near: Option<[f32; 2]>,
    laid: f32,
    under: f32,
    landed: f32,
    wet: f32,
}

impl Tally {
    fn add(&mut self, near: [f32; 2], laid: f32, under: f32, landed: f32, wet: f32) {
        self.strokes += 1;
        self.near.get_or_insert(near);
        self.laid += laid;
        self.under += under;
        self.landed += landed;
        self.wet += wet;
    }
    fn mean(&self, v: f32) -> f32 {
        v / self.strokes.max(1) as f32
    }
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len().max(1) as f32
}

/// Lay `program` as `render` does and report where it breaks a principle.
pub fn lint(program: &Program, focus: Option<&Focus>) -> Result<Report, Error> {
    let Resolved {
        ground,
        passes,
        item_ends,
        construction,
    } = program.resolve_items()?;
    let regions = construction.regions;
    let mut painting = canvas(program, ground);
    let size = painting.size();
    let mut masks = HashMap::<&Region, Mask>::new();
    let mut dissolved = HashMap::<(usize, usize), Tally>::new();
    let mut pending = Vec::new();
    for (p, pass) in passes.iter().enumerate() {
        if pass.dry {
            painting.dry();
        }
        for (s, stroke) in pass.strokes.iter().enumerate() {
            let item = item_ends[p].partition_point(|&end| end <= s);
            let mask = stroke
                .clip
                .as_deref()
                .map(|r| &*masks.entry(r).or_insert_with(|| Mask::new(r, size)));
            let samples = footprint(stroke, mask, size);
            let wet = stroke.brush.wet;
            // (sample, its laid L*, the open paint's L* under it) for a light into darker open paint.
            let mut lights = Vec::new();
            if wet > 0. && wet <= HOLD_WET && !samples.is_empty() {
                let open = painting.open_paint().unwrap_or(&[]);
                for (k, smp) in samples.iter().enumerate() {
                    if open.get(smp.index).is_none_or(|&o| o < OPEN) {
                        continue;
                    }
                    let laid = lightness(color_at(stroke, smp.t));
                    let under = lightness(painting.col[smp.index]);
                    if laid - under >= DISSOLVE_GAP {
                        lights.push((k, laid, under));
                    }
                }
            }
            stroke.lay_masked(&mut painting, mask, None);
            let n = samples.len() as f32;
            if lights.len() as f32 >= SHARE * n && !lights.is_empty() {
                let centre: Vec<_> = lights.iter().filter(|(k, ..)| samples[*k].centre).collect();
                let pick = if centre.is_empty() {
                    lights.iter().collect()
                } else {
                    centre
                };
                let landed: Vec<_> = pick
                    .iter()
                    .map(|l| {
                        (
                            samples[l.0].index,
                            lightness(painting.col[samples[l.0].index]),
                        )
                    })
                    .collect();
                let laid = mean(&pick.iter().map(|l| l.1).collect::<Vec<_>>());
                if laid - mean(&landed.iter().map(|l| l.1).collect::<Vec<_>>()) >= LOSS {
                    let under = mean(&pick.iter().map(|l| l.2).collect::<Vec<_>>());
                    pending.push(((p, item), samples[pick[0].0].at, laid, under, wet, landed));
                }
            }
        }
    }
    // Only what the finished painting still shows counts: paint laid over it later hides it.
    for (key, at, laid, under, wet, landed) in pending {
        let shows = landed
            .iter()
            .filter(|(i, l)| (lightness(painting.col[*i]) - l).abs() <= SHOWS)
            .count();
        if shows as f32 >= 0.5 * landed.len() as f32 {
            let end = mean(
                &landed
                    .iter()
                    .map(|(i, _)| lightness(painting.col[*i]))
                    .collect::<Vec<_>>(),
            );
            dissolved
                .entry(key)
                .or_default()
                .add(at, laid, under, end, wet);
        }
    }

    let mut findings = Vec::new();
    let item_path =
        |p: usize, i: usize| format!("passes[{p}].items[{i}] (pass {:?})", passes[p].name);
    let count = |p: usize, i: usize| item_ends[p][i] - if i == 0 { 0 } else { item_ends[p][i - 1] };
    let mut keys: Vec<_> = dissolved.keys().copied().collect();
    keys.sort();
    for (p, i) in keys {
        let t = &dissolved[&(p, i)];
        findings.push(finding(
            "light-into-open-dark",
            "edges",
            item_path(p, i),
            t.strokes,
            t.near.unwrap_or_default(),
            format!(
                "{} of {} strokes lay a light (L* {:.0}) at wet {:.2} into open paint at L* {:.0}; it lands at L* {:.0} and the finished painting still shows it.",
                t.strokes,
                count(p, i),
                t.mean(t.laid),
                t.mean(t.wet),
                t.mean(t.under),
                t.mean(t.landed)
            ),
        ));
    }
    for (p, pass) in passes.iter().enumerate() {
        for (s, stroke) in pass.strokes.iter().enumerate() {
            if let Some(f) = carry_rungs(stroke) {
                let item = item_ends[p].partition_point(|&end| end <= s);
                findings.push(finding(
                    "carry-rungs",
                    "strokes",
                    item_path(p, item),
                    1,
                    stroke.path[0],
                    f,
                ));
            }
        }
    }

    let thickness = thickness(&painting, size, &regions, focus)?;
    if thickness.light_over_dark < LIGHT_OVER_DARK {
        findings.push(finding(
            "thickness-inverted",
            "thickness-plan",
            "program".into(),
            0,
            [0., 0.],
            format!(
                "the lights are not thick: mean thickness in the lightest quarter{} is {:.2}x the darkest quarter's.{}",
                if focus.is_some() { " of the focus" } else { "" },
                thickness.light_over_dark,
                body_note(program)
            ),
        ));
    }
    if let Some(r) = thickness.focus_over_rest.filter(|&r| r < FOCUS_OVER_REST) {
        findings.push(finding(
            "thickness-inverted",
            "thickness-plan",
            "program".into(),
            0,
            [0., 0.],
            format!(
                "the focus is not thick: its mean thickness is {r:.2}x the rest's.{}",
                body_note(program)
            ),
        ));
    }
    Ok(Report {
        findings,
        thickness,
    })
}

fn body_note(program: &Program) -> String {
    let body = program.canvas.body;
    if body < VISIBLE_BODY {
        format!(
            " At body {body} the difference barely shows in the relief: about {VISIBLE_BODY} or more lets it read."
        )
    } else {
        String::new()
    }
}

/// A `carry` stroke whose colour steps visibly from piece to piece: its points are too far apart.
fn carry_rungs(stroke: &Brushstroke) -> Option<String> {
    let end = stroke.carry?;
    let widths: Vec<f32> = (0..stroke.path.len())
        .map(|i| width_at(&stroke.width, i))
        .collect();
    if stroke.brush.pickup <= 0. || mean(&widths) < CARRY_WIDTH {
        return None;
    }
    let (a, b) = (lab(stroke.color), lab(end));
    let delta = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    let segs: Vec<f32> = stroke
        .path
        .windows(2)
        .map(|s| (s[1][0] - s[0][0]).hypot(s[1][1] - s[0][1]))
        .collect();
    let total: f32 = segs.iter().sum();
    let longest = segs.iter().copied().fold(0., f32::max);
    let step = delta * longest / total.max(1e-6) * stroke.brush.pickup.min(1.);
    (step > CARRY_STEP)
        .then(|| format!("carry changes the colour by ΔE {step:.1} from one piece to the next (points up to {longest:.1} px apart): it prints rungs."))
}

fn thickness(
    painting: &brushworks::Painting,
    size: [usize; 2],
    regions: &Regions,
    focus: Option<&Focus>,
) -> Result<Thickness, Error> {
    let polygon = match focus {
        Some(Focus::Region(name)) => {
            let r = regions
                .get(name)
                .ok_or_else(|| Error::at("--focus", format!("unknown region {name:?}")))?;
            Some(Polygon::new(r))
        }
        _ => None,
    };
    let inside = |x: f32, y: f32| match focus {
        Some(Focus::Box([x0, y0, x1, y1])) => x >= *x0 && x < *x1 && y >= *y0 && y < *y1,
        Some(Focus::Region(_)) => polygon.as_ref().is_some_and(|p| p.coverage([x, y]) >= 0.5),
        None => false,
    };
    // Every second pixel each way is plenty for means over quarters of the canvas.
    let mut px = Vec::new();
    let (mut focus_sum, mut focus_n, mut rest_sum, mut rest_n) = (0f64, 0usize, 0f64, 0usize);
    for y in (0..size[1]).step_by(2) {
        for x in (0..size[0]).step_by(2) {
            let i = y * size[0] + x;
            let thick = painting.thick[i];
            let lit = (lightness(painting.col[i]), thick);
            if focus.is_none() {
                px.push(lit);
            } else {
                if inside(x as f32 + 0.5, y as f32 + 0.5) {
                    px.push(lit);
                    focus_sum += f64::from(thick);
                    focus_n += 1;
                } else {
                    rest_sum += f64::from(thick);
                    rest_n += 1;
                }
            }
        }
    }
    px.sort_by(|a, b| a.0.total_cmp(&b.0));
    let quarter = px.len() / 4;
    let avg =
        |s: &[(f32, f32)]| s.iter().map(|p| f64::from(p.1)).sum::<f64>() / s.len().max(1) as f64;
    let dark = avg(&px[..quarter]);
    let light = avg(&px[px.len() - quarter..]);
    if focus.is_some() && focus_n == 0 {
        return Err(Error::at(
            "--focus",
            "the focus covers no part of the canvas",
        ));
    }
    let focus_over_rest = focus.map(|_| {
        ((focus_sum / focus_n as f64) / (rest_sum / rest_n.max(1) as f64).max(1e-9)) as f32
    });
    Ok(Thickness {
        light_over_dark: (light / dark.max(1e-9)) as f32,
        focus_over_rest,
    })
}
