//! Shrinking files made to go wrong: pictures in every place one can be shown, kinds that must be left alone, and files
//! that lie. [`shrink`] checks each result against the original by itself too: objects, text and pages.
use flate2::{Compression, write::ZlibEncoder};
use hayro::hayro_syntax::Pdf as Read;
use hayro::hayro_syntax::object::stream::ImageDecodeParams;
use hayro::hayro_syntax::object::{Dict, Name, Object, Stream};
use imageworks::{Pixels, Quality};
use made::{Pdf, put, stream};
use pdfworks::{Error, ShrinkReport, Shrinking, Shrunk, open};
use std::io::Write;

mod made;
#[path = "made/scans.rs"]
#[allow(dead_code)]
mod scans;

fn shrink(pdf: &[u8]) -> Shrunk {
    shrink_with(pdf, &Shrinking::default())
}

fn shrink_with(pdf: &[u8], options: &Shrinking) -> Shrunk {
    let shrunk = open(pdf.to_vec()).unwrap().shrink(options).unwrap();
    assert!(shrunk.pdf.len() <= pdf.len());
    assert_eq!(shrunk.report.bytes_out, shrunk.pdf.len());
    assert_eq!(shrunk.report.unchanged, shrunk.pdf == pdf);
    shrunk
}

fn refused(pdf: &[u8]) -> Error {
    let doc = open(pdf.to_vec()).unwrap();
    doc.shrink(&Shrinking::default()).unwrap_err()
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut zlib = ZlibEncoder::new(Vec::new(), Compression::fast());
    zlib.write_all(data).unwrap();
    zlib.finish().unwrap()
}

/// Something like a photograph: soft shapes with a little grain. `side` pixels each way.
fn photo(side: u32, channels: usize) -> Vec<u8> {
    let mut grain = 1u32;
    (0..side * side)
        .flat_map(|i| {
            let (x, y) = ((i % side) as f32, (i / side) as f32);
            grain = grain.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (grain >> 28) as f32;
            (0..channels).map(move |c| {
                let c = c as f32 + 1.0;
                let wave = (x / (17.0 * c)).sin() + (y / (23.0 + c)).cos() + (x * y / 9000.0).sin();
                (120.0 + 35.0 * wave + noise) as u8
            })
        })
        .collect()
}

const RGB: &str = "/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8";
const GREY: &str = "/Type /XObject /Subtype /Image /ColorSpace /DeviceGray /BitsPerComponent 8";
/// Pixels each way of the pictures here, unless said otherwise.
const SIDE: u32 = 600;

fn add_picture(pdf: &mut Pdf, side: u32, extra: &str) -> usize {
    let dict = format!("{RGB} /Width {side} /Height {side} /Filter /FlateDecode {extra}");
    pdf.stream(&dict, &deflate(&photo(side, 3)))
}

/// A one-page file whose page has picture 6 as /P and draws `content`. What `more` adds is numbered from 7.
fn with_picture(content: &str, resources: &str, page: &str, more: impl Fn(&mut Pdf)) -> Vec<u8> {
    let resources = match resources.contains("/XObject << /P") {
        true => resources.to_string(),
        false => format!("/XObject << /P 6 0 R >> {resources}"),
    };
    let mut pdf = Pdf::new(&[content], page, &resources, "");
    add_picture(&mut pdf, SIDE, "");
    more(&mut pdf);
    pdf.bytes()
}

fn streams(pdf: &[u8], look: &mut dyn FnMut(&Stream<'_>)) {
    let pdf = Read::new(pdf.to_vec()).unwrap();
    for object in pdf.objects() {
        if let Object::Stream(stream) = object {
            look(&stream);
        }
    }
}

/// Width, height and filter of every picture in the file, masks included, in the order they are written.
fn pictures(pdf: &[u8]) -> Vec<(u32, u32, String)> {
    let mut all = Vec::new();
    streams(pdf, &mut |s| {
        let dict: &Dict<'_> = s.dict();
        if dict.get::<Name<'_>>("Subtype").as_deref() == Some(b"Image") {
            let side = |key: &str| dict.get::<u32>(key).unwrap();
            let filter = dict.get::<Name<'_>>("Filter");
            let filter = filter.map_or(String::new(), |f| String::from_utf8_lossy(&f).into());
            all.push((side("Width"), side("Height"), filter));
        }
    });
    all
}

fn count(pdf: &[u8], part: &[u8]) -> usize {
    pdf.windows(part.len()).filter(|w| *w == part).count()
}

// ---- pictures: how large each is shown

#[test]
fn a_picture_keeps_the_pixels_of_its_largest_place() {
    let none = |_: &mut Pdf| {};
    let form = |dict: &'static str, content: &'static str| {
        move |pdf: &mut Pdf| {
            let dict = format!("/Type /XObject /Subtype /Form {dict}");
            pdf.stream(&dict, content.as_bytes());
        }
    };
    let small = "q 36 0 0 36 50 50 cm /P Do Q ";
    // At 200 to the inch, 36 points are 100 pixels.
    let cases: Vec<(&str, u32, u32, Vec<u8>)> = vec![
        ("once", 100, 100, with_picture(small, "", "", none)),
        (
            "twice on a page",
            200,
            200,
            with_picture(&format!("{small} 72 0 0 72 200 200 cm /P Do"), "", "", none),
        ),
        (
            "a scale that ends with its Q",
            100,
            100,
            with_picture(&format!("q 9 0 0 9 0 0 cm Q {small}"), "", "", none),
        ),
        (
            "wide",
            400,
            100,
            with_picture("144 0 0 36 50 50 cm /P Do", "", "", none),
        ),
        (
            "mirrored and on its side",
            200,
            100,
            with_picture("0 72 -36 0 90 50 cm /P Do", "", "", none),
        ),
        (
            "an eighth of a turn",
            100,
            100,
            with_picture("25.45 25.45 -25.45 25.45 90 50 cm /P Do", "", "", none),
        ),
        (
            "on a slant",
            100,
            142,
            with_picture("36 0 36 36 90 50 cm /P Do", "", "", none),
        ),
        (
            "a page with larger units",
            200,
            200,
            with_picture(small, "", "/UserUnit 2", none),
        ),
        (
            "a form with a matrix and the page's resources",
            200,
            200,
            with_picture(
                &format!("{small} /F Do"),
                "/XObject << /P 6 0 R /F 7 0 R >>",
                "",
                form(
                    "/BBox [0 0 600 600] /Matrix [2 0 0 2 0 0]",
                    "36 0 0 36 50 50 cm /P Do",
                ),
            ),
        ),
        (
            "a pattern",
            200,
            200,
            with_picture(
                &format!("{small} /Pattern cs /T scn 200 200 144 144 re f"),
                "/Pattern << /T 7 0 R >>",
                "",
                |pdf| {
                    pdf.stream(
                        "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 36 36] \
                         /XStep 36 /YStep 36 /Matrix [2 0 0 2 0 0] /Resources << /XObject << /P 6 0 R >> >>",
                        b"36 0 0 36 0 0 cm /P Do",
                    );
                },
            ),
        ),
        (
            "a note's look, stretched",
            200,
            200,
            with_picture(
                small,
                "",
                "/Annots [<< /Type /Annot /Subtype /Stamp /Rect [200 200 272 272] /AP << /N 7 0 R >> >>]",
                form(
                    "/BBox [0 0 36 36] /Resources << /XObject << /P 6 0 R >> >>",
                    "36 0 0 36 0 0 cm /P Do",
                ),
            ),
        ),
        (
            "a button's other state",
            200,
            200,
            with_picture(
                small,
                "",
                "/Annots [<< /Type /Annot /Subtype /Widget /Rect [200 200 236 236] /AS /Off \
                 /AP << /N << /On 7 0 R >> >> >>]",
                form(
                    "/BBox [0 0 36 36] /Resources << /XObject << /P 6 0 R >> >>",
                    "72 0 0 72 0 0 cm /P Do",
                ),
            ),
        ),
        (
            "a soft mask",
            200,
            200,
            with_picture(
                &format!("{small} 2 0 0 2 0 0 cm /M gs 0 0 90 90 re f"),
                "/ExtGState << /M << /SMask << /S /Luminosity /G 7 0 R >> >> >>",
                "",
                form(
                    "/BBox [0 0 90 90] /Group << /S /Transparency /CS /DeviceRGB >> /Resources << /XObject << /P 6 0 R >> >>",
                    "36 0 0 36 0 0 cm /P Do",
                ),
            ),
        ),
        (
            "also in a font's glyphs, which aren't followed",
            SIDE,
            SIDE,
            with_picture(small, "/Font << /T3 7 0 R >>", "", |pdf| {
                pdf.add(
                    "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /FirstChar 65 \
                     /LastChar 65 /Widths [1] /Encoding << /Differences [65 /a] >> /CharProcs << /a 8 0 R >> \
                     /Resources << /XObject << /P 6 0 R >> >> >>",
                );
                pdf.stream("", b"1 0 d0 /P Do");
            }),
        ),
        (
            "large in a glyph that uses the page's resources",
            SIDE,
            SIDE,
            with_picture(
                &format!("{small} BT /T3 144 Tf 200 200 Td (a) Tj ET"),
                "/Font << /T3 7 0 R >>",
                "",
                |pdf| {
                    pdf.add(
                        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /FirstChar 97 \
                         /LastChar 97 /Widths [1] /Encoding << /Differences [97 /a] >> /CharProcs << /a 8 0 R >> >>",
                    );
                    pdf.stream("", b"1 0 d0 /P Do");
                },
            ),
        ),
        (
            "beside a font made of drawings alone",
            100,
            100,
            with_picture(small, "/Font << /T3 7 0 R >>", "", |pdf| {
                pdf.add(
                    "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /FirstChar 97 \
                     /LastChar 97 /Widths [1] /Encoding << /Differences [97 /a] >> /CharProcs << /a 8 0 R >> >>",
                );
                pdf.stream("", b"1 0 0 0 1 1 d1 0 0 1 1 re f");
            }),
        ),
        (
            "also in a form nothing draws",
            SIDE,
            SIDE,
            with_picture(
                small,
                "/Unused 7 0 R",
                "",
                form(
                    "/BBox [0 0 9 9] /Resources << /XObject << /P 6 0 R >> >>",
                    "/P Do",
                ),
            ),
        ),
        ("nowhere", SIDE, SIDE, with_picture("", "", "", none)),
    ];
    for (name, width, height, pdf) in cases {
        println!("{name}");
        let shrunk = shrink(&pdf);
        let [(w, h, _)] = &pictures(&shrunk.pdf)[..] else {
            panic!("{name}: {:?}", pictures(&shrunk.pdf));
        };
        // One more where a size like 36.0000001 is rounded up.
        assert!(
            w - width <= 1 && h - height <= 1,
            "{name}: {w} x {h}, not {width} x {height}"
        );
        assert_eq!(shrunk.report.recoded, 1, "{name}");
        assert_eq!(
            shrunk.report.resized,
            usize::from(width < SIDE || height < SIDE),
            "{name}"
        );
    }
}

#[test]
fn copies_become_one_picture_large_enough_for_every_page() {
    let mut pdf = Pdf::new(
        &["36 0 0 36 50 50 cm /A Do", "108 0 0 108 50 50 cm /B Do"],
        "",
        "/XObject << /A 8 0 R /B 9 0 R >>",
        "",
    );
    add_picture(&mut pdf, SIDE, "");
    add_picture(&mut pdf, SIDE, "");
    let shrunk = shrink(&pdf.bytes());
    let all = pictures(&shrunk.pdf);
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].0, all[0].1), (300, 300));
    assert_eq!((shrunk.report.pictures, shrunk.report.copies), (1, 1));
}

#[test]
fn like_pages_and_notes_are_not_merged() {
    let page = "0 0 9 9 re f %".to_string() + &" ".repeat(9000);
    let note = "/Annots [<< /Type /Annot /Subtype /Text /Rect [9 9 20 20] >>]";
    let shrunk = shrink(&Pdf::new(&[&page, &page, &page], note, "", "").bytes());
    assert_eq!(shrunk.report.copies, 2, "the drawing instructions");
    let read = Read::new(shrunk.pdf).unwrap();
    let mut ids: Vec<_> = read.pages().iter().map(|p| p.raw().obj_id()).collect();
    ids.dedup();
    assert_eq!(ids.len(), 3);
}

// ---- pictures: which are coded again

#[test]
fn kinds_that_cannot_be_coded_surely_are_left_alone_and_counted() {
    let (rgb, grey) = (photo(64, 3), photo(64, 1));
    let image = "/Type /XObject /Subtype /Image /Width 64 /Height 64";
    let four = photo(64, 4);
    let jpeg = Pixels::new(64, 64, rgb.clone()).unwrap();
    let jpeg = jpeg.jpeg(Quality::Fixed(95)).unwrap().bytes;
    let larger = Pixels::new(128, 128, photo(128, 3)).unwrap();
    let larger = larger.jpeg(Quality::Fixed(95)).unwrap().bytes;
    let cases: [(&str, &str, &[u8]); 19] = [
        (
            "1-bit colours",
            "/ColorSpace /DeviceRGB /BitsPerComponent 1",
            &grey[..1536],
        ),
        ("1-bit colours", "/ImageMask true /Filter /DCTDecode", &jpeg),
        (
            "pixels that don't fit their description",
            "/ColorSpace /DeviceGray /BitsPerComponent 1",
            &grey[..99],
        ),
        (
            "pixels that don't fit their description",
            "/ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /CCITTFaxDecode",
            &grey[..99],
        ),
        (
            "damaged",
            "/ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /JBIG2Decode",
            &grey[..99],
        ),
        ("JPEG 2000", "/Filter /JPXDecode", &rgb[..999]),
        ("CMYK", "/ColorSpace /DeviceCMYK /BitsPerComponent 8", &four),
        (
            "Indexed",
            "/ColorSpace [/Indexed /DeviceRGB 1 <000000FFFFFF>] /BitsPerComponent 8",
            &grey,
        ),
        (
            "Lab",
            "/ColorSpace [/Lab << /WhitePoint [0.95 1 1.09] >>] /BitsPerComponent 8",
            &rgb,
        ),
        (
            "spot colours",
            "/ColorSpace [/Separation /Gold /DeviceGray << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0] /N 1 >>] \
             /BitsPerComponent 8",
            &grey,
        ),
        (
            "a colour profile that doesn't match",
            "/ColorSpace [/ICCBased 7 0 R] /BitsPerComponent 8",
            &rgb,
        ),
        (
            "other bit depths",
            "/ColorSpace /DeviceGray /BitsPerComponent 4",
            &grey[..2048],
        ),
        (
            "a Decode array",
            "/ColorSpace /DeviceRGB /BitsPerComponent 8 /Decode [1 0 1 0 1 0]",
            &rgb,
        ),
        (
            "a colour-key mask",
            "/ColorSpace /DeviceRGB /BitsPerComponent 8 /Mask [0 9 0 9 0 9]",
            &rgb,
        ),
        (
            "a stencil mask",
            "/ColorSpace /DeviceRGB /BitsPerComponent 8 /Mask 8 0 R",
            &rgb,
        ),
        (
            "pixels that don't fit their description",
            "/ColorSpace /DeviceRGB /BitsPerComponent 8",
            &rgb[..9000],
        ),
        (
            "pixels that don't fit their description",
            "/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode",
            &larger,
        ),
        (
            "damaged",
            "/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode",
            &jpeg[..40],
        ),
        (
            "other colours",
            "/ColorSpace /Unheard /BitsPerComponent 8",
            &rgb,
        ),
    ];
    for (why, dict, data) in cases {
        let content = "9 0 0 9 50 50 cm /P Do %".to_string() + &" ".repeat(20_000);
        let mut pdf = Pdf::new(&[&content], "", "/XObject << /P 6 0 R >>", "");
        pdf.stream(&format!("{image} {dict}"), data);
        pdf.stream("/N 3", b"not a profile");
        let mask = format!("{image} /ImageMask true /BitsPerComponent 1");
        pdf.stream(&mask, &scans::noise(64, 64).bits(true));
        let shrunk = shrink(&pdf.bytes());
        assert_eq!(
            shrunk.report.left_alone.get(why),
            Some(&1),
            "{dict}: {:?}",
            shrunk.report
        );
        assert_eq!(shrunk.report.recoded, 0, "{dict}");
        assert!(pictures(&shrunk.pdf).iter().all(|p| (p.0, p.1) == (64, 64)));
    }
}

#[test]
fn a_soft_mask_stays_on_its_picture() {
    let mask = |side: u32, extra: &str| {
        let dict = format!("{GREY} /Width {side} /Height {side} /Filter /FlateDecode {extra}");
        stream(&dict, &deflate(&photo(side, 1)))
    };
    let file = |mask: Vec<u8>, shared: bool| {
        let content = "36 0 0 36 50 50 cm /P Do 1 0 0 1 2 2 cm /Q Do";
        let names = if shared {
            "/P 6 0 R /Q 8 0 R"
        } else {
            "/P 6 0 R"
        };
        let mut pdf = Pdf::new(&[content], "", &format!("/XObject << {names} >>"), "");
        add_picture(&mut pdf, SIDE, "/SMask 7 0 R");
        pdf.0.push(mask);
        if shared {
            add_picture(&mut pdf, SIDE / 2, "/SMask 7 0 R");
        }
        pdf.bytes()
    };
    let sides = |pdf: &[u8]| -> Vec<u32> {
        let mut all: Vec<u32> = pictures(&shrink(pdf).pdf).iter().map(|p| p.0).collect();
        all.sort();
        all
    };
    // A mask that is also a picture by itself, shown larger.
    let shown = |names: &str| {
        let content = "36 0 0 36 50 50 cm /P Do 4 0 0 4 2 2 cm /M Do";
        let mut pdf = Pdf::new(&[content], "", &format!("/XObject << {names} >>"), "");
        add_picture(&mut pdf, SIDE, "/SMask 7 0 R");
        pdf.0.push(mask(SIDE, ""));
        pdf.0.push(mask(SIDE, ""));
        pdf.bytes()
    };
    assert_eq!(sides(&shown("/P 6 0 R /M 7 0 R")), [600, 600]);
    assert_eq!(
        sides(&shown("/P 6 0 R /M 8 0 R")),
        [600, 600],
        "a copy of it"
    );
    // Both get smaller together, or neither does.
    assert_eq!(sides(&file(mask(SIDE, ""), false)), [100, 100]);
    assert_eq!(sides(&file(mask(SIDE / 2, ""), false)), [300, 600]);
    assert_eq!(
        sides(&file(mask(SIDE, "/Matte [0 0 0]"), false)),
        [600, 600]
    );
    assert_eq!(sides(&file(mask(SIDE, ""), true)), [300, 600, 600]);
}

#[test]
fn a_colour_profile_is_kept() {
    // Only its header is read here: 128 bytes that say it is for RGB.
    let mut profile = vec![0u8; 132];
    profile[16..20].copy_from_slice(b"RGB ");
    let mut pdf = Pdf::new(
        &["36 0 0 36 50 50 cm /P Do"],
        "",
        "/XObject << /P 6 0 R >>",
        "",
    );
    let space = RGB.replace("/DeviceRGB", "[/ICCBased 7 0 R]");
    let dict = format!("{space} /Width {SIDE} /Height {SIDE} /Filter /FlateDecode");
    pdf.stream(&dict, &deflate(&photo(SIDE, 3)));
    pdf.stream("/N 3 /Alternate /DeviceRGB", &profile);
    let shrunk = shrink(&pdf.bytes());
    assert_eq!(shrunk.report.recoded, 1);
    let mut kept = false;
    streams(&shrunk.pdf, &mut |s| {
        kept |= s.dict().get::<u8>("N") == Some(3) && s.decoded_data().unwrap()[..] == profile[..];
    });
    assert!(kept);
}

#[test]
fn a_picture_is_replaced_only_when_much_smaller() {
    // Already coded hard, and shown at its full size.
    let pixels = Pixels::new(SIDE, SIDE, photo(SIDE, 3)).unwrap();
    let jpeg = pixels.jpeg(Quality::Fixed(25)).unwrap().bytes;
    let content = "600 0 0 600 0 0 cm /P Do %".to_string() + &" ".repeat(20_000);
    let mut pdf = Pdf::new(&[&content], "", "/XObject << /P 6 0 R >>", "");
    let dict = format!("{RGB} /Width {SIDE} /Height {SIDE} /Filter /DCTDecode");
    pdf.stream(&dict, &jpeg);
    let shrunk = shrink(&pdf.bytes());
    assert_eq!((shrunk.report.small_already, shrunk.report.recoded), (1, 0));
    assert_eq!(count(&shrunk.pdf, &jpeg), 1, "the very same bytes");
}

#[test]
fn a_grey_picture_stays_grey_and_flat_art_stays_exact() {
    let mut pdf = Pdf::new(
        &["300 0 0 300 0 0 cm /P Do /Q Do"],
        "",
        "/XObject << /P 6 0 R /Q 7 0 R >>",
        "",
    );
    let dict = |kind: &str| format!("{kind} /Width {SIDE} /Height {SIDE}");
    pdf.stream(&dict(GREY), &photo(SIDE, 1));
    let flat: Vec<u8> = (0..SIDE * SIDE)
        .flat_map(|i| {
            if (i / 97 + i / SIDE / 50).is_multiple_of(2) {
                [200, 30, 30]
            } else {
                [255; 3]
            }
        })
        .collect();
    pdf.stream(&dict(RGB), &flat);
    let shrunk = shrink(&pdf.bytes());
    let filters: Vec<String> = pictures(&shrunk.pdf).into_iter().map(|p| p.2).collect();
    assert_eq!(filters, ["DCTDecode", "FlateDecode"]);
    streams(&shrunk.pdf, &mut |s| {
        if s.dict().get::<Name<'_>>("Filter").as_deref() == Some(b"DCTDecode") {
            assert_eq!(
                s.dict().get::<Name<'_>>("ColorSpace").as_deref(),
                Some(&b"DeviceGray"[..])
            );
            let raw = s.raw_data();
            let frame = raw.windows(2).position(|w| w == [0xFF, 0xC2]).unwrap();
            assert_eq!(raw[frame + 9], 1, "one component");
        }
    });
}

/// Soft-edged letters, black on white, from a corner at (8, 8): each dot of a letter is `dot` pixels wide. They lean, and
/// the line falls a little, so that no two edges are quite the same. The paper has `grain` shades of grain.
fn words(text: &str, width: usize, height: usize, dot: f32, grain: u32) -> Vec<u8> {
    let mut random = 1u32;
    let letter = |c: char| match c {
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        _ => [0; 7],
    };
    let dark = |x: f32, y: f32| {
        let (x, y) = (x - 8.0 + 0.23 * y, y - 8.0 - 0.06 * x);
        let (x, y) = (x / dot, y / dot);
        if x < 0.0 || !(0.0..7.0).contains(&y) {
            return false;
        }
        let row = text
            .chars()
            .nth(x as usize / 6)
            .map_or(0, |c| letter(c)[y as usize]);
        x as usize % 6 < 5 && row >> (4 - x as usize % 6) & 1 == 1
    };
    (0..width * height)
        .map(|i| {
            let (x, y) = ((i % width) as f32, (i / width) as f32);
            let parts =
                (0..16).filter(|n| dark(x + (n % 4) as f32 / 4.0, y + (n / 4) as f32 / 4.0));
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let paper = 255 - (random >> 16) % (grain + 1);
            (paper * (16 - parts.count() as u32) / 16) as u8
        })
        .collect()
}

#[test]
fn letters_stay_crisp() {
    // SSIMULACRA2 can give a few letters on white over 80 at a quality of 1, where grey ghosts surround each.
    let line = "SKIES KITE TIES SITES KITES SEEK IT";
    for (text, w, h, dot) in [
        ("KITE", 115, 48, 3.7),
        (line, 400, 32, 1.8),
        ("KITE SKI", 225, 73, 4.4),
    ] {
        for (channels, grain) in [(1, 0), (3, 0), (1, 3), (3, 3)] {
            let pixels: Vec<u8> = words(text, w, h, dot, grain)
                .into_iter()
                .flat_map(|v| std::iter::repeat_n(v, channels))
                .collect();
            let content = format!("{w} 0 0 {h} 50 50 cm /P Do");
            let mut pdf = Pdf::new(&[&content], "", "/XObject << /P 6 0 R >>", "");
            let kind = if channels == 1 { GREY } else { RGB };
            pdf.stream(&format!("{kind} /Width {w} /Height {h}"), &pixels);
            let shrunk = shrink(&pdf.bytes());
            assert_eq!(shrunk.report.put_back, 0);
            streams(&shrunk.pdf, &mut |s| {
                if s.dict().get::<u32>("Width") != Some(w as u32) {
                    return;
                }
                let params = ImageDecodeParams {
                    bpc: Some(8),
                    num_components: Some(channels as u8),
                    width: w as u32,
                    height: h as u32,
                    ..Default::default()
                };
                let new = s.decoded_image(&params).unwrap().data;
                assert_eq!(new.len(), pixels.len());
                let off = |x: usize, y: usize| {
                    let rows = (y..(y + 8).min(h))
                        .flat_map(|y| (x..(x + 8).min(w)).map(move |x| y * w + x));
                    let square = |i: usize| {
                        (f32::from(new[i * channels]) - f32::from(pixels[i * channels])).powi(2)
                    };
                    (rows.map(square).sum::<f32>() / 64.0).sqrt()
                };
                let blocks = (0..h)
                    .step_by(8)
                    .flat_map(|y| (0..w).step_by(8).map(move |x| (x, y)));
                let worst = blocks.map(|(x, y)| off(x, y)).fold(0.0, f32::max);
                assert!(worst < 20.0, "{text}, {channels}, {grain}: {worst}");
            });
        }
    }
}

#[test]
fn thin_coloured_letters_keep_their_colour() {
    // JPEGs here hold colour at half the resolution, which turns the edges of these pink and brown at any quality.
    let (w, h) = (400, 73);
    let pixels: Vec<u8> = words("SKIES KITE TIES SITES KITES SEEK", w, h, 2.0, 7)
        .into_iter()
        .flat_map(|v| [200 + (u16::from(v) * 55 / 255) as u8, v, v])
        .collect();
    let content = format!("{w} 0 0 {h} 50 50 cm /P Do");
    let mut pdf = Pdf::new(&[&content], "", "/XObject << /P 6 0 R >>", "");
    pdf.stream(&format!("{RGB} /Width {w} /Height {h}"), &pixels);
    let shrunk = shrink(&pdf.bytes());
    assert_eq!(pictures(&shrunk.pdf)[0].2, "FlateDecode");
}

#[test]
fn lossless_leaves_every_picture_as_it_is() {
    let pdf = with_picture("36 0 0 36 50 50 cm /P Do", "", "", |_| {});
    let options = Shrinking {
        lossless: true,
        ..Shrinking::default()
    };
    let shrunk = shrink_with(&pdf, &options);
    assert_eq!((shrunk.report.recoded, shrunk.report.furthest), (0, 0.0));
    assert!(!shrunk.report.unchanged);
    let mut exact = false;
    streams(&shrunk.pdf, &mut |s| {
        exact |= s.decoded_data().is_ok_and(|d| *d == *photo(SIDE, 3))
    });
    assert!(exact);
}

// ---- the rest of the file

#[test]
fn what_cannot_be_made_smaller_comes_back_as_it_was() {
    let first = shrink(&Pdf::page("BT /F1 12 Tf 72 700 Td (Blue Heron) Tj ET").bytes());
    // Reading our own object streams back, and finding nothing more to do.
    let again = shrink(&first.pdf);
    assert!(again.report.unchanged);
    assert_eq!(again.pdf, first.pdf);
    assert_eq!(
        again.report,
        ShrinkReport {
            bytes_in: first.pdf.len(),
            bytes_out: first.pdf.len(),
            unchanged: true,
            pages: 1,
            ..ShrinkReport::default()
        }
    );
}

#[test]
fn a_shrunk_file_shrinks_again_at_a_lower_resolution() {
    let pdf = with_picture("144 0 0 144 50 50 cm /P Do", "", "", |_| {});
    let first = shrink(&pdf);
    let options = Shrinking {
        dpi: 72,
        ..Shrinking::default()
    };
    let again = shrink_with(&first.pdf, &options);
    assert_eq!(pictures(&again.pdf)[0].0, 144);
}

#[test]
fn unreachable_objects_and_old_revisions_go() {
    let mut pdf = Pdf::page("BT /F1 12 Tf 72 700 Td (Old Heron) Tj ET");
    pdf.stream("/Orphan true", b"nothing refers to this");
    let mut bytes = pdf.bytes();
    let before = bytes.windows(9).rposition(|w| w == b"startxref").unwrap();
    let before: usize = std::str::from_utf8(&bytes[before + 10..])
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    // A second revision with other words on the page.
    let at = bytes.len();
    put(
        &mut bytes,
        5,
        &stream("", b"BT /F1 12 Tf 72 700 Td (New Heron) Tj ET"),
    );
    let table = bytes.len();
    bytes.extend(
        format!(
            "xref\n5 1\n{at:010} 00000 n \ntrailer\n<< /Size 7 /Root 1 0 R /Prev {before} >>\nstartxref\n{table}\n%%EOF\n"
        )
        .bytes(),
    );
    let shrunk = shrink(&bytes);
    let mut all = Vec::new();
    streams(&shrunk.pdf, &mut |s| {
        all.extend_from_slice(&s.decoded_data().unwrap_or_default())
    });
    assert_eq!(count(&all, b"New Heron"), 1);
    assert_eq!(count(&all, b"Old Heron"), 0);
    assert_eq!(count(&all, b"nothing refers"), 0);
}

#[test]
fn links_fields_bookmarks_tags_and_details_stay() {
    let mut pdf = Pdf::new(
        &[
            &("/P << /MCID 0 >> BDC BT /F1 12 Tf 72 700 Td (Blue Heron) Tj ET EMC %".to_string()
                + &" ".repeat(9000)),
        ],
        "/StructParents 0 /Annots [6 0 R 7 0 R]",
        "",
        "/Outlines 8 0 R /AcroForm << /Fields [7 0 R] /DR << /Font << /F1 3 0 R >> >> >> \
         /StructTreeRoot 10 0 R /MarkInfo << /Marked true >> /Lang (en) /Odd#20Name#2F (a\\)b\\\\ \\015) \
         /Numbers [-.5 +3 0.000012 123456789 4.] /Gone 99 0 R",
    );
    pdf.add("<< /Type /Annot /Subtype /Link /Rect [72 690 150 712] /A << /S /URI /URI (https://example.com/a?b=\\(1\\)) >> >>");
    pdf.add("<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V <FEFF00E90021> /Rect [72 600 200 620] /P 4 0 R >>");
    pdf.add("<< /Type /Outlines /First 9 0 R /Last 9 0 R /Count 1 >>");
    pdf.add("<< /Title (Birds) /Parent 8 0 R /Dest [4 0 R /Fit] >>");
    pdf.add("<< /Type /StructTreeRoot /K 11 0 R /ParentTree << /Nums [0 [11 0 R]] >> >>");
    pdf.add("<< /Type /StructElem /S /P /P 10 0 R /Pg 4 0 R /K 0 /Alt (words) >>");
    let shrunk = shrink(
        &pdf.bytes_with("/ID [<0102> <0102>] /Info << /Title (Magenta Kite) /Author 99 0 R >>"),
    );
    // Everything else is compared by the library before it returns; this is that comparison's own proof.
    assert_eq!(shrunk.report.missing, 1);
    let read = Read::new(shrunk.pdf.clone()).unwrap();
    let root = read.xref().get::<Dict<'_>>(read.xref().root_id()).unwrap();
    let text = |d: &Dict<'_>, key: &str| {
        d.get::<Object<'_>>(key)
            .unwrap()
            .into_string()
            .unwrap()
            .as_bytes()
            .to_vec()
    };
    assert_eq!(text(&root, "Odd Name/"), b"a)b\\ \r");
    let numbers = root
        .get::<hayro::hayro_syntax::object::Array<'_>>("Numbers")
        .unwrap();
    assert_eq!(
        numbers.iter::<f32>().collect::<Vec<_>>(),
        [-0.5, 3.0, 0.000012, 123456789.0, 4.0]
    );
    let outline = root
        .get::<Dict<'_>>("Outlines")
        .and_then(|o| o.get::<Dict<'_>>("First"))
        .unwrap();
    assert_eq!(text(&outline, "Title"), b"Birds");
    let notes = read.pages()[0]
        .raw()
        .get::<hayro::hayro_syntax::object::Array<'_>>("Annots")
        .unwrap();
    let notes: Vec<Dict<'_>> = notes.iter().collect();
    assert_eq!(
        text(&notes[0].get::<Dict<'_>>("A").unwrap(), "URI"),
        b"https://example.com/a?b=(1)"
    );
    assert_eq!(text(&notes[1], "V"), [0xFE, 0xFF, 0, 0xE9, 0, 0x21]);
    assert_eq!(count(&shrunk.pdf, b"/ID[(\x01\x02)"), 1);
    assert_eq!(count(&shrunk.pdf, b"(Magenta Kite)"), 1);
}

#[test]
fn older_codings_are_unpacked_and_deflated() {
    let words = "BT /F1 12 Tf 72 700 Td (Blue Heron) Tj ET ".repeat(200);
    let hex: String = words
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        + ">";
    let deflated: String = deflate(words.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        + ">";
    for (filter, data) in [
        ("/AHx", &hex),
        ("[/ASCIIHexDecode /FlateDecode]", &deflated),
    ] {
        let mut pdf = Pdf::page("");
        pdf.0[4] = stream(&format!("/Filter {filter}"), data.as_bytes());
        let shrunk = shrink(&pdf.bytes());
        assert_eq!(count(&shrunk.pdf, b"Hex"), 0, "{filter}");
        assert_eq!(count(&shrunk.pdf, b"AHx"), 0, "{filter}");
        assert!(
            open(shrunk.pdf)
                .unwrap()
                .text(0)
                .unwrap()
                .contains("Blue Heron")
        );
    }
}

#[test]
fn a_list_of_no_filters_does_not_become_two() {
    let words = "BT /F1 12 Tf 72 700 Td (Blue Heron) Tj ET ".repeat(200);
    for none in [
        "/Filter []",
        "/Filter null",
        "/Filter [] /DecodeParms [null]",
        "/DecodeParms << /Predictor 1 >>",
    ] {
        let mut pdf = Pdf::page("");
        pdf.0[4] = stream(none, words.as_bytes());
        let shrunk = shrink(&pdf.bytes());
        assert!(!shrunk.report.unchanged, "{none}");
        assert_eq!(count(&shrunk.pdf, b"/Filter[]"), 0, "{none}");
    }
}

// ---- refused

#[test]
fn signed_protected_and_strict_archive_files_are_refused() {
    let signed = |sig: &str| {
        let form = format!("/AcroForm << /Fields [<< /FT /Sig /T (s) /V {sig} >>] >>");
        Pdf::new(&[""], "", "", &form).bytes()
    };
    assert_eq!(
        refused(&signed(
            "<< /Type /Sig /ByteRange [0 9 20 30] /Contents <00> >>"
        )),
        Error::Signed
    );
    // A place for a signature is not one.
    assert!(
        open(signed("null"))
            .unwrap()
            .shrink(&Shrinking::default())
            .is_ok()
    );

    // Printing only, and it opens without a password.
    let protected = Pdf::page("").bytes_with(
        "/ID [<0f3986566d44b8fd1eea424e25edcefd> <0f3986566d44b8fd1eea424e25edcefd>] \
         /Encrypt << /Filter /Standard /V 2 /R 3 /Length 128 /P 4 \
         /O <eeda3c53f8733b921b9e3ba5938ff5630e3157e6eba7e59c2c562634c0d49ea3> \
         /U <abbbc214030153568320daa3c0a7125828bf4e5e4e758a4164004e56fffa0108> >>",
    );
    assert_eq!(refused(&protected), Error::Protected);

    let archive = |part: u8| {
        let mut pdf = Pdf::new(&[&" ".repeat(9000)], "", "", "/Metadata 6 0 R");
        let about = format!("<rdf:Description pdfaid:part='{part}' pdfaid:conformance='B'/>");
        pdf.stream("/Type /Metadata /Subtype /XML", about.as_bytes());
        pdf.bytes()
    };
    assert_eq!(refused(&archive(1)), Error::PdfA1);
    let two = shrink(&archive(2));
    assert_eq!(two.report.pdf_a.as_deref(), Some("2"));
    assert_eq!(
        count(&two.pdf, b"pdfaid:part='2'"),
        1,
        "metadata stays readable as it is"
    );
}

#[test]
fn a_file_that_says_something_twice_is_refused() {
    // Readers differ on which one counts, and only one would be kept.
    let twice = Pdf::new(&[""], "", "", "/Lang (en) /Lang (de)");
    assert_eq!(refused(&twice.bytes()), Error::Unsure);
}

#[test]
fn options_out_of_range_are_refused() {
    let doc = open(Pdf::page("").bytes()).unwrap();
    for (dpi, target) in [
        (71, 80.0),
        (1201, 80.0),
        (200, -1.0),
        (200, 100.5),
        (200, f64::NAN),
    ] {
        let options = Shrinking {
            dpi,
            target,
            lossless: false,
        };
        assert!(
            matches!(doc.shrink(&options), Err(Error::Shrinking(_))),
            "{options:?}"
        );
    }
}

// ---- hostile files

#[test]
fn streams_that_unpack_to_far_too_much_are_refused() {
    let zeros = deflate(&vec![0; 300 << 20]);
    let twice = deflate(&deflate(&vec![0; 64 << 20]));
    for (filter, data) in [
        ("/FlateDecode", &zeros),
        ("[/FlateDecode /FlateDecode]", &twice),
    ] {
        let mut pdf = Pdf::new(&[""], "", "", "/Bomb 6 0 R");
        pdf.stream(&format!("/Filter {filter}"), data);
        assert_eq!(refused(&pdf.bytes()), Error::Unpacks, "{filter}");
    }
}

#[test]
fn forms_that_multiply_are_refused_before_they_are_drawn() {
    let mut pdf = Pdf::new(&["/F Do"], "", "/XObject << /F 6 0 R >>", "");
    for next in 7..20 {
        let dict =
            format!("/Subtype /Form /BBox [0 0 9 9] /Resources << /XObject << /F {next} 0 R >> >>");
        pdf.stream(&dict, "/F Do ".repeat(10).as_bytes());
    }
    pdf.stream("/Subtype /Form /BBox [0 0 9 9]", b"0 0 1 1 re f");
    assert_eq!(refused(&pdf.bytes()), Error::Unpacks);
}

#[test]
fn circles_and_deep_nesting_end() {
    let pad = " ".repeat(9000);
    let mut pdf = Pdf::new(
        &[&("/F Do ".to_string() + &pad)],
        "",
        "/XObject << /F 6 0 R >>",
        "/Me 1 0 R",
    );
    let own = "/Subtype /Form /BBox [0 0 9 9] /Resources << /XObject << /F 6 0 R >> >>";
    pdf.stream(own, b"0 0 1 1 re f /F Do");
    shrink(&pdf.bytes());

    // Either an answer or a refusal, and no overflowing stack.
    for (open_with, close) in [("[", "]"), ("<< /A ", ">>")] {
        for deep in [100, 100_000] {
            let nested = open_with.repeat(deep) + "1 " + &close.repeat(deep);
            let mut pdf = Pdf::new(&[&pad], "", "", "/Deep 6 0 R");
            pdf.add(&nested);
            if let Ok(doc) = open(pdf.bytes()) {
                let _ = doc.shrink(&Shrinking::default());
            }
        }
    }
}

#[test]
fn lying_lengths_do_not_lose_words() {
    let words = "BT /F1 12 Tf 72 700 Td (Blue Heron) Tj ET ".repeat(50);
    let right = format!("/Length {}", words.len());
    for lie in [
        "/Length 5",
        "/Length 99999999",
        "/Length -1",
        "/Length 98 0 R",
    ] {
        let mut pdf = Pdf::page(&words);
        let object = String::from_utf8(pdf.0[4].clone()).unwrap();
        pdf.0[4] = object.replace(&right, lie).into_bytes();
        let bytes = pdf.bytes();
        let before = open(bytes.clone()).unwrap().text(0);
        assert_eq!(open(shrink(&bytes).pdf).unwrap().text(0), before, "{lie}");
    }
}

#[test]
fn pictures_that_lie_about_their_size_are_harmless() {
    let content = "36 0 0 36 50 50 cm /P Do %".to_string() + &" ".repeat(9000);
    for side in [5_000, 12_000, 100_000, u32::MAX] {
        let mut pdf = Pdf::new(&[&content], "", "/XObject << /P 6 0 R >>", "");
        let dict = format!("{RGB} /Width {side} /Height {side} /Filter /FlateDecode");
        pdf.stream(&dict, &deflate(&[7; 999]));
        let doc = open(pdf.bytes()).unwrap();
        let shrunk = doc.shrink(&Shrinking::default()).unwrap();
        assert_eq!(shrunk.report.left_alone.values().sum::<usize>(), 1);
    }
}

#[test]
fn a_huge_scan_is_packed_without_being_drawn() {
    // 25,000 pixels each way at one bit: 75 MiB unpacked, and at least eight times that to draw.
    let mut rows = vec![0xFFu8; 25_000 / 8 * 25_000];
    rows.iter_mut().step_by(4099).for_each(|b| *b = 0x18);
    let content = "600 0 0 700 0 0 cm /P Do /Q Do";
    let mut pdf = Pdf::new(&[content], "", "/XObject << /P 6 0 R /Q 7 0 R >>", "");
    pdf.stream(
        "/Subtype /Image /ColorSpace /DeviceGray /BitsPerComponent 1 /Width 25000 /Height 25000 /Filter /FlateDecode",
        &deflate(&rows),
    );
    add_picture(&mut pdf, SIDE, "");
    let shrunk = shrink(&pdf.bytes());
    // Nothing was drawn, so only the picture that can be compared to the last bit may change.
    let why = "in a file with a picture too large to draw";
    let report = &shrunk.report;
    assert_eq!(report.left_alone.get(why), Some(&1));
    assert_eq!((report.recoded, report.exact, report.pictures), (1, 1, 2));
    let mut kept = 0;
    streams(&shrunk.pdf, &mut |s| {
        kept += usize::from(packed_bits(s).is_some_and(|d| d == rows));
    });
    assert_eq!(kept, 1);
}

// ---- pictures of one bit to the pixel

/// The bits of a picture that has one to a pixel.
fn packed_bits(stream: &Stream<'_>) -> Option<Vec<u8>> {
    let dict = stream.dict();
    let one = dict.get::<u8>("BitsPerComponent") == Some(1);
    if !one && dict.get::<bool>("ImageMask") != Some(true) {
        return None;
    }
    let read = stream.decoded_image(&ImageDecodeParams {
        is_indexed: true,
        bpc: Some(1),
        num_components: Some(1),
        width: dict.get("Width")?,
        height: dict.get("Height")?,
        ..Default::default()
    });
    Some(read.ok()?.data.into_owned())
}

/// The bits and the filter of each 1-bit picture, in the order they are written.
fn all_bits(pdf: &[u8]) -> Vec<(Vec<u8>, String)> {
    let mut all = Vec::new();
    streams(pdf, &mut |s| {
        if let Some(bits) = packed_bits(s) {
            let filter = s.dict().get::<Name<'_>>("Filter").unwrap();
            all.push((bits, String::from_utf8_lossy(&filter).into()));
        }
    });
    all
}

/// Part of a page of text, 803 pixels wide so that rows end inside a byte.
fn letters() -> scans::Page {
    let page = scans::text(3);
    scans::Page::new(803, 600, |x, y| {
        page.black[((y + 250) * page.width + x + 300) as usize]
    })
}

const LOSSLESS: Shrinking = Shrinking {
    dpi: 200,
    target: 80.0,
    lossless: true,
};

/// A page with picture 6, stored as `dict` says, and what `more` adds.
fn with_bits(dict: &str, data: &[u8], more: impl Fn(&mut Pdf)) -> Vec<u8> {
    let resources = "/XObject << /P 6 0 R >> /ColorSpace << /C /DeviceRGB >>";
    let content = "0 0.4 0.2 rg 0 0 612 792 re f 0.8 0 0 rg q 500 0 0 400 50 50 cm /P Do Q";
    let mut pdf = Pdf::new(&[content], "", resources, "");
    pdf.stream(
        &format!("/Type /XObject /Subtype /Image /Width 803 /Height 600 {dict}"),
        data,
    );
    more(&mut pdf);
    pdf.bytes()
}

#[test]
fn a_1_bit_picture_keeps_every_bit_whatever_the_bits_mean() {
    let page = letters();
    for (what, white) in [
        ("/ColorSpace /DeviceGray /BitsPerComponent 1", true),
        (
            "/ColorSpace /DeviceGray /BitsPerComponent 1 /Decode [1 0]",
            false,
        ),
        ("/ImageMask true /BitsPerComponent 1", true),
        ("/ImageMask true", true),
        ("/ImageMask true /Decode [1 0]", false),
        (
            "/ColorSpace [/Indexed /DeviceRGB 1 <0000FFFFEE00>] /BitsPerComponent 1",
            true,
        ),
        (
            "/ColorSpace [/Indexed /DeviceRGB 1 <FFEE00000080>] /BitsPerComponent 1",
            false,
        ),
        (
            "/ColorSpace [/Indexed /DeviceRGB 1 <FFEE00000080>] /BitsPerComponent 1 /Decode [1 0]",
            true,
        ),
        (
            "/ColorSpace [/Separation /Gold /DeviceGray << /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0] /N 1 >>] \
             /BitsPerComponent 1",
            false,
        ),
        (
            "/ColorSpace /DeviceGray /BitsPerComponent 1 /Mask [0 0]",
            true,
        ),
        (
            "/ColorSpace /DeviceGray /BitsPerComponent 1 /SMask 7 0 R",
            true,
        ),
        (
            "/ColorSpace /DeviceGray /BitsPerComponent 1 /Mask 8 0 R",
            true,
        ),
    ] {
        let bits = page.bits(white);
        let dict = format!("{what} /Filter /FlateDecode");
        let pdf = with_bits(&dict, &deflate(&bits), |pdf| {
            let size = "/Type /XObject /Subtype /Image /Width 803 /Height 600";
            let grey = "/ColorSpace /DeviceGray /BitsPerComponent 1";
            pdf.stream(&format!("{size} {grey}"), &page.bits(false));
            pdf.stream(&format!("{size} /ImageMask true"), &page.bits(true));
        });
        for options in [Shrinking::default(), LOSSLESS] {
            let shrunk = shrink_with(&pdf, &options);
            // The page looks the same, not only alike.
            assert_eq!(shrunk.report.furthest, 0.0, "{what}");
            assert_eq!(shrunk.report.left_alone.len(), 0, "{what}");
            let masked = usize::from(what.contains("/Mask 8"));
            let done = (
                shrunk.report.pictures,
                shrunk.report.recoded,
                shrunk.report.exact,
            );
            assert_eq!(done, (1 + masked, 1 + masked, 1 + masked), "{what}");
            let all = all_bits(&shrunk.pdf);
            assert_eq!(all[0], (bits.clone(), "JBIG2Decode".into()), "{what}");
            // The mask on it, soft or not, is one too.
            if let Some(mask) = all.get(1) {
                let white = what.contains("/Mask 8");
                assert_eq!(mask, &(page.bits(white), "JBIG2Decode".into()), "{what}");
            }
        }
    }
}

/// Rows of bits as CCITT Group 3 codes them, each by itself. With `ends`, an end of line before each; with `two`, the
/// bit after it that says so, and every other row coded by the one above where they are the same; with `bytes`, each
/// row in bytes of its own.
fn group_3(page: &scans::Page, ends: bool, two: bool, bytes: bool) -> Vec<u8> {
    use fax::maps::{black::ENTRIES as BLACK, white::ENTRIES as WHITE};
    let mut out = String::new();
    let put = |out: &mut String, bits: fax::Bits| {
        *out += &format!("{:0width$b}", bits.data, width = usize::from(bits.len));
    };
    let mut above: &[bool] = &[];
    for row in page.black.chunks(page.width as usize) {
        if ends {
            out += "000000000001";
        }
        let changes = row.chunk_by(|a, b| a == b).count() - usize::from(!row[0]);
        if two && row == above {
            // Straight below: a 1 for each change, and one for the end.
            out += "0";
            out += &"1".repeat(changes + 1);
            continue;
        }
        above = row;
        if two {
            out += "1";
        }
        if row[0] {
            put(&mut out, WHITE[0].1);
        }
        for run in row.chunk_by(|a, b| a == b) {
            let table = if run[0] { &BLACK } else { &WHITE };
            if run.len() >= 64 {
                put(&mut out, table[63 + run.len() / 64].1);
            }
            put(&mut out, table[run.len() % 64].1);
        }
        if bytes {
            out += &"0".repeat((8 - out.len() % 8) % 8);
        }
    }
    let bits: Vec<u8> = out.bytes().map(|b| b - b'0').collect();
    let byte = |b: &[u8]| (0..8).fold(0, |n, k| n << 1 | b.get(k).unwrap_or(&0));
    bits.chunks(8).map(byte).collect()
}

/// The same as CCITT Group 4 codes them.
fn group_4(page: &scans::Page) -> Vec<u8> {
    let mut encoder = fax::encoder::Encoder::new(fax::VecWriter::new());
    for row in page.black.chunks(page.width as usize) {
        let colours = row.iter().map(|&black| match black {
            true => fax::Color::Black,
            false => fax::Color::White,
        });
        encoder.encode_line(colours, page.width).unwrap();
    }
    encoder.finish().unwrap().finish()
}

#[test]
fn faxes_of_every_kind_are_read_and_made_smaller() {
    let page = letters();
    let grey = "/ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /CCITTFaxDecode";
    for (what, data) in [
        ("/K -1", group_4(&page)),
        ("/K 0", group_3(&page, false, false, false)),
        ("/K 0 /EndOfLine true", group_3(&page, true, false, false)),
        (
            "/EncodedByteAlign true /EndOfBlock false",
            group_3(&page, false, false, true),
        ),
        ("/K 4 /EndOfLine true", group_3(&page, true, true, false)),
    ] {
        for (black_is_1, white) in [
            ("", true),
            ("/BlackIs1 false", true),
            ("/BlackIs1 true", false),
        ] {
            let dict =
                format!("{grey} /DecodeParms << {what} {black_is_1} /Columns 803 /Rows 600 >>");
            let pdf = with_bits(&dict, &data, |_| {});
            assert_eq!(packed_first(&pdf), page.bits(white), "{what} as made");
            let shrunk = shrink(&pdf);
            assert_eq!(
                (shrunk.report.exact, shrunk.report.furthest),
                (1, 0.0),
                "{what}"
            );
            assert_eq!(
                all_bits(&shrunk.pdf),
                [(page.bits(white), "JBIG2Decode".into())],
                "{what}"
            );
        }
    }
    // One that is cut short is what it was, and so is one that says it is wider than the picture.
    let whole = group_3(&page, false, false, false);
    for (columns, data) in [
        (803, &whole[..whole.len() / 2]),
        (900, &whole),
        (4_000_000_000u32, &whole),
    ] {
        let dict = format!("{grey} /DecodeParms << /Columns {columns} /Rows 600 >>");
        let padding = |pdf: &mut Pdf| {
            pdf.stream("/Type /Unused", &[0; 9000]);
        };
        let shrunk = shrink(&with_bits(&dict, data, padding));
        assert_eq!(shrunk.report.exact, 0);
        assert_eq!(shrunk.report.left_alone.values().sum::<usize>(), 1);
        assert_eq!(count(&shrunk.pdf, data), 1);
    }
}

fn packed_first(pdf: &[u8]) -> Vec<u8> {
    let mut first = None;
    streams(pdf, &mut |s| {
        first = first.take().or(packed_bits(s));
    });
    first.unwrap()
}

#[test]
fn the_smaller_coding_wins() {
    let coded = |page: scans::Page| {
        let shrunk = shrink_with(&scans::pdf(&[page]), &LOSSLESS);
        all_bits(&shrunk.pdf)[0].1.clone()
    };
    // What JBIG2 says about a page takes more bytes than a few white rows do.
    assert_eq!(coded(letters()), "JBIG2Decode");
    assert_eq!(coded(scans::halftone()), "JBIG2Decode");
    assert_eq!(coded(scans::Page::new(64, 9, |_, _| false)), "FlateDecode");
    // What nothing makes smaller stays as it is.
    let noise = scans::pdf(&[scans::noise(803, 600)]);
    let shrunk = shrink_with(&noise, &LOSSLESS);
    assert_eq!((shrunk.report.exact, shrunk.report.small_already), (0, 1));
}

#[test]
fn shapes_that_pictures_shared_go_once_no_picture_needs_them() {
    let page = letters();
    let first = shrink(&with_bits(
        "/ColorSpace /DeviceGray /BitsPerComponent 1",
        &page.bits(true),
        |_| {},
    ));
    let mut coded = Vec::new();
    streams(&first.pdf, &mut |s| {
        if packed_bits(s).is_some() {
            coded = s.raw_data().into_owned();
        }
    });
    // A comment segment (type 62) for no page in particular: nothing the pictures need, only large.
    let mut shapes = vec![0, 0, 0, 0, 62, 0, 0];
    let comment: Vec<u8> = scans::noise(800, 40).bits(true);
    shapes.extend((comment.len() as u32 + 4).to_be_bytes());
    shapes.extend([0x20, 0, 0, 0]);
    shapes.extend(&comment);
    let jbig2 = "/ColorSpace /DeviceGray /BitsPerComponent 1 /Filter [/JBIG2Decode] \
                 /DecodeParms [<< /JBIG2Globals 7 0 R >>]";
    let pdf = |damaged: bool| {
        with_bits(jbig2, &coded, |pdf| {
            pdf.stream("", &shapes);
            let other = format!(
                "/Type /XObject /Subtype /Image /Width 803 /Height 600 /Intent /Perceptual {jbig2}"
            );
            let coded = if damaged { &coded[..60] } else { &coded[..] };
            pdf.stream(&other, coded);
            // Shown as well, by a page that isn't there to be drawn.
            pdf.0[0] = b"<< /Type /Catalog /Pages 2 0 R /Other 8 0 R >>".to_vec();
        })
    };
    let both = shrink(&pdf(false));
    assert_eq!(
        (both.report.exact, count(&both.pdf, &comment[..99])),
        (2, 0)
    );
    assert_eq!(all_bits(&both.pdf).len(), 2);
    assert!(all_bits(&both.pdf).iter().all(|b| b.0 == page.bits(true)));
    // One that can't be read still needs them.
    let one = shrink(&pdf(true));
    assert_eq!(
        (one.report.exact, one.report.left_alone.get("damaged")),
        (0, Some(&1))
    );
}

#[test]
fn small_files_that_claim_huge_pictures_end_soon() {
    let claims = [
        (
            "/Width 60000 /Height 60000 /Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 60000 >>",
            "over 2,000 megapixels",
        ),
        (
            "/Width 4294967295 /Height 4294967295 /Filter /JBIG2Decode",
            "over 2,000 megapixels",
        ),
        (
            "/Width 0 /Height 9 /Filter /JBIG2Decode",
            "pixels that don't fit their description",
        ),
        (
            "/Width 30000 /Height 30000 /Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 30000 >>",
            "damaged",
        ),
    ];
    for (claim, why) in claims {
        let content = "q 9 0 0 9 50 50 cm /P Do Q %".to_string() + &" ".repeat(9_000);
        let mut pdf = Pdf::new(&[&content], "", "/XObject << /P 6 0 R >>", "");
        let image = "/Type /XObject /Subtype /Image /ColorSpace /DeviceGray /BitsPerComponent 1";
        pdf.stream(
            &format!("{image} {claim}"),
            &[0x26, 0xA1, 0x9F, 0xFF, 0x00, 0x51],
        );
        let report = shrink(&pdf.bytes()).report;
        assert_eq!(report.left_alone.get(why), Some(&1), "{claim}: {report:?}");
    }
}
