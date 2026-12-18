//! PNG (W3C PNG Third Edition), walked chunk by chunk. Kept: the critical chunks, the ancillary chunks that change
//! how the picture looks (transparency, colour space and profile, gamma, significant bits, HDR metadata, background,
//! pixel size) and the animation chunks of an APNG. Text (`tEXt`, `zTXt`, `iTXt`), Exif (`eXIf`), the modified time
//! (`tIME`) and every other ancillary chunk go, and so does anything after `IEND`. The orientation comes back as a
//! minimal `eXIf` where the original was.
use crate::{Clean, Error, Format, Found, Kind, be32};

pub const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The ancillary chunks that change how the picture looks.
const KEEP: [&[u8; 4]; 14] = [
    b"tRNS", b"cHRM", b"gAMA", b"iCCP", b"sBIT", b"sRGB", b"cICP", b"mDCV", b"cLLI", b"bKGD",
    b"pHYs", b"acTL", b"fcTL", b"fdAT",
];

/// The critical chunks.
const CRITICAL: [&[u8; 4]; 4] = [b"IHDR", b"PLTE", b"IDAT", b"IEND"];

pub fn scrub(b: &[u8]) -> Result<Clean, Error> {
    let mut found = Found::default();
    let mut out = Vec::with_capacity(b.len());
    out.extend_from_slice(SIGNATURE);
    let mut first = true;
    let mut pos = SIGNATURE.len();
    loop {
        let len = be32(b, pos)
            .ok_or_else(|| Error::Truncated(format!("it ends before IEND, at byte {pos}")))?;
        if len > i32::MAX as u32 {
            return Err(Error::Malformed(format!(
                "a chunk of length {len} at byte {pos}"
            )));
        }
        let end = (pos + 12)
            .checked_add(len as usize)
            .filter(|&end| end <= b.len())
            .ok_or_else(|| Error::Truncated(format!("it ends in the chunk at byte {pos}")))?;
        let kind: &[u8; 4] = b[pos + 4..pos + 8].try_into().expect("four bytes");
        if !kind.iter().all(u8::is_ascii_alphabetic) {
            return Err(Error::Malformed(format!(
                "a chunk named {kind:?} at byte {pos}"
            )));
        }
        if first && kind != b"IHDR" {
            return Err(Error::Malformed("the first chunk is not IHDR".into()));
        }
        first = false;
        let chunk = &b[pos..end];
        let data = &b[pos + 8..end - 4];
        pos = end;
        if CRITICAL.contains(&kind) || KEEP.contains(&kind) {
            out.extend_from_slice(chunk);
            if kind == b"IEND" {
                if pos < b.len() {
                    found.remove(Kind::AfterEnd, b.len() - pos);
                }
                break;
            }
            continue;
        }
        match kind {
            b"eXIf" => {
                if let Some(block) = found.exif(data, chunk.len()) {
                    out.extend(self::chunk(b"eXIf", &block));
                }
            }
            b"iTXt" if data.starts_with(b"XML:com.adobe.xmp\0") => {
                found.text(Kind::Xmp, data, chunk.len())
            }
            b"tEXt" | b"zTXt" | b"iTXt" => found.text(Kind::Text, data, chunk.len()),
            b"tIME" => found.remove(Kind::Time, chunk.len()),
            // bit 5 of the first letter: lower case is ancillary, safe to leave out
            _ if kind[0].is_ascii_lowercase() => found.text(Kind::Other, data, chunk.len()),
            _ => {
                return Err(Error::Unsupported(format!(
                    "the critical chunk {}",
                    String::from_utf8_lossy(kind)
                )));
            }
        }
    }
    Ok(found.finish(out, Format::Png))
}

/// A whole chunk: length, type, data, CRC.
pub(crate) fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut c = Vec::with_capacity(12 + data.len());
    c.extend_from_slice(&(data.len() as u32).to_be_bytes());
    c.extend_from_slice(kind);
    c.extend_from_slice(data);
    c.extend_from_slice(&crc32(&c[4..]).to_be_bytes());
    c
}

/// The CRC-32 PNG uses (ISO 3309, reflected, polynomial 0xEDB88320), over a chunk's type and data.
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |mut crc, &byte| {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
        crc
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn crc_matches_the_spec_check_value() {
        // the standard check value of CRC-32 over "123456789"
        assert_eq!(super::crc32(b"123456789"), 0xCBF4_3926);
        // IEND's CRC, as every PNG ends
        assert_eq!(super::crc32(b"IEND"), 0xAE42_6082);
    }
}
