//! Exif, as far as a scrubber needs it: the orientation to keep, whether a GPS position is there, and the minimal
//! block that carries only the orientation (CIPA DC-008, Exif 3.0: a TIFF header and IFD0).

/// What an Exif block holds that matters here.
#[derive(Default)]
pub struct Read {
    /// IFD0's Orientation (tag 0x0112), when it is a valid 1 to 8.
    pub orientation: Option<u16>,
    /// Whether the GPS IFD (tag 0x8825) holds a latitude or longitude (tags 2 and 4).
    pub location: bool,
}

const ORIENTATION: u16 = 0x0112;
const GPS_IFD: u16 = 0x8825;
const GPS_LATITUDE: u16 = 0x0002;
const GPS_LONGITUDE: u16 = 0x0004;

/// Read a TIFF-structured Exif block. A damaged block reads as holding nothing: it is removed all the same.
pub fn read(tiff: &[u8]) -> Read {
    let Some(t) = Tiff::new(tiff) else {
        return Read::default();
    };
    let mut read = Read::default();
    let Some(ifd0) = t.u32(4) else { return read };
    for (tag, kind, count, value_at) in t.entries(ifd0 as usize) {
        match tag {
            // SHORT, one value, held in the entry itself
            ORIENTATION if kind == 3 && count == 1 => {
                read.orientation = t.u16(value_at).filter(|o| (1..=8).contains(o));
            }
            // LONG or IFD, one value: the GPS IFD's offset
            GPS_IFD if (kind == 4 || kind == 13) && count == 1 => {
                if let Some(gps) = t.u32(value_at) {
                    read.location = t
                        .entries(gps as usize)
                        .any(|(tag, ..)| tag == GPS_LATITUDE || tag == GPS_LONGITUDE);
                }
            }
            _ => {}
        }
    }
    read
}

/// Whether text (XMP, or Exif written out as text) names a GPS position.
pub fn names_position(text: &[u8]) -> bool {
    [b"GPSLatitude".as_slice(), b"GPSLongitude".as_slice()]
        .iter()
        .any(|name| text.windows(name.len()).any(|w| w == *name))
}

/// The smallest Exif block that keeps an orientation: a big-endian TIFF header and an IFD0 with the one entry.
pub fn orientation_only(orientation: u16) -> [u8; 26] {
    let [hi, lo] = orientation.to_be_bytes();
    [
        b'M', b'M', 0, 42, 0, 0, 0, 8, // header: big-endian, IFD0 at 8
        0, 1, // one entry
        0x01, 0x12, 0, 3, 0, 0, 0, 1, hi, lo, 0, 0, // Orientation, SHORT, count 1, the value
        0, 0, 0, 0, // no next IFD
    ]
}

/// A TIFF block and its byte order.
struct Tiff<'a> {
    b: &'a [u8],
    little: bool,
}

impl<'a> Tiff<'a> {
    fn new(b: &'a [u8]) -> Option<Tiff<'a>> {
        let little = match b.get(..4)? {
            [b'I', b'I', 42, 0] => true,
            [b'M', b'M', 0, 42] => false,
            _ => return None,
        };
        Some(Tiff { b, little })
    }

    fn u16(&self, at: usize) -> Option<u16> {
        let v: [u8; 2] = self.b.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(v)
        } else {
            u16::from_be_bytes(v)
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let v: [u8; 4] = self.b.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(v)
        } else {
            u32::from_be_bytes(v)
        })
    }

    /// The entries of the IFD at `at` that lie inside the block: (tag, type, count, offset of the value field).
    fn entries(&self, at: usize) -> impl Iterator<Item = (u16, u16, u32, usize)> + '_ {
        let count = self.u16(at).unwrap_or(0) as usize;
        (0..count).map_while(move |i| {
            let e = at.checked_add(2 + i * 12)?;
            let value_at = e.checked_add(8)?;
            Some((self.u16(e)?, self.u16(e + 2)?, self.u32(e + 4)?, value_at))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_minimal_block_reads_back() {
        for o in 1..=8 {
            assert_eq!(read(&orientation_only(o)).orientation, Some(o));
        }
    }

    #[test]
    fn out_of_range_orientation_is_ignored() {
        assert_eq!(read(&orientation_only(9)).orientation, None);
        assert_eq!(read(&orientation_only(0)).orientation, None);
    }

    #[test]
    fn damaged_blocks_read_as_empty() {
        let full = orientation_only(6);
        for n in 0..full.len() {
            let r = read(&full[..n]);
            assert!(!r.location);
        }
        assert_eq!(read(b"II*\0\xff\xff\xff\xff").orientation, None);
    }
}
