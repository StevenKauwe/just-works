//! A page drawn to pixels, and whether a letter can be seen in them.
use crate::text::{Ink, Placed};
use hayro::hayro_interpret::{InterpreterSettings, InterpreterWarning, TransformExt};
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Vec2};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

/// The most pixels on a page: a larger page is drawn at a lower resolution.
const MAX_PIXELS: f64 = 40e6;
const MAX_PIXEL_SIDE: f64 = 16384.0;

/// Pixels to the point for a page of `size` points at `dpi`, or fewer if it is very large.
pub(crate) fn scale(size: (f32, f32), dpi: f64) -> f64 {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    (dpi / 72.0)
        .min((MAX_PIXELS / (w * h)).sqrt())
        .min(MAX_PIXEL_SIDE / w.max(h))
}

/// A page on white at `scale` pixels to the point, and what of it can't be drawn.
pub(crate) fn draw(page: &Page<'_>, scale: f64) -> (Pixels, BTreeSet<&'static str>) {
    let (w, h) = page.render_dimensions();
    let side = |n: f32| (n * scale as f32) as u16;
    draw_part(page, scale, Vec2::ZERO, side(w), side(h))
}

/// The `width` × `height` pixels of it from `corner` on.
pub(crate) fn draw_part(
    page: &Page<'_>,
    scale: f64,
    corner: Vec2,
    width: u16,
    height: u16,
) -> (Pixels, BTreeSet<&'static str>) {
    let warnings = Arc::new(Mutex::new(BTreeSet::new()));
    let sink = warnings.clone();
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |w| {
            let what = match w {
                InterpreterWarning::UnsupportedFont => "text in a font that can't be read",
                InterpreterWarning::ImageDecodeFailure => "a picture that can't be decoded",
                InterpreterWarning::UnresolvedAnnotationAppearance => {
                    "an annotation or form field without a drawing of its own"
                }
                _ => "something this reader doesn't know",
            };
            if let Ok(mut all) = sink.lock() {
                all.insert(what);
            }
        }),
        ..Default::default()
    };
    // Hinting and the glyph cache both move letters by part of a pixel, and the words are checked against where they
    // really are.
    let how = RenderSettings {
        hinting: false,
        glyph_caching: false,
        ..Default::default()
    };
    let mut ctx = RenderContext::new(width, height);
    let to_pixels =
        Affine::translate(-corner) * Affine::scale(scale) * page.initial_transform(true).to_kurbo();
    hayro::render_into(
        page,
        &RenderCache::new(),
        &settings,
        &how,
        &mut ctx,
        to_pixels,
    );
    ctx.flush();
    let mut pixmap = Pixmap::new(width, height);
    ctx.render_with(
        &mut pixmap,
        &mut Resources::default(),
        RasterizerSettings {
            target_init: TargetInit::Clear(WHITE),
            ..Default::default()
        },
    );
    let pixels = Pixels {
        width: width.into(),
        height: height.into(),
        // On an opaque white background premultiplied RGBA is plain RGBA: drop the alpha.
        rgb: pixmap
            .data_as_u8_slice()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect(),
    };
    let not_drawn = warnings.lock().map(|w| w.clone()).unwrap_or_default();
    (pixels, not_drawn)
}

/// A page as drawn.
pub(crate) struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Pixels {
    /// The whole pixels a box touches.
    pub fn whole(&self, r: Rect) -> Rect {
        r.expand().intersect(Rect::new(
            0.0,
            0.0,
            f64::from(self.width),
            f64::from(self.height),
        ))
    }

    pub fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width as usize + x) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    pub fn blacken(&mut self, area: Rect) {
        for y in area.y0 as usize..area.y1 as usize {
            let row = y * self.width as usize;
            self.rgb[(row + area.x0 as usize) * 3..(row + area.x1 as usize) * 3].fill(0);
        }
    }

    /// Whether the picture shows this letter: the pixels inside its outline have its colour, and the ones around it
    /// don't. False for anything less certain (partly covered or cut off, very faint, stroked, a pattern).
    pub fn shows(&self, g: &Placed) -> bool {
        let Ink::Filled(outline, color) = &g.ink else {
            return false;
        };
        let around = outline.bounding_box().expand().inflate(3.0, 3.0);
        let window = self.whole(around);
        let inner = outline.bounding_box();
        if !inner.is_finite() || self.whole(inner.expand()) != inner.expand() {
            return false;
        }
        let (x0, y0) = (window.x0 as usize, window.y0 as usize);
        let (w, h) = (window.width() as usize, window.height() as usize);
        let inside = inside(outline, window.origin(), w, h);
        let differs = |a: [u8; 3], b: [u8; 3]| {
            (0..3)
                .map(|c| a[c].abs_diff(b[c]))
                .max()
                .unwrap_or_default()
        };

        // Around the letter, but not next to it, where its edge is blended in.
        let mut near = inside.clone();
        spread(&mut near, w);
        let mut outside = Vec::with_capacity(w * h);
        let mut letter = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                if inside[y * w + x] {
                    letter.push(self.at(x0 + x, y0 + y));
                } else if !near[y * w + x] {
                    outside.push(self.at(x0 + x, y0 + y));
                }
            }
        }
        if letter.is_empty() || outside.is_empty() {
            return false;
        }
        let paper = commonest(&outside);
        let contrast = differs(*color, paper);
        let inked = |p: &&[u8; 3]| f64::from(differs(**p, *color)) < 0.6 * f64::from(contrast);
        contrast >= 24
            && letter.iter().filter(inked).count() * 4 >= letter.len() * 3
            && outside.iter().filter(inked).count() * 2 <= outside.len()
    }
}

/// The median of each channel: the colour of the paper, where most of it is paper. White if there are no pixels.
pub(crate) fn commonest(pixels: &[[u8; 3]]) -> [u8; 3] {
    if pixels.is_empty() {
        return [255; 3];
    }
    [0, 1, 2].map(|c| {
        let mut all: Vec<u8> = pixels.iter().map(|p| p[c]).collect();
        *all.select_nth_unstable(pixels.len() / 2).1
    })
}

/// Which pixels ink can touch, and the ones next to those.
pub(crate) struct Inked {
    /// With a pixel more on every side, for ink that is next to the picture.
    width: usize,
    height: usize,
    at: Vec<bool>,
}

impl Inked {
    /// The pixels of `picture` that these letters are on.
    pub fn new<'a>(picture: &Pixels, letters: impl Iterator<Item = Cow<'a, BezPath>>) -> Self {
        let (width, height) = (picture.width as usize + 2, picture.height as usize + 2);
        let mut all = Inked {
            width,
            height,
            at: vec![false; width * height],
        };
        letters.for_each(|outline| all.add(&outline));
        spread(&mut all.at, width);
        all
    }

    pub fn has(&self, x: usize, y: usize) -> bool {
        self.at[(y + 1) * self.width + x + 1]
    }

    fn add(&mut self, outline: &BezPath) {
        let origin = Point::new(-1.0, -1.0);
        let all = Rect::from_origin_size(origin, (self.width as f64, self.height as f64));
        let window = outline.bounding_box().expand().intersect(all);
        if window.width() < 1.0 || window.height() < 1.0 {
            return;
        }
        let corner = window.origin() - origin;
        let (w, h) = (window.width() as usize, window.height() as usize);
        let inside = inside(outline, window.origin(), w, h);
        for (y, row) in inside.chunks(w).enumerate() {
            let start = (corner.y as usize + y) * self.width + corner.x as usize;
            for (to, from) in self.at[start..start + w].iter_mut().zip(row) {
                *to |= from;
            }
        }
        // Strokes thinner than a pixel can have no pixel's centre in them.
        let mut edge = |a: Point, b: Point| {
            let steps = (2.0 * (b - a).hypot()).ceil().clamp(1.0, 1e5);
            for n in 0..=steps as u32 {
                let p = a.lerp(b, f64::from(n) / steps) - origin;
                if p.x >= 0.0 && p.y >= 0.0 {
                    let (x, y) = (p.x as usize, p.y as usize);
                    if x < self.width && y < self.height {
                        self.at[y * self.width + x] = true;
                    }
                }
            }
        };
        let (mut start, mut last) = (Point::ZERO, Point::ZERO);
        hayro::kurbo::flatten(outline, 0.1, |el| match el {
            PathEl::MoveTo(p) => (start, last) = (p, p),
            PathEl::LineTo(p) => {
                edge(last, p);
                last = p;
            }
            _ => {
                edge(last, start);
                last = start;
            }
        });
    }
}

/// Also marks the eight pixels around every marked one, in rows of `w`.
fn spread(marks: &mut [bool], w: usize) {
    let mut across = marks.to_vec();
    for (to, from) in across.chunks_mut(w).zip(marks.chunks(w)) {
        to[1..]
            .iter_mut()
            .zip(from)
            .for_each(|(to, from)| *to |= from);
        to.iter_mut()
            .zip(&from[1..])
            .for_each(|(to, from)| *to |= from);
    }
    marks.copy_from_slice(&across);
    let down = marks[w..].iter_mut().zip(&across);
    down.for_each(|(to, from)| *to |= from);
    let up = marks.iter_mut().zip(&across[w..]);
    up.for_each(|(to, from)| *to |= from);
}

/// An outline as straight lines, as it is looked at here: curves are followed once, not every time.
pub(crate) fn straight(outline: &BezPath) -> BezPath {
    let mut lines = BezPath::new();
    hayro::kurbo::flatten(outline, 0.1, |el| lines.push(el));
    lines
}

/// Which pixels of a `w` × `h` window at `origin` have their centre inside `outline`.
fn inside(outline: &BezPath, origin: Point, w: usize, h: usize) -> Vec<bool> {
    // How the winding number changes at each pixel, going right.
    let mut turns = vec![0i32; (w + 1) * h];
    let mut edge = |a: Point, b: Point| {
        let (top, bottom, turn) = if a.y < b.y { (a, b, 1) } else { (b, a, -1) };
        let first = (top.y - origin.y - 0.5).ceil().max(0.0) as usize;
        let end = ((bottom.y - origin.y - 0.5).ceil().max(0.0) as usize).min(h);
        for row in first..end {
            let y = row as f64 + 0.5 + origin.y;
            let x = top.x + (y - top.y) / (bottom.y - top.y) * (bottom.x - top.x);
            let column = ((x - origin.x - 0.5).ceil().max(0.0) as usize).min(w);
            turns[row * (w + 1) + column] += turn;
        }
    };
    let (mut start, mut last) = (Point::ZERO, Point::ZERO);
    hayro::kurbo::flatten(outline, 0.1, |el| match el {
        PathEl::MoveTo(p) => {
            edge(last, start);
            (start, last) = (p, p);
        }
        PathEl::LineTo(p) => {
            edge(last, p);
            last = p;
        }
        _ => {
            edge(last, start);
            last = start;
        }
    });
    edge(last, start);
    turns
        .chunks(w + 1)
        .flat_map(|row| {
            row[..w].iter().scan(0, |winding, turn| {
                *winding += turn;
                Some(*winding != 0)
            })
        })
        .collect()
}
