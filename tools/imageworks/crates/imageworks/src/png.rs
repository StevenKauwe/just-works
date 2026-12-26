//! A PNG encoder that uses every core. Bands of rows are filtered (each row by the filter with the smallest sum of
//! absolute values, like libpng's adaptive choice) and deflated at zlib level 6 in parallel. Each band's stream
//! starts primed with the 32 KiB of filtered data before it and ends on a sync flush, so the bands join into one
//! zlib stream that compresses about as well as a serial one (pigz's method).
use flate2::{Compress, Compression, FlushCompress};
use rayon::prelude::*;

const WINDOW: usize = 32 * 1024;

/// Encode 8-bit grey (`channels` 1), RGB (3) or RGBA (4) as PNG, with an optional ICC profile.
pub fn encode(
    pixels: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    icc: Option<&[u8]>,
) -> Vec<u8> {
    encode_in(
        pixels,
        width,
        height,
        channels,
        icc,
        bands(height, width * channels),
    )
}

/// [`encode`] in `bands` bands of rows.
pub(crate) fn encode_in(
    pixels: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    icc: Option<&[u8]>,
    bands: usize,
) -> Vec<u8> {
    let parts = pack(pixels, height, width * channels, channels, bands);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&(width as u32).to_be_bytes());
    header.extend_from_slice(&(height as u32).to_be_bytes());
    header.extend_from_slice(&[8, [0, 4, 2, 6][channels - 1], 0, 0, 0]);
    chunk(&mut out, b"IHDR", &[&header]);
    if let Some(icc) = icc {
        let packed = deflate(icc, &[], true);
        chunk(
            &mut out,
            b"iCCP",
            &[
                b"ICC Profile\0\0",
                &[0x78, 0x9c],
                &packed,
                &simd_adler32::adler32(&icc).to_be_bytes(),
            ],
        );
    }
    for part in &parts {
        chunk(&mut out, b"IDAT", &[part]);
    }
    chunk(&mut out, b"IEND", &[]);
    out
}

/// The filtered and deflated rows as one zlib stream: a PNG's image data, which is also a PDF's.
pub fn image_data(pixels: &[u8], width: usize, height: usize, channels: usize) -> Vec<u8> {
    let stride = width * channels;
    pack(pixels, height, stride, channels, bands(height, stride)).concat()
}

/// That stream in `bands` parts.
fn pack(
    pixels: &[u8],
    height: usize,
    stride: usize,
    channels: usize,
    bands: usize,
) -> Vec<Vec<u8>> {
    let rows_per = height.div_ceil(bands);
    let ranges: Vec<_> = (0..height)
        .step_by(rows_per)
        .map(|top| top..(top + rows_per).min(height))
        .collect();
    let filtered: Vec<Vec<u8>> = map(&ranges, |rows| {
        filter(pixels, stride, channels, rows.clone())
    });
    let deflated: Vec<(Vec<u8>, u32)> = map(&(0..ranges.len()).collect::<Vec<_>>(), |&n| {
        let prior = n.checked_sub(1).map_or(&[][..], |p| {
            &filtered[p][filtered[p].len().saturating_sub(WINDOW)..]
        });
        let last = n + 1 == ranges.len();
        (
            deflate(&filtered[n], prior, last),
            simd_adler32::adler32(&filtered[n].as_slice()),
        )
    });
    let adler = deflated
        .iter()
        .zip(&filtered)
        .fold(1, |sum, ((_, band), data)| combine(sum, *band, data.len()));

    let mut parts: Vec<Vec<u8>> = deflated.into_iter().map(|(data, _)| data).collect();
    parts[0].splice(..0, [0x78, 0x9c]);
    let last = parts.len() - 1;
    parts[last].extend_from_slice(&adler.to_be_bytes());
    parts
}

fn map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    items.par_iter().map(f).collect()
}

/// A band per 512 KiB of pixels: enough work for every core, and the same file on any machine.
fn bands(height: usize, stride: usize) -> usize {
    (height * stride)
        .div_ceil(512 * 1024)
        .clamp(1, height.min(64))
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], parts: &[&[u8]]) {
    let len: usize = parts.iter().map(|p| p.len()).sum();
    out.extend_from_slice(&(len as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    for part in parts {
        out.extend_from_slice(part);
    }
    let crc = crc32fast::hash(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Raw deflate of `data` at level 6 after `prior` as its dictionary, ending on a sync flush or, if `last`, the end.
fn deflate(data: &[u8], prior: &[u8], last: bool) -> Vec<u8> {
    let mut z = Compress::new(Compression::new(6), false);
    if !prior.is_empty() {
        z.set_dictionary(prior)
            .expect("a raw stream takes a dictionary");
    }
    let mut out = Vec::with_capacity(data.len() / 2 + 1024);
    let flush = if last {
        FlushCompress::Finish
    } else {
        FlushCompress::Sync
    };
    loop {
        let read = z.total_in() as usize;
        out.reserve(64 * 1024);
        let status = z
            .compress_vec(&data[read..], &mut out, flush)
            .expect("deflate");
        let done = if last {
            status == flate2::Status::StreamEnd
        } else {
            z.total_in() as usize == data.len() && out.len() < out.capacity()
        };
        if done {
            return out;
        }
    }
}

/// zlib's adler32_combine: the checksum of A then B from theirs and B's length.
fn combine(a: u32, b: u32, len_b: usize) -> u32 {
    const BASE: u64 = 65_521;
    let rem = len_b as u64 % BASE;
    let (a, b) = (u64::from(a), u64::from(b));
    let mut sum1 = a & 0xffff;
    let mut sum2 = rem * sum1 % BASE;
    sum1 += (b & 0xffff) + BASE - 1;
    sum2 += (a >> 16) + (b >> 16) + BASE - rem;
    sum1 %= BASE;
    sum2 %= BASE;
    (sum1 | sum2 << 16) as u32
}

/// Filter `rows`, each with the filter whose output has the smallest sum of absolute (signed) bytes.
fn filter(pixels: &[u8], stride: usize, bpp: usize, rows: std::ops::Range<usize>) -> Vec<u8> {
    let mut out = Vec::with_capacity(rows.len() * (stride + 1));
    let zero = vec![0u8; stride];
    let mut best = vec![0u8; stride];
    let mut trial = vec![0u8; stride];
    for y in rows {
        let row = &pixels[y * stride..(y + 1) * stride];
        let up = if y == 0 {
            &zero[..]
        } else {
            &pixels[(y - 1) * stride..y * stride]
        };
        let mut best_kind = 0;
        let mut best_score = u64::MAX;
        for kind in 0..5u8 {
            apply(kind, row, up, bpp, &mut trial);
            let score: u64 = trial
                .iter()
                .map(|&b| u64::from((b as i8).unsigned_abs()))
                .sum();
            if score < best_score {
                best_score = score;
                best_kind = kind;
                std::mem::swap(&mut best, &mut trial);
            }
        }
        out.push(best_kind);
        out.extend_from_slice(&best);
    }
    out
}

fn apply(kind: u8, row: &[u8], up: &[u8], bpp: usize, out: &mut [u8]) {
    match kind {
        0 => out.copy_from_slice(row),
        1 => {
            out[..bpp].copy_from_slice(&row[..bpp]);
            for i in bpp..row.len() {
                out[i] = row[i].wrapping_sub(row[i - bpp]);
            }
        }
        2 => {
            for i in 0..row.len() {
                out[i] = row[i].wrapping_sub(up[i]);
            }
        }
        3 => {
            for i in 0..row.len() {
                let left = if i >= bpp { u16::from(row[i - bpp]) } else { 0 };
                out[i] = row[i].wrapping_sub(((left + u16::from(up[i])) / 2) as u8);
            }
        }
        _ => {
            for i in 0..row.len() {
                let (a, c) = if i >= bpp {
                    (row[i - bpp], up[i - bpp])
                } else {
                    (0, 0)
                };
                out[i] = row[i].wrapping_sub(paeth(a, up[i], c));
            }
        }
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i16::from(a), i16::from(b), i16::from(c));
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}
