//! Scans made searchable: where the words land, what stays as it was, which pages are left alone, and what is refused.
//! Nothing is read here: the words and their places are made up, so where they should land is known exactly.
mod made;

use hayro::hayro_syntax::Pdf as Read;
use hayro::hayro_syntax::object::{Array, ObjectIdentifier, Stream};
use made::Pdf;
use pdfworks::{
    Error, Outcome, PageWords, ReadLine, ReadWord, Redaction, Searchable, SearchablePage,
    Shrinking, open,
};

/// A picture of 85 × 110 pixels, all one grey, as /S. Drawn over a letter page it has 10 to the inch.
const PICTURE: &str = "/Type /XObject /Subtype /Image /Width 85 /Height 110 /ColorSpace /DeviceGray /BitsPerComponent 8";
const WHOLE: &str = "q 612 0 0 792 0 0 cm /S Do Q";

/// Pages with these instructions, each with the picture at hand.
fn scans(contents: &[&str], extra: &str) -> Pdf {
    let number = 4 + 2 * contents.len();
    let resources = format!("/XObject << /S {number} 0 R >>");
    let mut pdf = Pdf::new(contents, extra, &resources, "");
    assert_eq!(pdf.stream(PICTURE, &[200; 85 * 110]), number);
    pdf
}

/// A word with its left, top, right and bottom, turned about the middle of `size` by `turn` quarters.
fn word(text: &str, [l, t, r, b]: [f32; 4]) -> ReadWord {
    ReadWord {
        text: text.into(),
        confidence: Some(0.9),
        corners: [[l, t], [r, t], [r, b], [l, b]],
    }
}

/// Words on page `page`, as read in a picture of `size`.
fn words(page: usize, size: (u32, u32), lines: Vec<Vec<ReadWord>>) -> PageWords {
    PageWords {
        page,
        width: size.0,
        height: size.1,
        lines: lines.into_iter().map(|words| ReadLine { words }).collect(),
    }
}

/// Two lines on a letter page, in points.
fn two_lines(page: usize) -> PageWords {
    let lines = vec![
        vec![
            word("Magenta", [72.0, 72.0, 130.0, 84.0]),
            word("kites", [134.0, 72.0, 160.0, 84.0]),
        ],
        vec![word("fly.", [72.0, 90.0, 90.0, 102.0])],
    ];
    words(page, (612, 792), lines)
}

fn searchable(pdf: &[u8], read: &[PageWords]) -> Searchable {
    let made = open(pdf.to_vec()).unwrap().searchable(read).unwrap();
    assert!(made.pdf.starts_with(pdf), "every old byte stays");
    made
}

fn refused(pdf: Vec<u8>, read: &[PageWords]) -> Error {
    open(pdf).unwrap().searchable(read).unwrap_err()
}

fn text(pdf: &[u8], page: usize) -> String {
    open(pdf.to_vec()).unwrap().text(page).unwrap()
}

fn outcomes(made: &Searchable) -> Vec<Outcome> {
    made.report.pages.iter().map(|p| p.outcome).collect()
}

/// Where redaction, which reads the page in its own way, sees a word: left, top, right, bottom in points.
fn seen_at(pdf: &[u8], page: usize, word: &str) -> [f64; 4] {
    let what = Redaction {
        find: vec![word.into()],
        reviewed: true,
        dpi: 72,
        ..Redaction::default()
    };
    let report = open(pdf.to_vec()).unwrap().redact(&what).unwrap().report;
    // It blacks out four points more on each side, and a word that isn't level in several boxes.
    let sides = report.pages[page].boxes.iter().map(|b| {
        let (l, t) = (b.x + 4.0, b.y + 4.0);
        [l, t, l + b.width - 8.0, t + b.height - 8.0]
    });
    let both = |a: [f64; 4], b: [f64; 4]| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    };
    sides.reduce(both).unwrap()
}

/// The same place on a page that a viewer turns by `turn` quarters to the right.
fn turned([x, y]: [f32; 2], turn: usize, (w, h): (f32, f32)) -> [f32; 2] {
    match turn {
        0 => [x, y],
        1 => [h - y, x],
        2 => [w - x, h - y],
        _ => [y, w - x],
    }
}

#[test]
fn words_land_where_they_are_on_every_kind_of_page() {
    let boxes = [
        ("/MediaBox [0 0 612 792]", (612.0, 792.0)),
        ("/MediaBox [-100 250 512 1042]", (612.0, 792.0)),
        (
            "/MediaBox [0 0 612 792] /CropBox [50 60 500 700]",
            (450.0, 640.0),
        ),
        (
            "/MediaBox [0 0 612 792] /CropBox [50 60 5000 700]",
            (562.0, 640.0),
        ),
        ("/MediaBox [0 0 612 792] /UserUnit 4", (612.0, 792.0)),
        ("/MediaBox [612 792 0 0]", (612.0, 792.0)),
    ];
    for (media, size) in boxes {
        for rotate in 0..4 {
            // As the page is shown, and as the words on it are turned: a page put on the scanner sideways.
            for lies in 0..4 {
                let mut pdf = scans(&["q 9000 0 0 9000 -4000 -4000 cm /S Do Q"], "");
                let extra = format!("{media} /Rotate {}", 90 * rotate);
                let page = String::from_utf8(pdf.0[3].clone()).unwrap();
                pdf.0[3] = page.replace("/MediaBox [0 0 612 792]", &extra).into();
                let doc = open(pdf.bytes()).unwrap();
                let shown = doc.size(0).unwrap();
                let turns = if rotate % 2 == 0 {
                    size
                } else {
                    (size.1, size.0)
                };
                assert_eq!(shown, turns, "{extra}");

                // Laid out on a page that reads upright, then turned with it. Read in a picture three times as large.
                let upright = if lies % 2 == 0 {
                    shown
                } else {
                    (shown.1, shown.0)
                };
                let mut read = two_lines(0);
                (read.width, read.height) = (3 * shown.0 as u32, 3 * shown.1 as u32);
                let all = read.lines.iter_mut().flat_map(|l| &mut l.words);
                let mut places = Vec::new();
                for word in all {
                    word.corners = word.corners.map(|c| turned(c, lies, upright));
                    let [a, _, c, _] = word.corners;
                    places.push([
                        a[0].min(c[0]),
                        a[1].min(c[1]),
                        a[0].max(c[0]),
                        a[1].max(c[1]),
                    ]);
                    word.corners = word.corners.map(|c| c.map(|n| 3.0 * n));
                }
                let made = searchable(&pdf.bytes(), &[read]);
                let what = format!("{extra}, words turned {lies}");
                assert_eq!(text(&made.pdf, 0), "Magenta kites\nfly.", "{what}");
                for (word, place) in ["Magenta", "kites", "fly."].iter().zip(places) {
                    let found = seen_at(&made.pdf, 0, word);
                    let off = (0..4).map(|i| (found[i] - f64::from(place[i])).abs());
                    let off = off.fold(0.0, f64::max);
                    assert!(off < 1.1, "{what}, {word}: {found:?}, not {place:?}");
                }
            }
        }
    }
}

#[test]
fn a_tilted_line_stays_one_line_and_follows_the_tilt() {
    for degrees in [-7.0_f32, -4.0, -1.0, 0.1, 1.0, 4.0, 7.0] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let names = ["one", "two", "three", "four", "five", "six", "seven"];
        let place = |i: usize, [x, y]: [f32; 2]| {
            let x = x + 70.0 * i as f32;
            [60.0 + x * cos - y * sin, 300.0 + x * sin + y * cos]
        };
        let line: Vec<ReadWord> = names
            .iter()
            .enumerate()
            .map(|(i, name)| ReadWord {
                corners: [[0.0, 0.0], [50.0, 0.0], [50.0, 12.0], [0.0, 12.0]].map(|c| place(i, c)),
                ..word(name, [0.0; 4])
            })
            .collect();
        let made = searchable(
            &scans(&[WHOLE], "").bytes(),
            &[words(0, (612, 792), vec![line])],
        );
        assert_eq!(text(&made.pdf, 0), names.join(" "), "{degrees}°");
        for (i, name) in names.iter().enumerate() {
            let [l, t, r, b] = seen_at(&made.pdf, 0, name);
            let middle = place(i, [25.0, 6.0]);
            let off =
                ((l + r) / 2.0 - f64::from(middle[0])).hypot((t + b) / 2.0 - f64::from(middle[1]));
            assert!(off < 2.5, "{degrees}°, {name}: {off} points off");
        }
    }
}

#[test]
fn lines_of_a_crooked_page_stay_apart() {
    // Where one line ends as high as the next one starts, a reader that goes by height takes them for one.
    for tenths in -49..=49_i16 {
        let (sin, cos) = (f32::from(tenths) / 10.0).to_radians().sin_cos();
        let lines: Vec<Vec<ReadWord>> = (0..40)
            .map(|line| {
                let place = |[x, y]: [f32; 2]| {
                    let (x, y) = (x - 306.0, y + 14.0 * line as f32 - 330.0);
                    [306.0 + x * cos - y * sin, 396.0 + x * sin + y * cos]
                };
                let word = |i: usize| {
                    let (l, r) = (60.0 + 41.0 * i as f32, 98.0 + 41.0 * i as f32);
                    ReadWord {
                        corners: [[l, 0.0], [r, 0.0], [r, 11.0], [l, 11.0]].map(place),
                        ..word(&format!("{line}-{i}"), [0.0; 4])
                    }
                };
                (0..12).map(word).collect()
            })
            .collect();
        let expected: Vec<String> = lines
            .iter()
            .map(|l| {
                l.iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        let made = searchable(&scans(&[WHOLE], "").bytes(), &[words(0, (612, 792), lines)]);
        assert_eq!(
            text(&made.pdf, 0),
            expected.join("\n"),
            "{tenths} tenths of a degree"
        );
    }
}

#[test]
fn a_page_with_a_scan_and_real_text_gets_only_what_it_lacks() {
    let stamp = format!("{WHOLE} BT /F1 12 Tf 72 710 Td (Magenta) Tj ET");
    let watermark = format!("{WHOLE} BT /F1 150 Tf 20 650 Td (MAGE) Tj ET");
    let hidden = format!("{WHOLE} BT 3 Tr /F1 12 Tf 72 710 Td (Mogenfa) Tj ET");
    let under = format!("BT /F1 12 Tf 72 710 Td (Mogenfa) Tj ET {WHOLE}");
    let logo = "q 60 0 0 80 500 700 cm /S Do Q BT /F1 12 Tf 72 710 Td (Magenta) Tj ET";
    let contents = [
        &stamp, &watermark, &hidden, &under, logo, " ", WHOLE, WHOLE, WHOLE,
    ];
    let pdf = scans(&contents, "").bytes();
    let doc = open(pdf.clone()).unwrap();
    assert_eq!(doc.unread().unwrap(), [0, 1, 6, 7, 8]);

    let everything = PageWords {
        lines: two_lines(0).lines[..1].to_vec(),
        ..two_lines(0)
    };
    let mut stamped = everything.clone();
    stamped.lines[0].words.truncate(1);
    // Words for pages that need none are not used.
    let given: Vec<PageWords> = (0..8)
        .map(|page| match page {
            7 => words(7, (612, 792), vec![]),
            _ => PageWords {
                page,
                ..everything.clone()
            },
        })
        .collect();
    let made = searchable(&pdf, &given);
    use Outcome::{Added, Empty, Hidden, Nothing, Text, Unread};
    let expected = [
        Added, Added, Hidden, Hidden, Text, Empty, Added, Nothing, Unread,
    ];
    assert_eq!(outcomes(&made), expected);
    assert_eq!(text(&made.pdf, 0), "kites\nMagenta");
    assert_eq!(text(&made.pdf, 1), "Magenta kites\nMAGE");
    for page in [2, 3, 4, 5, 7, 8] {
        assert_eq!(text(&made.pdf, page), text(&pdf, page), "page {page}");
    }
    let first = &made.report.pages[0];
    assert_eq!((first.words, first.already), (1, 1));

    // All of it there already.
    let made = searchable(&pdf, &[stamped]);
    assert_eq!(made.report.pages[0].outcome, Outcome::Already);
    assert!(made.report.unchanged);
    assert_eq!(made.pdf, pdf);
}

#[test]
fn pictures_left_unread_are_reported() {
    let footer = "BT /F1 9 Tf 72 30 Td (Scanned with a phone) Tj ET";
    let old = "BT 3 Tr /F1 12 Tf 200 400 Td (Mogenfa) Tj ET";
    let receipt = "q 380 0 0 472 116 200 cm /S Do Q"; // 37% of the page
    let strips: String = (0..59)
        .map(|i| format!("q 380 0 0 8 116 {} cm /S Do Q ", 200 + 8 * i))
        .collect();
    let logo = "q 144 0 0 54 72 700 cm /S Do Q"; // 2 by 3/4 inches
    let card = "q 252 0 0 144 300 600 cm /S Do Q";
    let cases = [
        (format!("{receipt} {footer}"), Outcome::Text, true),
        (format!("{strips} {footer}"), Outcome::Text, true),
        (format!("{card} {footer}"), Outcome::Text, true),
        (format!("{logo} {footer}"), Outcome::Text, false),
        (footer.into(), Outcome::Text, false),
        // Hidden text on the scan is for the scan. One beside it is not.
        (format!("{WHOLE} {old}"), Outcome::Hidden, false),
        (format!("{receipt} {old}"), Outcome::Hidden, false),
        (format!("{card} {old}"), Outcome::Hidden, true),
        (format!("{logo} {old}"), Outcome::Hidden, false),
        // Read, or said to need it.
        (WHOLE.into(), Outcome::Unread, false),
    ];
    let contents: Vec<&str> = cases.iter().map(|c| c.0.as_str()).collect();
    let made = searchable(&scans(&contents, "").bytes(), &[]);
    for (page, (content, outcome, pictures)) in made.report.pages.iter().zip(&cases) {
        let found = (page.outcome, page.pictures_not_read);
        assert_eq!(found, (*outcome, *pictures), "{content}");
    }
}

#[test]
fn a_second_run_changes_nothing() {
    let pdf = scans(&[WHOLE, WHOLE], "").bytes();
    let once = searchable(&pdf, &[two_lines(0), two_lines(1)]);
    assert_eq!(outcomes(&once), [Outcome::Added; 2]);
    let doc = open(once.pdf.clone()).unwrap();
    assert!(doc.unread().unwrap().is_empty());
    let twice = searchable(&once.pdf, &[two_lines(0), two_lines(1)]);
    assert_eq!(outcomes(&twice), [Outcome::Hidden; 2]);
    assert!(twice.report.unchanged);
    assert_eq!(twice.pdf, once.pdf);

    // Smaller afterwards, and the words are still there.
    let shrunk = open(once.pdf.clone()).unwrap().shrink(&Default::default());
    let shrunk = shrunk.unwrap();
    assert!(!shrunk.report.unchanged);
    assert_eq!(text(&shrunk.pdf, 0), "Magenta kites\nfly.");

    // One page now and the other later, in files with either kind of list of their objects.
    let packed = open(pdf.clone())
        .unwrap()
        .shrink(&Default::default())
        .unwrap();
    assert!(!packed.report.unchanged);
    for pdf in [pdf, packed.pdf] {
        let first = searchable(&pdf, &[two_lines(1)]).pdf;
        assert_eq!(open(first.clone()).unwrap().unread().unwrap(), [0]);
        let both = searchable(&first, &[two_lines(0)]).pdf;
        for page in 0..2 {
            assert_eq!(text(&both, page), "Magenta kites\nfly.");
        }
    }
}

#[test]
fn links_bookmarks_and_what_a_page_says_stay() {
    let mut pdf = scans(&[WHOLE], "/Annots [7 0 R] /Tabs /S /Trans << /S /Fade >>");
    pdf.add("<< /Type /Annot /Subtype /Link /Rect [9 9 99 99] /A << /S /URI /URI (https://example.com) >> >>");
    let bytes = pdf.bytes();
    let made = searchable(&bytes, &[two_lines(0)]).pdf;
    let added = String::from_utf8_lossy(&made[bytes.len()..]).into_owned();
    for part in [
        "/Annots[7 0 R]",
        "/Tabs/S",
        "/Trans<</S/Fade>>",
        "/Info<</Title(Magenta Kite)>>",
        "4 0 obj",
    ] {
        assert!(added.contains(part), "{part} in {added}");
    }
    let read = Read::new(made).unwrap();
    let page = read.pages()[0].raw();
    assert_eq!(
        page.get::<Array<'_>>("Contents")
            .unwrap()
            .raw_iter()
            .count(),
        2
    );
}

#[test]
fn instructions_and_resources_of_every_shape_are_kept() {
    let page = |parts: &str| {
        let mut pdf = scans(&[WHOLE], "");
        pdf.0[3] =
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] {parts} >>").into();
        pdf.stream("", b"q q 2 0 0 2 9 9 cm Q"); // 7, which leaves a q open
        pdf.stream("", b"BT /F1 9 Tf 72 30 Td (foot) Tj ET"); // 8
        pdf.add("[5 0 R 7 0 R 8 0 R]"); // 9
        pdf.add("<< /XObject << /S 6 0 R >> /Font 11 0 R >>"); // 10
        pdf.add("<< /F1 3 0 R /Words0 3 0 R /A#20B 3 0 R >>"); // 11
        pdf
    };
    let own = "/Resources << /XObject << /S 6 0 R >> /Font << /F1 3 0 R >> >>";
    for (parts, foot) in [
        (format!("{own} /Contents 5 0 R"), ""),
        (format!("{own} /Contents [7 0 R 5 0 R]"), ""),
        (format!("{own} /Contents 9 0 R"), "\nfoot"),
        ("/Resources 10 0 R /Contents 9 0 R".into(), "\nfoot"),
    ] {
        let made = searchable(&page(&parts).bytes(), &[two_lines(0)]);
        assert_eq!(
            text(&made.pdf, 0),
            format!("Magenta kites\nfly.{foot}"),
            "{parts}"
        );
    }
    // Inherited from the page tree.
    let mut pdf = page("/Contents 9 0 R");
    pdf.0[1] = b"<< /Type /Pages /Kids [4 0 R] /Count 1 /Resources 10 0 R >>".to_vec();
    let made = searchable(&pdf.bytes(), &[two_lines(0)]);
    assert_eq!(text(&made.pdf, 0), "Magenta kites\nfly.\nfoot");
}

#[test]
fn any_letters_come_back_as_they_were_read() {
    let texts = [
        "Žluťoučký",
        "(a\\b)",
        "<fi>",
        "東京",
        "🪁",
        "naïve—“so”",
        "a\u{301}",
    ];
    let line: Vec<ReadWord> = (0..)
        .zip(texts)
        .map(|(i, text)| {
            word(
                text,
                [72.0 + 60.0 * i as f32, 72.0, 122.0 + 60.0 * i as f32, 84.0],
            )
        })
        .collect();
    let pdf = scans(&[WHOLE], "").bytes();
    let made = searchable(&pdf, &[words(0, (612, 792), vec![line])]);
    assert_eq!(text(&made.pdf, 0), texts.join(" "));

    // Nothing to see in these.
    let none = ["", " \t", "\u{0}\u{7}", "\u{FFFD}"];
    let line = none
        .map(|text| word(text, [72.0, 72.0, 122.0, 84.0]))
        .to_vec();
    let made = searchable(&pdf, &[words(0, (612, 792), vec![line])]);
    assert_eq!(made.report.pages[0].outcome, Outcome::Nothing);
    assert!(made.report.unchanged);
}

#[test]
fn words_whose_boxes_touch_keep_a_space_between() {
    for over in [-1.0, 0.0, 3.0] {
        let line = vec![
            word("one", [72.0, 72.0, 100.0 + over, 84.0]),
            word("two", [100.0, 72.0, 130.0 + over, 84.0]),
            word("three", [130.0, 72.0, 170.0, 84.0]),
        ];
        let read = words(0, (612, 792), vec![line]);
        let made = searchable(&scans(&[WHOLE], "").bytes(), &[read]);
        assert_eq!(text(&made.pdf, 0), "one two three", "{over}");
        let ends = ["one", "two", "three"].map(|word| seen_at(&made.pdf, 0, word));
        for (a, b) in [(ends[0], ends[1]), (ends[1], ends[2])] {
            // To the pixel that redaction's boxes are rounded to.
            assert!(b[0] - a[2] > 1.4 - 2.0, "{over}: {ends:?}");
        }
        assert!((ends[2][2] - 170.0).abs() < 1.1, "{over}: {ends:?}");
    }
}

#[test]
fn how_sure_the_reader_was_is_passed_on() {
    let mut read = two_lines(0);
    read.lines[0].words[0].confidence = Some(0.5);
    read.lines[0].words[1].confidence = Some(0.98);
    read.lines[1].words[0].confidence = None;
    let pdf = scans(&[WHOLE], "").bytes();
    let page = searchable(&pdf, &[read.clone()]).report.pages.remove(0);
    assert!((page.confidence.unwrap() - 0.74).abs() < 1e-6, "{page:?}");
    assert_eq!((page.words, page.unsure), (3, 1));

    for line in &mut read.lines {
        line.words.iter_mut().for_each(|w| w.confidence = None);
    }
    let page: SearchablePage = searchable(&pdf, &[read]).report.pages.remove(0);
    assert_eq!((page.confidence, page.unsure), (None, 0));
}

#[test]
fn words_from_a_broken_reader_are_refused_or_harmless() {
    let pdf = scans(&[WHOLE], "").bytes();
    let with = |change: &dyn Fn(&mut PageWords)| {
        let mut read = two_lines(0);
        change(&mut read);
        read
    };
    type Change<'a> = &'a dyn Fn(&mut PageWords);
    let bad: [(Change<'_>, &str); 7] = [
        (&|r| r.width = 0, "no size"),
        (&|r| r.lines[0].words[0].corners[0][0] = f32::NAN, "corner"),
        (
            &|r| r.lines[0].words[0].corners[2][1] = f32::INFINITY,
            "corner",
        ),
        (&|r| r.lines[0].words[0].corners[2][1] = 1e30, "corner"),
        (
            &|r| r.lines[0].words[0].confidence = Some(f32::NAN),
            "confidence",
        ),
        (&|r| r.lines[0].words[0].text = "a".repeat(1001), "letters"),
        (
            &|r| r.lines[0].words = vec![r.lines[0].words[0].clone(); 200_001],
            "200,000",
        ),
    ];
    for (change, why) in bad {
        let error = refused(pdf.clone(), &[with(change)]);
        assert!(matches!(error, Error::Words { index: 0, .. }), "{error:?}");
        assert!(error.to_string().contains(why), "{error}");
    }
    let error = refused(pdf.clone(), &[two_lines(0), two_lines(0)]);
    assert!(error.to_string().contains("two sets"), "{error}");
    let error = refused(pdf.clone(), &[two_lines(3)]);
    assert!(matches!(error, Error::NoPage { index: 3, pages: 1 }));

    // Boxes with no width or height, or in the wrong order, lose no word and make no broken file.
    for (corners, words) in [
        ([[72.0, 72.0]; 4], 2),
        ([[72.0, 72.0], [72.0, 72.0], [72.0, 84.0], [72.0, 84.0]], 3),
        (
            [[300.0, 72.0], [310.0, 72.0], [310.0, 84.0], [300.0, 84.0]],
            3,
        ),
        (
            [[130.0, 84.0], [72.0, 84.0], [72.0, 72.0], [130.0, 72.0]],
            3,
        ),
    ] {
        let read = with(&|r| r.lines[0].words[0].corners = corners);
        let made = searchable(&pdf, &[read]);
        assert!(made.report.pages[0].words >= words, "{corners:?}");
        let found = text(&made.pdf, 0);
        let count = found.split_whitespace().count();
        assert_eq!(count, made.report.pages[0].words, "{corners:?}: {found}");
    }
}

#[test]
fn files_that_cannot_be_added_to_are_refused_before_anything_is_read() {
    let file = |catalog: &str| {
        let mut pdf = scans(&[WHOLE], "");
        pdf.0[0] = format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>").into();
        pdf
    };
    let mut signed = file("/AcroForm << /Fields [<< /FT /Sig /T (s) /V 7 0 R >>] >>");
    signed.add("<< /Type /Sig /ByteRange [0 9 20 30] /Contents <00> >>");

    // Its list isn't where it says, and hayro finds the objects by looking for them.
    let good = file("").bytes();
    let at = good.windows(9).rposition(|w| w == b"startxref").unwrap();
    let lost = [&good[..at], b"startxref\n12\n%%EOF\n"].concat();
    let cut = good[..good.windows(5).rposition(|w| w == b"xref\n").unwrap() - 5].to_vec();
    // Printing only, and it opens without a password.
    let protected = Pdf::page("").bytes_with(
        "/ID [<0f3986566d44b8fd1eea424e25edcefd> <0f3986566d44b8fd1eea424e25edcefd>] \
         /Encrypt << /Filter /Standard /V 2 /R 3 /Length 128 /P 4 \
         /O <eeda3c53f8733b921b9e3ba5938ff5630e3157e6eba7e59c2c562634c0d49ea3> \
         /U <abbbc214030153568320daa3c0a7125828bf4e5e4e758a4164004e56fffa0108> >>",
    );
    let twice = {
        let mut pdf = file("");
        pdf.0[3] = String::from_utf8(pdf.0[3].clone())
            .unwrap()
            .replace("/Parent", "/Rotate 0 /Rotate 90 /Parent")
            .into();
        pdf.bytes()
    };
    for (pdf, expected) in [
        (signed.bytes(), "Signed"),
        (protected, "Protected"),
        (lost, "NoIndex"),
        (cut, "NoIndex"),
        (twice, "Unsure"),
    ] {
        let doc = open(pdf.clone()).unwrap();
        assert_eq!(format!("{:?}", refused(pdf, &[two_lines(0)])), expected);
        if expected != "Unsure" {
            assert_eq!(format!("{:?}", doc.unread().unwrap_err()), expected);
        }
    }
}

/// The same file with its list as a stream, as most are since PDF 1.5.
fn with_stream(pdf: &[u8]) -> Vec<u8> {
    let at = pdf.windows(5).rposition(|w| w == b"xref\n").unwrap();
    let at = pdf[..at].windows(6).rposition(|w| w == b"endobj").unwrap() + 7;
    let mut out = pdf[..at].to_vec();
    let places: Vec<usize> = (0..at)
        .filter(|&i| i > 0 && pdf[i - 1] == b'\n' && number_at(pdf, i).is_some())
        .collect();
    let size = places.len() + 2;
    let mut rows = vec![0; 6];
    for place in places.iter().chain([&at]) {
        rows.push(1);
        rows.extend((*place as u32).to_be_bytes());
        rows.push(0);
    }
    let dict = format!("/Type /XRef /Size {size} /W [1 4 1] /Root 1 0 R");
    made::put(&mut out, size - 1, &made::stream(&dict, &rows));
    out.extend(format!("startxref\n{at}\n%%EOF\n").bytes());
    out
}

/// The number of the object that is exactly here.
fn number_at(pdf: &[u8], at: usize) -> Option<usize> {
    let line = pdf[at..].split(|&b| b == b'\n').next()?;
    let number = line.strip_suffix(b" 0 obj")?;
    std::str::from_utf8(number).ok()?.parse().ok()
}

/// The number a file says after the last `what`.
fn said(pdf: &[u8], what: &str) -> usize {
    let at = pdf.windows(what.len()).rposition(|w| w == what.as_bytes());
    let rest = pdf[at.unwrap() + what.len()..].trim_ascii_start();
    let end = rest.iter().position(|b| !b.is_ascii_digit()).unwrap();
    std::str::from_utf8(&rest[..end]).unwrap().parse().unwrap()
}

#[test]
fn places_are_counted_from_the_header() {
    let table = scans(&[WHOLE], "").bytes();
    let stream = with_stream(&table);
    for (kind, old) in [("table", &table), ("stream", &stream)] {
        for junk in ["", "junk line\n", &"mail header\r\n".repeat(70)] {
            let pdf = [junk.as_bytes(), old].concat();
            let made = searchable(&pdf, &[two_lines(0)]);
            assert_eq!(text(&made.pdf, 0), "Magenta kites\nfly.", "{kind} {junk}");
            // From here on as a program that counts from the header reads it.
            let new = &made.pdf[junk.len()..];
            assert_eq!(said(new, "/Prev"), said(old, "startxref"), "{kind}");
            let list = &new[said(new, "startxref")..];
            let mut places = Vec::new();
            if kind == "table" {
                let list = list.strip_prefix(b"xref\n").unwrap();
                let end = list.windows(7).position(|w| w == b"trailer").unwrap();
                let mut number = 0;
                for line in std::str::from_utf8(&list[..end]).unwrap().lines() {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    if let [place, _, "n"] = parts[..] {
                        places.push((number, place.parse().unwrap()));
                        number += 1;
                    } else {
                        number = parts[0].parse().unwrap();
                    }
                }
            } else {
                // The file hayro reads best is the one without the junk.
                let doc = Read::new(new.to_vec()).unwrap();
                let holder = number_at(new, said(new, "startxref")).unwrap();
                let id = ObjectIdentifier::new(holder as u32, 0);
                let list = doc.xref().get::<Stream<'_>>(id).unwrap();
                let index = list.dict().get::<Array<'_>>("Index").unwrap();
                let index: Vec<u32> = index.iter::<u32>().collect();
                let numbers = index.chunks(2).flat_map(|s| s[0]..s[0] + s[1]);
                for (number, row) in numbers.zip(list.decoded().unwrap().chunks(7)) {
                    let place = u32::from_be_bytes(row[1..5].try_into().unwrap());
                    places.push((number as usize, place as usize));
                }
            }
            assert!(places.len() >= 4, "{kind}: {places:?}");
            for (number, place) in places {
                assert_eq!(number_at(new, place), Some(number), "{kind} {junk}");
            }
        }
    }
}

#[test]
fn a_list_that_is_only_near_is_not_added_to() {
    let table = scans(&[WHOLE], "").bytes();
    let stream = with_stream(&table);
    for old in [table, stream] {
        let end = old.windows(9).rposition(|w| w == b"startxref").unwrap();
        let at = said(&old, "startxref");
        for off in [-10, -3, -1, 1, 3, 10] {
            let to = at as i64 + off;
            let pdf = [&old[..end], format!("startxref\n{to}\n%%EOF\n").as_bytes()].concat();
            let error = refused(pdf.clone(), &[two_lines(0)]);
            assert!(matches!(error, Error::NoIndex), "{off}: {error:?}");
            // Shrinking writes a list of its own, and takes such a file.
            open(pdf).unwrap().shrink(&Shrinking::default()).unwrap();
        }
        // Counted from the first byte, with something before the header.
        let junk = b"junk line\n";
        let to = at + junk.len();
        let pdf = [
            junk,
            &old[..end],
            format!("startxref\n{to}\n%%EOF\n").as_bytes(),
        ]
        .concat();
        let error = refused(pdf, &[two_lines(0)]);
        assert!(matches!(error, Error::NoIndex), "{error:?}");
    }
}

#[test]
fn a_scan_is_drawn_with_its_own_pixels() {
    let small = "q 60 0 0 80 500 700 cm /S Do Q";
    let fine = "q 30.6 0 0 39.6 500 700 cm /S Do Q"; // 200 to the inch
    let finer = "q 6.12 0 0 7.92 500 700 cm /S Do Q"; // 1,000 to the inch
    let pdf = scans(&[WHOLE, small, fine, finer, "9 9 50 50 re f"], "").bytes();
    let doc = open(pdf).unwrap();
    let sizes: Vec<(u32, u32)> = (0..5)
        .map(|i| doc.scan(i).map(|s| (s.width, s.height)).unwrap())
        .collect();
    assert_eq!(sizes[0], (85, 110));
    assert_eq!(sizes[1], (1700, 2200));
    assert_eq!(sizes[2], (1700, 2200));
    assert!(sizes[3].0 * sizes[3].1 <= 16_010_000, "{:?}", sizes[3]);
    assert!(sizes[3].0 > 3_500, "{:?}", sizes[3]);
    assert_eq!(sizes[4], (1700, 2200));
    let scan = doc.scan(0).unwrap();
    assert_eq!(scan.rgba.len(), 85 * 110 * 4);
    assert!(
        scan.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [200, 200, 200, 255])
    );

    // In layers, as many scanners store a page: coarse paper, and the letters finer, whichever comes first.
    let fine = "q 612 0 0 792 0 0 cm /F Do Q";
    for content in [format!("{WHOLE} {fine}"), format!("{fine} {WHOLE}")] {
        let mut pdf = scans(&[&content], "");
        let page = String::from_utf8(pdf.0[3].clone()).unwrap();
        pdf.0[3] = page.replace("/S 6 0 R", "/S 6 0 R /F 7 0 R").into();
        let mask = "/Type /XObject /Subtype /Image /Width 1275 /Height 1650 /ImageMask true /BitsPerComponent 1";
        pdf.stream(mask, &vec![0xF0; 160 * 1650]);
        let scan = open(pdf.bytes()).unwrap().scan(0).unwrap();
        assert_eq!((scan.width, scan.height), (1275, 1650), "{content}");
    }
    // Letters drawn as shapes over coarse paper.
    let pdf = scans(&[&format!("{WHOLE} 9 9 m 50 90 l 90 9 l f")], "").bytes();
    let scan = open(pdf).unwrap().scan(0).unwrap();
    assert_eq!((scan.width, scan.height), (1700, 2200));

    // A page that says it is four times larger than it says shows a drawing just as large.
    let pdf = scans(&["9 9 50 50 re f"], "/UserUnit 2").bytes();
    let scan = open(pdf).unwrap().scan(0).unwrap();
    assert_eq!((scan.width, scan.height), (3400, 4400));
}
