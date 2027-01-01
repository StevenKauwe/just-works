//! The pages that have a difference, the old beside the new, drawn with what is different marked: a PDF to look at.
use super::text::batches;
use super::{Comparison, Kind, page};
use crate::output::{self, Over};
use crate::pixels::{self, Pixels};
use crate::{Area, Document, Error};
use hayro::kurbo::{Rect, Vec2};
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

/// Pixels to the point: 108 to the inch.
const SCALE: f64 = 1.5;
/// Between the two pages, and above them for the line that says which they are, in points.
const GAP: f64 = 12.0;
const HEAD: f64 = 24.0;

const REMOVED: [u8; 3] = [255, 170, 160];
const ADDED: [u8; 3] = [150, 225, 165];
const MOVED: [u8; 3] = [165, 200, 255];
const RESTYLED: [u8; 3] = [255, 225, 130];

type Mark = (Area, [u8; 3]);

pub(super) fn write(
    old: &Document,
    new: &Document,
    comparison: &Comparison,
) -> Result<Option<Vec<u8>>, Error> {
    let mut marks: [BTreeMap<usize, Vec<Mark>>; 2] = Default::default();
    // How often a change joins a page of the one with a page of the other.
    let mut joined: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for change in &comparison.changes {
        for (d, side) in [&change.old, &change.new].into_iter().enumerate() {
            let color = match (change.kind, d) {
                (Kind::Moved, _) => MOVED,
                (Kind::Restyled, _) => RESTYLED,
                (_, 0) => REMOVED,
                _ => ADDED,
            };
            for area in side.iter().flat_map(|s| &s.boxes) {
                marks[d].entry(area.page).or_default().push((*area, color));
            }
        }
        if let (Some(a), Some(b)) = (&change.old, &change.new)
            && change.kind != Kind::Moved
            && let (Some(a), Some(b)) = (a.boxes.first(), b.boxes.first())
        {
            *joined.entry((a.page, b.page)).or_default() += 1;
        }
    }
    if marks.iter().all(BTreeMap::is_empty) {
        return Ok(None);
    }

    let counts = [old.pages(), new.pages()];
    // The page to show beside one: what its changes are joined with, or the one as far through the document.
    let beside = |d: usize, page: usize| -> usize {
        let best = joined
            .iter()
            .map(|(&(p, q), &n)| if d == 0 { (p, q, n) } else { (q, p, n) })
            .filter(|(p, ..)| *p == page)
            .max_by_key(|&(_, _, n)| n);
        let same = || match counts[0] == counts[1] {
            true => page,
            false => page * counts[1 - d] / counts[d].max(1),
        };
        best.map_or_else(same, |(_, q, _)| q)
            .min(counts[1 - d].max(1) - 1)
    };
    let mut sheets: BTreeSet<(usize, usize)> = BTreeSet::new();
    sheets.extend(marks[1].keys().map(|&q| (q, beside(1, q))));
    for &p in marks[0].keys() {
        if !sheets.iter().any(|s| s.1 == p) {
            sheets.insert((beside(0, p), p));
        }
    }

    let none = Vec::new();
    let sheets: Vec<(usize, usize)> = sheets.into_iter().collect();
    let mut pages = Vec::new();
    let size = |doc: &Document, page: usize| doc.size(page).map_or(0.0, page::pixels);
    let costs: Vec<f64> = sheets
        .iter()
        .map(|&(q, p)| size(old, p) + size(new, q))
        .collect();
    for some in batches(&costs, rayon::current_num_threads()) {
        let made: Vec<output::Page> = sheets[some]
            .par_iter()
            .map(|&(q, p)| {
                let marks = [(0, p), (1, q)].map(|(d, page)| marks[d].get(&page).unwrap_or(&none));
                let says = [
                    format!("Old, page {} of {}", p + 1, counts[0]),
                    format!("New, page {} of {}", q + 1, counts[1]),
                ];
                sheet([half(old, p)?, half(new, q)?], marks, says)
            })
            .collect::<Result<_, Error>>()?;
        pages.extend(made);
    }
    output::write(&pages).map(Some)
}

/// One page. All are drawn at one scale, so that the two of a sheet fit: one that is too large for it is cut off.
fn half(doc: &Document, index: usize) -> Result<Pixels, Error> {
    let size = doc.size(index).unwrap_or((72.0, 72.0));
    let side = |n: f32| (f64::from(n) * SCALE).clamp(1.0, 4000.0) as u16;
    let (width, height) = (side(size.0), side(size.1));
    let (picture, _) = pixels::draw_part(doc.page(index)?, SCALE, Vec2::ZERO, width, height);
    Ok(picture)
}

/// Both pages on one sheet, with their marks.
fn sheet(
    sides: [Pixels; 2],
    marks: [&Vec<Mark>; 2],
    says: [String; 2],
) -> Result<output::Page, Error> {
    let (gap, head) = ((GAP * SCALE) as usize, (HEAD * SCALE) as usize);
    let [a, b] = &sides;
    let (left, width) = (a.width as usize + gap, (a.width + b.width) as usize + gap);
    let height = a.height.max(b.height) as usize + head;
    // Grey, so that the edges of the pages show.
    let mut rgb = vec![208; width * height * 3];
    let mut over = Vec::new();
    for (((x, side), marks), says) in [(0, a), (left, b)].into_iter().zip(marks).zip(says) {
        for (y, row) in side.rgb.chunks(side.width as usize * 3).enumerate() {
            let at = ((y + head) * width + x) * 3;
            rgb[at..at + row.len()].copy_from_slice(row);
        }
        let corner = Vec2::new(x as f64, head as f64) / SCALE;
        let page = Rect::new(0.0, 0.0, side.width.into(), side.height.into());
        let page = page.scale_from_origin(1.0 / SCALE);
        for (area, color) in marks {
            let at = Rect::from_origin_size((area.x, area.y), (area.width, area.height));
            let at = at.inflate(1.0, 0.0).intersect(page);
            if at.width() > 0.0 && at.height() > 0.0 {
                over.push(Over::Mark(at + corner, *color));
            }
        }
        over.push(Over::Label(corner.x + 6.0, 16.0, says));
    }
    Ok(output::Page {
        size: (
            (width as f64 / SCALE) as f32,
            (height as f64 / SCALE) as f32,
        ),
        picture: output::encode(width as u32, height as u32, rgb)?,
        words: Vec::new(),
        over,
    })
}
