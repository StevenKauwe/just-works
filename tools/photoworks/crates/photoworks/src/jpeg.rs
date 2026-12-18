//! JPEG (ITU-T T.81), walked marker by marker. Kept: the frame, scan, table and restart markers and the compressed
//! data between them, a JFIF header without its thumbnail, the ICC profile (APP2 `ICC_PROFILE`) and Adobe's colour
//! transform (APP14 `Adobe`, which says how to read CMYK and YCCK data). Every other application segment and comment
//! goes, and so does everything after the end-of-image marker. The orientation comes back as a minimal Exif APP1, where
//! the original Exif was.
use crate::{Clean, Error, Format, Found, Kind, be16};

const SOI: u8 = 0xD8;
const EOI: u8 = 0xD9;
const SOS: u8 = 0xDA;
const APP0: u8 = 0xE0;
const APP1: u8 = 0xE1;
const APP2: u8 = 0xE2;
const APP13: u8 = 0xED;
const APP14: u8 = 0xEE;
const COM: u8 = 0xFE;

/// Adobe's APP14 payload.
const ADOBE: usize = 12;
/// A JFIF header up to its thumbnail's size: identifier, version, units, densities.
const JFIF_HEAD: usize = 12;

pub fn scrub(b: &[u8]) -> Result<Clean, Error> {
    let mut found = Found::default();
    let mut out = Vec::with_capacity(b.len());
    out.extend_from_slice(&[0xFF, SOI]);
    let mut pos = 2;
    let mut scanned = false;
    loop {
        // a marker: 0xFF, any number of 0xFF fill bytes, the code
        if pos >= b.len() {
            if scanned {
                break; // cut short in its last scan: keep what is there, as a viewer shows it
            }
            return Err(Error::Truncated("it ends before its first scan".into()));
        }
        if b[pos] != 0xFF {
            return Err(Error::Malformed(format!("no marker at byte {pos}")));
        }
        while b.get(pos) == Some(&0xFF) {
            pos += 1;
        }
        let Some(&code) = b.get(pos) else {
            if scanned {
                break;
            }
            return Err(Error::Truncated(format!(
                "it ends in a marker at byte {pos}"
            )));
        };
        let start = pos - 1;
        pos += 1;
        match code {
            EOI => {
                out.extend_from_slice(&[0xFF, EOI]);
                if pos < b.len() {
                    found.remove(Kind::AfterEnd, b.len() - pos);
                }
                break;
            }
            // markers without a segment: restart (outside a scan they mean nothing, but do no harm) and TEM
            0xD0..=0xD7 | 0x01 => {
                out.extend_from_slice(&[0xFF, code]);
                continue;
            }
            SOI | 0x00 => {
                return Err(Error::Malformed(format!(
                    "marker {code:#04X} at byte {start}"
                )));
            }
            _ => {}
        }
        let len = be16(b, pos)
            .ok_or_else(|| Error::Truncated(format!("it ends in segment {code:#04X}")))?
            as usize;
        if len < 2 {
            return Err(Error::Malformed(format!(
                "segment {code:#04X} of length {len}"
            )));
        }
        let end = pos + len;
        if end > b.len() {
            return Err(Error::Truncated(format!("it ends in segment {code:#04X}")));
        }
        let body = &b[pos + 2..end];
        let segment = end - start;
        pos = end;
        match code {
            // frames, tables, restart interval, number of lines, hierarchical progression, expansion
            0xC0..=0xC3
            | 0xC5..=0xC7
            | 0xC9..=0xCB
            | 0xCD..=0xCF
            | 0xC4
            | 0xCC
            | 0xDB
            | 0xDC
            | 0xDD
            | 0xDE
            | 0xDF => out.extend_from_slice(&b[start..end]),
            SOS => {
                out.extend_from_slice(&b[start..end]);
                // the compressed data runs to the next marker that is neither a stuffed 0xFF00 nor a restart
                let data = pos;
                while pos < b.len() {
                    if b[pos] == 0xFF {
                        match b.get(pos + 1) {
                            Some(0x00 | 0xD0..=0xD7) => pos += 2,
                            _ => break,
                        }
                    } else {
                        pos += 1;
                    }
                }
                out.extend_from_slice(&b[data..pos]);
                scanned = true;
            }
            APP0 if body.starts_with(b"JFIF\0") && body.len() >= JFIF_HEAD + 2 => {
                // the header, with a thumbnail of 0 by 0
                out.extend_from_slice(&[0xFF, APP0, 0, (2 + JFIF_HEAD + 2) as u8]);
                out.extend_from_slice(&body[..JFIF_HEAD]);
                out.extend_from_slice(&[0, 0]);
                if body.len() > JFIF_HEAD + 2 {
                    found.remove(Kind::Thumbnail, body.len() - JFIF_HEAD - 2);
                }
            }
            APP0 if body.starts_with(b"JFXX\0") => found.remove(Kind::Thumbnail, segment),
            APP1 if body.starts_with(b"Exif\0\0") => {
                if let Some(block) = found.exif(&body[6..], segment) {
                    out.extend_from_slice(&[0xFF, APP1, 0, (2 + 6 + block.len()) as u8]);
                    out.extend_from_slice(b"Exif\0\0");
                    out.extend_from_slice(&block);
                }
            }
            APP1 if body.starts_with(b"http://ns.adobe.com/") => {
                found.text(Kind::Xmp, body, segment)
            }
            APP2 if body.starts_with(b"ICC_PROFILE\0") => out.extend_from_slice(&b[start..end]),
            // Adobe's 12 bytes (identifier, version, two flag words, transform); anything after them goes
            APP14 if body.starts_with(b"Adobe") && body.len() >= ADOBE => {
                out.extend_from_slice(&[0xFF, APP14, 0, (2 + ADOBE) as u8]);
                out.extend_from_slice(&body[..ADOBE]);
                if body.len() > ADOBE {
                    found.remove(Kind::Other, body.len() - ADOBE);
                }
            }
            APP13 if body.starts_with(b"Photoshop 3.0\0") => found.remove(Kind::Iptc, segment),
            COM => found.remove(Kind::Comment, segment),
            0xE0..=0xEF => found.text(Kind::Other, body, segment),
            _ => {
                return Err(Error::Unsupported(format!(
                    "marker {code:#04X} at byte {start}"
                )));
            }
        }
    }
    Ok(found.finish(out, Format::Jpeg))
}
