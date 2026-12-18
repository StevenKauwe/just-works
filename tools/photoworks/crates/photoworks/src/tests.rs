//! The fixtures in tests/data are small pictures with metadata planted in every place a camera, phone or editor
//! puts it, each holding the text `PLANTED` (and a GPS position in its Exif). `cargo test -p photoworks --
//! --ignored write_fixtures` rebuilds them.
use crate::{Error, Format, Kind, exif, png, scrub};
use image::{ImageDecoder, ImageReader, RgbaImage};
use std::io::Cursor;
use std::path::PathBuf;

const PLANTED: &[u8] = b"PLANTED";
/// A stand-in colour profile, which must survive (decoders ignore one they can't parse).
const PROFILE: &[u8] = b"PROFILE-KEPT";

fn data(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn picture() -> RgbaImage {
    RgbaImage::from_fn(24, 16, |x, y| {
        image::Rgba([(x * 10) as u8, (y * 15) as u8, 128, 255])
    })
}

/// The pixels and the orientation a decoder reads.
fn decode(bytes: &[u8]) -> (Vec<u8>, image::metadata::Orientation) {
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .unwrap()
        .into_decoder()
        .unwrap();
    let orientation = decoder.orientation().unwrap();
    let mut pixels = vec![0; decoder.total_bytes() as usize];
    decoder.read_image(&mut pixels).unwrap();
    (pixels, orientation)
}

/// Exif with an orientation, a GPS position and a camera make that says PLANTED.
fn planted_exif(orientation: u16) -> Vec<u8> {
    let mut t = b"II*\0\x08\0\0\0".to_vec();
    // IFD0 at 8: three entries, then the next-IFD offset; GPS IFD at 50; the make's text at 80
    let entry = |t: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
        t.extend_from_slice(&tag.to_le_bytes());
        t.extend_from_slice(&kind.to_le_bytes());
        t.extend_from_slice(&count.to_le_bytes());
        t.extend_from_slice(&value.to_le_bytes());
    };
    t.extend_from_slice(&3u16.to_le_bytes());
    entry(&mut t, 0x010F, 2, 8, 80); // Make
    entry(&mut t, 0x0112, 3, 1, u32::from(orientation)); // Orientation
    entry(&mut t, 0x8825, 4, 1, 50); // GPS IFD
    t.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(t.len(), 50);
    t.extend_from_slice(&2u16.to_le_bytes());
    entry(&mut t, 0x0001, 2, 2, u32::from_le_bytes(*b"N\0\0\0")); // GPSLatitudeRef
    entry(&mut t, 0x0002, 5, 3, 88); // GPSLatitude (its rationals are not needed here)
    t.extend_from_slice(&0u32.to_le_bytes());
    t.resize(80, 0);
    t.extend_from_slice(b"PLANTED\0");
    t
}

const XMP: &[u8] = b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description exif:GPSLatitude=\"21,18.5N\" \
    xmp:CreatorTool=\"PLANTED\"/></rdf:RDF></x:xmpmeta>";

fn segment(code: u8, body: &[u8]) -> Vec<u8> {
    let mut s = vec![0xFF, code];
    s.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    s.extend_from_slice(body);
    s
}

fn planted_jpeg() -> Vec<u8> {
    let mut base = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut base, 90)
        .encode_image(&image::DynamicImage::ImageRgba8(picture()).to_rgb8())
        .unwrap();
    // the encoder writes SOI then JFIF APP0; give the JFIF header a 2 by 2 thumbnail that says PLANTED
    assert_eq!(&base[2..4], &[0xFF, 0xE0]);
    let app0_end = 4 + usize::from(u16::from_be_bytes([base[4], base[5]]));
    let mut jfif = base[6..6 + 12].to_vec();
    jfif.extend_from_slice(&[2, 2]);
    jfif.extend_from_slice(b"PLANTEDxxxxx");
    let mut f = base[..2].to_vec();
    f.extend(segment(0xE0, &jfif));
    f.extend(segment(
        0xE1,
        &[b"Exif\0\0".as_slice(), &planted_exif(6)].concat(),
    ));
    f.extend(segment(
        0xE1,
        &[b"http://ns.adobe.com/xap/1.0/\0".as_slice(), XMP].concat(),
    ));
    f.extend(segment(
        0xE2,
        &[b"ICC_PROFILE\0\x01\x01".as_slice(), PROFILE].concat(),
    ));
    f.extend(segment(0xE2, b"MPF\0PLANTED"));
    f.extend(segment(
        0xED,
        b"Photoshop 3.0\08BIM\x04\x04\0\0\0\0\0\x07PLANTED",
    ));
    f.extend(segment(0xEE, b"Adobe\0\x64\0\0\0\0\x01"));
    f.extend(segment(0xEC, b"Ducky\0PLANTED"));
    f.extend(segment(0xFE, b"PLANTED comment"));
    f.extend_from_slice(&base[app0_end..]);
    // a phone's second image or motion-photo video after the end
    f.extend_from_slice(b"\xFF\xD8PLANTED trailer");
    f
}

fn planted_png() -> Vec<u8> {
    let mut base = Vec::new();
    picture()
        .write_to(&mut Cursor::new(&mut base), image::ImageFormat::Png)
        .unwrap();
    let ihdr_end = 8 + 25;
    let mut f = base[..ihdr_end].to_vec();
    f.extend(png::chunk(b"gAMA", &45455u32.to_be_bytes()));
    f.extend(png::chunk(b"eXIf", &planted_exif(3)));
    f.extend(png::chunk(b"tEXt", b"Author\0PLANTED"));
    f.extend(png::chunk(
        b"iTXt",
        &[b"XML:com.adobe.xmp\0\0\0\0\0".as_slice(), XMP].concat(),
    ));
    f.extend(png::chunk(b"tIME", &[0x07, 0xEA, 12, 18, 3, 14, 8]));
    f.extend(png::chunk(b"prVt", b"PLANTED"));
    f.extend_from_slice(&base[ihdr_end..]);
    f.extend_from_slice(b"PLANTED trailer");
    f
}

fn riff_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut c = kind.to_vec();
    c.extend_from_slice(&(data.len() as u32).to_le_bytes());
    c.extend_from_slice(data);
    if data.len() % 2 == 1 {
        c.push(0);
    }
    c
}

fn planted_webp() -> Vec<u8> {
    let mut base = Vec::new();
    picture()
        .write_to(&mut Cursor::new(&mut base), image::ImageFormat::WebP)
        .unwrap();
    assert_eq!(&base[12..16], b"VP8L");
    let (w, h) = (24u32 - 1, 16u32 - 1);
    let mut vp8x = vec![0x20 | 0x10 | 0x08 | 0x04, 0, 0, 0]; // ICC, alpha, EXIF, XMP
    vp8x.extend_from_slice(&w.to_le_bytes()[..3]);
    vp8x.extend_from_slice(&h.to_le_bytes()[..3]);
    let mut body = b"WEBP".to_vec();
    body.extend(riff_chunk(b"VP8X", &vp8x));
    body.extend(riff_chunk(b"ICCP", PROFILE));
    body.extend_from_slice(&base[12..]);
    body.extend(riff_chunk(b"EXIF", &planted_exif(8)));
    body.extend(riff_chunk(b"XMP ", XMP));
    body.extend(riff_chunk(b"PLNT", b"PLANTED"));
    let mut f = b"RIFF".to_vec();
    f.extend_from_slice(&(body.len() as u32).to_le_bytes());
    f.extend(body);
    f.extend_from_slice(b"PLANTED trailer");
    f
}

const FIXTURES: [&str; 3] = ["planted.jpg", "planted.png", "planted.webp"];

#[test]
#[ignore = "rebuilds tests/data"]
fn write_fixtures() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in FIXTURES
        .iter()
        .zip([planted_jpeg(), planted_png(), planted_webp()])
    {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
}

/// Every fixture: nothing planted survives, the pixels and orientation are the original's, the colour profile
/// stays, the position is noticed, and a second scrub changes nothing.
#[test]
fn every_planted_part_goes_and_the_picture_stays() {
    for (name, format, orientation) in [
        ("planted.jpg", Format::Jpeg, 6),
        ("planted.png", Format::Png, 3),
        ("planted.webp", Format::Webp, 8),
    ] {
        let original = data(name);
        let clean = scrub(&original).unwrap();
        assert_eq!(clean.format, format, "{name}");
        assert!(
            !contains(&clean.bytes, PLANTED),
            "{name}: something planted survived"
        );
        assert!(clean.location, "{name}: the position went unnoticed");
        assert_eq!(clean.orientation, orientation, "{name}");
        let (pixels, seen) = decode(&original);
        let (clean_pixels, clean_seen) = decode(&clean.bytes);
        assert!(pixels == clean_pixels, "{name}: the pixels changed");
        assert_eq!(
            clean_seen, seen,
            "{name}: a decoder reads another orientation"
        );
        assert_eq!(
            seen,
            image::metadata::Orientation::from_exif(orientation as u8).unwrap()
        );
        if format != Format::Png {
            assert!(
                contains(&clean.bytes, PROFILE),
                "{name}: the colour profile went"
            );
        }
        let again = scrub(&clean.bytes).unwrap();
        assert_eq!(
            again.bytes, clean.bytes,
            "{name}: a second scrub changed it"
        );
        assert!(again.removed.is_empty(), "{name}: {:?}", again.removed);
        assert_eq!(again.orientation, orientation);
        assert!(!again.location);
    }
}

#[test]
fn it_says_what_it_removed() {
    let kinds = |name: &str| -> Vec<Kind> {
        scrub(&data(name))
            .unwrap()
            .removed
            .iter()
            .map(|r| r.kind)
            .collect()
    };
    use Kind::*;
    assert_eq!(
        kinds("planted.jpg"),
        [Exif, Xmp, Iptc, Comment, Thumbnail, AfterEnd, Other]
    );
    assert_eq!(
        kinds("planted.png"),
        [Exif, Xmp, Text, Time, AfterEnd, Other]
    );
    assert_eq!(kinds("planted.webp"), [Exif, Xmp, AfterEnd, Other]);
    let clean = scrub(&data("planted.jpg")).unwrap();
    let total: usize = clean.removed.iter().map(|r| r.bytes).sum();
    // what went, plus the minimal Exif block that came back (4 + 6 + 26 bytes), is the difference in size
    assert_eq!(data("planted.jpg").len() - total + 36, clean.bytes.len());
}

#[test]
fn a_clean_file_comes_back_unchanged() {
    for format in [
        image::ImageFormat::Jpeg,
        image::ImageFormat::Png,
        image::ImageFormat::WebP,
    ] {
        let mut bytes = Vec::new();
        let picture = image::DynamicImage::ImageRgba8(picture());
        let picture = if format == image::ImageFormat::Jpeg {
            picture.to_rgb8().into()
        } else {
            picture
        };
        picture
            .write_to(&mut Cursor::new(&mut bytes), format)
            .unwrap();
        let clean = scrub(&bytes).unwrap();
        assert_eq!(clean.bytes, bytes, "{format:?}");
        assert!(clean.removed.is_empty() && !clean.location && clean.orientation == 1);
    }
}

#[test]
fn upright_files_get_no_exif_back() {
    let mut f = planted_jpeg();
    // turn the planted orientation (6) into 1: it is the only 6 in IFD0's Orientation entry
    let at = f.windows(4).position(|w| w == [0x12, 0x01, 3, 0]).unwrap() + 8;
    f[at] = 1;
    let clean = scrub(&f).unwrap();
    assert_eq!(clean.orientation, 1);
    assert!(!contains(&clean.bytes, b"Exif\0\0"));
}

/// A file cut short anywhere, or with any byte of its headers changed, is scrubbed or refused, never a panic; and
/// a cut-short file that scrubs keeps nothing planted.
#[test]
fn damaged_files_never_panic() {
    for name in FIXTURES {
        let f = data(name);
        for n in 0..f.len() {
            if let Ok(clean) = scrub(&f[..n]) {
                assert!(!contains(&clean.bytes, PLANTED), "{name} cut at {n}");
            }
        }
        for at in 0..f.len().min(700) {
            for flip in [0x01, 0x80, 0xFF] {
                let mut g = f.clone();
                g[at] ^= flip;
                let _ = scrub(&g);
            }
        }
    }
}

/// An animated WebP's frames keep their image data and lose anything else put inside them.
#[test]
fn animation_frames_are_scrubbed_too() {
    let still = data("planted.webp");
    let image = &still[still.windows(4).position(|w| w == b"VP8L").unwrap()..];
    let vp8l_len = u32::from_le_bytes(image[4..8].try_into().unwrap()) as usize;
    let vp8l = &image[..8 + vp8l_len + vp8l_len % 2];
    let mut frame = vec![0; 6]; // x, y
    frame.extend_from_slice(&23u32.to_le_bytes()[..3]);
    frame.extend_from_slice(&15u32.to_le_bytes()[..3]);
    frame.extend_from_slice(&[100, 0, 0, 0]); // duration, flags
    frame.extend(riff_chunk(b"PLNT", b"PLANTED"));
    frame.extend_from_slice(vp8l);
    let mut vp8x = vec![0x10 | 0x02, 0, 0, 0];
    vp8x.extend_from_slice(&23u32.to_le_bytes()[..3]);
    vp8x.extend_from_slice(&15u32.to_le_bytes()[..3]);
    let mut body = b"WEBP".to_vec();
    body.extend(riff_chunk(b"VP8X", &vp8x));
    body.extend(riff_chunk(b"ANIM", &[0; 6]));
    body.extend(riff_chunk(b"ANMF", &frame));
    let mut f = b"RIFF".to_vec();
    f.extend_from_slice(&(body.len() as u32).to_le_bytes());
    f.extend(body);
    let clean = scrub(&f).unwrap();
    assert!(!contains(&clean.bytes, PLANTED));
    assert!(
        contains(&clean.bytes, vp8l),
        "the frame's image data changed"
    );
    assert_eq!(
        clean.removed,
        [crate::Removed {
            kind: Kind::Other,
            bytes: 16
        }]
    );
    assert_eq!(clean.bytes.len(), f.len() - 16);
    let frames = image::codecs::webp::WebPDecoder::new(Cursor::new(&clean.bytes)).unwrap();
    assert!(
        image::AnimationDecoder::into_frames(frames)
            .collect_frames()
            .unwrap()
            .len()
            == 1
    );
}

#[test]
fn what_it_refuses() {
    assert_eq!(scrub(b"GIF89a"), Err(Error::Unknown));
    assert_eq!(scrub(&[]), Err(Error::Unknown));
    // a critical PNG chunk it doesn't know
    let mut f = planted_png();
    let at = f.windows(4).position(|w| w == b"prVt").unwrap();
    f[at] = b'P';
    assert!(matches!(scrub(&f), Err(Error::Unsupported(_))));
    // a JPEG marker it doesn't know (JPEG-LS's SOF55)
    let mut f = planted_jpeg();
    let at = f.windows(2).position(|w| w == [0xFF, 0xEC]).unwrap();
    f[at + 1] = 0xF7;
    assert!(matches!(scrub(&f), Err(Error::Unsupported(_))));
}

#[test]
fn the_exif_reader_finds_what_was_planted() {
    let r = exif::read(&planted_exif(6));
    assert_eq!(r.orientation, Some(6));
    assert!(r.location);
}
