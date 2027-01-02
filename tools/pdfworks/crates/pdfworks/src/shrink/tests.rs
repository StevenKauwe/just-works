//! What the tests from outside can't reach: the check against files that are wrong, what happens when it refuses new
//! pictures, and the sum LZW data comes to.
use super::{New, Report, Shrunk, check, largest, lzw_length, repack};
use crate::graph::Graph;
use crate::{Error, open};
use std::collections::HashMap;

fn file(content: &str, page: &str, name: &str) -> Vec<u8> {
    format!(
        "%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R /Name ({name}) >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /XObject << /P 5 0 R >> \
         /Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> {page} >>\nendobj\n\
         4 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj\n",
        content.len()
    )
    .into_bytes()
}

/// `file` with a grey picture of `side` pixels, each `value`.
fn shown(content: &str, page: &str, name: &str, side: usize, value: u8) -> Vec<u8> {
    let mut out = file(content, page, name);
    let pixels = String::from(char::from(value)).repeat(side * side);
    out.extend(
        format!(
            "5 0 obj\n<< /Subtype /Image /ColorSpace /DeviceGray /BitsPerComponent 8 /Width {side} /Height {side} \
             /Length {} >>\nstream\n{pixels}\nendstream\nendobj\ntrailer\n<< /Root 1 0 R >>\n",
            side * side
        )
        .bytes(),
    );
    out
}

#[test]
fn the_check_refuses_whatever_changed() {
    let content = "q 90 0 0 90 50 50 cm /P Do Q BT /F 12 Tf 9 9 Td (Blue Heron) Tj ET";
    let old = open(shown(content, "", "a", 40, b'A')).unwrap();
    let graph = Graph::read(&old.pdf).unwrap();
    let check = |new: &[u8]| check::check(&old, &graph, new, 1600);

    assert_eq!(check(&shown(content, "", "a", 40, b'A')), Ok(0.0));
    // Fewer pixels, and a shade off: a picture may be.
    let close = check(&shown(content, "", "a", 20, b'E')).unwrap();
    assert!((3.0..5.0).contains(&close), "{close}");

    let wrong: [(&str, Vec<u8>); 7] = [
        ("another shade", shown(content, "", "a", 40, b'Z')),
        (
            "other words",
            shown(&content.replace("Heron", "Horne"), "", "a", 40, b'A'),
        ),
        (
            "something unseen",
            shown(&(content.to_string() + " "), "", "a", 40, b'A'),
        ),
        (
            "another size",
            shown(content, "/MediaBox [0 0 200 201]", "a", 40, b'A'),
        ),
        ("another name", shown(content, "", "b", 40, b'A')),
        ("no picture", file(content, "", "a")),
        ("not a PDF", b"%PDF-1.7".to_vec()),
    ];
    for (what, new) in wrong {
        assert_eq!(check(&new), Err(Error::Unproven), "{what}");
    }
}

#[test]
fn pictures_that_spoil_a_page_are_put_back() {
    let content = "q 90 0 0 90 50 50 cm /P Do Q %".to_string() + &" ".repeat(9000);
    let bytes = shown(&content, "", "a", 40, b'A');
    let old = open(bytes.clone()).unwrap();
    let graph = Graph::read(&old.pdf).unwrap();
    let settled = |value: u8| {
        let picture = New {
            data: vec![value; 40 * 40],
            without: &[],
            with: String::new(),
        };
        let coded = graph
            .streams()
            .filter(|(_, s)| super::picture::is(s.dict()))
            .map(|(id, _)| id)
            .zip([picture])
            .collect();
        let report = Report {
            recoded: 1,
            resized: 1,
            ..Report::default()
        };
        let new = repack(&graph).unwrap();
        old.settle(&graph, largest(&graph), new, coded, &HashMap::new(), report)
            .unwrap()
    };
    let counts = |s: &Shrunk| (s.report.recoded, s.report.resized, s.report.put_back);
    let close = settled(b'E');
    assert_eq!(counts(&close), (1, 1, 0));
    assert!(close.report.furthest > 3.0);
    let far = settled(b'Z');
    assert_eq!(counts(&far), (0, 0, 1));
    assert!(!far.report.unchanged && far.report.furthest == 0.0);
    assert!(far.pdf.len() < bytes.len() / 2);
}

/// LZW as PDF has it, with the width changing one code early or not.
fn lzw(data: &[u8], early: bool) -> Vec<u8> {
    let (mut out, mut held, mut bits) = (Vec::new(), 0u32, 0);
    let mut put = |code: usize, table: usize| {
        let next = table + usize::from(early);
        let width = (usize::BITS - next.min(4095).leading_zeros()).max(9);
        held = held << width | code as u32;
        bits += width;
        while bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    };
    let mut table: Vec<Vec<u8>> = Vec::new();
    let code = |table: &[Vec<u8>], word: &[u8]| match word {
        [one] => Some(usize::from(*one)),
        _ => table.iter().position(|t| t == word).map(|i| 258 + i),
    };
    put(256, 258);
    let mut word: Vec<u8> = Vec::new();
    for &byte in data {
        let longer = [&word[..], &[byte]].concat();
        if code(&table, &longer).is_some() {
            word = longer;
            continue;
        }
        put(code(&table, &word).unwrap(), 258 + table.len());
        table.push(longer);
        if table.len() == 4093 - 258 {
            put(256, 258 + table.len());
            table.clear();
        }
        word = vec![byte];
    }
    put(code(&table, &word).unwrap(), 258 + table.len());
    put(257, 258 + table.len() + 1);
    put(0, 0);
    out
}

#[test]
fn lzw_length_is_what_it_unpacks_to() {
    let mut mixed = vec![0u8; 40_000];
    mixed.extend((0..60_000u32).map(|i| ((i * i) >> 7) as u8 % 11));
    for early in [true, false] {
        for data in [&mixed[..], &mixed[..1], &mixed[39_000..42_000]] {
            assert_eq!(
                lzw_length(&lzw(data, early), early),
                data.len() as u64,
                "{early}"
            );
        }
    }
}
