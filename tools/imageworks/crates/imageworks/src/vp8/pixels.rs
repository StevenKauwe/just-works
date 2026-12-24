//! Prediction uses unfiltered neighbours. Save just their borders so the
//! preceding rows can be filtered while we reconstruct the next ones.
use super::{Header, Intra, Mode, Modes, entropy::Coeffs};

pub(super) struct Plane {
    pub pixels: Vec<u8>,
    pub top: Vec<u8>,
}

impl Plane {
    pub fn new(stride: usize, lines: usize) -> Self {
        Self {
            pixels: vec![0; stride * lines],
            top: vec![127; stride + 4],
        }
    }
}

pub(super) fn reconstruct<const N: usize>(
    pixels: &mut [u8],
    top: &mut [u8],
    row: usize,
    channel: usize,
    header: &Header,
    modes: &[Modes],
    coeffs: &[Coeffs],
) {
    let stride = top.len() - 4;
    let cols = stride / N;
    for (r, (line, ms)) in pixels
        .chunks_exact_mut(stride * N)
        .zip(modes.chunks_exact(cols))
        .enumerate()
    {
        let first = row + r == 0;
        let mut left = [129; N];
        let mut corner = if first { 127 } else { 129 };
        let last = top[stride - 1];
        top[stride..].fill(last);
        for (x, m) in ms.iter().enumerate() {
            let c = &coeffs[r * cols + x];
            let segment = &header.segments[m.segment as usize];
            let above = &top[x * N..];
            let up: &[u8; N] = above.first_chunk().unwrap();
            let mode = if channel == 0 { m.y } else { m.uv };
            let mut tile = [[0; N]; N];
            if mode == Mode::Split {
                split(&mut tile, above, &left, corner, m, c, segment.y);
            } else {
                predict(&mut tile, mode, up, &left, corner, first, x == 0);
                if !m.skip {
                    let dc = if channel == 0 {
                        luma_dc(c, segment.y2)
                    } else {
                        [0; 16]
                    };
                    let q = if channel == 0 { segment.y } else { segment.uv };
                    let base = [0, 16, 20][channel];
                    for (i, &v) in dc.iter().enumerate().take(N * N / 16) {
                        let k = base + i;
                        if c.ends[k] == 0 && v == 0 {
                            continue;
                        }
                        let x = i % (N / 4) * 4;
                        let y = i / (N / 4) * 4;
                        let mut block =
                            std::array::from_fn(|r| tile[y + r][x..x + 4].try_into().unwrap());
                        add(&mut block, &c.blocks[k], q, v, c.ends[k]);
                        for (r, b) in block.iter().enumerate() {
                            tile[y + r][x..x + 4].copy_from_slice(b);
                        }
                    }
                }
            }
            corner = up[N - 1];
            top[x * N..][..N].copy_from_slice(&tile[N - 1]);
            for (i, src) in tile.iter().enumerate() {
                left[i] = src[N - 1];
                line[i * stride + x * N..][..N].copy_from_slice(src);
            }
        }
    }
}

pub(super) fn predict<const N: usize>(
    tile: &mut [[u8; N]; N],
    mode: Mode,
    up: &[u8; N],
    left: &[u8; N],
    corner: u8,
    first: bool,
    start: bool,
) {
    match mode {
        Mode::Dc => {
            let sum = |v: &[u8; N]| v.iter().map(|&a| usize::from(a)).sum::<usize>();
            let v = match (first, start) {
                (true, true) => 128,
                (false, true) => (sum(up) + N / 2) / N,
                (true, false) => (sum(left) + N / 2) / N,
                _ => (sum(left) + sum(up) + N) / (2 * N),
            };
            tile.fill([v as u8; N]);
        }
        Mode::Vertical => tile.fill(*up),
        Mode::Horizontal => *tile = left.map(|l| [l; N]),
        Mode::TrueMotion => *tile = motion(up, left, corner),
        Mode::Split => unreachable!(),
    }
}

fn motion<const N: usize>(up: &[u8; N], left: &[u8; N], corner: u8) -> [[u8; N]; N] {
    left.map(|l| up.map(|u| (i16::from(l) + i16::from(u) - i16::from(corner)).clamp(0, 255) as u8))
}

/// The last subblock of each row borrows its upper right pixels from the
/// macroblock above and to the right, even below the first row.
fn split<const N: usize>(
    tile: &mut [[u8; N]; N],
    above: &[u8],
    left: &[u8; N],
    corner: u8,
    m: &Modes,
    c: &Coeffs,
    q: [i32; 2],
) {
    let (up, rest) = above.split_first_chunk::<N>().unwrap();
    let right = rest.first_chunk::<4>().unwrap();
    for i in 0..16 {
        let x = (i % 4) * 4;
        let y = (i / 4) * 4;
        let line = if y == 0 { up } else { &tile[y - 1] };
        let p = if x > 0 {
            line[x - 1]
        } else if y > 0 {
            left[y - 1]
        } else {
            corner
        };
        let u = line[x..].first_chunk::<4>().unwrap();
        let r = if x == 12 {
            right
        } else {
            line[x + 4..].first_chunk().unwrap()
        };
        let l = std::array::from_fn(|j| {
            if x == 0 {
                left[y + j]
            } else {
                tile[y + j][x - 1]
            }
        });
        let mut block = intra(m.sub[i], p, *u, *r, l);
        if c.ends[i] != 0 {
            add(&mut block, &c.blocks[i], q, 0, c.ends[i]);
        }
        for (j, b) in block.iter().enumerate() {
            tile[y + j][x..x + 4].copy_from_slice(b);
        }
    }
}

fn avg(a: u8, b: u8) -> u8 {
    (u16::from(a) + u16::from(b)).div_ceil(2) as u8
}
fn smooth(a: u8, b: u8, c: u8) -> u8 {
    ((u16::from(a) + 2 * u16::from(b) + u16::from(c) + 2) >> 2) as u8
}

pub(super) fn intra(
    mode: Intra,
    p: u8,
    up: [u8; 4],
    right: [u8; 4],
    left: [u8; 4],
) -> [[u8; 4]; 4] {
    let [a, b, c, d] = up;
    let [e, f, g, h] = right;
    let [i, j, k, l] = left;
    match mode {
        Intra::Dc => {
            let sum = up.into_iter().chain(left).map(u16::from).sum::<u16>();
            [[((sum + 4) >> 3) as u8; 4]; 4]
        }
        Intra::Tm => motion(&up, &left, p),
        Intra::Ve => {
            [[
                smooth(p, a, b),
                smooth(a, b, c),
                smooth(b, c, d),
                smooth(c, d, e),
            ]; 4]
        }
        Intra::He => [
            smooth(p, i, j),
            smooth(i, j, k),
            smooth(j, k, l),
            smooth(k, l, l),
        ]
        .map(|v| [v; 4]),
        Intra::Ld | Intra::Rd => {
            let s = if matches!(mode, Intra::Ld) {
                [a, b, c, d, e, f, g, h, h]
            } else {
                [l, k, j, i, p, a, b, c, d]
            };
            std::array::from_fn(|y| {
                std::array::from_fn(|x| {
                    let t = x + if matches!(mode, Intra::Ld) { y } else { 3 - y };
                    smooth(s[t], s[t + 1], s[t + 2])
                })
            })
        }
        Intra::Vr => [
            [avg(p, a), avg(a, b), avg(b, c), avg(c, d)],
            [
                smooth(i, p, a),
                smooth(p, a, b),
                smooth(a, b, c),
                smooth(b, c, d),
            ],
            [smooth(j, i, p), avg(p, a), avg(a, b), avg(b, c)],
            [
                smooth(k, j, i),
                smooth(i, p, a),
                smooth(p, a, b),
                smooth(a, b, c),
            ],
        ],
        Intra::Vl => [
            [avg(a, b), avg(b, c), avg(c, d), avg(d, e)],
            [
                smooth(a, b, c),
                smooth(b, c, d),
                smooth(c, d, e),
                smooth(d, e, f),
            ],
            [avg(b, c), avg(c, d), avg(d, e), smooth(e, f, g)],
            [
                smooth(b, c, d),
                smooth(c, d, e),
                smooth(d, e, f),
                smooth(f, g, h),
            ],
        ],
        Intra::Hd => [
            [avg(i, p), smooth(i, p, a), smooth(p, a, b), smooth(a, b, c)],
            [avg(j, i), smooth(j, i, p), avg(i, p), smooth(i, p, a)],
            [avg(k, j), smooth(k, j, i), avg(j, i), smooth(j, i, p)],
            [avg(l, k), smooth(l, k, j), avg(k, j), smooth(k, j, i)],
        ],
        Intra::Hu => [
            [avg(i, j), smooth(i, j, k), avg(j, k), smooth(j, k, l)],
            [avg(j, k), smooth(j, k, l), avg(k, l), smooth(k, l, l)],
            [avg(k, l), smooth(k, l, l), l, l],
            [l; 4],
        ],
    }
}

fn luma_dc(c: &Coeffs, q: [i32; 2]) -> [i32; 16] {
    if c.ends[24] <= 1 {
        return [(i32::from(c.blocks[24][0]) * q[0] + 3) >> 3; 16];
    }
    transform::<true>(&c.blocks[24], q, 0)
}

#[inline]
fn add(pixels: &mut [[u8; 4]; 4], block: &[i16; 16], q: [i32; 2], dc: i32, end: u8) {
    let residual = if end <= 1 {
        [(i32::from(block[0]) * q[0] + dc + 4) >> 3; 16]
    } else {
        transform::<false>(block, q, dc)
    };
    for (p, v) in pixels.as_flattened_mut().iter_mut().zip(residual) {
        *p = (i32::from(*p) + v).clamp(0, 255) as u8;
    }
}

/// Both transforms run down columns first. Only the cosine products
/// need widening, even for the largest token and quantiser.
#[inline]
pub(super) fn transform<const WALSH: bool>(block: &[i16; 16], q: [i32; 2], dc: i32) -> [i32; 16] {
    let pass = |[a, b, c, d]: [i32; 4]| {
        if WALSH {
            let (s, t, u, v) = (a + d, b + c, b - c, a - d);
            [s + t, v + u, s - t, v - u]
        } else {
            let mul = |v: i32, k: i64| ((i64::from(v) * k) >> 16) as i32;
            let u = mul(b, 35468) - d - mul(d, 20091);
            let v = b + mul(b, 20091) + mul(d, 35468);
            [a + c + v, a - c + u, a - c - u, a + c - v]
        }
    };
    let mut input = block.map(|v| i32::from(v) * q[1]);
    input[0] = i32::from(block[0]) * q[0] + dc;
    let columns: [_; 4] = std::array::from_fn(|x| pass(std::array::from_fn(|y| input[4 * y + x])));
    let mut out = [0; 16];
    for (y, r) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *r = pass(std::array::from_fn(|x| columns[x][y]))
            .map(|v| (v + if WALSH { 3 } else { 4 }) >> 3);
    }
    out
}
