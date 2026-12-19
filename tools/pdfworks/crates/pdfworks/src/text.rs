//! A page's text: hayro hands every glyph it draws to a [`Device`]; this one keeps each glyph's Unicode, where it
//! starts and ends and how big its font is, then joins them in drawing order into words and lines.
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::xref::XRef;
use hayro::kurbo::{Affine, BezPath, Point, Rect, Vec2};

/// Glyph space is 1000 units to the em (hayro_font::UNITS_PER_EM).
const EM: f64 = 1000.0;
/// A gap wider than this many ems between two glyphs on a line is a word space. A space in the standard fonts is
/// 0.25–0.28 em and kerning or tracking stays well under 0.1 em.
const WORD_GAP: f64 = 0.15;
/// A glyph whose baseline moves more than this many ems across the line, or that steps back along it by more, starts
/// a new line.
const NEW_LINE: f64 = 0.5;

pub(crate) fn extract(page: &Page<'_>, xref: &XRef) -> String {
    let cache = InterpreterCache::new();
    // Positions are compared with each other only, so the initial transform and bounding box don't matter.
    let mut context = Context::new(
        Affine::IDENTITY,
        Rect::new(0.0, 0.0, 1.0, 1.0),
        &cache,
        xref,
        InterpreterSettings::default(),
    );
    let mut glyphs = Glyphs::default();
    interpret_page(page, &mut context, &mut glyphs);
    join(&glyphs.0)
}

/// One drawn glyph in page space.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
    pub text: String,
    pub start: Point,
    pub end: Point,
    /// The baseline's direction: one em along it.
    pub along: Vec2,
    /// The em's height in page units: the font size.
    pub size: f64,
}

#[derive(Default)]
struct Glyphs(Vec<Placed>);

impl Device<'_> for Glyphs {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'_>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'_>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: Image<'_, '_>, _: ImageDrawProps<'_>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: DrawProps<'_>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let to_page = props.transform * glyph.transform();
            let start = to_page * Point::ZERO;
            let size = (to_page * Point::new(0.0, EM) - start).hypot();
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
            self.0.push(Placed {
                text,
                start,
                end: to_page * Point::new(advance, 0.0),
                along: to_page * Point::new(EM, 0.0) - start,
                size,
            });
        }
    }
}

/// Glyphs in drawing order to text: a new line where a glyph leaves the previous one's baseline or steps back along
/// it, a space where it leaves a word gap. Spaces at the ends of lines are dropped.
pub(crate) fn join(glyphs: &[Placed]) -> String {
    let mut out = String::new();
    let mut last: Option<&Placed> = None;
    for g in glyphs {
        if let Some(p) = last {
            let em = p.size.max(g.size).max(f64::EPSILON);
            let along = if p.along.hypot() > 0.0 {
                p.along.normalize()
            } else {
                Vec2::new(1.0, 0.0)
            };
            let across = Vec2::new(-along.y, along.x);
            let step = g.start - p.end;
            let drift = (g.start - p.start).dot(across);
            if drift.abs() > NEW_LINE * em || step.dot(along) < -NEW_LINE * em {
                trim_end_spaces(&mut out);
                out.push('\n');
            } else if step.dot(along) > WORD_GAP * em
                && !out.ends_with(char::is_whitespace)
                && !g.text.starts_with(char::is_whitespace)
            {
                out.push(' ');
            }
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
