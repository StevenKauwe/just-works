//! One picture: whether it can be coded again surely, and the smallest way to do so that looks the same.
use super::graph::New;
use super::{Filter, Options, WORTHWHILE, filters};
use hayro::hayro_syntax::object::stream::ImageDecodeParams;
use hayro::hayro_syntax::object::{Dict, Name, Object, Stream};
use imageworks::{Pixels, Quality};

/// Shrink only to at most this share of the pixels: a small step softens a picture and saves little.
const FEWER: f64 = 0.7;
/// The lowest quality a JPEG is made at for a target. A photograph needs more than this to look close enough; a few
/// letters on white can score 85 at quality 1, with grey ghosts around each.
fn lowest(target: f64) -> u8 {
    (target * target / 90.0).clamp(1.0, 100.0) as u8
}
/// How far a JPEG's worst 8 × 8 pixels may be off for a target, of 255. Photographs stay below it; thin red lines on
/// white don't at any quality, as colour is kept at half the resolution.
fn roughest(target: f64) -> f64 {
    (60.0 - target / 2.0).max(20.0)
}
const MISFIT: &str = "pixels that don't fit their description";
/// How a picture is stored, all of which a new one has its own of.
const STORED: &[&str] = &[
    "Width",
    "Height",
    "BitsPerComponent",
    "Filter",
    "DecodeParms",
];

/// Grey or RGB pixels as the file holds them, or why they are left alone.
pub(super) fn read(stream: &Stream<'_>) -> Result<Pixels, &'static str> {
    let dict = stream.dict();
    let has = |key: &str| dict.contains_key(key);
    let filters = filters(stream).ok_or("an unknown filter")?;
    if dict.get::<bool>("ImageMask") == Some(true) || dict.get::<u8>("BitsPerComponent") == Some(1)
    {
        return Err("1-bit");
    }
    if let Some(coded) = filters.iter().find_map(|f| match f {
        Filter::Jpeg2000 => Some("JPEG 2000"),
        Filter::OneBit => Some("1-bit"),
        _ => None,
    }) {
        return Err(coded);
    }
    let channels = channels(
        &dict
            .get::<Object<'_>>("ColorSpace")
            .ok_or("other colours")?,
    )?;
    // A JPEG has eight bits whatever the dictionary says.
    let jpeg = filters.last() == Some(&Filter::Jpeg);
    if !jpeg && dict.get::<u8>("BitsPerComponent") != Some(8) {
        return Err("other bit depths");
    }
    if has("Decode") {
        return Err("a Decode array");
    }
    match dict.get::<Object<'_>>("Mask") {
        None | Some(Object::Null(_)) => {}
        Some(Object::Array(_)) => return Err("a colour-key mask"),
        Some(_) => return Err("a stencil mask"),
    }
    let side = |key: &str| dict.get::<u32>(key).ok_or(MISFIT);
    let (width, height) = (side("Width")?, side("Height")?);
    if u64::from(width) * u64::from(height) > imageworks::MAX_PIXELS
        || width.max(height) > imageworks::MAX_SIDE
    {
        return Err("over 50 megapixels");
    }
    let read = stream
        .decoded_image(&ImageDecodeParams {
            bpc: Some(8),
            num_components: Some(channels),
            width,
            // hayro cuts a JPEG down to the size it is asked for, and then says it has that one. Asked for a row more
            // than there should be, it tells.
            height: height + 1,
            ..Default::default()
        })
        .map_err(|_| "damaged")?;
    if read
        .image_data
        .is_some_and(|d| (d.width, d.height) != (width, height))
    {
        return Err(MISFIT);
    }
    let mut data = read.data.into_owned();
    let size = width as usize * height as usize * usize::from(channels);
    // Some writers leave a line end after the pixels.
    if !jpeg && data.len() > size && data.len() <= size + 2 {
        data.truncate(size);
    }
    if data.len() != size {
        return Err(MISFIT);
    }
    Pixels::new(width, height, data).map_err(|_| "damaged")
}

/// The channels of a colour space whose numbers mean grey or red, green and blue.
fn channels(space: &Object<'_>) -> Result<u8, &'static str> {
    let named = |name: &[u8]| match name {
        b"DeviceGray" | b"G" | b"CalGray" => Ok(1),
        b"DeviceRGB" | b"RGB" | b"CalRGB" => Ok(3),
        b"DeviceCMYK" | b"CMYK" => Err("CMYK"),
        b"Indexed" | b"I" => Err("Indexed"),
        b"Lab" => Err("Lab"),
        b"Separation" | b"DeviceN" => Err("spot colours"),
        _ => Err("other colours"),
    };
    let family = match space {
        Object::Name(name) => return named(name),
        Object::Array(all) => all,
        _ => return Err("other colours"),
    };
    let mut parts = family.flex_iter();
    let name = parts.next::<Name<'_>>().ok_or("other colours")?;
    if &*name != b"ICCBased" {
        return named(&name);
    }
    let profile = parts.next::<Stream<'_>>().ok_or("other colours")?;
    let channels = profile.dict().get::<u8>("N");
    let bytes = profile.decoded_data().map_err(|_| "other colours")?;
    match (channels, bytes.get(16..20)) {
        (Some(1), Some(b"GRAY")) => Ok(1),
        (Some(3), Some(b"RGB ")) => Ok(3),
        (Some(4), Some(b"CMYK")) => Err("CMYK"),
        _ => Err("a colour profile that doesn't match"),
    }
}

/// A soft mask that lies over its picture pixel for pixel and only it uses.
pub(super) fn mask(stream: &Stream<'_>, over: &Pixels) -> Option<Pixels> {
    let mask = read(stream).ok()?;
    let fits = mask.channels() == 1
        && (mask.width(), mask.height()) == (over.width(), over.height())
        && !stream.dict().contains_key("Matte");
    fits.then_some(mask)
}

pub(super) struct Made {
    pub picture: New,
    pub mask: Option<New>,
    pub resized: bool,
}

/// The new picture (and mask), if they are worth having in place of `now` bytes of picture and of mask. `size` is the longest it is shown, in
/// points.
pub(super) fn make(
    picture: Pixels,
    mask: Option<Pixels>,
    size: Option<(f64, f64)>,
    now: (usize, usize),
    options: &Options,
) -> Option<Made> {
    let (w, h) = (picture.width(), picture.height());
    let side = |points: f64, now: u32| {
        let wanted = (points / 72.0 * f64::from(options.dpi)).ceil();
        wanted.clamp(1.0, f64::from(now)) as u32
    };
    let (sw, sh) = size.map_or((w, h), |s| (side(s.0, w), side(s.1, h)));
    let area = |w: u32, h: u32| f64::from(w) * f64::from(h);
    let resized = area(sw, sh) <= FEWER * area(w, h);

    let picture_channels = picture.channels();
    let mut all = match &mask {
        Some(mask) => with_alpha(&picture, mask)?,
        None => picture,
    };
    if resized {
        all = all.shrink(sw, sh).ok()?;
    }
    let (colour, alpha) = match &mask {
        Some(_) => {
            let (colour, alpha) = apart(&all, picture_channels)?;
            (colour, Some(alpha))
        }
        None => (all.clone(), None),
    };
    // Judged through its mask, which a grey one isn't: that asks a little more of it.
    let judged = if colour.channels() == 3 {
        &all
    } else {
        &colour
    };
    let mut jpeg = judged.jpeg(Quality::Target(options.target)).ok()?;
    let met = jpeg.judged.is_some_and(|j| j.met());
    let lowest = lowest(options.target);
    if jpeg.quality < lowest {
        jpeg = judged.jpeg(Quality::Fixed(lowest)).ok()?;
    }
    let exact = colour.image_data();
    let picture = if exact.len() <= jpeg.bytes.len() {
        flate(&colour, exact)
    } else if met && jpeg.worst_block <= roughest(options.target) {
        New {
            without: STORED,
            with: stored(&colour, "DCTDecode"),
            data: jpeg.bytes,
        }
    } else if resized {
        flate(&colour, exact)
    } else {
        return None;
    };
    let mask = alpha.filter(|_| resized).map(|alpha| {
        let data = alpha.image_data();
        flate(&alpha, data)
    });
    let new = picture.data.len() + mask.as_ref().map_or(now.1, |m| m.data.len());
    (new as f64 <= WORTHWHILE * (now.0 + now.1) as f64).then_some(Made {
        picture,
        mask,
        resized,
    })
}

/// The picture as RGBA, its mask as alpha.
fn with_alpha(picture: &Pixels, mask: &Pixels) -> Option<Pixels> {
    let colour = picture.data().chunks_exact(picture.channels().into());
    let data = colour
        .zip(mask.data())
        .flat_map(|(p, &a)| [p[0], p[p.len() / 2], p[p.len() - 1], a])
        .collect();
    Pixels::new(picture.width(), picture.height(), data).ok()
}

/// RGBA as a picture of `channels` (1 for one that was grey) and its mask.
fn apart(all: &Pixels, channels: u8) -> Option<(Pixels, Pixels)> {
    let pixels = all.data().as_chunks::<4>().0;
    let part = |data: Vec<u8>| Pixels::new(all.width(), all.height(), data).ok();
    let colour = pixels
        .iter()
        .flat_map(|p| p[..channels.into()].iter().copied());
    Some((
        part(colour.collect())?,
        part(pixels.iter().map(|p| p[3]).collect())?,
    ))
}

fn stored(pixels: &Pixels, filter: &str) -> String {
    let (w, h) = (pixels.width(), pixels.height());
    format!("/Width {w}/Height {h}/BitsPerComponent 8/Filter/{filter}")
}

fn flate(pixels: &Pixels, data: Vec<u8>) -> New {
    let with = stored(pixels, "FlateDecode")
        + &format!(
            "/DecodeParms<</Predictor 15/Colors {}/Columns {}>>",
            pixels.channels(),
            pixels.width()
        );
    New {
        data,
        without: STORED,
        with,
    }
}

/// Whether a stream is a picture.
pub(super) fn is(dict: &Dict<'_>) -> bool {
    dict.get::<Name<'_>>("Subtype").as_deref() == Some(b"Image")
}
