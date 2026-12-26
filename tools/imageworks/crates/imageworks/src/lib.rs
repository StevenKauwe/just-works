//! Fit a still picture into a box for the web, upright and with its RGB profile.
use fast_image_resize::images::Image;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::codecs::webp::WebPEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits};
pub use jw_device::{Choice, Ran};
use score::Original;
use std::{fmt, io::Cursor, str::FromStr};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

mod auto;
mod bands;
mod baseline;
mod jpeg;
mod pixels;
mod png;
mod score;
#[cfg(test)]
mod tests;
mod vp8;
mod webp;

pub use pixels::{Coded, Pixels};

pub const MAX_PIXELS: u64 = 50_000_000;
pub const MAX_SIDE: u32 = 16_384;
/// The largest compressed colour profile a PNG may carry (iCCP).
const MAX_PROFILE_PACKED: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    /// Lossy, with alpha kept exactly.
    Webp,
    WebpLossless,
}
impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
            Self::Webp => "webp",
            Self::WebpLossless => "webp-lossless",
        }
    }
    pub fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Webp | Self::WebpLossless => "image/webp",
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Webp | Self::WebpLossless => "webp",
        }
    }
    /// Whether it gives up detail for size, and so takes a [`Quality`].
    pub fn lossy(self) -> bool {
        matches!(self, Self::Jpeg | Self::Webp)
    }
}
impl FromStr for Format {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "jpeg" | "jpg" => Ok(Self::Jpeg),
            "png" => Ok(Self::Png),
            "webp" => Ok(Self::Webp),
            "webp-lossless" => Ok(Self::WebpLossless),
            _ => Err("choose jpeg, png, webp or webp-lossless".into()),
        }
    }
}

/// How a lossy format chooses what to give up. PNG and lossless WebP give up nothing and take no notice of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quality {
    /// The encoder's own scale, from 1 to 100.
    Fixed(u8),
    /// Search for a quality whose result, decoded, scores at least this against the fitted picture, while one lower
    /// doesn't. The score is SSIMULACRA2, from 0 to 100; see [`TARGETS`]. Only a few qualities are tried: on photos
    /// that finds the lowest that will do, but on flat colour with faint grain a lower one can go unseen.
    Target(f64),
}
/// Names for targets, as the metric's authors describe the scores.
pub const TARGETS: [(&str, f64); 4] = [
    ("medium", 50.),
    ("high", 70.),
    ("very-high", 80.),
    ("visually-lossless", 90.),
];
impl Quality {
    fn check(self) -> Result<(), Error> {
        match self {
            Self::Fixed(q) if !(1..=100).contains(&q) => {
                Err(Error::Options("quality must be between 1 and 100".into()))
            }
            Self::Target(t) if !(0. ..=100.).contains(&t) => {
                Err(Error::Options("a target must be between 0 and 100".into()))
            }
            _ => Ok(()),
        }
    }
    /// A target by its name in [`TARGETS`] or as a score.
    pub fn target(s: &str) -> Result<Self, String> {
        let named = TARGETS.iter().find(|t| t.0 == s).map(|t| t.1);
        named
            .or_else(|| s.parse().ok().filter(|v| (0. ..=100.).contains(v)))
            .map(Self::Target)
            .ok_or_else(|| {
                "a target is medium, high, very-high, visually-lossless or a score from 0 to 100"
                    .into()
            })
    }
}

/// How close a file came to its target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Judged {
    pub target: f64,
    /// The file's own score.
    pub score: f64,
}
impl Judged {
    /// False when no quality the search tried reaches the target: the file is then at quality 100.
    pub fn met(&self) -> bool {
        self.score >= self.target
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub max_width: u32,
    pub max_height: u32,
    pub format: Format,
    pub quality: Quality,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            max_width: 2048,
            max_height: 2048,
            format: Format::Jpeg,
            quality: Quality::Fixed(80),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Kept,
    None,
    Dropped,
}
impl Profile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kept => "kept",
            Self::None => "none",
            Self::Dropped => "dropped",
        }
    }
}

pub struct Fitted {
    pub bytes: Vec<u8>,
    pub format: Format,
    pub width: u32,
    pub height: u32,
    /// Source dimensions as displayed upright.
    pub source_width: u32,
    pub source_height: u32,
    /// EXIF orientation applied to the pixels (1 through 8).
    pub orientation: u16,
    pub profile: Profile,
    /// The quality a lossy file was coded at.
    pub quality: Option<u8>,
    /// Its score, when a target chose the quality.
    pub judged: Option<Judged>,
}

#[derive(Debug)]
pub enum Error {
    NotAnImage,
    Cmyk,
    Animated,
    TooLarge { width: u32, height: u32 },
    Transparent,
    Options(String),
    Decode(String),
    Encode(String),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnImage => f.write_str("not a JPEG, PNG or WebP file"),
            Self::Cmyk => {
                f.write_str("a CMYK JPEG (print colours) isn't supported: save it as RGB")
            }
            Self::Animated => f.write_str("an animated picture isn't supported: only still images"),
            Self::TooLarge { width, height } => {
                write!(f, "{width}×{height} is over the 50-megapixel limit")
            }
            Self::Transparent => {
                f.write_str("it has transparent pixels, which JPEG can't hold: choose png, webp or webp-lossless")
            }
            Self::Options(s) => f.write_str(s),
            Self::Decode(s) => write!(f, "couldn't read the picture: {s}"),
            Self::Encode(s) => write!(f, "couldn't write the picture: {s}"),
        }
    }
}
impl std::error::Error for Error {}

enum Input<'a> {
    Jpeg,
    Png,
    Webp,
    Lossy {
        data: &'a [u8],
        alpha: Option<&'a [u8]>,
    },
}

fn preflight(bytes: &[u8]) -> Result<Input<'_>, Error> {
    let truncated = || Error::Decode("truncated".into());
    if bytes.starts_with(&[255, 216, 255]) {
        let mut rest = &bytes[2..];
        loop {
            rest = rest.strip_prefix(&[255]).ok_or_else(truncated)?;
            while let Some(next) = rest.strip_prefix(&[255]) {
                rest = next;
            }
            let (&marker, data) = rest.split_first().ok_or_else(truncated)?;
            rest = data;
            match marker {
                0xda => return Ok(Input::Jpeg),
                0x01 | 0xd0..=0xd7 => continue,
                0 | 0xd8 | 0xd9 => return Err(truncated()),
                _ => {}
            }
            let [a, b, ..] = *rest else {
                return Err(truncated());
            };
            let len = u16::from_be_bytes([a, b]) as usize;
            let body = rest.get(2..len).ok_or_else(truncated)?;
            if matches!(marker,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf)
                && *body.get(5).ok_or_else(truncated)? == 4
            {
                return Err(Error::Cmyk);
            }
            rest = &rest[len..];
        }
    }
    if let Some(mut rest) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") {
        loop {
            let (header, data) = rest.split_at_checked(8).ok_or_else(truncated)?;
            match &header[4..] {
                b"IDAT" => return Ok(Input::Png),
                b"acTL" => return Err(Error::Animated),
                _ => {}
            }
            let len = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
            // The decoder inflates a profile within its whole budget: deflate can grow 64 KiB to about 66 MB.
            if &header[4..] == b"iCCP" && len > MAX_PROFILE_PACKED {
                return Err(Error::Decode(
                    "its colour profile is over 64 KiB compressed".into(),
                ));
            }
            rest = data
                .get(len..)
                .and_then(|d| d.get(4..))
                .ok_or_else(truncated)?;
        }
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        if bytes.get(12..16) == Some(b"VP8X") && bytes.get(20).is_some_and(|flags| flags & 2 != 0) {
            return Err(Error::Animated);
        }
        // image-webp allocates a metadata chunk's declared length before reading it, so every chunk must fit in
        // the file (its padding byte may be missing at the very end).
        let mut rest = &bytes[12..];
        let (mut frame, mut alpha) = (None, None);
        while !rest.is_empty() {
            let header = rest.get(..8).ok_or_else(truncated)?;
            let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
            let body = rest
                .get(8..)
                .filter(|b| b.len() >= len)
                .ok_or_else(truncated)?;
            match &header[..4] {
                b"VP8 " if frame.is_none() => frame = Some(&body[..len]),
                b"ALPH" if alpha.is_none() => alpha = Some(&body[..len]),
                b"ANIM" | b"ANMF" => return Err(Error::Animated),
                _ => {}
            }
            rest = body.get(len + (len & 1)..).unwrap_or(&[]);
        }
        return Ok(match frame {
            Some(data) => Input::Lossy { data, alpha },
            None => Input::Webp,
        });
    }
    Err(Error::NotAnImage)
}

fn target(w: u32, h: u32, bw: u32, bh: u32) -> (u32, u32) {
    if w <= bw && h <= bh {
        return (w, h);
    }
    // Each product has two u32 factors, so it fits in u64.
    let x = u64::from(w).checked_mul(bh.into()).unwrap();
    let y = u64::from(h).checked_mul(bw.into()).unwrap();
    let round = |n: u64, d: u32| ((n + u64::from(d) / 2) / u64::from(d)).max(1) as u32;
    if x >= y {
        (bw, round(y, w))
    } else {
        (round(x, h), bh)
    }
}

/// Decode, shrink without enlarging, apply EXIF orientation and encode a new file.
pub fn fit(bytes: &[u8], options: &Options) -> Result<Fitted, Error> {
    let Options {
        max_width,
        max_height,
        format,
        quality,
    } = *options;
    if !(1..=MAX_SIDE).contains(&max_width) || !(1..=MAX_SIDE).contains(&max_height) {
        return Err(Error::Options(format!(
            "width and height must each be between 1 and {MAX_SIDE}"
        )));
    }
    quality.check()?;

    let kind = preflight(bytes)?;
    let (mut picture, orientation, icc, (w, h), (tw, th)) = if matches!(kind, Input::Jpeg) {
        decode_jpeg(bytes, max_width, max_height)?
    } else {
        decode_other(bytes, kind, max_width, max_height)?
    };
    let (reduced, transparent) = opaque_as_rgb(picture);
    picture = reduced;
    let (profile, icc) = keep_rgb(icc);
    if transparent && format == Format::Jpeg {
        return Err(Error::Transparent);
    }
    let (source_width, source_height) = if orientation.to_exif() >= 5 {
        (h, w)
    } else {
        (w, h)
    };
    check_webp_side(format, tw, th)?;
    if (picture.width(), picture.height()) != (tw, th) {
        picture = resize(picture, tw, th)?;
    }
    if orientation != Orientation::NoTransforms {
        picture = orient(&picture, orientation);
    }
    let width = picture.width();
    let height = picture.height();
    let (bytes, chosen, judged) = write(
        picture.as_bytes(),
        width,
        height,
        icc.as_deref(),
        format,
        quality,
    )?;
    Ok(Fitted {
        bytes,
        format,
        width,
        height,
        source_width,
        source_height,
        orientation: orientation.to_exif().into(),
        profile,
        quality: chosen,
        judged,
    })
}

/// A still picture in memory, upright: what [`fit`] works on, for tools that change pixels between reading and
/// writing.
#[derive(Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// 8 bits a channel, rows top to bottom: RGBA (straight alpha) if any pixel is transparent, else RGB.
    pub pixels: Vec<u8>,
    /// The RGB colour profile the pixels are in; none means sRGB.
    pub icc: Option<Vec<u8>>,
    /// What became of the file's profile.
    pub profile: Profile,
}
impl Picture {
    /// Read a JPEG, PNG or WebP with [`fit`]'s limits, and turn it upright by its EXIF orientation.
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let kind = preflight(bytes)?;
        let (picture, orientation, icc, _, _) = if matches!(kind, Input::Jpeg) {
            decode_jpeg(bytes, u32::MAX, u32::MAX)?
        } else {
            decode_other(bytes, kind, u32::MAX, u32::MAX)?
        };
        let (mut picture, _) = opaque_as_rgb(picture);
        if orientation != Orientation::NoTransforms {
            picture = orient(&picture, orientation);
        }
        let (profile, icc) = keep_rgb(icc);
        Ok(Self {
            width: picture.width(),
            height: picture.height(),
            pixels: picture.into_bytes(),
            icc,
            profile,
        })
    }

    /// Write a new file, with the colour profile and no other metadata.
    pub fn encode(&self, format: Format, quality: Quality) -> Result<Vec<u8>, Error> {
        let count = self.width as usize * self.height as usize;
        let channels = self.pixels.len().checked_div(count).unwrap_or(0);
        if !matches!(channels, 3 | 4) || self.pixels.len() != count * channels {
            return Err(Error::Options(format!(
                "{} bytes are not {}×{} RGB or RGBA pixels",
                self.pixels.len(),
                self.width,
                self.height
            )));
        }
        quality.check()?;
        if format == Format::Jpeg && channels == 4 {
            return Err(Error::Transparent);
        }
        check_webp_side(format, self.width, self.height)?;
        let icc = self.icc.as_deref();
        write(&self.pixels, self.width, self.height, icc, format, quality).map(|(bytes, ..)| bytes)
    }
}

/// An 8-bit grey picture (a mask) as PNG.
pub fn grey_png(pixels: &[u8], width: u32, height: u32) -> Result<Vec<u8>, Error> {
    if pixels.is_empty() || pixels.len() as u64 != u64::from(width) * u64::from(height) {
        return Err(Error::Options(format!(
            "{} bytes are not {width}×{height} grey pixels",
            pixels.len()
        )));
    }
    Ok(png::encode(
        pixels,
        width as usize,
        height as usize,
        1,
        None,
    ))
}

fn check_webp_side(format: Format, w: u32, h: u32) -> Result<(), Error> {
    if format == Format::Webp && w.max(h) as usize > vp8::encode::MAX_SIDE {
        return Err(Error::Encode(format!(
            "a lossy WebP side is at most {} pixels",
            vp8::encode::MAX_SIDE
        )));
    }
    Ok(())
}

/// The picture as RGB unless a pixel is transparent, and whether one is.
fn opaque_as_rgb(picture: DynamicImage) -> (DynamicImage, bool) {
    let transparent = picture
        .as_rgba8()
        .is_some_and(|rgba| rgba.pixels().any(|p| p[3] < 255));
    if transparent {
        (picture, true)
    } else {
        (picture.into_rgb8().into(), false)
    }
}

/// Keep a profile only if it is a sound RGB one: the pixels are RGB.
fn keep_rgb(icc: Option<Vec<u8>>) -> (Profile, Option<Vec<u8>>) {
    match icc {
        Some(p) if rgb_profile(&p) => (Profile::Kept, Some(p)),
        Some(_) => (Profile::Dropped, None),
        None => (Profile::None, None),
    }
}

/// A file, and for a lossy one the quality used and how it was judged.
type Written = (Vec<u8>, Option<u8>, Option<Judged>);

/// Encode RGB or RGBA `pixels`.
fn write(
    pixels: &[u8],
    width: u32,
    height: u32,
    icc: Option<&[u8]>,
    format: Format,
    quality: Quality,
) -> Result<Written, Error> {
    let channels = pixels.len() / (width as usize * height as usize);
    let (w, h) = (width as usize, height as usize);
    let (mut chosen, mut judged) = (None, None);
    let bytes = match format {
        Format::Jpeg => {
            let codec = jpeg::Picture::new(pixels, w, h, icc);
            let coded = match quality {
                Quality::Fixed(q) => {
                    chosen = Some(q);
                    codec.code(q)
                }
                Quality::Target(t) => {
                    let (coded, q, j) = auto::search(&codec, &Original::new(pixels, w, h), t);
                    (chosen, judged) = (Some(q), Some(j));
                    coded
                }
            };
            codec.write(&coded)
        }
        Format::Webp => {
            let codec = webp::Picture::new(pixels, w, h, icc);
            let coded = match quality {
                Quality::Fixed(q) => {
                    chosen = Some(q);
                    codec.code(q, false)
                }
                Quality::Target(t) => {
                    let (coded, q, j) = auto::search(&&codec, &Original::new(pixels, w, h), t);
                    (chosen, judged) = (Some(q), Some(j));
                    coded
                }
            };
            codec.write(&coded)
        }
        Format::Png => png::encode(pixels, w, h, channels, icc),
        Format::WebpLossless => {
            let mut out = Vec::new();
            let failed = |e: &dyn fmt::Display| Error::Encode(e.to_string());
            let mut encoder = WebPEncoder::new_lossless(&mut out);
            if let Some(p) = icc {
                encoder
                    .set_icc_profile(p.to_vec())
                    .map_err(|e| failed(&e))?;
            }
            let color = if channels == 4 {
                image::ExtendedColorType::Rgba8
            } else {
                image::ExtendedColorType::Rgb8
            };
            encoder
                .write_image(pixels, width, height, color)
                .map_err(|e| failed(&e))?;
            out
        }
    };
    Ok((bytes, chosen, judged))
}

/// Why the work stays on the CPU (measured; see README "Devices").
pub const CPU_WHY: &str = "measured: opening the GPU (42–83 ms) takes longer than the whole job on every core (about 25 ms for a 12 MP photo)";
pub fn device(choice: Choice) -> Result<Ran, String> {
    match choice {
        Choice::Gpu => Err(format!("imageworks has no GPU path: {CPU_WHY}")),
        Choice::Cpu => Ok(Ran::cpu(threads(), "asked for")),
        Choice::Auto => Ok(Ran::cpu(threads(), CPU_WHY)),
    }
}
fn threads() -> usize {
    rayon::current_num_threads()
}

/// Lanczos3 from `picture` (grey, RGB8 or RGBA8, straight alpha) to `w`×`h`.
fn resize(picture: DynamicImage, w: u32, h: u32) -> Result<DynamicImage, Error> {
    let failed = |e: &dyn fmt::Display| Error::Encode(format!("resizing: {e}"));
    let (sw, sh) = (picture.width(), picture.height());
    let pixel = match &picture {
        DynamicImage::ImageLuma8(_) => PixelType::U8,
        DynamicImage::ImageRgba8(_) => PixelType::U8x4,
        _ => PixelType::U8x3,
    };
    let source = Image::from_vec_u8(sw, sh, picture.into_bytes(), pixel).map_err(|e| failed(&e))?;
    let mut small = Image::new(w, h, pixel);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    Resizer::new()
        .resize(&source, &mut small, &options)
        .map_err(|e| failed(&e))?;
    let bytes = small.into_vec();
    Ok(match pixel {
        PixelType::U8 => image::GrayImage::from_raw(w, h, bytes).map(DynamicImage::from),
        PixelType::U8x4 => image::RgbaImage::from_raw(w, h, bytes).map(DynamicImage::from),
        _ => image::RgbImage::from_raw(w, h, bytes).map(DynamicImage::from),
    }
    .expect("the resizer fills w×h pixels"))
}

/// An RGB ICC profile whose header, size and tag table agree, so nothing rides after or between its tags unseen.
fn rgb_profile(p: &[u8]) -> bool {
    let word = |at: usize| {
        p.get(at..at + 4)
            .map(|b| u32::from_be_bytes(b.try_into().unwrap()) as usize)
    };
    let (Some(size), Some(count)) = (word(0), word(128)) else {
        return false;
    };
    if size != p.len() || &p[36..40] != b"acsp" || &p[16..20] != b"RGB " {
        return false;
    }
    let Some(end) = count.checked_mul(12).and_then(|n| n.checked_add(132)) else {
        return false;
    };
    end <= size
        && (0..count).all(|i| {
            let (offset, length) = (word(132 + 12 * i + 4), word(132 + 12 * i + 8));
            matches!((offset, length), (Some(o), Some(l)) if o >= end && o.checked_add(l).is_some_and(|e| e <= size))
        })
}

type Decoded = (
    DynamicImage,
    Orientation,
    Option<Vec<u8>>,
    (u32, u32),
    (u32, u32),
);

/// The stored size to resize to: the box, with its axes swapped for a quarter turn.
fn stored_target(w: u32, h: u32, orientation: Orientation, bw: u32, bh: u32) -> (u32, u32) {
    if orientation.to_exif() >= 5 {
        target(w, h, bh, bw)
    } else {
        target(w, h, bw, bh)
    }
}

/// Read metadata once and let zune handle any scan we cannot split.
fn decode_jpeg(bytes: &[u8], bw: u32, bh: u32) -> Result<Decoded, Error> {
    let failed = |e: zune_jpeg::errors::DecodeErrors| Error::Decode(e.to_string());
    let options = DecoderOptions::default()
        .set_strict_mode(false)
        .set_max_width(65_535)
        .set_max_height(65_535)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(failed)?;
    let (w, h) = decoder.dimensions().expect("headers were decoded");
    let (w, h) = (w as u32, h as u32);
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(Error::TooLarge {
            width: w,
            height: h,
        });
    }
    let orientation = decoder
        .exif()
        .and_then(|exif| Orientation::from_exif_chunk(exif))
        .unwrap_or(Orientation::NoTransforms);
    let icc = decoder.icc_profile();
    let (tw, th) = stored_target(w, h, orientation, bw, bh);
    let (dw, dh) = decoder.output_dimensions().expect("headers were decoded");
    let cores = threads();
    let pixels = match bands::plan(bytes, cores) {
        Some(bands::Plan::Restarted(plan)) => plan.decode(bytes, dw * dh * 3).map_err(failed)?,
        Some(bands::Plan::Continuous(scan)) => match scan.decode(&mut decoder, 4 * cores) {
            Some(pixels) => pixels,
            None => decoder.decode().map_err(failed)?,
        },
        None => decoder.decode().map_err(failed)?,
    };
    let picture = image::RgbImage::from_raw(dw as u32, dh as u32, pixels)
        .ok_or_else(|| Error::Decode("short picture".into()))?;
    Ok((picture.into(), orientation, icc, (w, h), (tw, th)))
}

fn decode_other(bytes: &[u8], kind: Input<'_>, bw: u32, bh: u32) -> Result<Decoded, Error> {
    let format = if matches!(kind, Input::Png) {
        ImageFormat::Png
    } else {
        ImageFormat::WebP
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(65_535);
    limits.max_image_height = Some(65_535);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits.clone());
    let decode = |e: image::ImageError| Error::Decode(e.to_string());
    let mut decoder = reader.into_decoder().map_err(decode)?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(Error::TooLarge {
            width: w,
            height: h,
        });
    }
    limits.reserve(decoder.total_bytes()).map_err(decode)?;
    decoder.set_limits(limits.clone()).map_err(decode)?;
    let orientation = decoder.orientation().map_err(decode)?;
    let icc = decoder.icc_profile().map_err(decode)?;
    let mut picture = if let Input::Lossy { data, alpha } = kind {
        let alpha = if decoder.color_type().has_alpha() {
            Some(alpha.ok_or_else(|| Error::Decode("missing WebP alpha".into()))?)
        } else {
            None
        };
        vp8::decode(data, alpha, w, h, limits)
            .ok_or_else(|| Error::Decode("invalid VP8 or alpha data".into()))?
    } else {
        DynamicImage::from_decoder(decoder).map_err(decode)?
    };
    if picture.color().has_alpha() {
        picture = picture.into_rgba8().into();
    }
    let target = stored_target(w, h, orientation, bw, bh);
    Ok((picture, orientation, icc, (w, h), target))
}

/// Turn or mirror `picture` (RGB8 or RGBA8) as EXIF `orientation` says, a row of the result per task.
fn orient(picture: &DynamicImage, orientation: Orientation) -> DynamicImage {
    use rayon::prelude::*;
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let n = usize::from(picture.color().bytes_per_pixel());
    let code = orientation.to_exif();
    let (ow, oh) = if code >= 5 { (h, w) } else { (w, h) };
    let src = picture.as_bytes();
    let mut out = vec![0u8; ow * oh * n];
    out.par_chunks_mut(ow * n)
        .enumerate()
        .for_each(|(oy, row)| {
            for (ox, px) in row.chunks_exact_mut(n).enumerate() {
                let (sx, sy) = match code {
                    2 => (w - 1 - ox, oy),
                    3 => (w - 1 - ox, h - 1 - oy),
                    4 => (ox, h - 1 - oy),
                    5 => (oy, ox),
                    6 => (oy, h - 1 - ox),
                    7 => (w - 1 - oy, h - 1 - ox),
                    8 => (w - 1 - oy, ox),
                    _ => (ox, oy),
                };
                let at = (sy * w + sx) * n;
                px.copy_from_slice(&src[at..at + n]);
            }
        });
    let (ow, oh) = (ow as u32, oh as u32);
    if n == 4 {
        image::RgbaImage::from_raw(ow, oh, out).map(DynamicImage::from)
    } else {
        image::RgbImage::from_raw(ow, oh, out).map(DynamicImage::from)
    }
    .expect("the turned picture has every pixel")
}
