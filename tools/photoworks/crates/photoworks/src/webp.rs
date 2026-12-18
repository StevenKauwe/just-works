//! WebP (RFC 9649), walked chunk by chunk inside its RIFF container. Kept: the image data (`VP8 `, `VP8L`, `ALPH`),
//! the extended header (`VP8X`), the colour profile (`ICCP`) and animation (`ANIM`, and each frame's `ANMF` header
//! and image data). `EXIF`, `XMP ` and every other chunk, at the top or inside a frame, go, and so does anything
//! after the RIFF container. Padding is written as zero. The orientation comes back as a minimal `EXIF` chunk where
//! the original was, which only an extended (`VP8X`) file can hold.
use crate::{Clean, Error, Format, Found, Kind, le32};

const KEEP: [&[u8; 4]; 6] = [b"VP8X", b"VP8 ", b"VP8L", b"ALPH", b"ICCP", b"ANIM"];
/// What a frame (`ANMF`) holds after its 16-byte header.
const KEEP_IN_FRAME: [&[u8; 4]; 3] = [b"VP8 ", b"VP8L", b"ALPH"];
const FRAME_HEADER: usize = 16;

/// VP8X flags (RFC 9649, section 2.7): which optional chunks the file holds.
const FLAG_EXIF: u8 = 0x08;
const FLAG_XMP: u8 = 0x04;

pub fn scrub(b: &[u8]) -> Result<Clean, Error> {
    let mut found = Found::default();
    let size = le32(b, 4).ok_or(Error::Unknown)? as usize;
    let riff_end = size
        .checked_add(8)
        .filter(|&end| end <= b.len())
        .ok_or_else(|| Error::Truncated("it ends inside its RIFF container".into()))?;
    if size % 2 == 1 || size < 4 {
        return Err(Error::Malformed(format!("a RIFF size of {size}")));
    }
    let mut out = Vec::with_capacity(riff_end);
    out.extend_from_slice(b"RIFF\0\0\0\0WEBP");
    let mut vp8x = None;
    let mut exif = false;
    for (at, kind, data) in chunks(b, 12, riff_end)? {
        if kind == b"VP8X" {
            if vp8x.is_some() || out.len() != 12 || data.len() < 10 {
                return Err(Error::Malformed("VP8X is not the first chunk, once".into()));
            }
            vp8x = Some(out.len());
        }
        if KEEP.contains(&kind) {
            put(&mut out, kind, data);
            continue;
        }
        let bytes = 8 + data.len() + data.len() % 2;
        match kind {
            b"ANMF" => {
                let header = data.get(..FRAME_HEADER).ok_or_else(|| {
                    Error::Malformed(format!("a frame shorter than its header at byte {at}"))
                })?;
                let mut frame = header.to_vec();
                for (_, kind, data) in chunks(data, FRAME_HEADER, data.len())? {
                    if KEEP_IN_FRAME.contains(&kind) {
                        put(&mut frame, kind, data);
                    } else {
                        found.text(Kind::Other, data, 8 + data.len() + data.len() % 2);
                    }
                }
                put(&mut out, b"ANMF", &frame);
            }
            // a TIFF block (some writers put Exif's own "Exif\0\0" in front of it)
            b"EXIF" => {
                let block = found.exif(data.strip_prefix(b"Exif\0\0").unwrap_or(data), bytes);
                if let Some(block) = block.filter(|_| vp8x.is_some()) {
                    put(&mut out, b"EXIF", &block);
                    exif = true;
                }
            }
            b"XMP " => found.text(Kind::Xmp, data, bytes),
            _ => found.text(Kind::Other, data, bytes),
        }
    }
    if riff_end < b.len() {
        found.remove(Kind::AfterEnd, b.len() - riff_end);
    }
    match vp8x {
        Some(at) => {
            let flags = &mut out[at + 8];
            *flags &= !(FLAG_EXIF | FLAG_XMP);
            if exif {
                *flags |= FLAG_EXIF;
            }
        }
        // a simple file has no place for an orientation, and no viewer reads one there
        None => found.orientation = None,
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(found.finish(out, Format::Webp))
}

/// A chunk: where it starts, its name and its data (without padding).
type Chunk<'a> = (usize, &'a [u8; 4], &'a [u8]);

/// The chunks of `b[from..end]`.
fn chunks(b: &[u8], from: usize, end: usize) -> Result<Vec<Chunk<'_>>, Error> {
    let mut all = Vec::new();
    let mut pos = from;
    while pos < end {
        if pos + 8 > end {
            return Err(Error::Truncated(format!(
                "it ends in the chunk header at byte {pos}"
            )));
        }
        let kind: &[u8; 4] = b[pos..pos + 4].try_into().expect("four bytes");
        let len = le32(b, pos + 4).expect("inside") as usize;
        // chunks are padded to an even size
        let next = len
            .checked_add(len % 2)
            .and_then(|padded| (pos + 8).checked_add(padded))
            .filter(|&next| next <= end)
            .ok_or_else(|| Error::Truncated(format!("it ends in the chunk at byte {pos}")))?;
        all.push((pos, kind, &b[pos + 8..pos + 8 + len]));
        pos = next;
    }
    Ok(all)
}

/// Write a chunk, padded with a zero byte to an even size.
fn put(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(kind);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}
