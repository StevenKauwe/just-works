//! VP8 keyframes only. Derived from image-webp 0.2.5 (image-rs).
//! Copyright the image-webp contributors. MIT OR Apache-2.0.
//! See tools/imageworks/LICENSE-image-webp and the repository's LICENSE-APACHE.
mod color;
pub(crate) mod encode;
mod entropy;
mod filter;
mod pixels;
mod tables;
#[cfg(test)]
mod tests;
mod wave;
mod write;

use entropy::{Coeffs, Context, Reader};
use filter::Filter;
use pixels::Plane;
use rayon::prelude::*;
use tables::{AC_QUANT, COEFF_PROBS, COEFF_UPDATE_PROBS, DC_QUANT, Tables};

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Dc,
    Vertical,
    Horizontal,
    TrueMotion,
    Split,
}

// The order indexes the 4×4 probability table.
#[derive(Clone, Copy, Default)]
enum Intra {
    #[default]
    Dc,
    Tm,
    Ve,
    He,
    Ld,
    Rd,
    Vr,
    Vl,
    Hd,
    Hu,
}

#[derive(Clone, Copy, Default)]
struct Modes {
    y: Mode,
    uv: Mode,
    sub: [Intra; 16],
    segment: u8,
    skip: bool,
}

#[derive(Clone, Copy, Default)]
struct Segment {
    y: [i32; 2],
    y2: [i32; 2],
    uv: [i32; 2],
    level: [u8; 2],
}

struct Header {
    segments: [Segment; 4],
    map: Option<[u8; 3]>,
    skip: Option<u8>,
    simple: bool,
    sharpness: u8,
    probs: Tables,
}

struct Decoder<'a> {
    width: usize,
    height: usize,
    header: Header,
    modes: Reader<'a>,
    tokens: Vec<Reader<'a>>,
    above: Vec<[Intra; 4]>,
    context: Vec<Context>,
}

fn le24(bytes: &[u8]) -> usize {
    usize::from(bytes[0]) | (usize::from(bytes[1]) << 8) | (usize::from(bytes[2]) << 16)
}

impl<'a> Decoder<'a> {
    fn new(data: &'a [u8], width: usize, height: usize) -> Option<Self> {
        let (tag, data) = data.split_at_checked(10)?;
        if tag[0] & 1 != 0
            || tag[3..6] != [0x9d, 1, 0x2a]
            || usize::from(u16::from_le_bytes([tag[6], tag[7]]) & 0x3fff) != width
            || usize::from(u16::from_le_bytes([tag[8], tag[9]]) & 0x3fff) != height
            || width == 0
            || height == 0
        {
            return None;
        }
        let (first, data) = data.split_at_checked(le24(tag) >> 5)?;
        let mut modes = Reader::new(first);
        let (header, n) = Header::read(&mut modes)?;
        let (lengths, mut data) = data.split_at_checked(3 * (n - 1))?;
        let mut tokens = Vec::with_capacity(n);
        for len in lengths.as_chunks::<3>().0 {
            let (part, rest) = data.split_at_checked(le24(len))?;
            tokens.push(Reader::new(part));
            data = rest;
        }
        tokens.push(Reader::new(data));
        let cols = width.div_ceil(16);
        Some(Self {
            width,
            height,
            header,
            modes,
            tokens,
            above: vec![[Intra::Dc; 4]; cols],
            context: vec![Context::default(); cols],
        })
    }
}

impl Header {
    fn read(r: &mut Reader<'_>) -> Option<(Self, usize)> {
        if r.flag() {
            return None;
        }
        r.flag(); // Clamping hint.
        let mut absolute = false;
        let mut quant = [0; 4];
        let mut filter = [0; 4];
        let mut map = None;
        if r.flag() {
            let update_map = r.flag();
            if r.flag() {
                absolute = r.flag();
                quant = std::array::from_fn(|_| r.delta(7));
                filter = std::array::from_fn(|_| r.delta(6));
            }
            if update_map {
                map = Some(std::array::from_fn(|_| {
                    if r.flag() { r.literal(8) } else { 255 }
                }));
            }
        }
        let simple = r.flag();
        let level = i32::from(r.literal(6));
        let sharpness = r.literal(3);
        let mut deltas = [0; 8];
        if r.flag() && r.flag() {
            deltas = std::array::from_fn(|_| r.delta(6));
        }
        let n = 1 << r.literal(2);
        let base = i32::from(r.literal(7));
        let [ydc, y2dc, y2ac, uvdc, uvac] = std::array::from_fn(|_| r.delta(4));
        let segments = std::array::from_fn(|i| {
            let q = quant[i] + if absolute { 0 } else { base };
            let dc = |d: i32| i32::from(DC_QUANT[(q + d).clamp(0, 127) as usize]);
            let ac = |d: i32| i32::from(AC_QUANT[(q + d).clamp(0, 127) as usize]);
            let f = (filter[i] + if absolute { 0 } else { level }).clamp(0, 63) + deltas[0];
            Segment {
                y: [dc(ydc), ac(0)],
                y2: [dc(y2dc) * 2, (ac(y2ac) * 155 / 100).max(8)],
                uv: [dc(uvdc).min(132), ac(uvac)],
                level: if level == 0 {
                    [0; 2]
                } else {
                    [f.clamp(0, 63) as u8, (f + deltas[4]).clamp(0, 63) as u8]
                },
            }
        });
        r.flag(); // No following frames to inherit probabilities.
        let mut probs = COEFF_PROBS;
        for (table, update) in probs
            .iter_mut()
            .flatten()
            .flatten()
            .flatten()
            .zip(COEFF_UPDATE_PROBS.iter().flatten().flatten().flatten())
        {
            if r.bit(*update) {
                *table = r.literal(8);
            }
        }
        let skip = r.flag().then(|| r.literal(8));
        r.check()?;
        Some((
            Self {
                segments,
                map,
                skip,
                simple,
                sharpness,
                probs,
            },
            n,
        ))
    }
}

// A multiple of every possible partition count, so each band starts in partition zero.
const ROWS: usize = 8;

#[derive(Default)]
struct Band {
    row: usize,
    modes: Vec<Modes>,
    coeffs: Vec<Coeffs>,
    filters: Vec<Filter>,
}

impl Band {
    fn read(
        &mut self,
        parts: &mut [Reader<'_>],
        header: &Header,
        above: &mut [Context],
    ) -> Option<()> {
        self.coeffs.clear();
        self.coeffs.resize(self.modes.len(), Coeffs::default());
        read_tokens(parts, &header.probs, above, self)?;
        self.filters.clear();
        self.filters.extend(
            self.modes
                .iter()
                .zip(&self.coeffs)
                .map(|(m, c)| Filter::new(header, m, c)),
        );
        Some(())
    }
}

struct Frame {
    planes: [Plane; 3],
    width: usize,
    height: usize,
}

impl Decoder<'_> {
    /// Modes, tokens, reconstruction and filtering advance one band at a time.
    /// Joins never wait for work that hasn't been scheduled, even with one worker.
    fn decode(mut self) -> Option<Frame> {
        let (width, height) = (self.width, self.height);
        let cols = width.div_ceil(16);
        let rows = height.div_ceil(16);
        let mut planes = std::array::from_fn(|i| {
            let n = if i == 0 { 16 } else { 8 };
            Plane::new(cols * n, rows * n)
        });
        let mut current = Band::default();
        let mut prev = Band::default();
        let mut filter_row = 0;
        let mut filters = Vec::new();
        let header = &self.header;
        // Three empty bands drain the pipeline. At most two bands need coefficients.
        for row in (0..rows + 3 * ROWS).step_by(ROWS) {
            let row = row.min(rows);
            let count = (rows - row).min(ROWS) * cols;
            let mut next = Band {
                row,
                modes: vec![Modes::default(); count],
                ..Band::default()
            };
            let (tokens, (modes, ())) = rayon::join(
                || current.read(&mut self.tokens, header, &mut self.context),
                || {
                    rayon::join(
                        || self.modes.modes(header, &mut self.above, &mut next.modes),
                        || {
                            planes.par_iter_mut().enumerate().for_each(|(i, p)| {
                                if i == 0 {
                                    p.process::<16>(i, header, &prev, filter_row, &filters)
                                } else {
                                    p.process::<8>(i, header, &prev, filter_row, &filters)
                                }
                            })
                        },
                    )
                },
            );
            tokens?;
            modes?;
            next.coeffs = prev.coeffs;
            next.filters = filters;
            filter_row = prev.row;
            filters = prev.filters;
            prev = current;
            current = next;
        }
        Some(Frame {
            planes,
            width,
            height,
        })
    }
}

impl Plane {
    fn process<const N: usize>(
        &mut self,
        channel: usize,
        h: &Header,
        prev: &Band,
        row: usize,
        filters: &[Filter],
    ) {
        let stride = self.top.len() - 4;
        let (before, after) = self.pixels.split_at_mut(prev.row * stride * N);
        rayon::join(
            || {
                pixels::reconstruct::<N>(
                    &mut after[..prev.modes.len() * N * N],
                    &mut self.top,
                    prev.row,
                    channel,
                    h,
                    &prev.modes,
                    &prev.coeffs,
                )
            },
            || filter::apply::<N>(before, stride, row, filters, h.simple),
        );
    }
}

fn read_tokens(
    parts: &mut [Reader<'_>],
    probs: &Tables,
    above: &mut [Context],
    band: &mut Band,
) -> Option<()> {
    let cols = above.len();
    let n = parts.len();
    if n == 1 || rayon::current_num_threads() == 1 {
        for (r, (m, c)) in band
            .modes
            .chunks_exact(cols)
            .zip(band.coeffs.chunks_exact_mut(cols))
            .enumerate()
        {
            parts[r % n].tokens(probs, above, &mut [0; 9], m, c)?;
        }
        return Some(());
    }
    // Advance the rows on a diagonal. Each task owns a different token
    // partition and the contexts for the columns completed by the row above.
    let step = cols.div_ceil(2 * n);
    let stripes = cols.div_ceil(step);
    for (modes, coeffs) in band
        .modes
        .chunks(n * cols)
        .zip(band.coeffs.chunks_mut(n * cols))
    {
        let mut left = [[0; 9]; 8];
        let rows = modes.len() / cols;
        for d in 0..rows + stripes - 1 {
            let end = rows.min(d + 1);
            parts[..end]
                .par_iter_mut()
                .zip(&mut left)
                .zip(coeffs.par_chunks_exact_mut(cols))
                .enumerate()
                .rev()
                .zip(above.par_chunks_mut(step).skip(d + 1 - end))
                .try_for_each(|((r, ((reader, left), out)), top)| {
                    let x = (d - r) * step;
                    let at = r * cols + x;
                    reader.tokens(
                        probs,
                        top,
                        left,
                        &modes[at..at + top.len()],
                        &mut out[x..x + top.len()],
                    )
                })?;
        }
    }
    Some(())
}

pub(super) fn decode(
    data: &[u8],
    alpha: Option<&[u8]>,
    width: u32,
    height: u32,
    mut limits: image::Limits,
) -> Option<image::DynamicImage> {
    let (w, h) = (width as usize, height as usize);
    let decoder = Decoder::new(data, w, h)?;
    // The caller reserved the output. The temporary VP8L buffer for alpha
    // fits the same reservation because it is freed before rendering.
    let padded = w.next_multiple_of(16) * h.next_multiple_of(16);
    let band = ROWS * w.div_ceil(16);
    let scratch =
        band * (2 * size_of::<Coeffs>() + 3 * size_of::<Modes>() + 3 * size_of::<Filter>());
    limits.reserve_usize(padded * 3 / 2 + scratch).ok()?;
    let (frame, alpha) = rayon::join(
        || decoder.decode(),
        || match alpha {
            None => Some(None),
            Some(data) => color::alpha(data, w, h, limits).map(Some),
        },
    );
    Some(frame?.render(alpha?.as_deref()))
}
