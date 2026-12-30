//! STL, binary and ASCII.
use crate::mesh::MAX_TRIANGLES;
use crate::{Error, Mesh};

const HEADER: usize = 84;
const TRIANGLE: usize = 50;

pub(crate) fn read(bytes: &[u8]) -> Result<Mesh, Error> {
    let count = bytes
        .get(80..HEADER)
        .map(|n| u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize);
    let room = bytes.len().saturating_sub(HEADER) / TRIANGLE;
    // Many binary files begin with "solid", as text ones do; one whose length is right is binary all the same.
    let exact = count.is_some_and(|n| n == room && (bytes.len() - HEADER).is_multiple_of(TRIANGLE));
    if !exact && is_text(bytes) {
        return text(bytes);
    }
    let Some(count) = count else {
        return Err(Error::NotAModel);
    };
    if count > room {
        return Err(Error::Damaged(format!(
            "it says it holds {count} triangles, and there is room for {room}"
        )));
    }
    if count > MAX_TRIANGLES {
        return Err(Error::TooManyTriangles(count as u64));
    }
    let mut corners = Vec::with_capacity(count * 3);
    for t in bytes[HEADER..].as_chunks::<TRIANGLE>().0.iter().take(count) {
        // The normal is skipped: which way a triangle faces is in the order of its corners.
        corners.extend([12, 24, 36].map(|p| {
            [p, p + 4, p + 8]
                .map(|k| f64::from(f32::from_le_bytes([t[k], t[k + 1], t[k + 2], t[k + 3]])))
        }));
    }
    Mesh::from_corners(corners)
}

/// It begins with "solid", and the start of it has no byte that text would not.
fn is_text(bytes: &[u8]) -> bool {
    let start = bytes.trim_ascii_start();
    start.len() >= 5
        && start[..5].eq_ignore_ascii_case(b"solid")
        && !start[..start.len().min(1024)].contains(&0)
}

fn text(bytes: &[u8]) -> Result<Mesh, Error> {
    let mut corners: Vec<[f64; 3]> = Vec::new();
    let mut in_facet = 0;
    let mut ended = false;
    // Lines are counted by their line feeds; a few old files have only carriage returns.
    let lines = bytes
        .split(|&b| b == b'\n')
        .enumerate()
        .flat_map(|(i, line)| line.split(|&b| b == b'\r').map(move |line| (i, line)));
    for (i, line) in lines {
        let wrong = |what: &str| Error::Damaged(format!("line {}: {what}", i + 1));
        let mut words = line
            .split(|b| b.is_ascii_whitespace())
            .filter(|w| !w.is_empty());
        let Some(first) = words.next() else { continue };
        ended = first.eq_ignore_ascii_case(b"endsolid");
        if first.eq_ignore_ascii_case(b"vertex") {
            let mut number = || std::str::from_utf8(words.next()?).ok()?.parse::<f64>().ok();
            let (Some(x), Some(y), Some(z)) = (number(), number(), number()) else {
                return Err(wrong("a vertex needs three numbers"));
            };
            corners.push([x, y, z]);
            in_facet += 1;
        } else if first.eq_ignore_ascii_case(b"endfacet") {
            if in_facet != 3 {
                return Err(wrong("a facet needs three corners"));
            }
            in_facet = 0;
            if corners.len() / 3 > MAX_TRIANGLES {
                return Err(Error::TooManyTriangles(corners.len() as u64 / 3));
            }
        }
    }
    if !ended {
        return Err(Error::Damaged(
            "it is cut short: it does not end with endsolid".into(),
        ));
    }
    Mesh::from_corners(corners)
}
