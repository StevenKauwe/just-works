//! What `shrink` takes to hold a black and white picture, and `compare` to hold pages that ask for too much, and what
//! it takes to put words on such pages. One test,
//! since all of a program's memory is counted together.
mod made;
#[path = "made/scans.rs"]
#[allow(dead_code)]
mod scans;

use made::Pdf;
use pdfworks::{Shrinking, Shrunk};
use peak_alloc::PeakAlloc;

#[global_allocator]
static MEMORY: PeakAlloc = PeakAlloc;

/// Shrinks a file, and says how many MB more were held at once than before.
fn peak(pdf: &[u8]) -> (Shrunk, f32) {
    let options = Shrinking {
        lossless: true,
        ..Shrinking::default()
    };
    let before = MEMORY.current_usage_as_mb();
    MEMORY.reset_peak_usage();
    let shrunk = pdfworks::open(pdf.to_vec()).unwrap().shrink(&options);
    (shrunk.unwrap(), MEMORY.peak_usage_as_mb() - before)
}

/// A JBIG2 segment on page 1, or 0 for one that is shared.
fn segment(number: u8, kind: u8, page: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0, 0, 0, number, kind, 0, page];
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(data);
    out
}

fn numbers(numbers: [u32; 4], rest: &[u8]) -> Vec<u8> {
    let numbers = numbers.iter().flat_map(|n| n.to_be_bytes());
    numbers.chain(rest.iter().copied()).collect()
}

/// A page, and a generic region with nothing in it but the end.
fn page(side: u32) -> Vec<u8> {
    segment(0, 48, 1, &numbers([side, side, 0, 0], &[1, 0, 0]))
}

fn region(side: u32) -> Vec<u8> {
    let how = [0, 0, 3, 255, 253, 255, 2, 254, 254, 254, 0xFF, 0xAC];
    segment(1, 38, 1, &numbers([side, side, 0, 0], &how))
}

/// A dictionary of one symbol, as tall and wide as said, by tables B.4 and B.2 of the standard, in 8 bytes by B.1.
fn symbol(page: u8, side: u32) -> Vec<u8> {
    let tall = format!("11111{:032b}", side - 76);
    let wide = format!("111110{:032b}111111", side - 75);
    let bits = tall + &wide + "01000" + &"0".repeat(80);
    let coded = bits.as_bytes().as_chunks::<8>().0.iter();
    let coded = coded.map(|b| b.iter().fold(0, |byte, bit| byte << 1 | (bit - b'0')));
    let mut data = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 1];
    data.extend(coded);
    segment(1, 0, page, &data)
}

/// Eight pages, each with a picture that the file says is 100 pixels each way.
fn hostile(data: &[u8], shared: Option<&[u8]>) -> Vec<u8> {
    let contents: Vec<String> = (0..8)
        .map(|i| format!("q 99 0 0 99 0 0 cm /P{i} Do Q %{}", " ".repeat(9_000)))
        .collect();
    let contents: Vec<&str> = contents.iter().map(String::as_str).collect();
    let names: String = (0..8).map(|i| format!("/P{i} {} 0 R ", 20 + i)).collect();
    let mut pdf = Pdf::new(&contents, "", &format!("/XObject << {names} >>"), "");
    let dict = "/Type /XObject /Subtype /Image /ColorSpace /DeviceGray /BitsPerComponent 1 /Width 100 /Height 100 \
                /Filter /JBIG2Decode";
    let shapes = shared.map_or("", |_| "/DecodeParms << /JBIG2Globals 28 0 R >>");
    for i in 0..8 {
        assert_eq!(pdf.stream(&format!("{dict} {shapes} /I {i}"), data), 20 + i);
    }
    if let Some(shared) = shared {
        pdf.stream("", shared);
    }
    pdf.bytes()
}

#[test]
fn pictures_take_no_more_memory_than_their_size_needs() {
    let misfit = "pixels that don't fit their description";
    let hungry = "far more in it than its size needs";
    let cases = [
        (
            "a page",
            [page(60_000), region(60_000)].concat(),
            None,
            misfit,
        ),
        (
            "a region",
            [page(100), region(60_000)].concat(),
            None,
            hungry,
        ),
        (
            "a symbol",
            [page(100), symbol(1, 60_000)].concat(),
            None,
            hungry,
        ),
        (
            "a shared symbol",
            page(100),
            Some(symbol(0, 60_000)),
            hungry,
        ),
    ];
    for (what, data, shared, why) in cases {
        let pdf = hostile(&data, shared.as_deref());
        let (shrunk, peak) = peak(&pdf);
        println!("{what}: {peak:.0} MB");
        let report = shrunk.report;
        assert_eq!(report.left_alone.get(why), Some(&8), "{what}: {report:?}");
        // The file is packed all the same, and checked without drawing what it claims.
        assert!(!report.unchanged, "{what}");
        assert!(peak < 30.0, "{what}: {peak} MB");
    }

    // Grain takes little more than the bits, with too many specks to look at and with just few enough: none is worth
    // looking for again.
    for share in [0.105, 0.028] {
        let mut chance = scans::Chance(5);
        let black = (0..4960 * 7016).map(|_| chance.next() < share).collect();
        let grain = scans::pdf(&[scans::Page {
            width: 4960,
            height: 7016,
            black,
        }]);
        let (_, peak) = peak(&grain);
        println!("grain, {share} black: {peak:.0} MB");
        assert!(peak < 100.0, "grain, {share} black: {peak} MB");
    }

    compared_within_bounds();
    searchable_within_bounds();
}

/// How many MB more than before were held at once to compare two files, and what came of it.
fn compared(old: Vec<u8>, new: Vec<u8>) -> (Result<pdfworks::Comparison, pdfworks::Error>, f32) {
    let (old, new) = (pdfworks::open(old).unwrap(), pdfworks::open(new).unwrap());
    let before = MEMORY.current_usage_as_mb();
    MEMORY.reset_peak_usage();
    let found = old.compare(&new);
    (found, MEMORY.peak_usage_as_mb() - before)
}

fn compared_within_bounds() {
    // Pictures that ask for more than their size needs: no page is drawn, the words are still read, and that is said.
    let data = [page(60_000), region(60_000)].concat();
    let other = [page(60_001), region(60_001)].concat();
    let (found, peak) = compared(hostile(&data, None), hostile(&other, None));
    let found = found.unwrap();
    println!("compared, pictures that ask for too much: {peak:.0} MB");
    assert_eq!(found.verdict, pdfworks::Verdict::NoneFound);
    assert_eq!(found.not_compared.len(), 16, "{:?}", found.not_compared);
    assert!(peak < 30.0, "{peak} MB");

    // Pictures that say they are huge and aren't, in every kind a file can say it in.
    for dict in [
        "/ColorSpace /DeviceRGB /BitsPerComponent 8",
        "/ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 60000 /Rows 60000 >>",
        "/ColorSpace /DeviceGray /BitsPerComponent 16 /Filter /FlateDecode",
        "/ImageMask true /BitsPerComponent 1",
    ] {
        let file = |byte: u8| {
            let contents = ["q 99 0 0 99 0 0 cm /P0 Do Q BT /F1 12 Tf 72 700 Td (Kites) Tj ET"; 4];
            let mut pdf = Pdf::new(&contents, "", "/XObject << /P0 12 0 R >>", "");
            let dict = format!("/Type /XObject /Subtype /Image /Width 60000 /Height 60000 {dict}");
            assert_eq!(pdf.stream(&dict, &[byte; 40]), 12);
            pdf.bytes()
        };
        let (found, peak) = compared(file(1), file(2));
        println!("compared, {dict}: {peak:.0} MB");
        let found = found.unwrap();
        assert!(!found.not_compared.is_empty(), "{dict}: {found:?}");
        assert!(peak < 30.0, "{dict}: {peak} MB");
    }

    // Pages as large as a file can say, and with no size to speak of, on which hayro draws nothing.
    use pdfworks::Verdict::{Different, NoneFound};
    for (side, most, verdict) in [
        ("14400", 700.0, Different),
        ("1000000000", 700.0, NoneFound),
        ("0.001", 20.0, NoneFound),
        ("0", 20.0, NoneFound),
    ] {
        let file = |x: u32| {
            let content = format!("{x} 9 50 50 re f BT /F1 12 Tf 72 700 Td (Kites) Tj ET");
            let pages = vec![content.as_str(); 24];
            let mut pdf = Pdf::new(&pages, "", "", "");
            for object in &mut pdf.0 {
                let size = format!("/MediaBox [0 0 {side} {side}]");
                let text = String::from_utf8_lossy(object);
                *object = text.replace("/MediaBox [0 0 612 792]", &size).into_bytes();
            }
            pdf.bytes()
        };
        let (found, peak) = compared(file(9), file(200));
        println!("compared, {side} points: {peak:.0} MB");
        let found = found.unwrap();
        assert_eq!(found.verdict, verdict, "{side}");
        // What couldn't be drawn at its size is said, for every page.
        assert_eq!(found.not_compared.len(), 48);
        assert!(peak < most, "{side}: {peak} MB");
    }

    // A few bytes that draw for ever.
    let bomb = |last: &str| {
        let mut pdf = Pdf::new(&["/X0 Do"], "", "/XObject << /X0 6 0 R >>", "");
        for i in 7..30 {
            let form = format!(
                "/Type /XObject /Subtype /Form /BBox [0 0 9 9] /Resources << /XObject << /X {i} 0 R >> >>"
            );
            pdf.stream(&form, "/X Do ".repeat(100).as_bytes());
        }
        pdf.stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 9 9]",
            last.as_bytes(),
        );
        pdf.bytes()
    };
    let (found, peak) = compared(bomb("0 0 1 1 re f"), bomb("0 0 2 2 re f"));
    assert!(matches!(found, Err(pdfworks::Error::Unpacks)), "{found:?}");
    assert!(peak < 30.0, "{peak} MB");
}

/// How many MB more than before were held at once to draw each page for a reader and add a word to all of them, and what
/// became of the pages.
fn searchable(pdf: Vec<u8>) -> (Vec<pdfworks::Outcome>, f32) {
    let doc = pdfworks::open(pdf).unwrap();
    let before = MEMORY.current_usage_as_mb();
    MEMORY.reset_peak_usage();
    let word = pdfworks::ReadWord {
        text: "Kites".into(),
        confidence: None,
        corners: [[0.1, 0.1], [0.5, 0.1], [0.5, 0.2], [0.1, 0.2]],
    };
    let read: Vec<pdfworks::PageWords> = doc
        .unread()
        .unwrap()
        .into_iter()
        .filter(|&page| doc.scan(page).is_ok())
        .map(|page| pdfworks::PageWords {
            page,
            width: 1,
            height: 1,
            lines: vec![pdfworks::ReadLine {
                words: vec![word.clone()],
            }],
        })
        .collect();
    let made = doc.searchable(&read).unwrap();
    let pages = made.report.pages.iter().map(|p| p.outcome).collect();
    (pages, MEMORY.peak_usage_as_mb() - before)
}

fn searchable_within_bounds() {
    use pdfworks::Outcome::{Added, Empty, TooLarge};
    // Pictures that ask for more than their size needs are never drawn, and nobody is told that their pages are searchable.
    for (data, shared) in [
        ([page(60_000), region(60_000)].concat(), None),
        (page(100), Some(symbol(0, 60_000))),
    ] {
        let (pages, peak) = searchable(hostile(&data, shared.as_deref()));
        println!("searchable, a picture that asks for too much: {peak:.0} MB");
        assert_eq!(pages, [TooLarge; 8]);
        assert!(peak < 30.0, "{peak} MB");
    }

    // Small files that say a page or a picture is huge. A page is drawn in 16 million pixels at most, 4 bytes each, and
    // again as red, green and blue.
    let sized = |side: &str, content: &str, dict: &str| {
        let mut pdf = Pdf::new(&[content; 12], "", "/XObject << /P0 28 0 R >>", "");
        for object in &mut pdf.0 {
            let size = format!("/MediaBox [0 0 {side} {side}]");
            let text = String::from_utf8_lossy(object);
            *object = text.replace("/MediaBox [0 0 612 792]", &size).into_bytes();
        }
        let dict = format!("/Type /XObject /Subtype /Image {dict}");
        assert_eq!(pdf.stream(&dict, &[7; 40]), 28);
        pdf.bytes()
    };
    let huge = "/Width 60000 /Height 60000 /ColorSpace /DeviceRGB /BitsPerComponent 8";
    let small = "/Width 4 /Height 5 /ColorSpace /DeviceGray /BitsPerComponent 8";
    let draw = "q 99 0 0 99 0 0 cm /P0 Do Q";
    let speck = "q 0.0001 0 0 0.0001 9 9 cm /P0 Do Q";
    for (side, content, dict, expected, most) in [
        ("612", draw, huge, None, 300.0),
        ("612", speck, small, Some(Added), 300.0),
        ("14400", draw, small, Some(Added), 1100.0),
        ("1000000000", draw, small, None, 1100.0),
        ("0", draw, small, None, 300.0), // Read as a page of the usual size.
        ("612", "", small, Some(Empty), 30.0),
    ] {
        let (pages, peak) = searchable(sized(side, content, dict));
        println!(
            "searchable, {side} points, {content}, {dict}: {peak:.0} MB, {:?}",
            pages[0]
        );
        if let Some(expected) = expected {
            assert_eq!(pages, [expected; 12], "{side} {content} {dict}");
        }
        assert!(peak < most, "{side} {content} {dict}: {peak} MB");
    }
}
