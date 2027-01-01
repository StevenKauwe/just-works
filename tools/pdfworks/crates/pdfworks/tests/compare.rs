//! What comparing says of made-up documents whose differences are known.
#[allow(dead_code)]
mod made;

use made::Pdf;
use pdfworks::{Comparison, Document, Verdict};
use std::io::Cursor;

/// A page of made-up words, laid out by hand: Courier, whose letters are all 0.6 em wide.
struct Sheet {
    size: (f64, f64),
    font: f64,
    margin: f64,
    columns: usize,
    header: fn(usize, usize) -> String,
    footer: fn(usize, usize) -> String,
}

const LETTER: Sheet = Sheet {
    size: (612.0, 792.0),
    font: 11.0,
    margin: 72.0,
    columns: 1,
    header: |_, _| String::new(),
    footer: |_, _| String::new(),
};

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

fn line(x: f64, y: f64, font: f64, text: &str) -> String {
    format!(
        "BT /F1 {font} Tf {x:.2} {y:.2} Td ({}) Tj ET\n",
        escape(text)
    )
}

impl Sheet {
    /// The contents of the pages that these paragraphs fill.
    fn pages(&self, paragraphs: &[String]) -> Vec<String> {
        let gap = 24.0;
        let columns = self.columns as f64;
        let wide = (self.size.0 - 2.0 * self.margin - gap * (columns - 1.0)) / columns;
        let letters = (wide / (0.6 * self.font)) as usize;
        let lead = 1.3 * self.font;
        let rows = ((self.size.1 - 2.0 * self.margin) / lead) as usize;
        let mut lines: Vec<String> = Vec::new();
        for paragraph in paragraphs {
            let mut row = String::new();
            for word in paragraph.split(' ') {
                if !row.is_empty() && row.len() + 1 + word.len() > letters {
                    lines.push(std::mem::take(&mut row));
                }
                if !row.is_empty() {
                    row.push(' ');
                }
                row += word;
            }
            lines.push(row);
        }
        let pages: Vec<&[String]> = lines.chunks(rows * self.columns).collect();
        let of = pages.len();
        let mut out = Vec::new();
        for (n, page) in pages.iter().enumerate() {
            let mut content = String::new();
            let edge = self.margin / 2.0;
            for (text, y) in [
                ((self.header)(n, of), self.size.1 - edge),
                ((self.footer)(n, of), edge),
            ] {
                if !text.is_empty() {
                    content += &line(self.margin, y, 9.0, &text);
                }
            }
            for (i, row) in page.iter().enumerate() {
                let x = self.margin + (i / rows) as f64 * (wide + gap);
                let y = self.size.1 - self.margin - (i % rows) as f64 * lead;
                content += &line(x, y, self.font, row);
            }
            out.push(content);
        }
        out
    }

    fn pdf(&self, paragraphs: &[String]) -> Document {
        open(&self.made(&self.pages(paragraphs)))
    }

    fn made(&self, pages: &[String]) -> Pdf {
        made(self.size, pages, "", "")
    }
}

/// Pages of one size, with Courier as /F1.
fn made(size: (f64, f64), pages: &[String], resources: &str, extra: &str) -> Pdf {
    let mut pdf = Pdf::default();
    let kids: String = (0..pages.len())
        .map(|i| format!("{} 0 R ", 4 + 2 * i))
        .collect();
    pdf.add("<< /Type /Catalog /Pages 2 0 R >>");
    pdf.add(&format!(
        "<< /Type /Pages /Kids [{kids}] /Count {} >>",
        pages.len()
    ));
    pdf.add("<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>");
    for (i, content) in pages.iter().enumerate() {
        pdf.add(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] {extra} \
             /Resources << /Font << /F1 3 0 R >> {resources} >> /Contents {} 0 R >>",
            size.0,
            size.1,
            5 + 2 * i
        ));
        pdf.stream("", content.as_bytes());
    }
    pdf
}

fn open(pdf: &Pdf) -> Document {
    pdfworks::open(pdf.bytes()).unwrap()
}

/// Letter pages with these contents.
fn pages(contents: &[&str]) -> Document {
    let contents: Vec<String> = contents.iter().map(|c| c.to_string()).collect();
    open(&LETTER.made(&contents))
}

/// What changed, in short: kind, part and the words on both sides.
fn short(c: &Comparison) -> Vec<String> {
    let side = |s: &Option<pdfworks::Side>| {
        s.as_ref().map_or("-".into(), |s| match s.text.as_str() {
            "" => format!("{} on {}", s.boxes.len(), s.boxes[0].page),
            text => text.to_string(),
        })
    };
    let one = |c: &pdfworks::Change| {
        let looks: String = c.looks.iter().map(|l| format!(" {l}")).collect();
        let (old, new) = (side(&c.old), side(&c.new));
        format!("{:?} {:?}{looks}: {old} > {new}", c.kind, c.part)
    };
    c.changes.iter().map(one).collect()
}

fn compare(old: &Document, new: &Document) -> Vec<String> {
    short(&old.compare(new).unwrap())
}

/// Numbers that are the same on every run.
struct Chance(u64);

impl Chance {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
    fn word(&mut self) -> String {
        let (a, b) = (b"bdfgklmnprstvz", b"aeiou");
        let pairs = 1 + self.below(3);
        let mut out = String::new();
        for _ in 0..pairs {
            out.push(char::from(a[self.below(a.len())]));
            out.push(char::from(b[self.below(b.len())]));
        }
        out
    }
    fn paragraph(&mut self) -> String {
        let words: Vec<String> = (0..30 + self.below(60))
            .map(|_| match self.below(12) {
                0 => format!("{}.{:02}", self.below(900), self.below(100)),
                1 => "the".into(),
                _ => self.word(),
            })
            .collect();
        words.join(" ")
    }
    fn paragraphs(&mut self, n: usize) -> Vec<String> {
        (0..n).map(|_| self.paragraph()).collect()
    }
}

#[test]
fn files_that_are_the_same() {
    let text = Chance(7).paragraphs(12);
    let pdf = LETTER.made(&LETTER.pages(&text));
    let doc = open(&pdf);
    let c = doc.compare(&open(&pdf)).unwrap();
    assert_eq!((c.verdict, c.changes.len()), (Verdict::Identical, 0));
    // Other bytes, the same pages.
    let other = pdfworks::open(pdf.bytes_with("/Info << /Title (Blue Kite) >>")).unwrap();
    let c = doc.compare(&other).unwrap();
    assert_eq!((c.verdict, short(&c)), (Verdict::Same, vec![]));
    assert!(doc.marked(&other, &c).unwrap().is_none());
}

#[test]
fn another_page_size_changes_nothing() {
    let text = Chance(8).paragraphs(40);
    let old = LETTER.pdf(&text);
    for (size, margin, columns) in [
        ((420.0, 595.0), 40.0, 1),
        ((842.0, 595.0), 50.0, 2),
        ((612.5, 791.3), 71.3, 1),
    ] {
        let new = Sheet {
            size,
            margin,
            columns,
            ..LETTER
        }
        .pdf(&text);
        let c = old.compare(&new).unwrap();
        assert_eq!((c.verdict, short(&c)), (Verdict::Same, vec![]), "{size:?}");
    }
}

#[test]
fn one_digit_in_a_table() {
    let table = |cell: &str| {
        let mut out = String::new();
        for row in 0..30 {
            let y = 700.0 - 20.0 * f64::from(row);
            out += &format!("72 {} 450 0.5 re f\n", y - 5.0);
            for column in 0..5 {
                let n = format!("{}.{:02}", 10 + row * 7 % 90, column * 13 + row);
                let n = if (row, column) == (17, 3) { cell } else { &n };
                out += &line(72.0 + 90.0 * f64::from(column), y, 10.0, n);
            }
        }
        out
    };
    let (old, new) = (pages(&[&table("41.86")]), pages(&[&table("41.36")]));
    let c = old.compare(&new).unwrap();
    assert_eq!(short(&c), ["Replaced Words: 41.86 > 41.36"]);
    let at = c.changes[0].new.as_ref().unwrap().boxes[0];
    assert_eq!(at.page, 0);
    assert!(
        (at.x - 342.0).abs() < 1.0 && (at.width - 30.0).abs() < 1.0,
        "{at:?}"
    );
    assert!((at.y + at.height - (792.0 - 360.0)).abs() < 4.0, "{at:?}");
}

#[test]
fn text_removed_across_a_page_break() {
    let text = Chance(9).paragraphs(20);
    let words: Vec<&str> = text.iter().flat_map(|p| p.split(' ')).collect();
    let all = [words.join(" ")];
    let first = LETTER.pages(&all)[0].matches(['\n']).count();
    assert!(first > 40);
    let on_first = LETTER
        .pdf(&all)
        .compare(&LETTER.pdf(&[words[1..].join(" ")]))
        .unwrap();
    assert_eq!(
        short(&on_first),
        [format!("Removed Words: {} > -", words[0])]
    );
    // Some forty words around the end of the first page.
    let held: usize = LETTER.pages(&all)[0]
        .split(['(', ')'])
        .skip(1)
        .step_by(2)
        .map(|l| l.split(' ').count())
        .sum();
    let (a, b) = (held - 20, held + 20);
    let rest = [[&words[..a], &words[b..]].concat().join(" ")];
    let c = LETTER.pdf(&all).compare(&LETTER.pdf(&rest)).unwrap();
    assert_eq!(
        short(&c),
        [format!("Removed Words: {} > -", words[a..b].join(" "))]
    );
    let boxes = &c.changes[0].old.as_ref().unwrap().boxes;
    let on: Vec<usize> = boxes.iter().map(|b| b.page).collect();
    assert!(
        on.contains(&0) && on.contains(&1) && on.is_sorted(),
        "{on:?}"
    );
}

#[test]
fn headers_and_page_numbers() {
    let text = Chance(10).paragraphs(50);
    let plain = Sheet {
        header: |_, _| "Kite catalogue, second edition".into(),
        footer: |n, of| format!("Page {} of {of}", n + 1),
        ..LETTER
    };
    let small = |header| Sheet {
        size: (500.0, 600.0),
        header,
        ..plain
    };
    // More pages, so other numbers on them: nothing.
    let old = plain.pdf(&text);
    assert_eq!(
        compare(&old, &small(plain.header).pdf(&text)),
        Vec::<String>::new()
    );
    // A change in the header is one change.
    let new = small(|_, _| "Kite catalogue, third edition".into()).pdf(&text);
    assert_eq!(
        compare(&old, &new),
        ["Replaced Running: Kite catalogue, second edition > Kite catalogue, third edition"]
    );
    // On one page only.
    let new = Sheet {
        header: |n, _| {
            format!(
                "Kite catalogue, {} edition",
                if n == 3 { "third" } else { "second" }
            )
        },
        ..plain
    };
    let found = compare(&old, &new.pdf(&text));
    assert!(found.iter().any(|c| c.contains("third")), "{found:?}");
    // The header is gone, and the numbers count from another.
    let new = Sheet {
        header: |_, _| String::new(),
        ..plain
    };
    assert_eq!(
        compare(&old, &new.pdf(&text)),
        ["Removed Running: Kite catalogue, second edition > -"]
    );
    let new = Sheet {
        footer: |n, of| format!("Page {} of {of}", n + 5),
        ..plain
    };
    assert_eq!(compare(&old, &new.pdf(&text)).len(), 1);
}

#[test]
fn random_edits_are_all_found_and_nothing_else() {
    for seed in 1..=24 {
        let mut chance = Chance(seed * 7919);
        let text = chance.paragraphs(30);
        let (mut new, mut expect) = (Vec::new(), Vec::new());
        let mut until = 6;
        for paragraph in &text {
            let mut out: Vec<String> = Vec::new();
            for word in paragraph.split(' ') {
                until -= 1;
                if until > 0 {
                    out.push(word.into());
                    continue;
                }
                until = 5 + chance.below(60);
                let fresh = format!("q{}x", chance.word());
                match chance.below(3) {
                    0 => {
                        expect.push(format!("Replaced Words: {word} > {fresh}"));
                        out.push(fresh);
                    }
                    1 => {
                        expect.push(format!("Added Words: - > {fresh}"));
                        out.extend([fresh, word.into()]);
                    }
                    _ => expect.push(format!("Removed Words: {word} > -")),
                }
            }
            new.push(out.join(" "));
        }
        let plain = Sheet {
            header: |_, _| "Made-up words".into(),
            footer: |n, _| format!("{}", n + 1),
            ..LETTER
        };
        let other = Sheet {
            size: (480.0, 640.0),
            columns: 1 + seed as usize % 2,
            margin: 50.0,
            ..plain
        };
        let mut found = compare(&plain.pdf(&text), &other.pdf(&new));
        found.sort();
        expect.sort();
        assert_eq!(found, expect, "seed {seed}");
    }
}

/// Letter pages that can draw the pictures /P0, /P1 ..., each 8-bit colour, `side` pixels each way.
fn pictured(contents: &[&str], side: usize, pictures: &[Vec<u8>]) -> Document {
    let contents: Vec<String> = contents.iter().map(|c| c.to_string()).collect();
    let first = 4 + 2 * contents.len();
    let names: String = (0..pictures.len())
        .map(|i| format!("/P{i} {} 0 R ", first + i))
        .collect();
    let mut pdf = made(
        LETTER.size,
        &contents,
        &format!("/XObject << {names} >>"),
        "",
    );
    let dict = format!(
        "/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8 /Width {side} /Height {side}"
    );
    for picture in pictures {
        pdf.stream(&dict, picture);
    }
    open(&pdf)
}

/// A picture of soft waves, other ones for another seed.
fn waves(side: usize, seed: f64) -> Vec<u8> {
    let at = |i: usize| {
        (
            (i % side) as f64 / side as f64,
            (i / side) as f64 / side as f64,
        )
    };
    let wave = |v: f64| (127.0 + 100.0 * v.sin()) as u8;
    (0..side * side)
        .map(at)
        .flat_map(|(x, y)| {
            [
                wave(9.0 * x + seed),
                wave(7.0 * y + 5.0 * x),
                wave(4.0 * (x + y) * seed),
            ]
        })
        .collect()
}

#[test]
fn pictures() {
    let text = line(72.0, 700.0, 11.0, "Two kites over a green field");
    let more = line(72.0, 300.0, 11.0, "and some words under them");
    let at = |n: usize, x: f64, y: f64| format!("q 150 0 0 150 {x} {y} cm /P{n} Do Q\n");
    let both = [waves(90, 1.0), waves(90, 2.0)];
    let page = |draw: String| pictured(&[&format!("{text}{draw}{more}")], 90, &both);
    let old = page(at(0, 72.0, 500.0) + &at(1, 300.0, 500.0));
    // The same a little to the side, and the same again.
    let c = old
        .compare(&page(at(0, 72.3, 499.8) + &at(1, 300.1, 500.4)))
        .unwrap();
    assert_eq!((c.verdict, short(&c)), (Verdict::NoneFound, vec![]));
    assert_eq!(c.only_seen.len(), 2);
    // Another picture, one taken away, one put in, both changed about.
    let other = page(at(0, 72.0, 500.0) + &at(0, 300.0, 500.0));
    assert_eq!(compare(&old, &other), ["Replaced Figure: 1 on 0 > 1 on 0"]);
    assert_eq!(
        compare(&old, &page(at(0, 72.0, 500.0))),
        ["Removed Figure: 1 on 0 > -"]
    );
    assert_eq!(
        compare(&page(at(0, 72.0, 500.0)), &old),
        ["Added Figure: - > 1 on 0"]
    );
    assert!(!compare(&old, &page(at(1, 72.0, 500.0) + &at(0, 300.0, 500.0))).is_empty());
    // A few pixels of it only, and where they are.
    let mut touched = both.clone();
    for y in 40..44 {
        touched[1][(y * 90 + 30) * 3..(y * 90 + 36) * 3].fill(0);
    }
    let draw = at(0, 72.0, 500.0) + &at(1, 300.0, 500.0);
    let c = old
        .compare(&pictured(&[&format!("{text}{draw}{more}")], 90, &touched))
        .unwrap();
    assert_eq!(short(&c), ["Replaced Figure: 1 on 0 > 1 on 0"]);
    let b = c.changes[0].new.as_ref().unwrap().boxes[0];
    let (x, y) = (300.0 + 33.0 * 150.0 / 90.0, 142.0 + 42.0 * 150.0 / 90.0);
    assert!(
        (b.x + b.width / 2.0 - x).abs() < 5.0 && (b.y + b.height / 2.0 - y).abs() < 5.0,
        "{b:?}"
    );
    assert!(b.width < 25.0 && b.height < 25.0, "{b:?}");
}

#[test]
fn stamps_signatures_and_drawings() {
    let text: String = (0..30)
        .map(|i| {
            line(
                72.0,
                700.0 - 14.0 * f64::from(i),
                11.0,
                "the kites are all still flying over there",
            )
        })
        .collect();
    let old = pages(&[&text]);
    let with = |draw: &str| compare(&old, &pages(&[&format!("{text}{draw}")]));
    // A signature below, a small tick, one dot, a stamp drawn over the words, a highlighted word, one struck out.
    assert_eq!(
        with("80 120 m 90 160 100 90 120 130 c 150 110 l S"),
        ["Added Figure: - > 1 on 0"]
    );
    assert_eq!(
        with("500 400 m 503 396 l 509 405 l S"),
        ["Added Figure: - > 1 on 0"]
    );
    assert_eq!(with("500 400 1 1 re f"), ["Added Figure: - > 1 on 0"]);
    let stamp = with("1 0 0 RG 3 w 100 400 200 80 re S");
    let hidden = |c: &String| c.contains("shows: ") || c == "Added Figure: - > 24 on 0";
    assert!(stamp.len() == 3 && stamp.iter().all(hidden), "{stamp:?}");
    let marked = pages(&[&format!("1 1 0 rg 98.4 697 33 11 re f 0 g {text}")]);
    assert_eq!(
        compare(&old, &marked),
        ["Restyled Words colour: kites > kites"]
    );
    assert_eq!(
        with("0.5 w 98.4 703 m 131.4 703 l S"),
        ["Restyled Words colour: kites > kites"]
    );
    // A dot among the letters, and one between two words.
    for dot in ["104.4 706 1 1 re f", "134 701 1 1 re f"] {
        let found = with(dot);
        assert!(
            found.len() == 1 && found[0].contains("colour: kites"),
            "{dot}: {found:?}"
        );
    }
    // Covered, or white: the words are in the file, and can't be seen.
    assert_eq!(
        with("1 g 98.4 696 33 12 re f"),
        ["Restyled Words shows: kites > kites"]
    );
    let black = with("0 g 98.4 696 33 12 re f");
    assert!(
        black.iter().any(|c| c.contains("shows: kites")),
        "{black:?}"
    );
    // A line of a drawing with the same words around it.
    let drawn = |y: u32| pages(&[&format!("{text} 1 w 100 100 m 200 {y} l 300 100 l S")]);
    assert_eq!(
        compare(&drawn(160), &drawn(170)),
        ["Replaced Figure: 1 on 0 > 1 on 0"]
    );
    assert_eq!(compare(&drawn(160), &drawn(160)), Vec::<String>::new());
}

#[test]
fn a_stamp_laid_on_the_page_as_an_annotation() {
    let text = vec![line(72.0, 700.0, 11.0, "Kites for sale")];
    let old = open(&made(LETTER.size, &text, "", ""));
    let mut pdf = made(LETTER.size, &text, "", "/Annots [6 0 R]");
    pdf.add("<< /Type /Annot /Subtype /Stamp /Rect [300 300 400 340] /F 4 /AP << /N 7 0 R >> >>");
    pdf.stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 100 40] /Resources << /Font << /F1 3 0 R >> >>",
        b"1 0 0 rg 0 0 100 3 re f BT /F1 20 Tf 5 12 Td (SOLD) Tj ET",
    );
    let found = compare(&old, &open(&pdf));
    assert_eq!(found, ["Added Words: - > SOLD", "Added Figure: - > 1 on 0"]);
}

#[test]
fn scans_are_never_said_to_be_the_same() {
    // A page of text as a picture, black on white.
    let scan = |digit: &str| {
        let content: String = (0..40)
            .map(|i| {
                line(
                    40.0,
                    740.0 - 17.0 * f64::from(i),
                    11.0,
                    "a kite of 12 colours and 3 tails",
                )
            })
            .collect::<String>()
            + &line(40.0, 40.0, 11.0, &format!("in all {digit} kites"));
        let page = pages(&[&content]).thumbnail(0, 1275, 1650).unwrap();
        let (w, h) = (page.width, page.height);
        let mut reader = png::Decoder::new(Cursor::new(page.png))
            .read_info()
            .unwrap();
        let mut rgb = vec![0; (w * h * 3) as usize];
        reader.next_frame(&mut rgb).unwrap();
        let content = vec!["q 612 0 0 792 0 0 cm /P0 Do Q".to_string()];
        let mut pdf = made(LETTER.size, &content, "/XObject << /P0 6 0 R >>", "");
        pdf.stream(&format!("/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8 /Width {w} /Height {h}"), &rgb);
        pdf
    };
    let old = open(&scan("38"));
    let again = pdfworks::open(scan("38").bytes_with("/Info << /Title (Again) >>")).unwrap();
    let c = old.compare(&again).unwrap();
    assert_eq!((c.verdict, c.words), (Verdict::NoneFound, [0, 0]));
    assert_eq!(c.only_seen.len(), 2);
    let c = old.compare(&open(&scan("33"))).unwrap();
    assert_eq!(short(&c), ["Replaced Figure: 1 on 0 > 1 on 0"]);
    let b = c.changes[0].new.as_ref().unwrap().boxes[0];
    assert!(b.y > 700.0 && b.width < 30.0, "{b:?}");
}

#[test]
fn a_passage_that_moved() {
    let mut chance = Chance(21);
    let text = chance.paragraphs(30);
    let mut new = text.clone();
    let taken = new.remove(4);
    new.insert(17, taken.clone());
    assert_eq!(
        compare(&LETTER.pdf(&text), &LETTER.pdf(&new)),
        [format!("Moved Words: {taken} > {taken}")]
    );
}

#[test]
fn two_columns_read_as_one() {
    let text = Chance(22).paragraphs(24);
    let columns = Sheet {
        columns: 2,
        margin: 50.0,
        ..LETTER
    };
    let mut new = text.clone();
    new[9] = new[9].replacen(' ', " zebra ", 1);
    assert_eq!(
        compare(&columns.pdf(&text), &columns.pdf(&new)),
        ["Added Words: - > zebra"]
    );
    assert_eq!(
        compare(&LETTER.pdf(&text), &columns.pdf(&text)),
        Vec::<String>::new()
    );
}

#[test]
fn what_stands_elsewhere_among_the_same_words() {
    let form = |mark: (f64, f64), draw: &str| {
        let mut out = String::new();
        for (row, label) in [
            "Kite with a tail",
            "Kite without one",
            "String of cotton",
            "String of silk",
            "A spool",
        ]
        .into_iter()
        .enumerate()
        {
            let y = 700.0 - 20.0 * row as f64;
            out += &line(72.0, y, 11.0, label);
            out += &line(300.0, y, 11.0, "yes");
            out += &line(400.0, y, 11.0, "no");
        }
        pages(&[&format!("{out}{}{draw}", line(mark.0, mark.1, 11.0, "x"))])
    };
    let old = form((330.0, 660.0), "");
    // From one column to the next, and from one row to the next: the words come in the same order.
    assert_eq!(
        compare(&old, &form((430.0, 660.0), "")),
        ["Moved Words: x > x"]
    );
    assert_eq!(
        compare(&old, &form((330.0, 680.0), "")),
        ["Moved Words: x > x"]
    );
    assert_eq!(
        compare(&old, &form((330.4, 660.3), "")),
        Vec::<String>::new()
    );
    // The same for a tick that is drawn, and for a plain box.
    let tick = |x: f64, y: f64| {
        form(
            (330.0, 660.0),
            &format!(
                "{x} {y} m {} {} l {} {} l S",
                x + 3.0,
                y - 4.0,
                x + 9.0,
                y + 5.0
            ),
        )
    };
    let block = |x: f64, y: f64| form((330.0, 660.0), &format!("{x} {y} 6 6 re f"));
    assert_eq!(
        compare(&tick(330.0, 625.0), &tick(430.0, 625.0)),
        ["Moved Figure: 1 on 0 > 1 on 0"]
    );
    assert_eq!(
        compare(&block(330.0, 621.0), &block(330.0, 641.0)),
        ["Moved Figure: 1 on 0 > 1 on 0"]
    );
    let c = block(330.0, 621.0).compare(&block(330.2, 621.3)).unwrap();
    assert_eq!((c.verdict, short(&c)), (Verdict::Same, vec![]));
}

#[test]
fn a_picture_that_moved_while_the_text_was_laid_out_anew() {
    let words: Vec<String> = (0..120).map(|n| format!("kite{n}")).collect();
    // `across` words to a line, and each picture after so many of them.
    let page = |across: usize, after: &[usize]| {
        let (mut out, mut y) = (String::new(), 740.0);
        for (n, some) in words.chunks(across).enumerate() {
            if let Some(picture) = after.iter().position(|a| *a == n * across) {
                y -= 150.0;
                out += &format!("q 140 0 0 140 72 {y} cm /P{picture} Do Q\n");
            }
            y -= 14.0;
            out += &line(72.0, y, 11.0, &some.join(" "));
        }
        pictured(&[&out], 90, &[waves(90, 1.0), waves(90, 2.0)])
    };
    let old = page(8, &[24]);
    // After the same words: no change, but that it is where it was can't be sure.
    let c = old.compare(&page(6, &[24])).unwrap();
    assert_eq!((c.verdict, short(&c)), (Verdict::NoneFound, vec![]));
    assert!(!c.not_compared.is_empty());
    // After 72 more of them.
    assert_eq!(
        compare(&old, &page(6, &[96])),
        ["Moved Figure: 1 on 0 > 1 on 0"]
    );
    // Two that changed places, 24 words apart.
    assert_eq!(
        compare(&page(8, &[24, 48]), &page(6, &[48, 24])),
        ["Moved Figure: 1 on 0 > 1 on 0"]
    );
}

/// A font of boxes: `a` to `c` are wide, tall and small ones, with what the file says they are.
fn boxes(says: Option<&str>, draws: [&str; 3]) -> Pdf {
    let content = vec!["BT /F2 20 Tf 72 700 Td (abcab) Tj ET".to_string()];
    let mut pdf = made(LETTER.size, &content, "", "");
    // The font goes into the page's resources.
    let page = String::from_utf8(pdf.0[3].clone()).unwrap();
    pdf.0[3] = page
        .replace("/F1 3 0 R", "/F1 3 0 R /F2 6 0 R")
        .into_bytes();
    let map = says.map_or("", |_| "/ToUnicode 10 0 R");
    pdf.add(&format!(
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] /FirstChar 97 \
         /LastChar 99 /Widths [1000 1000 1000] /Encoding << /Differences [97 /x1 /x2 /x3] >> /Resources << >> \
         /CharProcs << /x1 7 0 R /x2 8 0 R /x3 9 0 R >> {map} >>"
    ));
    for draw in draws {
        pdf.stream(
            "",
            format!("1000 0 0 0 1000 1000 d1 {draw} re f").as_bytes(),
        );
    }
    if let Some(says) = says {
        let chars: String = says
            .chars()
            .enumerate()
            .map(|(i, c)| format!("<{:02X}> <{:04X}>\n", 97 + i, c as u32))
            .collect();
        let map = format!(
            "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n1 begincodespacerange\n<00> <FF>\n\
             endcodespacerange\n3 beginbfchar\n{chars}endbfchar\nendcmap end end"
        );
        pdf.stream("", map.as_bytes());
    }
    pdf
}

#[test]
fn letters_that_lie_or_say_nothing() {
    let (wide, tall, small) = ("50 0 900 300", "350 0 300 900", "300 300 400 400");
    let plain = open(&boxes(Some("789"), [wide, tall, small]));
    // The same words for another program, and other letters to look at.
    let lies = open(&boxes(Some("789"), [wide, small, tall]));
    assert_eq!(
        compare(&plain, &lies),
        ["Restyled Words shape: 78978 > 78978"]
    );
    // The same to look at, and other words.
    let says = open(&boxes(Some("788"), [wide, tall, small]));
    assert_eq!(compare(&plain, &says), ["Replaced Words: 78978 > 78878"]);
    // Nothing says what the letters are: they are told apart by their shapes, and the report says so.
    let dumb = |draws| open(&boxes(None, draws));
    let c = dumb([wide, tall, small])
        .compare(&dumb([wide, tall, "300 300 400 401"]))
        .unwrap();
    assert_eq!((c.verdict, c.changes.len()), (Verdict::Different, 1));
    let same =
        pdfworks::open(boxes(None, [wide, tall, small]).bytes_with("/Info << /Title (B) >>"));
    let c = dumb([wide, tall, small]).compare(&same.unwrap()).unwrap();
    assert_eq!((c.verdict, c.changes.len()), (Verdict::NoneFound, 0));
    assert!(
        c.only_seen
            .iter()
            .all(|n| n.what.contains(&pdfworks::Unsearchable::Glyphs))
    );
}

#[test]
fn words_broken_at_the_end_of_a_line() {
    let rows = |rows: &[&str]| {
        let all: String = rows
            .iter()
            .enumerate()
            .map(|(i, r)| line(72.0, 700.0 - 14.0 * i as f64, 11.0, r))
            .collect();
        pages(&[&all])
    };
    let whole = rows(&[
        "the kites are made of extraordinary paper",
        "and sold at 10-20 a piece",
    ]);
    let broken = rows(&[
        "the kites are made of extraor-",
        "dinary paper and sold at 10-",
        "20 a piece",
    ]);
    assert_eq!(compare(&whole, &broken), Vec::<String>::new());
    assert_eq!(compare(&broken, &whole), Vec::<String>::new());
    let other = rows(&[
        "the kites are made of extraor-",
        "dinary paper and sold at 10-",
        "30 a piece",
    ]);
    assert_eq!(compare(&whole, &other), ["Replaced Words: 10-20 > 10- 30"]);
    let other = rows(&[
        "the kites are made of extraor-",
        "dinarily paper and sold at 10-",
        "20 a piece",
    ]);
    assert_eq!(
        compare(&whole, &other),
        ["Replaced Words: extraordinary > extraor- dinarily"]
    );
}

#[test]
fn looks_of_words() {
    let set = |how: &str| pages(&[&format!("{} {how}", line(72.0, 740.0, 11.0, "Kites"))]);
    let old = set("BT /F1 11 Tf 72 700 Td (and strings) Tj ET");
    let found = |how: &str| compare(&old, &set(how));
    assert_eq!(
        found("BT /F1 13 Tf 72 700 Td (and strings) Tj ET"),
        ["Restyled Words size: and strings > and strings"]
    );
    assert_eq!(
        found("BT 0.7 0 0 rg /F1 11 Tf 72 700 Td (and strings) Tj ET"),
        ["Restyled Words colour: and strings > and strings"]
    );
    assert_eq!(
        found("BT 3 Tr /F1 11 Tf 72 700 Td (and strings) Tj ET"),
        ["Restyled Words shows: and strings > and strings"]
    );
    assert_eq!(
        found("BT 1 g /F1 11 Tf 72 700 Td (and strings) Tj ET"),
        ["Restyled Words shows: and strings > and strings"]
    );
}

#[test]
fn pages_and_paper() {
    let text = line(72.0, 740.0, 11.0, "Kites");
    let old = pages(&[&text, &line(72.0, 740.0, 11.0, "Strings")]);
    let blank = pages(&[&text, "", &line(72.0, 740.0, 11.0, "Strings")]);
    assert_eq!(compare(&old, &blank), ["Added Page: - > 1 on 1"]);
    assert_eq!(compare(&blank, &old), ["Removed Page: 1 on 1 > -"]);
    let yellow = pages(&[
        &format!("1 1 0.8 rg 0 0 612 792 re f 0 g {text}"),
        &line(72.0, 740.0, 11.0, "Strings"),
    ]);
    let found = compare(&old, &yellow);
    assert!(found.iter().any(|c| c.contains("Paper")), "{found:?}");
}

#[test]
fn edits_to_a_document_with_figures_in_it() {
    for seed in 1..=12u64 {
        let mut chance = Chance(seed * 104_729);
        let text = chance.paragraphs(24);
        let pictures: Vec<Vec<u8>> = (0..6)
            .map(|i| waves(40, 1.0 + f64::from(i) * 0.7))
            .collect();
        // Each page has a picture at the foot of its text, or the other document's has another.
        let sheet = |size| Sheet {
            size,
            margin: 110.0,
            footer: |n, _| format!("{}", n + 1),
            ..LETTER
        };
        let make = |sheet: &Sheet, text: &[String], changed: usize| {
            let mut contents = sheet.pages(text);
            for (i, c) in contents.iter_mut().enumerate().take(5) {
                let n = if i == changed { 5 } else { i };
                *c += &format!("q 60 0 0 60 {} 45 cm /P{n} Do Q", sheet.size.0 - 200.0);
            }
            let size = sheet.size;
            let first = 4 + 2 * contents.len();
            let names: String = (0..6)
                .map(|i| format!("/P{i} {} 0 R ", first + i))
                .collect();
            let mut pdf = made(size, &contents, &format!("/XObject << {names} >>"), "");
            for p in &pictures {
                pdf.stream("/Type /XObject /Subtype /Image /ColorSpace /DeviceRGB /BitsPerComponent 8 /Width 40 /Height 40", p);
            }
            open(&pdf)
        };
        let (one, other) = (sheet((612.0, 792.0)), sheet((595.0, 842.0)));
        let changed = chance.below(3);
        assert_eq!(
            compare(&make(&one, &text, 9), &make(&other, &text, 9)),
            Vec::<String>::new()
        );
        let mut new = text.clone();
        let p = chance.below(24);
        new[p] = new[p].replacen(' ', " qx ", 1);
        let mut found = compare(&make(&one, &text, 9), &make(&other, &new, changed));
        found.sort();
        assert_eq!(
            found,
            [
                "Added Words: - > qx".into(),
                format!("Replaced Figure: 1 on {changed} > 1 on {changed}")
            ]
        );
    }
}

#[test]
fn marked_pages() {
    let text = Chance(33).paragraphs(40);
    let mut new = text.clone();
    new[30] = new[30].replacen(' ', " zebra ", 1);
    let (old, new) = (LETTER.pdf(&text), LETTER.pdf(&new));
    let c = old.compare(&new).unwrap();
    let marked = pdfworks::open(old.marked(&new, &c).unwrap().unwrap()).unwrap();
    assert_eq!(marked.pages(), 1);
    let page = c.changes[0].new.as_ref().unwrap().boxes[0].page + 1;
    let (a, b) = (old.pages(), new.pages());
    assert_eq!(
        marked.text(0).unwrap(),
        format!("Old, page {page} of {a} New, page {page} of {b}")
    );
    let (w, h) = marked.size(0).unwrap();
    assert!((w - 2.0 * 612.0 - 12.0).abs() < 2.0 && (h - 792.0 - 24.0).abs() < 2.0);
}

#[test]
fn long_documents_with_nothing_in_common() {
    let old = Chance(41).paragraphs(1500);
    let new: Vec<String> = Chance(43)
        .paragraphs(1500)
        .iter()
        .map(|p| p.replace('a', "y"))
        .collect();
    let c = LETTER.pdf(&old).compare(&LETTER.pdf(&new)).unwrap();
    assert!(c.words[0] > 80_000 && c.verdict == Verdict::Different);
    // Every word is in the report or is in both.
    let told = |side: fn(&pdfworks::Change) -> &Option<pdfworks::Side>| -> usize {
        let sides = c
            .changes
            .iter()
            .filter(|c| c.kind != pdfworks::Kind::Restyled)
            .filter_map(|c| side(c).as_ref());
        sides.map(|s| s.text.split(' ').count()).sum()
    };
    assert_eq!(c.words[0] - told(|c| &c.old), c.words[1] - told(|c| &c.new));
}

#[test]
fn pages_full_of_drawings_that_all_changed() {
    // Two hundred little drawings on each of thirty pages, every one another than before.
    let file = |bend: u32| {
        let page: String = (0..200)
            .map(|i| {
                let (x, y) = (40 + 25 * (i % 20), 60 + 60 * (i / 20));
                format!(
                    "{x} {y} m {} {} l {} {y} l S\n",
                    x + 5 + bend,
                    y + 9 + i % 7,
                    x + 12
                )
            })
            .collect();
        open(&LETTER.made(&vec![page; 30]))
    };
    let (old, new) = (file(1), file(3));
    let start = std::time::Instant::now();
    let c = old.compare(&new).unwrap();
    println!("{} changes in {:?}", c.changes.len(), start.elapsed());
    assert_eq!(c.verdict, Verdict::Different);
    let again = pdfworks::open(LETTER.made(&["0 0 m 1 1 l S".into()]).bytes()).unwrap();
    assert_eq!(old.compare(&again).unwrap().verdict, Verdict::Different);
}
