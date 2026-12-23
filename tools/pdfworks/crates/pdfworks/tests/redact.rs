//! Redaction against files made to leak. `gone` is the proof: it unpacks every stream of the new file and looks for
//! the secret in every encoding the original used, reads the text back, and `picture` compares what is shown.
use flate2::read::ZlibDecoder;
use pdfworks::{Area, Error, Redacted, Redaction, Unsearchable, open};
use std::io::Read;

const SECRET: &str = "Magenta Kite";
/// Pixels to the point at the default 200 to the inch.
const SCALE: f64 = 200.0 / 72.0;

/// A PDF under construction: objects 1, 2, 3 ... Object 1 is the catalog and 2 the page tree.
#[derive(Clone, Default)]
struct Pdf(Vec<Vec<u8>>);

impl Pdf {
    /// Letter pages drawing `contents`, with Helvetica as /F1 (unless `resources` has fonts); `extra` goes in every
    /// page and `resources` in its resources, `catalog` in the catalog.
    fn new(contents: &[&str], extra: &str, resources: &str, catalog: &str) -> Pdf {
        let kids: String = (0..contents.len())
            .map(|i| format!("{} 0 R ", 4 + 2 * i))
            .collect();
        let fonts = if resources.contains("/Font") {
            ""
        } else {
            "/Font << /F1 3 0 R >>"
        };
        let mut pdf = Pdf::default();
        pdf.add(&format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>"));
        pdf.add(&format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} >>",
            contents.len()
        ));
        pdf.add(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        );
        for (i, content) in contents.iter().enumerate() {
            pdf.add(&format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] {extra} \
                 /Resources << {fonts} {resources} >> /Contents {} 0 R >>",
                5 + 2 * i
            ));
            pdf.stream("", content.as_bytes());
        }
        pdf
    }

    fn page(content: &str) -> Pdf {
        Pdf::new(&[content], "", "", "")
    }

    fn add(&mut self, object: &str) -> usize {
        self.0.push(object.as_bytes().to_vec());
        self.0.len()
    }

    fn stream(&mut self, dict: &str, data: &[u8]) -> usize {
        self.0.push(stream(dict, data));
        self.0.len()
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", self.0.len() + 1);
        for (i, object) in self.0.iter().enumerate() {
            table += &format!("{:010} 00000 n \n", out.len());
            put(&mut out, i + 1, object);
        }
        let at = out.len();
        let size = self.0.len() + 1;
        out.extend(table.bytes());
        out.extend(
            format!("trailer\n<< /Size {size} /Root 1 0 R /Info << /Title ({SECRET}) >> >>\nstartxref\n{at}\n%%EOF\n")
                .bytes(),
        );
        out
    }
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut object = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    object.extend(data);
    object.extend(b"\nendstream");
    object
}

fn put(out: &mut Vec<u8>, number: usize, object: &[u8]) {
    out.extend(format!("{number} 0 obj\n").bytes());
    out.extend(object);
    out.extend(b"\nendobj\n");
}

fn find(phrase: &str) -> Redaction {
    Redaction {
        find: vec![phrase.into()],
        ..Redaction::default()
    }
}

/// `find`, for pages with pictures or drawings.
fn find_reviewed(phrase: &str) -> Redaction {
    Redaction {
        reviewed: true,
        ..find(phrase)
    }
}

fn cover(page: usize, x: f64, y: f64, width: f64, height: f64) -> Redaction {
    Redaction {
        boxes: vec![Area {
            page,
            x,
            y,
            width,
            height,
        }],
        ..Redaction::default()
    }
}

fn redact(pdf: &[u8], redaction: &Redaction) -> Redacted {
    open(pdf.to_vec()).unwrap().redact(redaction).unwrap()
}

fn text(pdf: &[u8]) -> String {
    let doc = open(pdf.to_vec()).unwrap();
    let pages: Vec<_> = (0..doc.pages()).map(|i| doc.text(i).unwrap()).collect();
    pages.join("\n\u{c}\n")
}

/// The file as it is, and then every stream in it unpacked. Written apart from the library, so the two can't share a
/// mistake.
fn unpacked(pdf: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![pdf.to_vec()];
    let mut at = 0;
    while let Some(start) = position(&pdf[at..], b"stream\n").map(|i| at + i + 7) {
        let end = start + position(&pdf[start..], b"endstream").unwrap();
        let mut plain = Vec::new();
        if ZlibDecoder::new(&pdf[start..end])
            .read_to_end(&mut plain)
            .is_ok()
        {
            out.push(plain);
        }
        at = end + 9;
    }
    out
}

fn position(all: &[u8], part: &[u8]) -> Option<usize> {
    all.windows(part.len()).position(|w| w == part)
}

/// `needle` as bytes: plain, UTF-16 both ways, and each of those in hex.
fn encodings(needle: &str) -> Vec<Vec<u8>> {
    let plain = needle.as_bytes().to_vec();
    let big: Vec<u8> = needle.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let little: Vec<u8> = needle.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut all = vec![plain, big, little];
    for i in 0..3 {
        let hex: String = all[i].iter().map(|b| format!("{b:02x}")).collect();
        all.push(hex.to_uppercase().into_bytes());
        all.push(hex.into_bytes());
    }
    all
}

/// How many times the words of `secret` are in the file, in any encoding, in any stream.
fn traces(pdf: &[u8], secret: &str) -> usize {
    let parts = unpacked(pdf);
    secret
        .split_whitespace()
        .flat_map(encodings)
        .map(|n| parts.iter().filter(|p| position(p, &n).is_some()).count())
        .sum()
}

/// The new file holds no trace of `secret`, and nothing but the kinds of object it is meant to have.
fn gone(new: &Redacted, secret: &str) {
    assert_eq!(traces(&new.pdf, secret), 0, "traces of {secret:?}");
    let said = text(&new.pdf).to_lowercase();
    for word in secret.to_lowercase().split_whitespace() {
        assert!(!said.contains(word), "{word:?} is in the text: {said:?}");
    }
    only_what_we_write(&new.pdf);
}

/// Every name outside a stream is one this library writes, so no other part of a PDF came along.
fn only_what_we_write(pdf: &[u8]) {
    const NAMES: &str = " Type Catalog Pages Page Parent Kids Count MediaBox Contents Resources XObject P Font Image \
        Subtype Width Height ColorSpace DeviceRGB DeviceGray BitsPerComponent Filter FlateDecode DCTDecode DecodeParms \
        Predictor Colors Columns Length Type0 F Blank BaseFont Encoding Identity DescendantFonts ToUnicode CIDFontType2 \
        DW CIDToGIDMap CIDSystemInfo Registry Ordering Supplement FontDescriptor FontName Flags FontBBox ItalicAngle Ascent \
        Descent CapHeight StemV FontFile2 Size Root ";
    let mut outside = Vec::new();
    let mut at = 0;
    while let Some(start) = position(&pdf[at..], b"stream\n").map(|i| at + i) {
        outside.extend(&pdf[at..start]);
        at = start + 7 + position(&pdf[start + 7..], b"endstream").unwrap() + 9;
    }
    outside.extend(&pdf[at..]);
    let outside = String::from_utf8_lossy(&outside).into_owned();
    for name in outside.split('/').skip(1) {
        let name: String = name
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        assert!(NAMES.contains(&format!(" {name} ")), "/{name} in the file");
    }
    assert_eq!(outside.matches("%%EOF").count(), 1, "one revision");
}

/// Page `index` as RGB pixels, at the size redaction draws it.
fn picture(pdf: &[u8], index: usize) -> (usize, Vec<u8>) {
    let doc = open(pdf.to_vec()).unwrap();
    let (w, h) = doc.size(index).unwrap();
    let side = |n: f32| (f64::from(n) * SCALE) as u32;
    let png = doc.thumbnail(index, side(w), side(h)).unwrap().png;
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info().unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut rgb).unwrap();
    rgb.truncate(info.buffer_size());
    (info.width as usize, rgb)
}

/// The boxes are black in the new file, and everything else is as it was. Returns the mean difference outside.
fn looks_right(old: &[u8], new: &Redacted) {
    for (i, page) in new.report.pages.iter().enumerate() {
        let ((width, before), (new_width, after)) = (picture(old, i), picture(&new.pdf, i));
        assert_eq!((width, before.len()), (new_width, after.len()));
        let (mut total, mut far, mut outside) = (0u64, 0u64, 0u64);
        for (n, (a, b)) in before
            .as_chunks::<3>()
            .0
            .iter()
            .zip(after.as_chunks::<3>().0)
            .enumerate()
        {
            let (x, y) = ((n % width) as f64 / SCALE, (n / width) as f64 / SCALE);
            // Half a pixel in from the box's edge, and one out: the picture is placed again when it is drawn.
            let within = |by: f64| {
                page.boxes.iter().any(|r| {
                    x >= r.x - by
                        && x < r.x + r.width + by
                        && y >= r.y - by
                        && y < r.y + r.height + by
                })
            };
            if within(-1.0 / SCALE) {
                assert!(
                    b.iter().all(|&v| v < 8),
                    "page {i}: {b:?} in a box at {x}, {y}"
                );
            } else if !within(1.5 / SCALE) {
                let d = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
                total += u64::from(d);
                far += u64::from(d > 128);
                outside += 1;
            }
        }
        let (mean, far) = (total as f64 / outside as f64, far as f64 / outside as f64);
        println!("page {i}: mean difference {mean:.4}, far off {far:.6}");
        assert!(mean < MEAN, "page {i}: mean difference {mean}");
        assert!(far < FAR, "page {i}: {far} of the pixels are far off");
    }
}
/// Bars for `looks_right`.
const MEAN: f64 = 0.5;
const FAR: f64 = 0.002;

/// Redact the secret by finding it, and prove it.
fn finds(pdf: &[u8]) -> Redacted {
    assert!(traces(pdf, SECRET) > 0, "the original must have the secret");
    let new = redact(pdf, &find_reviewed(SECRET));
    gone(&new, SECRET);
    looks_right(pdf, &new);
    new
}

#[test]
fn a_phrase_goes_and_the_rest_stays() {
    let pdf = Pdf::page(
        "BT /F1 12 Tf 72 720 Td (Fly the Magenta Kite today) Tj 0 -16 Td (Bring a long string) Tj ET \
         0.2 0.4 0.8 rg 72 600 200 60 re f",
    )
    .bytes();
    let new = redact(&pdf, &find(SECRET));
    gone(&new, SECRET);
    looks_right(&pdf, &new);
    assert_eq!(text(&new.pdf), "Fly the today\nBring a long string");
    assert_eq!(new.report.found_on, [1]);
    let page = &new.report.pages[0];
    assert_eq!((page.words, page.words_left_out), (7, 0));
    assert_eq!(page.boxes.len(), 1);
    // The same input gives the same file: no date, no random id.
    assert_eq!(redact(&pdf, &find(SECRET)).pdf, new.pdf);
}

#[test]
fn a_box_takes_every_word_it_touches() {
    let pdf =
        Pdf::page("BT /F1 12 Tf 72 720 Td (Magenta) Tj 100 0 Td (Kite) Tj 100 0 Td (stays) Tj ET")
            .bytes();
    // The box covers the end of the first word and the start of the second.
    let new = redact(&pdf, &cover(0, 100.0, 60.0, 80.0, 14.0));
    gone(&new, SECRET);
    looks_right(&pdf, &new);
    assert_eq!(text(&new.pdf), "stays");
}

#[test]
fn split_text_is_found() {
    let cases = [
        // Kerned apart, letter by letter, and with word gaps instead of spaces.
        "[(M) 60 (ag) -20 (en) 35 (ta) -300 (K) 10 (ite)] TJ",
        "(Mag) Tj (en) Tj (ta ) Tj (Ki) Tj (te) Tj",
        "3 Tc (Magenta Kite) Tj",
        "9 Tc (Magenta Kite) Tj",
        // Over a line end, with and without a hyphen.
        "(the Magen-) Tj 0 -14 Td (ta Kite) Tj",
        "(the Magenta) Tj 0 -14 Td (Kite) Tj",
        "/F1 9 Tf (MAGENTA) Tj /F1 12 Tf ( kite) Tj",
        "<4D6167656E7461204B697465> Tj",
        "(\\115agenta\\040\\113ite) Tj",
        // Accents.
        "(M\\341genta K\\356te) Tj",
        // Filled, then stroked.
        "2 Tr (Magenta Kite) Tj",
        "1 Tr (Magenta Kite) Tj",
    ];
    for case in cases {
        let pdf = Pdf::page(&format!(
            "q BT /F1 12 Tf 72 720 Td {case} ET Q BT /F1 12 Tf 72 600 Td (plain words) Tj ET"
        ))
        .bytes();
        let new = redact(&pdf, &find(SECRET));
        gone(&new, SECRET);
        looks_right(&pdf, &new);
        assert!(text(&new.pdf).ends_with("plain words"), "{case}");
        dark_only_in_boxes(&new, 700.0, case);
    }
}

/// Above `bottom` (from the paper's bottom), no ink is left outside the boxes: every letter of the secret is covered.
fn dark_only_in_boxes(new: &Redacted, bottom: f64, case: &str) {
    let (width, rgb) = picture(&new.pdf, 0);
    let boxes = &new.report.pages[0].boxes;
    let the = case.contains("the ");
    for (n, p) in rgb.as_chunks::<3>().0.iter().enumerate() {
        let (x, y) = ((n % width) as f64 / SCALE, (n / width) as f64 / SCALE);
        let in_box = boxes.iter().any(|r| {
            x >= r.x - 0.5
                && x <= r.x + r.width + 0.5
                && y >= r.y - 0.5
                && y <= r.y + r.height + 0.5
        });
        let ink = p.iter().any(|&v| v < 200);
        if ink && !in_box && y < 792.0 - bottom && !(the && x < 95.0) {
            panic!("{case}: ink left at {x:.1}, {y:.1}");
        }
    }
}

#[test]
fn letters_drawn_out_of_order_or_twice_are_found() {
    // Every other letter first, then the ones between them, each at its own place.
    let place = |i: usize, c: char, by: f64| {
        format!("1 0 0 1 {} 720 Tm ({c}) Tj ", 72.0 + 10.0 * i as f64 + by)
    };
    let letters: Vec<(usize, char)> = SECRET.chars().enumerate().collect();
    let (even, odd): (Vec<_>, Vec<_>) = letters.iter().copied().partition(|(i, _)| i % 2 == 0);
    let shuffled: String = even
        .iter()
        .chain(&odd)
        .map(|&(i, c)| place(i, c, 0.0))
        .collect();
    // Each letter twice, half a point apart, to look bold.
    let bold: String = letters
        .iter()
        .map(|&(i, c)| place(i, c, 0.0) + &place(i, c, 0.5))
        .collect();
    for case in [shuffled, bold] {
        let pdf = Pdf::page(&format!("BT /F1 12 Tf {case} ET")).bytes();
        let new = redact(&pdf, &find(SECRET));
        gone(&new, SECRET);
        assert_eq!(text(&new.pdf), "");
        dark_only_in_boxes(&new, 0.0, &case);
    }
}

#[test]
fn a_browser_s_pdf() {
    // Two-byte codes in subset TrueType fonts, ligatures, a phrase half bold and half italic, and the phrase again in
    // the title, the outline, the structure tree's text and a link (see tests/data/browser.html).
    let pdf = include_bytes!("data/browser.pdf");
    let new = redact(pdf, &find(SECRET));
    gone(&new, SECRET);
    gone(&new, "magenta-kite example.com Chromium");
    looks_right(pdf, &new);
    assert_eq!(new.report.pages[0].boxes.len(), 2);
    assert_eq!(new.report.pages[0].words_left_out, 0);
    let said = text(&new.pdf);
    assert!(
        said.contains(
            "O\u{FB00}ices, fjords and di\u{FB00}icult wa\u{FB04}es: ligatures and “quotes”."
        ),
        "{said}"
    );
    assert_eq!(
        said.replace(char::is_whitespace, ""),
        text(pdf)
            .replace(char::is_whitespace, "")
            .replace("MagentaKite", "")
            .replace("magentakite", "")
    );
}

/// A Type 0 font with two-byte codes and only a ToUnicode map to say what they are.
#[test]
fn codes_that_only_their_map_explains() {
    let mut pdf = Pdf::new(
        &[
            "BT /F2 14 Tf 72 720 Td <00010002000300020005> Tj <000200080009000A000B> Tj 0 -20 Td <0003000B> Tj ET",
        ],
        "",
        "/Font << /F2 6 0 R >>",
        "",
    );
    pdf.add(
        "<< /Type /Font /Subtype /Type0 /BaseFont /Codes /Encoding /Identity-H /DescendantFonts [7 0 R] /ToUnicode 8 0 R >>",
    );
    pdf.add(
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Codes /DW 600 \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> >>",
    );
    let codes = [
        (1, "M"),
        (2, "a"),
        (3, "g"),
        (5, "ent"),
        (8, " "),
        (9, "K"),
        (10, "i"),
        (11, "te"),
    ];
    let entries: String = codes
        .iter()
        .map(|(code, s)| {
            let hex: String = s.encode_utf16().map(|u| format!("{u:04X}")).collect();
            format!("<{code:04X}> <{hex}>\n")
        })
        .collect();
    pdf.stream(
        "",
        format!(
            "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /X def /CMapType 2 def\n\
             1 begincodespacerange <0000> <FFFF> endcodespacerange\n{} beginbfchar\n{entries}endbfchar\n\
             endcmap CMapName currentdict /CMap defineresource pop end end",
            codes.len()
        )
        .as_bytes(),
    );
    let bytes = pdf.bytes();
    assert_eq!(text(&bytes), "Magaenta Kite\ngte");
    let new = redact(&bytes, &find_reviewed("Magaenta Kite"));
    gone(&new, "Magaenta Kite");
    // Its map gone, the codes themselves are too.
    assert_eq!(traces(&new.pdf, "\u{1}\u{2}\u{3}\u{2}\u{5}"), 0);
}

#[test]
fn a_form_shared_by_pages_goes_from_each() {
    let page = "q 1 0 0 1 0 -100 cm /X Do Q BT /F1 12 Tf 72 300 Td (page words) Tj ET";
    let mut pdf = Pdf::new(&[page, page, "/X Do"], "", "/XObject << /X 10 0 R >>", "");
    let dict = |more: &str| {
        format!(
            "/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> {more} >>"
        )
    };
    // The phrase is half in the form and half in a form inside that.
    pdf.stream(
        &dict("/XObject << /Y 11 0 R >>"),
        b"BT /F1 12 Tf 72 720 Td (Magenta) Tj ET /Y Do",
    );
    pdf.stream(&dict(""), b"BT /F1 12 Tf 125 720 Td (Kite) Tj ET");
    let new = finds(&pdf.bytes());
    assert_eq!(new.report.found_on, [3]);
    assert_eq!(text(&new.pdf), "page words\n\u{c}\npage words\n\u{c}\n");

    // A box on one page leaves the others as they were.
    let one = redact(&pdf.bytes(), &cover(1, 60.0, 160.0, 200.0, 20.0));
    looks_right(&pdf.bytes(), &one);
    assert_eq!(text(&one.pdf).matches("Magenta").count(), 2);
}

#[test]
fn pictures_lose_the_pixels_under_a_box() {
    // A photograph (noise), and the same drawn inline.
    let (w, h) = (120usize, 60usize);
    let noise: Vec<u8> = (0..w * h)
        .scan(7u32, |s, _| {
            *s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
            Some((*s >> 16) as u8)
        })
        .collect();
    let hex: String = noise.iter().map(|b| format!("{b:02X}")).collect();
    let inline =
        format!("q 240 0 0 120 72 200 cm BI /W {w} /H {h} /CS /G /BPC 8 /F /AHx ID {hex}> EI Q");
    let mut pdf = Pdf::new(
        &["q 240 0 0 120 72 600 cm /I Do Q", &inline],
        "",
        "/XObject << /I 8 0 R >>",
        "",
    );
    pdf.stream(
        &format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent 8"),
        &noise,
    );
    let bytes = pdf.bytes();
    // The right half of each.
    let mut both = cover(0, 192.0, 60.0, 200.0, 140.0);
    both.boxes.push(Area {
        page: 1,
        y: 460.0,
        ..both.boxes[0]
    });
    let new = redact(&bytes, &both);
    looks_right(&bytes, &new);
    only_what_we_write(&new.pdf);
    for part in unpacked(&new.pdf) {
        assert!(position(&part, &noise[60..76]).is_none());
        assert!(position(&part, &hex.as_bytes()[120..152]).is_none());
    }

    // Finding a phrase can't look into a picture, so it says so.
    let doc = open(bytes).unwrap();
    let Err(Error::Unsearchable(pages)) = doc.redact(&find(SECRET)) else {
        panic!("a page of pictures passed for searched");
    };
    assert_eq!(pages.len(), 2);
    assert!(pages[0].1.contains(&Unsearchable::Pictures));
}

#[test]
fn a_page_of_photographs_is_a_jpeg_with_the_box_blanked_first() {
    let side = 1200usize;
    let noise: Vec<u8> = (0..side * side * 3)
        .scan(1u32, |s, _| {
            *s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
            Some((*s >> 16) as u8)
        })
        .collect();
    let mut pdf = Pdf::new(
        &["612 0 0 792 0 0 cm /I Do"],
        "",
        "/XObject << /I 6 0 R >>",
        "",
    );
    pdf.stream(
        &format!("/Type /XObject /Subtype /Image /Width {side} /Height {side} /ColorSpace /DeviceRGB /BitsPerComponent 8"),
        &noise,
    );
    let new = redact(&pdf.bytes(), &cover(0, 100.0, 100.0, 300.0, 200.0));
    assert!(position(&new.pdf, b"/DCTDecode").is_some());
    only_what_we_write(&new.pdf);
    let (width, rgb) = picture(&new.pdf, 0);
    let at = |x: f64, y: f64| rgb[((y * SCALE) as usize * width + (x * SCALE) as usize) * 3];
    for (x, y) in [(105.0, 105.0), (250.0, 200.0), (395.0, 295.0)] {
        assert!(at(x, y) < 12, "{} at {x}, {y}", at(x, y));
    }
}

#[test]
fn turned_and_cropped_pages() {
    // The secret at 150, 500 on the paper; the crop box starts at 100, 200 and is 400 × 500.
    let content = "BT /F1 12 Tf 150 500 Td (Magenta Kite) Tj 0 -100 Td (plain words) Tj ET";
    // Where its baseline starts, on the page as shown.
    let shown = [
        (0, 50.0, 200.0),
        (90, 300.0, 50.0),
        (180, 350.0, 300.0),
        (270, 200.0, 350.0),
    ];
    for (turn, x, y) in shown {
        let crop = format!("/CropBox [100 200 500 700] /Rotate {turn}");
        let bytes = Pdf::new(&[content], &crop, "", "").bytes();
        let new = finds(&bytes);
        let r = &new.report.pages[0].boxes[0];
        assert!(
            x >= r.x - 0.5
                && x <= r.x + r.width + 0.5
                && y >= r.y - 0.5
                && y <= r.y + r.height + 0.5,
            "turned {turn}: {r:?} should have {x}, {y} on its edge"
        );
        let said = text(&new.pdf);
        assert_eq!(said, "plain words", "turned {turn}: {:?}", new.report);
        // The same place as a box.
        let by_box = redact(&bytes, &cover(0, r.x, r.y, r.width, r.height));
        gone(&by_box, SECRET);
        looks_right(&bytes, &by_box);
        let size = |pdf: &[u8]| open(pdf.to_vec()).unwrap().size(0).unwrap();
        assert_eq!(size(&bytes), size(&new.pdf));
    }
}

#[test]
fn annotations_and_form_fields() {
    let mut pdf = Pdf::new(
        &["BT /F1 12 Tf 72 720 Td (See the note) Tj ET"],
        "/Annots [6 0 R 7 0 R 8 0 R 9 0 R]",
        "",
        "/AcroForm << /Fields [7 0 R] /NeedAppearances false >>",
    );
    pdf.add("<< /Type /Annot /Subtype /FreeText /Rect [72 600 300 630] /Contents (Magenta Kite) /AP << /N 10 0 R >> >>");
    pdf.add("<< /Type /Annot /Subtype /Widget /FT /Tx /T (kite name) /V (Magenta Kite) /DV (Magenta Kite) /Rect [72 500 300 530] /AP << /N 10 0 R >> >>");
    // A comment without a drawing, a hidden one, and what they say only in UTF-16.
    let wide = "FEFF004D006100670065006E007400610020004B006900740065";
    pdf.add(&format!("<< /Type /Annot /Subtype /Text /Rect [400 600 420 620] /Contents <{wide}> /RC (<p>Magenta Kite</p>) >>"));
    pdf.add("<< /Type /Annot /Subtype /FreeText /F 2 /Rect [72 400 300 430] /Contents (Magenta Kite) /AP << /N 10 0 R >> >>");
    pdf.stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 228 30] /Resources << /Font << /F1 3 0 R >> >>",
        b"BT /F1 12 Tf 4 10 Td (Magenta Kite) Tj ET",
    );
    let new = finds(&pdf.bytes());
    assert_eq!(new.report.pages[0].boxes.len(), 2);
    assert_eq!(text(&new.pdf), "See the note");
}

#[test]
fn what_only_the_file_knows() {
    // Metadata, an outline, structure text, an attachment, a script, a named destination, page labels, private data.
    let mut pdf = Pdf::new(
        &[
            "/Span << /ActualText (Magenta Kite) /MCID 0 >> BDC BT /F1 12 Tf 72 720 Td (Our club) Tj ET EMC",
        ],
        "/PieceInfo << /App << /Private (Magenta Kite) >> >>",
        "",
        "/Metadata 6 0 R /Outlines 7 0 R /StructTreeRoot 9 0 R /Names << /EmbeddedFiles << /Names [(Magenta Kite) 11 0 R] >> \
         /JavaScript << /Names [(a) << /S /JavaScript /JS (app.alert\\('Magenta Kite'\\)) >>] >> >> \
         /PageLabels << /Nums [0 << /P (Magenta Kite) >>] >>",
    );
    pdf.stream(
        "/Type /Metadata /Subtype /XML",
        b"<x:xmpmeta><dc:title>Magenta Kite</dc:title></x:xmpmeta>",
    );
    pdf.add("<< /Type /Outlines /First 8 0 R /Last 8 0 R /Count 1 >>");
    pdf.add("<< /Title (Magenta Kite) /Parent 7 0 R /Dest [4 0 R /Fit] >>");
    pdf.add("<< /Type /StructTreeRoot /K 10 0 R >>");
    pdf.add("<< /Type /StructElem /S /Span /P 9 0 R /Pg 4 0 R /K 0 /Alt (Magenta Kite) /E (Magenta Kite) >>");
    pdf.add("<< /Type /Filespec /F (Magenta Kite.txt) /EF << /F 12 0 R >> >>");
    pdf.stream("/Type /EmbeddedFile", b"Magenta Kite");
    // Nothing points at this one.
    pdf.stream("", b"BT (Magenta Kite) Tj ET");
    let bytes = pdf.bytes();
    assert!(traces(&bytes, SECRET) > 0);
    let new = redact(&bytes, &cover(0, 400.0, 400.0, 10.0, 10.0));
    gone(&new, SECRET);
    assert_eq!(text(&new.pdf), "Our club");
}

#[test]
fn earlier_revisions() {
    let first = Pdf::page("BT /F1 12 Tf 72 720 Td (Magenta Kite) Tj ET").bytes();
    let was = String::from_utf8_lossy(&first).into_owned();
    let at: usize = was
        .rsplit("startxref\n")
        .next()
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    // The page's content replaced, the old one still in the file.
    let mut bytes = first.clone();
    let offset = bytes.len();
    put(
        &mut bytes,
        5,
        &stream("", b"BT /F1 12 Tf 72 720 Td (Second draft) Tj ET"),
    );
    let table = bytes.len();
    bytes.extend(
        format!("xref\n5 1\n{offset:010} 00000 n \ntrailer\n<< /Size 6 /Root 1 0 R /Prev {at} >>\nstartxref\n{table}\n%%EOF\n").bytes(),
    );
    assert_eq!(text(&bytes), "Second draft");
    assert!(traces(&bytes, SECRET) > 0);
    let new = redact(&bytes, &find("draft"));
    gone(&new, SECRET);
    gone(&new, "draft");
    assert_eq!(text(&new.pdf), "Second");
    // The old text isn't in this document any more: looking for it is a mistake worth hearing about.
    assert_eq!(
        open(bytes).unwrap().redact(&find(SECRET)).unwrap_err(),
        Error::NotFound(0)
    );
}

#[test]
fn object_streams() {
    // Everything but the streams in an object stream, listed by a cross-reference stream.
    let pdf = Pdf::new(
        &["BT /F1 12 Tf 72 720 Td (Fly the Magenta Kite) Tj ET"],
        "/Annots [<< /Type /Annot /Subtype /Text /Rect [0 0 9 9] /Contents (Magenta Kite) >>]",
        "",
        "",
    );
    let (mut heads, mut bodies) = (String::new(), Vec::new());
    for (i, object) in pdf.0[..4].iter().enumerate() {
        heads += &format!("{} {} ", i + 1, bodies.len());
        bodies.extend(object);
        bodies.push(b' ');
    }
    let mut packed = heads.clone().into_bytes();
    packed.extend(&bodies);
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut zlib, &packed).unwrap();
    let packed = zlib.finish().unwrap();

    let mut out = b"%PDF-1.7\n".to_vec();
    let content = out.len();
    put(&mut out, 5, &pdf.0[4]);
    let objects = out.len();
    put(
        &mut out,
        6,
        &stream(
            &format!(
                "/Type /ObjStm /N 4 /First {} /Filter /FlateDecode",
                heads.len()
            ),
            &packed,
        ),
    );
    let table = out.len();
    let mut rows = vec![[0, 0, 0, 0]];
    rows.extend((0..4).map(|i| [2, 0, 6, i]));
    for at in [content, objects, table] {
        rows.push([1, (at >> 8) as u8, at as u8, 0]);
    }
    put(
        &mut out,
        7,
        &stream("/Type /XRef /Size 8 /W [1 2 1] /Root 1 0 R", &rows.concat()),
    );
    out.extend(format!("startxref\n{table}\n%%EOF\n").bytes());
    assert_eq!(text(&out), "Fly the Magenta Kite");
    let new = finds(&out);
    assert_eq!(text(&new.pdf), "Fly the");
}

#[test]
fn text_that_doesn_t_show_is_not_carried_over() {
    let hidden = [
        ("invisible", "3 Tr 72 600 Td (Magenta Kite) Tj"),
        ("white on white", "1 g 72 600 Td (Magenta Kite) Tj"),
        ("nearly white", "0.95 g 72 600 Td (Magenta Kite) Tj"),
        ("off the page", "72 900 Td (Magenta Kite) Tj"),
        ("half off the page", "580 600 Td (Magenta Kite) Tj"),
        (
            "under a black box",
            "72 600 Td (Magenta Kite) Tj ET 0 g 60 590 200 30 re f BT",
        ),
        (
            "under a white box",
            "72 600 Td (Magenta Kite) Tj ET 1 g 60 590 200 30 re f BT",
        ),
        (
            "under a white box with other words on it",
            "72 600 Td (Magenta Kite) Tj ET 1 g 60 590 200 30 re f 0 g BT /F1 12 Tf 72 600 Td (Harbour Seal) Tj",
        ),
        (
            "clipped away",
            "ET q 0 0 10 10 re W n BT /F1 12 Tf 72 600 Td (Magenta Kite) Tj ET Q BT",
        ),
        (
            "half clipped",
            "ET q 0 603 612 200 re W n BT /F1 12 Tf 72 600 Td (Magenta Kite) Tj ET Q BT",
        ),
        (
            "too small to read",
            "/F1 0.2 Tf 72 600 Td (Magenta Kite) Tj",
        ),
        ("see-through", "/Clear gs 72 600 Td (Magenta Kite) Tj"),
    ];
    for (how, draw) in hidden {
        let content = format!("BT /F1 12 Tf 72 720 Td (plain words) Tj ET BT /F1 12 Tf {draw} ET");
        let bytes = Pdf::new(
            &[&content],
            "",
            "/ExtGState << /Clear << /ca 0.05 >> >>",
            "",
        )
        .bytes();
        assert!(text(&bytes).contains(SECRET), "{how}");
        // A box somewhere else: nobody knew the text was there.
        let new = redact(&bytes, &cover(0, 10.0, 10.0, 10.0, 10.0));
        let said = text(&new.pdf);
        assert!(
            !said.contains("Magenta") && !said.contains("Kite"),
            "{how}: {said}"
        );
        assert!(said.starts_with("plain words"), "{how}: {said}");
        assert_eq!(new.report.pages[0].words_left_out, 2, "{how}");
        gone(&new, SECRET);
        // Looked for, it is found, and its place is covered too.
        gone(&redact(&bytes, &find(SECRET)), SECRET);
    }
}

#[test]
fn drawings_under_a_box() {
    let bytes =
        Pdf::page("5 w 100 700 m 200 650 l 300 700 l S 1 0 0 rg 400 400 50 50 re f").bytes();
    let new = redact(&bytes, &cover(0, 90.0, 80.0, 220.0, 80.0));
    looks_right(&bytes, &new);
    only_what_we_write(&new.pdf);
    let Err(Error::Unsearchable(pages)) = open(bytes).unwrap().redact(&find("red")) else {
        panic!("a drawing passed for searched");
    };
    assert_eq!(
        pages[0].1.iter().copied().collect::<Vec<_>>(),
        [Unsearchable::Drawings]
    );
}

#[test]
fn letters_drawn_by_the_file_itself() {
    // A Type 3 font without characters for its codes, and text inside a tiling pattern.
    let mut pdf = Pdf::new(
        &["BT /F3 20 Tf 72 700 Td (ab) Tj ET /Pattern cs /T scn 72 500 200 50 re f"],
        "",
        "/Font << /F3 6 0 R >> /Pattern << /T 8 0 R >>",
        "",
    );
    pdf.add("<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] /Encoding << /Differences [97 /x1 /x2] >> /CharProcs << /x1 7 0 R /x2 7 0 R >> /FirstChar 97 /LastChar 98 /Widths [1000 1000] /Resources << >> >>");
    pdf.stream("", b"1000 0 0 0 800 800 d1 0 0 800 800 re f");
    pdf.stream(
        "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 100 20] /XStep 100 /YStep 20 /Resources << /Font << /F1 3 0 R >> >>",
        b"BT /F1 12 Tf 2 4 Td (Magenta Kite) Tj ET",
    );
    let bytes = pdf.bytes();
    let Err(Error::Unsearchable(pages)) = open(bytes.clone()).unwrap().redact(&find(SECRET)) else {
        panic!("letters without characters passed for searched");
    };
    assert!(pages[0].1.contains(&Unsearchable::Glyphs));
    assert!(pages[0].1.contains(&Unsearchable::Patterns));
    let new = redact(&bytes, &cover(0, 60.0, 230.0, 230.0, 70.0));
    gone(&new, SECRET);
    looks_right(&bytes, &new);
}

#[test]
fn it_refuses_rather_than_guess() {
    let doc = open(Pdf::page("BT /F1 12 Tf 72 720 Td (plain words) Tj ET").bytes()).unwrap();
    let refused = |r: Redaction| doc.redact(&r).unwrap_err();
    assert_eq!(refused(Redaction::default()), Error::NothingToRedact);
    assert_eq!(refused(find(SECRET)), Error::NotFound(0));
    assert_eq!(refused(find(" - ")), Error::EmptyPhrase(0));
    let mut two = find("plain");
    two.find.push("plane".into());
    assert_eq!(refused(two), Error::NotFound(1));
    assert_eq!(
        refused(cover(1, 1.0, 1.0, 1.0, 1.0)),
        Error::NoPage { index: 1, pages: 1 }
    );
    for (x, y, w, h) in [
        (1.0, 1.0, 0.0, 5.0),
        (1.0, 1.0, -5.0, 5.0),
        (700.0, 1.0, 5.0, 5.0),
        (1.0, 1.0, f64::NAN, 5.0),
        (-9.0, 1.0, 5.0, 5.0),
    ] {
        assert_eq!(refused(cover(0, x, y, w, h)), Error::Area(0));
    }
    let fine = Redaction {
        dpi: 601,
        ..find("plain")
    };
    assert_eq!(refused(fine), Error::Dpi(601));
}

#[test]
fn what_is_left_doesn_t_spell_the_phrase_either() {
    let bytes = Pdf::page("BT /F1 12 Tf 72 720 Td (big ki kite te day) Tj ET").bytes();
    let new = redact(&bytes, &find("kite"));
    assert_eq!(text(&new.pdf), "big day");
}

#[test]
fn a_box_hides_which_letters_it_covers() {
    // Low letters and tall ones get boxes of one height; an accent that reaches higher is covered as well.
    let height = |word: &str, ask: &str| {
        let bytes = Pdf::page(&format!("BT /F1 24 Tf 72 600 Td ({word}) Tj ET")).bytes();
        let new = redact(&bytes, &find(ask));
        dark_only_in_boxes(&new, 0.0, word);
        new.report.pages[0].boxes[0].height
    };
    assert_eq!(height("nurse", "nurse"), height("fly", "fly"));
    assert!(height("\\305ngstr\\366m", "Angstrom") > height("fly", "fly"));
}

/// `words` drawn letter by letter, `step` ems apart, with a copy of each letter `dx`, `dy` ems away.
struct Shadow {
    dx: f64,
    dy: f64,
    /// The copy is drawn before its letter, so the letter is on top.
    under: bool,
    grey: f64,
    /// Between the end of a letter and the start of the next.
    tracking: f64,
}

impl Shadow {
    /// At 24 points, from `x`, `y`.
    fn draw(&self, words: &str, x: f64, y: f64) -> String {
        let mut out = String::new();
        let mut at = x;
        for c in words.chars() {
            let letter = format!("0 g 1 0 0 1 {at:.3} {y:.3} Tm ({c}) Tj\n");
            let copy = format!(
                "{} g 1 0 0 1 {:.3} {:.3} Tm ({c}) Tj\n",
                self.grey,
                at + 24.0 * self.dx,
                y + 24.0 * self.dy
            );
            out += &if self.under {
                copy + &letter
            } else {
                letter + &copy
            };
            at += 24.0 * (helvetica(c) + self.tracking);
        }
        out
    }
}

/// Helvetica's widths, for the letters the shadow tests use.
fn helvetica(c: char) -> f64 {
    match c {
        'i' | 'l' | 'j' => 0.222,
        't' | 'f' | ' ' => 0.278,
        'k' | 'z' => 0.5,
        'S' | 'E' | 'K' => 0.667,
        'C' | 'R' => 0.722,
        'T' => 0.611,
        'M' => 0.833,
        _ => 0.556,
    }
}

#[test]
fn letters_with_a_shadow_each_are_found() {
    for word in ["SECRET", "little kite", "Magenta 777"] {
        // A page for each kind of shadow, so that they are drawn on every core.
        let (mut cases, mut pages) = (Vec::new(), Vec::new());
        for by in [0.12, 0.125, 0.17, 0.22, 0.25, 0.278, 0.33, 0.4, 0.5] {
            let ways = [(1, -1), (-1, 1), (1, 0), (-1, 0), (0, 1), (0, -1)];
            for (dx, dy) in ways.map(|(x, y)| (by * f64::from(x), by * f64::from(y))) {
                for (under, grey) in [(true, 0.7), (false, 0.7), (true, 0.0)] {
                    for tracking in [0.0, 0.08, 0.3] {
                        let shadow = Shadow {
                            dx,
                            dy,
                            under,
                            grey,
                            tracking,
                        };
                        // The plain one is found either way: the other must not be missed in silence.
                        pages.push(format!(
                            "BT /F1 24 Tf 72 700 Td (plain {word} here) Tj {} ET",
                            shadow.draw(word, 72.0, 500.0)
                        ));
                        cases.push(format!("{word} {dx} {dy} {under} {grey} {tracking}"));
                    }
                }
            }
        }
        let contents: Vec<&str> = pages.iter().map(String::as_str).collect();
        let new = redact(&Pdf::new(&contents, "", "", "").bytes(), &find(word));
        let doc = open(new.pdf.clone()).unwrap();
        let missed: Vec<&String> = (0..cases.len())
            .filter(|&i| {
                let page = &new.report.pages[i];
                doc.text(i).unwrap() != "plain here"
                    || (page.words, page.words_left_out) != (2, 0)
                    // Looking at the pictures takes longest: every seventh meets each kind.
                    || (i % 7 == 0 && !only_boxes_below(&new, i, 200.0))
            })
            .map(|i| &cases[i])
            .collect();
        assert!(missed.is_empty(), "{} missed: {missed:#?}", missed.len());
    }
}

/// Below `top` points from the top, the page has ink only inside its boxes.
fn only_boxes_below(new: &Redacted, page: usize, top: f64) -> bool {
    let (width, rgb) = picture(&new.pdf, page);
    rgb.as_chunks::<3>().0.iter().enumerate().all(|(n, p)| {
        let (x, y) = ((n % width) as f64 / SCALE, (n / width) as f64 / SCALE);
        y < top
            || p.iter().all(|&v| v > 200)
            || new.report.pages[page].boxes.iter().any(|r| {
                let edge = 1.5 / SCALE;
                x >= r.x - edge
                    && x <= r.x + r.width + edge
                    && y >= r.y - edge
                    && y <= r.y + r.height + edge
            })
    })
}

#[test]
fn a_shadowed_phrase_is_found_wherever_it_runs() {
    let shadow = Shadow {
        dx: 0.17,
        dy: -0.17,
        under: true,
        grey: 0.7,
        tracking: 0.05,
    };
    let wrapped = shadow.draw("the Magenta", 72.0, 500.0) + &shadow.draw("Kite", 72.0, 470.0);
    // Further off than any shadow, in another colour.
    let far = Shadow {
        dx: 1.3,
        dy: -0.1,
        ..shadow
    }
    .draw(SECRET, 72.0, 500.0);
    // Three copies of each letter, the last at the other side.
    let three: String = SECRET
        .chars()
        .enumerate()
        .map(|(i, c)| {
            let x = 72.0 + 20.0 * i as f64;
            format!(
                "0.8 g 1 0 0 1 {} 495 Tm ({c}) Tj 0.5 g 1 0 0 1 {} 505 Tm ({c}) Tj 0 g 1 0 0 1 {x} 500 Tm ({c}) Tj\n",
                x + 5.0,
                x - 5.0
            )
        })
        .collect();
    // On a slope.
    let sloped = format!(
        "ET q 0.866 0.5 -0.5 0.866 200 -20 cm BT /F1 24 Tf {} ET Q BT",
        shadow.draw(SECRET, 72.0, 300.0)
    );
    for case in [wrapped, far, three, sloped] {
        let pdf = Pdf::page(&format!("BT /F1 24 Tf {case} ET")).bytes();
        let new = redact(&pdf, &find(SECRET));
        gone(&new, SECRET);
    }
}

#[test]
fn doubled_letters_are_not_shadows() {
    for (said, ask) in [
        ("some manna and a balloon", "mana"),
        ("a ball in the hall", "bal in"),
        ("they will sell it all", "wil sel"),
    ] {
        let pdf = Pdf::page(&format!("BT /F1 12 Tf 72 700 Td ({said}) Tj ET")).bytes();
        let error = open(pdf).unwrap().redact(&find(ask)).unwrap_err();
        assert!(matches!(error, Error::NotFound(0)), "{said}: {error}");
    }
}

#[test]
fn a_page_crowded_with_letters_is_read_too() {
    // Thousands of letters on one spot, and thousands more all over: slow, if each is held against every other.
    let mut content = String::from("BT /F1 10 Tf 1 0 0 1 72 760 Tm (Magenta Kite) Tj\n");
    for i in 0..20_000 {
        let (x, y) = (f64::from(i % 97) * 0.03, f64::from(i % 89) * 0.03);
        let c = ["a", "b"][i as usize % 2];
        content += &format!("1 0 0 1 {:.2} {:.2} Tm ({c}) Tj\n", 100.0 + x, 400.0 + y);
        let (x, y) = (f64::from(i % 499) * 0.3, f64::from(i % 211) * 0.7);
        let c = char::from(b'a' + (i % 23) as u8);
        content += &format!("1 0 0 1 {:.2} {:.2} Tm ({c}) Tj\n", 300.0 + x, 200.0 + y);
    }
    let new = redact(&Pdf::page(&(content + "ET")).bytes(), &find(SECRET));
    assert_eq!(new.report.found_on, [1]);
    gone(&new, SECRET);
}
