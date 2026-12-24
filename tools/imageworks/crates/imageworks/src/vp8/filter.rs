//! VP8 deblocking. A vertical edge sees the horizontal filtering of the
//! macroblock to its left, so visit macroblocks in raster order.
use super::{Header, Mode, Modes, entropy::Coeffs};

#[derive(Clone, Copy, Default)]
pub(super) struct Filter {
    limit: u8,
    inner: u8,
    hev: u8,
    sub: bool,
}

impl Filter {
    pub fn new(h: &Header, m: &Modes, c: &Coeffs) -> Self {
        let split = m.y == Mode::Split;
        let level = h.segments[m.segment as usize].level[usize::from(split)];
        if level == 0 {
            return Self::default();
        }
        let s = h.sharpness;
        let inner = if s == 0 {
            level
        } else {
            (level >> if s > 4 { 2 } else { 1 }).clamp(1, 9 - s)
        };
        let hev = u8::from(level >= 15) + u8::from(level >= 40);
        let sub =
            split || (!m.skip && (c.ends[..24].iter().any(|&v| v != 0) || c.blocks[24] != [0; 16]));
        Self {
            limit: 2 * level + inner,
            inner,
            hev,
            sub,
        }
    }
}

pub(super) fn apply<const N: usize>(
    pixels: &mut [u8],
    stride: usize,
    row: usize,
    filters: &[Filter],
    simple: bool,
) {
    if simple && N == 8 {
        return;
    }
    for (r, line) in filters.chunks_exact(stride / N).enumerate() {
        let y = (row + r) * N;
        for (x, &f) in line.iter().enumerate() {
            let start = y * stride + x * N;
            macroblock::<N>(pixels, start, stride, [x > 0, y > 0], f, simple);
        }
    }
}

/// Filter the macroblock at `start` and, where `edges` says there is one, its edge with the one to its left and
/// the one above.
#[inline]
pub(super) fn macroblock<const N: usize>(
    pixels: &mut [u8],
    start: usize,
    stride: usize,
    edges: [bool; 2],
    f: Filter,
    simple: bool,
) {
    if f.limit == 0 {
        return;
    }
    if edges[0] {
        vertical::<N, true>(pixels, start - 4, stride, f, simple);
    }
    if f.sub {
        for dx in (0..N - 4).step_by(4) {
            vertical::<N, false>(pixels, start + dx, stride, f, simple);
        }
    }
    if edges[1] {
        horizontal::<N, true>(pixels, start - 4 * stride, stride, f, simple);
    }
    if f.sub {
        for dy in (0..N - 4).step_by(4) {
            horizontal::<N, false>(pixels, start + dy * stride, stride, f, simple);
        }
    }
}

#[inline]
fn vertical<const N: usize, const OUTER: bool>(
    pixels: &mut [u8],
    start: usize,
    stride: usize,
    f: Filter,
    simple: bool,
) {
    let rows: [[u8; 8]; N] =
        std::array::from_fn(|i| *pixels[start + i * stride..].first_chunk().unwrap());
    let mut cols = std::array::from_fn(|x| std::array::from_fn(|y| rows[y][x]));
    edge::<N, OUTER>(&mut cols, f, simple);
    for i in 0..N {
        let row: [u8; 8] = std::array::from_fn(|x| cols[x][i]);
        pixels[start + i * stride..][..8].copy_from_slice(&row);
    }
}

#[inline]
fn horizontal<const N: usize, const OUTER: bool>(
    pixels: &mut [u8],
    start: usize,
    stride: usize,
    f: Filter,
    simple: bool,
) {
    let mut rows = std::array::from_fn(|i| *pixels[start + i * stride..].first_chunk().unwrap());
    edge::<N, OUTER>(&mut rows, f, simple);
    let skip = if OUTER { 1 } else { 2 };
    for (i, r) in rows.iter().enumerate().take(8 - skip).skip(skip) {
        pixels[start + i * stride..][..N].copy_from_slice(r);
    }
}

/// Eight samples straddle the edge, with one independent lane per row or column.
#[inline]
fn edge<const N: usize, const OUTER: bool>(v: &mut [[u8; N]; 8], f: Filter, simple: bool) {
    let limit = i16::from(f.limit) + if OUTER { 4 } else { 0 };
    let [p3, p2, p1, p0, q0, q1, q2, q3] = v;
    for i in 0..N {
        let [a, b, c, d] = [p3[i], p2[i], p1[i], p0[i]];
        let [e, g, h, j] = [q0[i], q1[i], q2[i], q3[i]];
        let near = c.abs_diff(d).max(e.abs_diff(g));
        let far = a
            .abs_diff(b)
            .max(b.abs_diff(c))
            .max(g.abs_diff(h))
            .max(h.abs_diff(j));
        let change = 2 * i16::from(d.abs_diff(e)) + i16::from(c.abs_diff(g) / 2);
        let enable = (change <= limit) & (simple | (near.max(far) <= f.inner));
        let sharp = simple | (near > f.hev);
        let clip = |n: i16| n.clamp(-128, 127);
        let adjust = |p: u8, n: i16| (i16::from(p) + n).clamp(0, 255) as u8;
        let outer = if OUTER | sharp {
            clip(i16::from(c) - i16::from(g))
        } else {
            0
        };
        let w = if enable {
            clip(outer + 3 * (i16::from(e) - i16::from(d)))
        } else {
            0
        };
        let mut q = clip(w + 4) >> 3;
        let mut p = clip(w + 3) >> 3;
        let next = if OUTER {
            let smooth = if sharp { 0 } else { w };
            let wide = (27 * smooth + 63) >> 7;
            if !sharp {
                p = wide;
                q = wide;
            }
            let last = (9 * smooth + 63) >> 7;
            p2[i] = adjust(b, last);
            q2[i] = adjust(h, -last);
            (18 * smooth + 63) >> 7
        } else if sharp {
            0
        } else {
            (q + 1) >> 1
        };
        p1[i] = adjust(c, next);
        p0[i] = adjust(d, p);
        q0[i] = adjust(e, -q);
        q1[i] = adjust(g, -next);
    }
}
