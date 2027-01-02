//! A page's text: hayro hands every glyph it draws to a [`Device`]; this one keeps each glyph's Unicode, where it
//! starts and ends, how big its font is and its shape, and notes what else the page draws. [`join`] puts the glyphs
//! together in drawing order into words and lines.
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageData, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint, SoftMask, interpret_page, pattern::Pattern,
};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::xref::XRef;
use hayro::kurbo::{Affine, BezPath, PathEl, PathSeg, Point, Rect, Shape, Vec2};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fmt;
use std::hash::{DefaultHasher, Hasher};

/// Glyph space is 1000 units to the em (hayro_font::UNITS_PER_EM).
const EM: f64 = 1000.0;
/// A gap wider than this many ems between two glyphs on a line is a word space. A space in the standard fonts is
/// 0.25–0.28 em and kerning or tracking stays well under 0.1 em.
const WORD_GAP: f64 = 0.15;
/// A glyph whose baseline moves more than this many ems across the line, or that steps back along it by more, starts
/// a new line.
const NEW_LINE: f64 = 0.5;

/// What page `page` draws, in the coordinates `to_device` gives (positions are compared with each other only when
/// just the text is wanted, so any will do then).
pub(crate) fn read(page: &Page<'_>, xref: &XRef, to_device: Affine) -> Drawn {
    read_into(Drawn::default(), page, xref, to_device)
}

/// The same, with the [`Placed::shape`] of each glyph.
pub(crate) fn read_shapes(page: &Page<'_>, xref: &XRef, to_device: Affine) -> Drawn {
    let drawn = Drawn {
        shapes: true,
        ..Drawn::default()
    };
    read_into(drawn, page, xref, to_device)
}

fn read_into(mut drawn: Drawn, page: &Page<'_>, xref: &XRef, to_device: Affine) -> Drawn {
    let cache = InterpreterCache::new();
    let mut context = Context::new(
        to_device,
        Rect::new(0.0, 0.0, 1.0, 1.0),
        &cache,
        xref,
        InterpreterSettings::default(),
    );
    interpret_page(page, &mut context, &mut drawn);
    drawn
}

/// One drawn glyph.
#[derive(Clone, Debug, Default)]
pub(crate) struct Placed {
    pub text: String,
    pub start: Point,
    pub end: Point,
    /// The baseline's direction: one em along it.
    pub along: Vec2,
    /// One em up from the baseline. Its length is the font size.
    pub up: Vec2,
    pub ink: Ink,
    /// A number for the glyph's own drawing, whatever its size, place and colour: the same for the same drawing, in any
    /// file. 0 if it wasn't asked for ([`read_shapes`]).
    pub shape: u64,
}

impl Placed {
    /// Whether it shows something that its text doesn't say: its font names no character, or only one that has no look
    /// of its own.
    pub fn unread(&self) -> bool {
        let unread =
            |c: char| c == '\u{FFFD}' || c.is_control() || matches!(c, '\u{E000}'..='\u{F8FF}');
        !matches!(self.ink, Ink::None) && (self.text.is_empty() || self.text.chars().any(unread))
    }
}

/// A glyph's shape on the page.
#[derive(Clone, Debug, Default)]
pub(crate) enum Ink {
    /// Nothing is drawn: a space, or text drawn invisibly (a scan's OCR layer).
    #[default]
    None,
    /// An outline filled with one colour (red, green, blue).
    Filled(BezPath, [u8; 3]),
    /// Drawn some other way, inside this box: stroked, filled with a pattern, or a Type 3 glyph's own drawing.
    Other(Rect),
}

impl Ink {
    pub fn bounds(&self) -> Option<Rect> {
        match self {
            Ink::None => None,
            Ink::Filled(path, _) => Some(path.bounding_box()),
            Ink::Other(bounds) => Some(*bounds),
        }
    }
}

/// Something on a page that can show words a text search can't read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Unsearchable {
    /// A photo, a scan or a stencil.
    Pictures,
    /// A path with a curve or a slanted line: anything but upright rules and boxes. Letters can be drawn as paths.
    Drawings,
    /// A tiling pattern or a soft mask, which has drawing instructions of its own.
    Patterns,
    /// Visible glyphs whose font doesn't say which characters they are.
    Glyphs,
}

impl fmt::Display for Unsearchable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unsearchable::Pictures => "pictures",
            Unsearchable::Drawings => "drawings",
            Unsearchable::Patterns => "patterns",
            Unsearchable::Glyphs => "letters with no characters",
        })
    }
}

/// Everything a page draws that matters to its text.
#[derive(Default)]
pub(crate) struct Drawn {
    pub glyphs: Vec<Placed>,
    pub unsearchable: BTreeSet<Unsearchable>,
    pub pictures: Vec<Shown>,
    shapes: bool,
}

/// A picture on a page.
pub(crate) struct Shown {
    /// How many glyphs were drawn before it.
    pub after: usize,
    /// From its own pixels to the page's coordinates.
    pub at: Affine,
    pub width: u32,
    pub height: u32,
    /// Whether it hides what was drawn before it.
    pub covers: bool,
}

impl Drawn {
    fn note(&mut self, paint: &Paint<'_>, mask: Option<&SoftMask<'_>>) {
        let tiled = matches!(paint, Paint::Pattern(p) if matches!(**p, Pattern::Tiling(_)));
        if tiled || mask.is_some() {
            self.unsearchable.insert(Unsearchable::Patterns);
        }
    }
}

impl<'a> Device<'a> for Drawn {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        self.note(&props.paint, props.soft_mask.as_ref());
        let upright = |seg: PathSeg| match seg {
            PathSeg::Line(l) => l.p0.x == l.p1.x || l.p0.y == l.p1.y,
            _ => false,
        };
        if !path.segments().all(upright) {
            self.unsearchable.insert(Unsearchable::Drawings);
        }
    }
    fn draw_rect(&mut self, _: &Rect, props: DrawProps<'a>, _: &DrawMode) {
        self.note(&props.paint, props.soft_mask.as_ref());
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        mask: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
        if mask.is_some() {
            self.unsearchable.insert(Unsearchable::Patterns);
        }
    }
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        self.unsearchable.insert(Unsearchable::Pictures);
        let covers = match &image {
            Image::Stencil(_) => false,
            Image::Raster(picture) => {
                let dict = picture.stream().dict();
                let whole = !dict.contains_key("SMask") && !dict.contains_key("Mask");
                whole && props.soft_mask.is_none() && matches!(props.blend_mode, BlendMode::Normal)
            }
        };
        self.pictures.push(Shown {
            after: self.glyphs.len(),
            at: props.transform,
            width: image.width(),
            height: image.height(),
            covers,
        });
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        self.note(&props.paint, props.soft_mask.as_ref());
        for glyph in run.glyphs() {
            let to_page = props.transform * glyph.transform();
            let start = to_page * Point::ZERO;
            // Both kinds give their advance in glyph space; half an em stands in for a missing one.
            let advance = match &**glyph {
                Glyph::Outline(g) => g.advance_width(),
                Glyph::Type3(g) => g.advance_width(),
            }
            .map_or(EM / 2.0, f64::from);
            let text = match glyph.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => '\u{FFFD}'.to_string(),
            };
            let ink = match (&**glyph, mode, &props.paint) {
                (_, DrawMode::Invisible, _) => Ink::None,
                (Glyph::Outline(g), mode, paint) => {
                    let outline = to_page * g.outline();
                    match (mode, paint) {
                        _ if outline.is_empty() => Ink::None,
                        (DrawMode::Fill(_), Paint::Color(c)) => {
                            let [r, g, b, _] = c.to_rgba().to_rgba8();
                            Ink::Filled(outline, [r, g, b])
                        }
                        (DrawMode::Stroke(s) | DrawMode::FillAndStroke(_, s), _) => {
                            let [a, b, c, d, _, _] = props.transform.as_coeffs();
                            // A miter can reach further than half the line's width.
                            let reach = f64::from(s.line_width * s.miter_limit.max(1.0)) / 2.0
                                * a.hypot(b).max(c.hypot(d));
                            Ink::Other(outline.bounding_box().inflate(reach, reach))
                        }
                        _ => Ink::Other(outline.bounding_box()),
                    }
                }
                (Glyph::Type3(g), _, paint) => {
                    let mut extent = Extent(None);
                    g.interpret(&mut extent, props.transform, glyph.transform(), paint);
                    extent.0.map_or(Ink::None, Ink::Other)
                }
            };
            let shape = match &**glyph {
                _ if !self.shapes => 0,
                Glyph::Outline(g) => {
                    let mut shape = Outline::default();
                    shape.path(&g.outline(), Affine::IDENTITY);
                    shape.0.finish()
                }
                Glyph::Type3(g) => {
                    let mut shape = Outline::default();
                    g.interpret(&mut shape, Affine::IDENTITY, Affine::IDENTITY, &props.paint);
                    shape.0.finish()
                }
            };
            let placed = Placed {
                text,
                start,
                end: to_page * Point::new(advance, 0.0),
                along: to_page * Point::new(EM, 0.0) - start,
                up: to_page * Point::new(0.0, EM) - start,
                ink,
                shape,
            };
            if placed.unread() {
                self.unsearchable.insert(Unsearchable::Glyphs);
            }
            self.glyphs.push(placed);
        }
    }
}

/// What a glyph's drawing adds up to ([`Placed::shape`]), to a thousandth of an em.
#[derive(Default)]
struct Outline(DefaultHasher);

impl Outline {
    fn number(&mut self, n: f64) {
        self.0.write_i64(n.round() as i64);
    }

    fn path(&mut self, path: &BezPath, at: Affine) {
        for el in (at * path).elements() {
            let (kind, points) = match *el {
                PathEl::MoveTo(a) => (0, [Some(a), None, None]),
                PathEl::LineTo(a) => (1, [Some(a), None, None]),
                PathEl::QuadTo(a, b) => (2, [Some(a), Some(b), None]),
                PathEl::CurveTo(a, b, c) => (3, [Some(a), Some(b), Some(c)]),
                PathEl::ClosePath => (4, [None; 3]),
            };
            self.0.write_u8(kind);
            for p in points.into_iter().flatten() {
                self.number(p.x);
                self.number(p.y);
            }
        }
    }

    fn mode(&mut self, mode: &DrawMode) {
        match mode {
            DrawMode::Stroke(s) | DrawMode::FillAndStroke(_, s) => {
                self.number(f64::from(s.line_width));
            }
            _ => self.0.write_u8(5),
        }
    }
}

impl<'a> Device<'a> for Outline {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        self.path(path, props.transform);
        self.mode(mode);
    }
    fn push_clip_path(&mut self, clip: &ClipPath) {
        self.0.write_u8(6);
        self.path(&clip.path, Affine::IDENTITY);
    }
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            match &**glyph {
                Glyph::Outline(g) => self.path(&g.outline(), props.transform * glyph.transform()),
                Glyph::Type3(g) => {
                    g.interpret(self, props.transform, glyph.transform(), &props.paint);
                }
            }
        }
    }
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let size = Rect::new(0.0, 0.0, image.width().into(), image.height().into());
        let at = props.transform.transform_rect_bbox(size);
        for n in [at.x0, at.y0, at.x1, at.y1] {
            self.number(n);
        }
        match image {
            Image::Stencil(image) => {
                image.with_stencil(|stencil, _| self.0.write(&stencil.data), None)
            }
            Image::Raster(image) => image.with_rgba(
                |image, _| match image {
                    ImageData::Rgb(image) => self.0.write(&image.data),
                    ImageData::Luma(image) => self.0.write(&image.data),
                },
                None,
            ),
        }
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// The box around everything a Type 3 glyph draws.
struct Extent(Option<Rect>);

impl Extent {
    fn add(&mut self, r: Rect) {
        self.0 = Some(self.0.map_or(r, |all| all.union(r)));
    }
}

impl<'a> Device<'a> for Extent {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let reach = match mode {
            DrawMode::Stroke(s) | DrawMode::FillAndStroke(_, s) => {
                f64::from(s.line_width * s.miter_limit.max(1.0)) / 2.0
            }
            _ => 0.0,
        };
        let bounds = path.bounding_box().inflate(reach, reach);
        self.add(props.transform.transform_rect_bbox(bounds));
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let to_page = props.transform * glyph.transform();
            match &**glyph {
                Glyph::Outline(g) => self.add((to_page * g.outline()).bounding_box()),
                Glyph::Type3(g) => {
                    g.interpret(self, props.transform, glyph.transform(), &props.paint);
                }
            }
        }
    }
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let size = Rect::new(0.0, 0.0, image.width().into(), image.height().into());
        self.add(props.transform.transform_rect_bbox(size));
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// What lies between two glyphs drawn one after the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gap {
    None,
    Space,
    Line,
}

/// A new line where `g` leaves `p`'s baseline or steps back along it, a space where it leaves a word gap.
pub(crate) fn gap(p: &Placed, g: &Placed) -> Gap {
    let em = p.up.hypot().max(g.up.hypot()).max(f64::EPSILON);
    let along = if p.along.hypot() > 0.0 {
        p.along.normalize()
    } else {
        Vec2::new(1.0, 0.0)
    };
    let across = Vec2::new(-along.y, along.x);
    let step = (g.start - p.end).dot(along);
    let drift = (g.start - p.start).dot(across);
    if drift.abs() > NEW_LINE * em || step < -NEW_LINE * em {
        Gap::Line
    } else if step > WORD_GAP * em {
        Gap::Space
    } else {
        Gap::None
    }
}

/// Glyphs in drawing order to text (see [`gap`]). Spaces at the ends of lines are dropped.
pub(crate) fn join(glyphs: &[Placed]) -> String {
    let mut out = String::new();
    let mut last: Option<&Placed> = None;
    for g in glyphs {
        match last.map_or(Gap::None, |p| gap(p, g)) {
            Gap::Line => {
                trim_end_spaces(&mut out);
                out.push('\n');
            }
            Gap::Space
                if !out.ends_with(char::is_whitespace)
                    && !g.text.starts_with(char::is_whitespace) =>
            {
                out.push(' ');
            }
            _ => {}
        }
        out.push_str(&g.text);
        last = Some(g);
    }
    trim_end_spaces(&mut out);
    out
}

fn trim_end_spaces(out: &mut String) {
    out.truncate(out.trim_end_matches([' ', '\t']).len());
}
