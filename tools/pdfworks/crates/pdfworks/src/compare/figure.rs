//! What shows on a page beside its words: pictures, stamps, signatures, drawings and rules. They are found in the pixels
//! rather than in the page's instructions, so that whatever shows is found, however it was drawn, and nothing else is.
use super::page;
use crate::Document;
use crate::pixels::{self, Pixels};
use hayro::kurbo::{Rect, Vec2};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hasher};

/// Figures are made of squares of this many pixels ...
const SQUARE: usize = 2;
/// ... that are this many apart or nearer.
const REACH: usize = 3;
/// More than this many on a page are gathered from larger squares.
const MOST: usize = 128;
/// A pixel this far (of 255) from the paper's colour shows.
const SHOWS: u8 = 3;
/// A figure with no pixel this far from the paper's and fewer than [`SPECK`] pixels is the edge of something else.
const FAINT: u8 = 32;
const SPECK: usize = 6;
/// Figures that start this close to each other, in points down the page, are side by side.
const LEVEL: f64 = 3.0;

/// Two figures are held against each other at this many times the page's resolution.
const ZOOM: f64 = 2.0;
/// ... unless that is more pixels than this, and never at less than the page's resolution.
const MOST_PIXELS: f64 = 16e6;
/// How far, in those pixels, one may have to be moved to lie over the other.
const SHIFT: i64 = 4;
/// How far a pixel may be from every pixel within one of it on the other side. Photos, drawings and scans moved by parts
/// of a pixel have none that is further off at 24, and one in a tile at 16.
const TOLERANCE: u8 = 24;
/// ... and how far where the colour is even on both sides.
const EVEN: u8 = 5;
/// Squares of this many of those pixels with [`BAD`] or more that are further off are different. A dot one point wide that was
/// added to a scan makes 4 to 10.
const TILE: usize = 16;
const BAD: u32 = 3;
/// How many pixels of the page two figures' sides may differ by and still be one size.
const SIZE: f64 = 2.5;

pub(super) struct Figure {
    pub page: usize,
    /// In points from the page's top left corner.
    pub at: Rect,
    /// Of its pixels, without words and paper: the same for the same picture drawn in the same place of a pixel.
    pub hash: u64,
    /// Pixels to the point of the page.
    scale: f64,
    /// Parts of it that aren't its own: words, and other figures. In points.
    not: Vec<Rect>,
}

/// The paper's colour and the figures on it, down the page. `holes` are where the words are.
pub(super) fn find(
    picture: &Pixels,
    holes: &[Rect],
    page: usize,
    scale: f64,
) -> ([u8; 3], Vec<Figure>) {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let mut word = vec![false; width * height];
    for hole in holes {
        let r = picture.whole(*hole);
        for y in r.y0 as usize..r.y1 as usize {
            word[y * width + r.x0 as usize..y * width + r.x1.max(r.x0) as usize].fill(true);
        }
    }
    let rgb = picture.rgb.as_chunks::<3>().0;
    let paper = paper(rgb, &word);
    let off = |i: usize| match word[i] {
        true => 0,
        false => (0..3).fold(0, |m, c| m.max(rgb[i][c].abs_diff(paper[c]))),
    };

    let mut square = SQUARE;
    loop {
        let (columns, rows) = (width.div_ceil(square), height.div_ceil(square));
        // 0 for an empty square, else 1 and then the number of its figure.
        let mut of = vec![0u32; columns * rows];
        for y in 0..height {
            for x in 0..width {
                if off(y * width + x) > SHOWS {
                    of[y / square * columns + x / square] = 1;
                }
            }
        }
        let groups = gather(&mut of, columns, REACH);
        let mut found = Vec::new();
        for (n, squares) in groups.iter().enumerate() {
            let own = n as u32 + 2;
            let sides = |s: usize| {
                let (x, y) = (s % columns * square, s / columns * square);
                (x..(x + square).min(width), y..(y + square).min(height))
            };
            let (mut low, mut high) = ((usize::MAX, usize::MAX), (0, 0));
            let (mut count, mut strongest) = (0, 0);
            for &s in squares {
                let (xs, ys) = sides(s);
                for y in ys {
                    for x in xs.clone() {
                        let off = off(y * width + x);
                        if off > SHOWS {
                            low = (low.0.min(x), low.1.min(y));
                            high = (high.0.max(x + 1), high.1.max(y + 1));
                            count += 1;
                            strongest = strongest.max(off);
                        }
                    }
                }
            }
            if strongest < FAINT && count < SPECK {
                continue;
            }
            let mut hash = DefaultHasher::new();
            hash.write_usize(high.0 - low.0);
            for y in low.1..high.1 {
                for x in low.0..high.0 {
                    let i = y * width + x;
                    let mine = of[y / square * columns + x / square] == own;
                    let p = if mine && off(i) > SHOWS {
                        rgb[i]
                    } else {
                        paper
                    };
                    hash.write(&p);
                }
            }
            let bounds = Rect::new(low.0 as f64, low.1 as f64, high.0 as f64, high.1 as f64);
            let mut not: Vec<Rect> = holes
                .iter()
                .map(|h| h.expand().intersect(bounds))
                .filter(|h| h.width() > 0.0 && h.height() > 0.0)
                .collect();
            for row in low.1 / square..high.1.div_ceil(square) {
                for column in low.0 / square..high.0.div_ceil(square) {
                    if ![0, own].contains(&of[row * columns + column]) {
                        let (xs, ys) = sides(row * columns + column);
                        not.push(Rect::new(
                            xs.start as f64,
                            ys.start as f64,
                            xs.end as f64,
                            ys.end as f64,
                        ));
                    }
                }
            }
            let back = 1.0 / scale;
            found.push(Figure {
                page,
                at: bounds.scale_from_origin(back),
                hash: hash.finish(),
                scale,
                not: not.into_iter().map(|r| r.scale_from_origin(back)).collect(),
            });
        }
        if found.len() <= MOST {
            found.sort_by(|a, b| a.at.y0.total_cmp(&b.at.y0));
            // Side by side from left to right, even if one starts a little higher.
            let mut rest = &mut found[..];
            while let Some(first) = rest.first() {
                let low = first.at.y0 + LEVEL;
                let (row, more) = rest.split_at_mut(rest.partition_point(|f| f.at.y0 <= low));
                row.sort_by(|a, b| a.at.x0.total_cmp(&b.at.x0));
                rest = more;
            }
            return (paper, found);
        }
        square *= 2;
    }
}

/// The commonest colour outside the words.
fn paper(rgb: &[[u8; 3]], word: &[bool]) -> [u8; 3] {
    let mut counts: HashMap<[u8; 3], u32> = HashMap::new();
    let mut last = ([255; 3], 0);
    for (p, word) in rgb.iter().zip(word) {
        if *word {
            continue;
        }
        // Runs of one colour are long on most pages.
        if *p == last.0 {
            last.1 += 1;
        } else {
            *counts.entry(last.0).or_default() += last.1;
            last = (*p, 1);
        }
    }
    *counts.entry(last.0).or_default() += last.1;
    let most = counts.into_iter().max_by_key(|(color, n)| (*n, *color));
    most.map_or([255; 3], |(color, _)| color)
}

/// Numbers the groups of squares that are `reach` apart or nearer, from 2, and lists them.
fn gather(of: &mut [u32], columns: usize, reach: usize) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for start in 0..of.len() {
        if of[start] != 1 {
            continue;
        }
        let own = groups.len() as u32 + 2;
        of[start] = own;
        let mut group = vec![start];
        let mut next = 0;
        while let Some(&s) = group.get(next) {
            next += 1;
            let (x, y) = (s % columns, s / columns);
            for y in y.saturating_sub(reach)..=(y + reach).min(of.len() / columns - 1) {
                for x in x.saturating_sub(reach)..=(x + reach).min(columns - 1) {
                    let s = y * columns + x;
                    if of[s] == 1 {
                        of[s] = own;
                        group.push(s);
                    }
                }
            }
        }
        groups.push(group);
    }
    groups
}

/// Whether two figures are as wide and as tall as each other.
pub(super) fn one_size(a: &Figure, b: &Figure) -> bool {
    let most = SIZE / a.scale.min(b.scale);
    (a.at.width() - b.at.width()).abs() <= most && (a.at.height() - b.at.height()).abs() <= most
}

/// How many pixels it takes, at most, to draw the figures of a page of `size` points again, and the ones they are held
/// against.
pub(super) fn cost(size: (f32, f32)) -> f64 {
    2.0 * (ZOOM * ZOOM * page::pixels(size))
        .min(MOST_PIXELS)
        .max(page::pixels(size))
}

/// Draws figures again. The last page of each document stays, as the next figure is mostly on the same.
pub(super) struct Again<'a> {
    docs: [&'a Document; 2],
    last: [Option<(usize, f64, Pixels)>; 2],
}

impl<'a> Again<'a> {
    pub fn new(docs: [&'a Document; 2]) -> Self {
        let last = [None, None];
        Again { docs, last }
    }

    /// Where figure `b` of the new document looks different from figure `a` of the old, in points on its page. They are
    /// of one size.
    pub fn differences(&mut self, a: &Figure, b: &Figure) -> Result<Vec<Rect>, crate::Error> {
        let margin = 2.0;
        let (w, h) = (
            a.at.width().max(b.at.width()) + 2.0 * margin,
            a.at.height().max(b.at.height()) + 2.0 * margin,
        );
        let least = a.scale.min(b.scale);
        let scale = (ZOOM * least)
            .min((MOST_PIXELS / (w * h)).sqrt())
            .max(least)
            .min(f64::from(u16::MAX - 1) / w.max(h));
        let size = ((w * scale).ceil() as usize, (h * scale).ceil() as usize);
        let corner = |f: &Figure| {
            let corner = (f.at.origin().to_vec2() - Vec2::new(margin, margin)) * scale;
            Vec2::new(corner.x.round(), corner.y.round())
        };
        let (from, to) = (corner(a), corner(b));
        let one = self.part(0, a, scale, from, size)?;
        let other = self.part(1, b, scale, to, size)?;
        let places = compare(&one.0, &one.1, &other.0, &other.1);
        let places = places.into_iter();
        let places = places.map(|r| (r + to).scale_from_origin(1.0 / scale));
        Ok(places.map(|r| r.intersect(b.at)).collect())
    }

    /// The part of a figure's page from `corner` on, and which pixels of it aren't the figure's.
    fn part(
        &mut self,
        d: usize,
        f: &Figure,
        scale: f64,
        corner: Vec2,
        (width, height): (usize, usize),
    ) -> Result<(Pixels, Vec<bool>), crate::Error> {
        let (doc, last) = (self.docs[d], &mut self.last[d]);
        let (w, h) = doc.size(f.page)?;
        let page = doc.page(f.page)?;
        let (wide, tall) = (f64::from(w) * scale, f64::from(h) * scale);
        let picture = if wide * tall <= MOST_PIXELS && wide.max(tall) < f64::from(u16::MAX) {
            if last.as_ref().is_none_or(|l| (l.0, l.1) != (f.page, scale)) {
                // Before the next is drawn, so that there are never two.
                *last = None;
                *last = Some((f.page, scale, pixels::draw(page, scale).0));
            }
            let Some((_, _, all)) = last else {
                return Err(crate::Error::Broken);
            };
            cut(all, corner, width, height)
        } else {
            pixels::draw_part(page, scale, corner, width as u16, height as u16).0
        };
        let mut not = vec![false; width * height];
        for hole in &f.not {
            let r = picture.whole(hole.scale_from_origin(scale) - corner);
            for y in r.y0 as usize..r.y1 as usize {
                let row = y * width;
                not[row + r.x0 as usize..row + r.x1.max(r.x0) as usize].fill(true);
            }
        }
        Ok((picture, not))
    }
}

/// A part of a picture, white where it reaches over the edge.
fn cut(all: &Pixels, corner: Vec2, width: usize, height: usize) -> Pixels {
    let mut rgb = vec![255; width * height * 3];
    let (left, top) = (corner.x as i64, corner.y as i64);
    let from = (-left).clamp(0, width as i64);
    let to = (i64::from(all.width) - left).clamp(from, width as i64);
    for y in 0..height as i64 {
        let row = y + top;
        if !(0..i64::from(all.height)).contains(&row) || from == to {
            continue;
        }
        let start = ((row * i64::from(all.width) + left + from) * 3) as usize;
        let length = ((to - from) * 3) as usize;
        let at = ((y * width as i64 + from) * 3) as usize;
        rgb[at..at + length].copy_from_slice(&all.rgb[start..start + length]);
    }
    Pixels {
        width: width as u32,
        height: height as u32,
        rgb,
    }
}

/// The places where two pictures of one size differ, once the first is moved to fit best.
fn compare(a: &Pixels, not_a: &[bool], b: &Pixels, not_b: &[bool]) -> Vec<Rect> {
    let (width, height) = (a.width as usize, a.height as usize);
    let (a, b) = (a.rgb.as_chunks::<3>().0, b.rgb.as_chunks::<3>().0);
    let off = |a: [u8; 3], b: [u8; 3]| (0..3).fold(0, |m, c| m.max(a[c].abs_diff(b[c])));
    // The pixel of `b` that lies under this one of `a`.
    let under = |i: usize, (dx, dy): (i64, i64)| -> Option<usize> {
        let (x, y) = ((i % width) as i64 + dx, (i / width) as i64 + dy);
        let inside = x >= 0 && y >= 0 && x < width as i64 && y < height as i64;
        inside.then_some(y as usize * width + x as usize)
    };

    // Edges say best how far one has to be moved.
    let edges: Vec<usize> = (0..a.len() - width)
        .filter(|&i| i % width + 1 < width)
        .filter(|&i| off(a[i], a[i + 1]).max(off(a[i], a[i + width])) > TOLERANCE)
        .collect();
    let some = edges.iter().step_by(edges.len() / 4000 + 1);
    let cost = |by: (i64, i64)| -> u64 {
        let one = |&i: &usize| match under(i, by) {
            Some(j) if !not_a[i] && !not_b[j] => u64::from(off(a[i], b[j])),
            _ => 0,
        };
        some.clone().map(one).sum()
    };
    let by = (-SHIFT..=SHIFT)
        .flat_map(|dy| (-SHIFT..=SHIFT).map(move |dx| (dx, dy)))
        .min_by_key(|&(dx, dy)| (cost((dx, dy)), dx * dx + dy * dy))
        .unwrap_or_default();

    // The lowest and the highest within one pixel of this one, unless something there isn't to be compared.
    let around = |all: &[[u8; 3]], not: &[bool], i: usize| -> Option<([u8; 3], [u8; 3])> {
        let (x, y) = (i % width, i / width);
        let (mut low, mut high) = ([255u8; 3], [0u8; 3]);
        for y in y.saturating_sub(1)..=(y + 1).min(height - 1) {
            for x in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                let i = y * width + x;
                if not[i] {
                    return None;
                }
                for c in 0..3 {
                    (low[c], high[c]) = (low[c].min(all[i][c]), high[c].max(all[i][c]));
                }
            }
        }
        Some((low, high))
    };
    let far = |i: usize, j: usize| {
        let (Some(by_a), Some(by_b)) = (around(a, not_a, i), around(b, not_b, j)) else {
            return false;
        };
        let even = |(low, high): ([u8; 3], [u8; 3])| off(low, high) <= EVEN;
        let most = if even(by_a) && even(by_b) {
            EVEN
        } else {
            TOLERANCE
        };
        let out = |p: [u8; 3], (low, high): ([u8; 3], [u8; 3])| {
            (0..3)
                .any(|c| p[c] < low[c].saturating_sub(most) || p[c] > high[c].saturating_add(most))
        };
        out(a[i], by_b) || out(b[j], by_a)
    };
    let columns = width.div_ceil(TILE);
    let mut bad = vec![0u32; columns * height.div_ceil(TILE)];
    for i in 0..a.len() {
        let Some(j) = under(i, by) else { continue };
        if not_a[i] || not_b[j] || off(a[i], b[j]) <= EVEN {
            continue;
        }
        if far(i, j) {
            bad[j / width / TILE * columns + j % width / TILE] += 1;
        }
    }
    let mut of: Vec<u32> = bad.iter().map(|&n| u32::from(n >= BAD)).collect();
    let tiles = |s: &usize| {
        let (x, y) = ((s % columns * TILE) as f64, (s / columns * TILE) as f64);
        Rect::new(x, y, x + TILE as f64, y + TILE as f64)
    };
    gather(&mut of, columns, 1)
        .iter()
        .filter_map(|group| group.iter().map(tiles).reduce(|a, b| a.union(b)))
        .collect()
}
