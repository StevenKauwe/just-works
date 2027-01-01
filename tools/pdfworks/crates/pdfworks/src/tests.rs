use super::*;

/// A PDF whose pages draw `contents` (one content stream each) with Helvetica as /F1 and Times-Roman as /F2, on
/// US Letter pages; `rotate` sets every page's /Rotate.
pub(crate) fn pdf(contents: &[&str], rotate: u32) -> Vec<u8> {
    let mut objects: Vec<String> = Vec::new();
    let kids: Vec<String> = (0..contents.len())
        .map(|i| format!("{} 0 R", 5 + 2 * i))
        .collect();
    objects.push("<< /Type /Catalog /Pages 2 0 R >>".into());
    objects.push(format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids.join(" "),
        contents.len()
    ));
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>".into());
    for (i, content) in contents.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Rotate {rotate} \
             /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>",
            6 + 2 * i
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len() + 1
        ));
    }
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn text_of(content: &str) -> String {
    open(pdf(&[content], 0)).unwrap().text(0).unwrap()
}

#[test]
fn lines_and_words_come_out_in_reading_order() {
    let text =
        text_of("BT /F1 12 Tf 72 720 Td (Fresh bread daily) Tj 0 -16 Td (Open from 7 to 3) Tj ET");
    assert_eq!(text, "Fresh bread daily\nOpen from 7 to 3");
}

#[test]
fn a_gap_without_a_space_glyph_is_a_word_space_and_kerning_is_not() {
    // TJ moves the next glyph back by n/1000 em: -300 opens a word gap, 80 tightens a kerned pair.
    assert_eq!(
        text_of("BT /F1 12 Tf 72 720 Td [(Seven) -300 (days)] TJ ET"),
        "Seven days"
    );
    assert_eq!(
        text_of("BT /F1 12 Tf 72 720 Td [(W) 80 (ave)] TJ ET"),
        "Wave"
    );
    // Words placed one by one on the same baseline.
    assert_eq!(
        text_of("BT /F2 10 Tf 72 700 Td (Total) Tj 60 0 Td (42) Tj ET"),
        "Total 42"
    );
}

#[test]
fn gaps_are_measured_in_ems_of_the_type_as_drawn() {
    // A 4 pt font drawn at twice its size: a 0.3 em gap is a word space.
    assert_eq!(
        text_of("2 0 0 2 0 0 cm BT /F1 4 Tf 36 360 Td [(one) -300 (two)] TJ ET"),
        "one two"
    );
    // A 2.4 pt gap after 36 pt type is tracking, not a space.
    assert_eq!(
        text_of("BT /F1 36 Tf 72 600 Td [(on) -66 (e)] TJ ET"),
        "one"
    );
}

#[test]
fn invisible_text_is_kept_and_a_text_free_page_is_empty() {
    assert_eq!(
        text_of("BT 3 Tr /F1 12 Tf 72 720 Td (scanned words) Tj ET"),
        "scanned words"
    );
    assert_eq!(text_of("0 0 1 rg 72 72 100 100 re f"), "");
}

#[test]
fn pages_are_counted_and_read_one_by_one() {
    let doc = open(pdf(
        &[
            "BT /F1 12 Tf 72 720 Td (first) Tj ET",
            "BT /F1 12 Tf 72 720 Td (second) Tj ET",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(doc.pages(), 2);
    assert_eq!(doc.text(1).unwrap(), "second");
    assert_eq!(doc.size(0).unwrap(), (612.0, 792.0));
    assert_eq!(doc.text(2), Err(Error::NoPage { index: 2, pages: 2 }));
}

#[test]
fn what_is_not_a_pdf_is_refused() {
    assert!(matches!(open(b"GIF89a".to_vec()), Err(Error::NotPdf)));
    assert!(matches!(
        open(b"%PDF-1.7\nnothing else".to_vec()),
        Err(Error::Broken)
    ));
}

fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgb);
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

#[test]
fn a_thumbnail_fits_the_box_and_shows_the_page() {
    // A black square over the page's top-left quarter (PDF's origin is bottom-left).
    let doc = open(pdf(&["0 g 0 396 306 396 re f"], 0)).unwrap();
    let thumb = doc.thumbnail(0, 256, 256).unwrap();
    assert_eq!((thumb.width, thumb.height), (197, 256));
    let (w, h, rgb) = decode(&thumb.png);
    assert_eq!((w, h), (197, 256));
    let at = |x: u32, y: u32| rgb[((y * w + x) * 3) as usize];
    assert_eq!(at(10, 10), 0, "top left is the black square");
    assert_eq!(at(w - 10, h - 10), 255, "bottom right is white paper");
    assert_eq!(at(w - 10, 10), 255);

    // Small boxes, and a page turned a quarter: landscape.
    let turned = open(pdf(&["0 g 0 396 306 396 re f"], 90)).unwrap();
    let thumb = turned.thumbnail(0, 64, 64).unwrap();
    assert_eq!((thumb.width, thumb.height), (64, 49));
    let (w, _, rgb) = decode(&thumb.png);
    assert_eq!(
        rgb[((5 * w + (w - 5)) * 3) as usize],
        0,
        "turned clockwise, the square is top right"
    );
    let tiny = doc.thumbnail(0, 2, 2).unwrap();
    assert_eq!((tiny.width, tiny.height), (1, 2));
    assert_eq!(
        doc.thumbnail(0, 1, 1).unwrap_err(),
        Error::Thin { index: 0 },
        "a page under a pixel wide"
    );
}

#[test]
fn a_thumbnail_box_must_be_sane() {
    let doc = open(pdf(&[""], 0)).unwrap();
    assert_eq!(doc.thumbnail(0, 0, 10).unwrap_err(), Error::Box(0, 10));
    assert_eq!(
        doc.thumbnail(0, 10, MAX_SIDE + 1).unwrap_err(),
        Error::Box(10, MAX_SIDE + 1)
    );
    assert!(matches!(
        doc.thumbnail(3, 10, 10),
        Err(Error::NoPage { .. })
    ));
}

#[test]
fn only_the_cpu_runs_it() {
    assert!(matches!(
        device(Choice::Auto),
        Ok(Ran::Cpu { threads: 1, .. })
    ));
    assert!(device(Choice::Gpu).unwrap_err().contains("no GPU path"));
}

/// tests/data/sample.pdf, the file the WebAssembly check reads.
fn sample() -> Vec<u8> {
    pdf(
        &[
            "0.9 0.6 0.2 rg 72 600 468 120 re f \
             BT /F1 24 Tf 90 650 Td (Garden Notes) Tj ET \
             BT /F2 12 Tf 72 560 Td (Plant the beans after the last frost.) Tj \
             0 -16 Td [(Water) -300 (twice) -300 (a) -300 (week.)] TJ ET",
            "0 0 1 RG 4 w 100 100 m 500 700 l S \
             BT /F1 10 Tf 72 72 Td (Page two: a line and a caption.) Tj ET",
        ],
        0,
    )
}

const SAMPLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample.pdf");

#[test]
fn the_sample_file_is_the_one_written_here() {
    assert!(
        std::fs::read(SAMPLE).unwrap() == sample(),
        "tests/data/sample.pdf differs from sample(): write it again with `cargo test -p pdfworks -- --ignored write_sample`"
    );
    let doc = open(sample()).unwrap();
    assert_eq!(
        doc.text(0).unwrap(),
        "Garden Notes\nPlant the beans after the last frost.\nWater twice a week."
    );
}

#[test]
#[ignore]
fn write_sample() {
    std::fs::write(SAMPLE, sample()).unwrap();
}

#[test]
fn a_page_without_a_usable_size_is_refused() {
    // A width too large for any float: hayro reads it as infinity.
    let huge = "9".repeat(320);
    let bytes = String::from_utf8(pdf(&["0 g 0 0 10 10 re f"], 0))
        .unwrap()
        .replace(
            "/MediaBox [0 0 612 792]",
            &format!("/MediaBox [0 0 {huge} 792]"),
        );
    // The xref offsets after the page moved; hayro rebuilds a broken xref table by scanning.
    let doc = open(bytes.into_bytes()).unwrap();
    assert_eq!(doc.size(0), Err(Error::PageSize { index: 0 }));
    assert_eq!(
        doc.thumbnail(0, 64, 64).unwrap_err(),
        Error::PageSize { index: 0 }
    );
}

#[test]
fn a_word_layer_holds_more_characters_than_one_font() {
    // Outside the first plane too, slanted, and a page with no words.
    let long: String = (0..300)
        .filter_map(|i| char::from_u32(0x4E00 + i))
        .collect();
    let word = |text: &str, start, end| output::Word {
        text: text.into(),
        start,
        end,
        size: 20,
    };
    let page = |words| output::Page {
        size: (300.0, 200.0),
        picture: output::encode(600, 400, vec![255; 600 * 400 * 3]).unwrap(),
        words,
        over: Vec::new(),
    };
    let written = output::write(&[
        page(vec![
            word(&long, (10, 50), (590, 50)),
            word("a\u{1F331}b", (10, 100), (70, 100)),
            word("up", (10, 300), (50, 260)),
        ]),
        page(vec![]),
    ])
    .unwrap();
    let doc = open(written).unwrap();
    assert_eq!(doc.size(0), Ok((300.0, 200.0)));
    assert_eq!(doc.text(0).unwrap(), format!("{long}\na\u{1F331}b\nup"));
    assert_eq!(doc.text(1).unwrap(), "");
}
