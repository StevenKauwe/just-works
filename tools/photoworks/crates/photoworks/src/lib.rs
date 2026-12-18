//! photoworks: photos safe to share. [`scrub`] takes a JPEG, PNG or WebP file and returns the same picture without
//! the details a camera, a phone or an editor wrote into it: where it was taken, the camera and its serial number,
//! when, the software, the owner, comments, embedded thumbnails and anything stored after the picture's end (a
//! phone's second image or motion-photo video).
//!
//! Nothing is decoded or re-encoded: the compressed picture data is copied byte for byte, so the pixels are exactly
//! the original's. Only what a viewer needs to show the picture as it was taken is kept: the data and its tables,
//! the colour profile, and the orientation (rewritten as the only entry of a minimal Exif block, in the formats
//! whose viewers honour it).
//!
//! It is an allowlist: every part of the file not known to be needed for display goes, so a new kind of metadata
//! goes too. A part the format says a decoder must understand, which photoworks doesn't know, is an error rather
//! than a guess.
//!
//! ```
//! # fn main() -> Result<(), photoworks::Error> {
//! # let photo = include_bytes!("../tests/data/planted.png");
//! let clean = photoworks::scrub(photo)?;
//! assert!(clean.location);
//! for r in &clean.removed {
//!     println!("removed {} ({} bytes)", r.kind, r.bytes);
//! }
//! # Ok(())
//! # }
//! ```

mod exif;
mod jpeg;
mod png;
mod webp;

#[cfg(test)]
mod tests;

use std::fmt;

/// The image formats photoworks reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    Webp,
}

impl Format {
    /// What the file is, from its first bytes; `None` for anything else.
    pub fn detect(bytes: &[u8]) -> Option<Format> {
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Format::Jpeg)
        } else if bytes.starts_with(png::SIGNATURE) {
            Some(Format::Png)
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some(Format::Webp)
        } else {
            None
        }
    }

    /// `jpeg`, `png` or `webp`.
    pub fn as_str(self) -> &'static str {
        match self {
            Format::Jpeg => "jpeg",
            Format::Png => "png",
            Format::Webp => "webp",
        }
    }

    /// The media type: `image/jpeg`, `image/png` or `image/webp`.
    pub fn mime(self) -> &'static str {
        match self {
            Format::Jpeg => "image/jpeg",
            Format::Png => "image/png",
            Format::Webp => "image/webp",
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A kind of metadata [`scrub`] removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Exif: camera, serial numbers, times, settings, GPS position, the Exif thumbnail.
    Exif,
    /// XMP: editing history, owner, rights, often a copy of the Exif fields and the GPS position.
    Xmp,
    /// IPTC (in a JPEG's Photoshop block): captions, names, places, keywords.
    Iptc,
    /// A JPEG comment.
    Comment,
    /// A JFIF thumbnail of the picture.
    Thumbnail,
    /// PNG text: titles, authors, software, times, sometimes whole Exif or XMP blocks as text.
    Text,
    /// A PNG's last-modified time.
    Time,
    /// Anything after the picture's end: a phone's second image (depth, HDR gain map), a motion-photo video, a
    /// maker's trailer.
    AfterEnd,
    /// Any other part not needed to show the picture.
    Other,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Exif => "exif",
            Kind::Xmp => "xmp",
            Kind::Iptc => "iptc",
            Kind::Comment => "comment",
            Kind::Thumbnail => "thumbnail",
            Kind::Text => "text",
            Kind::Time => "time",
            Kind::AfterEnd => "after-end",
            Kind::Other => "other",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One kind of metadata removed, and how many bytes of the file it took up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removed {
    pub kind: Kind,
    pub bytes: usize,
}

/// A scrubbed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clean {
    /// The file without its metadata.
    pub bytes: Vec<u8>,
    pub format: Format,
    /// The Exif orientation kept (1 to 8; 1 is upright, and also what a file without one gets).
    pub orientation: u16,
    /// Whether the file held a GPS position (in Exif or XMP), now removed.
    pub location: bool,
    /// What was removed, one entry per kind, in [`Kind`] order. Empty when the file had nothing to remove.
    pub removed: Vec<Removed>,
}

/// Why a file could not be scrubbed. Nothing is returned for such a file: a caller that sends it anyway sends it
/// with whatever metadata it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a JPEG, PNG or WebP file.
    Unknown,
    /// The file ends inside a part that must be whole.
    Truncated(String),
    /// The file breaks its format's rules.
    Malformed(String),
    /// The file holds a part its format says a decoder must understand, which photoworks doesn't know.
    Unsupported(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unknown => f.write_str("not a JPEG, PNG or WebP file"),
            Error::Truncated(why) => write!(f, "the file is cut short: {why}"),
            Error::Malformed(why) => write!(f, "the file is damaged: {why}"),
            Error::Unsupported(why) => {
                write!(f, "the file holds something photoworks doesn't know: {why}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// Remove every part of a JPEG, PNG or WebP file that isn't needed to show the picture, without re-encoding it.
pub fn scrub(bytes: &[u8]) -> Result<Clean, Error> {
    match Format::detect(bytes).ok_or(Error::Unknown)? {
        Format::Jpeg => jpeg::scrub(bytes),
        Format::Png => png::scrub(bytes),
        Format::Webp => webp::scrub(bytes),
    }
}

/// What a format's scrubber found, as it walks the file.
#[derive(Default)]
struct Found {
    orientation: Option<u16>,
    location: bool,
    removed: Vec<Removed>,
}

impl Found {
    fn remove(&mut self, kind: Kind, bytes: usize) {
        match self.removed.iter_mut().find(|r| r.kind == kind) {
            Some(r) => r.bytes += bytes,
            None => self.removed.push(Removed { kind, bytes }),
        }
    }

    /// An Exif block (TIFF bytes), removed. Returns the orientation block to write in its place: the first Exif
    /// block's orientation, unless it is upright. Written where the original was, it stays where viewers looked for
    /// it (a viewer may ignore one that comes after the picture's data).
    fn exif(&mut self, tiff: &[u8], bytes: usize) -> Option<[u8; 26]> {
        let read = exif::read(tiff);
        self.location |= read.location;
        // the block a scrub writes back is not metadata removed: scrubbing twice reports nothing the second time
        let ours = read
            .orientation
            .is_some_and(|o| tiff == exif::orientation_only(o));
        if !ours {
            self.remove(Kind::Exif, bytes);
        }
        if self.orientation.is_some() {
            return None;
        }
        self.orientation = read.orientation;
        read.orientation
            .filter(|&o| o != 1)
            .map(exif::orientation_only)
    }

    /// Text that may be XMP or hold a copy of the Exif fields: whether it names a GPS position.
    fn text(&mut self, kind: Kind, text: &[u8], bytes: usize) {
        self.location |= exif::names_position(text);
        self.remove(kind, bytes);
    }

    fn finish(mut self, bytes: Vec<u8>, format: Format) -> Clean {
        self.removed.sort_by_key(|r| r.kind);
        Clean {
            bytes,
            format,
            orientation: self.orientation.unwrap_or(1),
            location: self.location,
            removed: self.removed,
        }
    }
}

/// Read a big-endian u16 at `at`, if it is there.
fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

/// Read a big-endian u32 at `at`, if it is there.
fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// Read a little-endian u32 at `at`, if it is there.
fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}
