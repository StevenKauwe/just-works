//! JBIG2 (ITU-T T.88) without loss: the whole picture as one generic region, or shapes that come back exactly the same
//! drawn once and placed many times, with a generic region for the rest. No shape ever stands for one that differs
//! from it, not even in a pixel.
//!
//! Section and annex numbers are the standard's.
use super::bits::Bits;
use std::collections::HashMap;

/// Shapes larger than this either way aren't looked for again, nor is anything in a picture of more black runs than
/// this: both bound the memory that takes.
const LARGEST: u32 = 512;
/// A letter page of text has some 110,000 at 300 pixels to the inch, and four times that at 1200.
const MOST_RUNS: usize = 1_000_000;
/// The fewest runs a shape has that can pay, however often it comes back: see `pays`. Specks have fewer, and there can
/// be millions of them.
const LEAST: u32 = 6;

/// The smaller of the two ways to code `black` (1 is black), as PDF embeds it: segments with no file header.
pub(super) fn encode(black: &Bits) -> Vec<u8> {
    let mut plain = start(black);
    region(&mut plain, 1, black);
    match with_symbols(black) {
        Some(symbols) if symbols.len() < plain.len() => symbols,
        _ => plain,
    }
}

// ---- segments (7.2, 7.4)

/// The page information segment. The page begins white.
fn start(page: &Bits) -> Vec<u8> {
    let mut data = Vec::new();
    // No resolution given; lossless; not striped.
    for number in [page.width, page.height, 0, 0] {
        data.extend(number.to_be_bytes());
    }
    data.extend([1, 0, 0]);
    let mut out = Vec::new();
    segment(&mut out, 0, 48, None, &data);
    out
}

fn segment(out: &mut Vec<u8>, number: u32, kind: u8, refers_to: Option<u8>, data: &[u8]) {
    out.extend(number.to_be_bytes());
    out.push(kind);
    // How many segments it refers to, in the top three bits, and which.
    out.push(u8::from(refers_to.is_some()) << 5);
    out.extend(refers_to);
    // The page it is on.
    out.push(1);
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(data);
}

/// Where a region is: over the whole page, black pixels added to those there.
fn whole(page: &Bits) -> Vec<u8> {
    let mut data = Vec::new();
    for number in [page.width, page.height, 0, 0] {
        data.extend(number.to_be_bytes());
    }
    data.push(0);
    data
}

/// An immediate generic region (7.4.6): template 0, rows like the one above told in one decision.
fn region(out: &mut Vec<u8>, number: u32, bits: &Bits) {
    let first = repeats(bits).map_or(NEAR, |distance| [-distance, 0]);
    let mut data = whole(bits);
    data.push(1 << 3);
    data.extend(adaptive(first));
    let mut coder = Coder::new();
    generic(&mut coder, &mut vec![0; 1 << 16], bits, first, true);
    data.extend(coder.finish());
    segment(out, number, 38, None, &data);
}

/// Where the first adaptive pixel of template 0 is, unless a pattern puts it elsewhere.
const NEAR: [i8; 2] = [3, -1];

/// The places of the four adaptive pixels as they are written, with the first at `first`.
fn adaptive(first: [i8; 2]) -> [u8; 8] {
    let [x, y] = first;
    [x, y, -3, -1, 2, -2, -2, -2].map(|n| n as u8)
}

/// The distance at which rows repeat themselves better than neighbours are alike, as in a halftone. Seeing the pixel
/// that far back then tells more than one near by.
fn repeats(bits: &Bits) -> Option<i8> {
    const ROWS: u32 = 64;
    let step = (bits.height / ROWS).max(1);
    let mut differ = [0u64; 64];
    let mut row = vec![0; bits.width as usize];
    for y in (step / 2..bits.height).step_by(step as usize) {
        bits.unpack(y, &mut row);
        for (distance, differ) in differ.iter_mut().enumerate().skip(1) {
            let later = row.get(distance..).unwrap_or_default();
            *differ += later.iter().zip(&row).filter(|(a, b)| a != b).count() as u64;
        }
    }
    // Up to four back is in the template already.
    let best = (5..64).min_by_key(|&d| differ[d])?;
    (differ[best] < differ[1] && bits.width > 128).then_some(best as i8)
}

// ---- generic region decoding procedure, the other way round (6.2)

fn generic(coder: &mut Coder, contexts: &mut [u8], bits: &Bits, first: [i8; 2], repeat: bool) {
    /// The context that says whether a row is like the one above (figure 8).
    const SAME: usize = 0x9B25;
    /// White on both sides of a row, as far as any context looks.
    const SIDE: usize = 64;
    let width = bits.width as usize;
    let mut rows = [0; 3].map(|_| vec![0u8; width + 2 * SIDE]);
    let mut same_before = false;
    // The first pixel is either in its near place, above, or somewhere to the left.
    let back = (first != NEAR).then_some(-first[0] as usize);
    for y in 0..bits.height {
        rows.rotate_right(1);
        let [now, above, higher] = &mut rows;
        bits.unpack(y, &mut now[SIDE..SIDE + width]);
        if repeat {
            let same = now == above;
            coder.bit(&mut contexts[SAME], same != same_before);
            same_before = same;
            if same {
                continue;
            }
        }
        let bit = |row: &[u8], x: usize| usize::from(row[x]);
        let mut a = bit(higher, SIDE) << 1 | bit(higher, SIDE + 1);
        let mut b = bit(above, SIDE) << 2 | bit(above, SIDE + 1) << 1 | bit(above, SIDE + 2);
        let mut c = 0;
        for x in SIDE..SIDE + width {
            a = (a << 1 | bit(higher, x + 2)) & 0x1F;
            b = (b << 1 | bit(above, x + 3)) & 0x7F;
            let mut context = a << 11 | b << 4 | c;
            if let Some(back) = back {
                context = context & !0x10 | bit(now, x - back) << 4;
            }
            let pixel = bit(now, x);
            coder.bit(&mut contexts[context], pixel == 1);
            c = (c << 1 | pixel) & 0xF;
        }
    }
}

// ---- shapes that come back: a symbol dictionary (6.5) and a text region (6.4)

/// Black pixels that hang together, by sides or corners.
struct Shape {
    left: u32,
    bottom: u32,
    bits: Bits,
    /// Its runs, by their numbers.
    runs: Vec<u32>,
}

struct Run {
    y: u32,
    from: u32,
    to: u32,
}

fn with_symbols(page: &Bits) -> Option<Vec<u8>> {
    let (runs, shapes) = shapes(page)?;
    let mut places: HashMap<&Bits, Vec<usize>> = HashMap::new();
    for (i, shape) in shapes.iter().enumerate() {
        places.entry(&shape.bits).or_default().push(i);
    }
    // A run costs some 3 bits in a generic region, and a place in a text region some 16.
    let pays = |places: &Vec<usize>| {
        (places.len() - 1) * shapes[places[0]].runs.len() * 3 > places.len() * 16
    };
    let mut symbols: Vec<(&Bits, Vec<usize>)> = places.into_iter().filter(|p| pays(&p.1)).collect();
    if symbols.len() < 2 {
        return None;
    }
    // In classes of one height, then by width; the first place makes the order the same every time.
    symbols.sort_unstable_by_key(|(bits, places)| (bits.height, bits.width, places[0]));

    let mut out = start(page);
    let shown: Vec<&Bits> = symbols.iter().map(|s| s.0).collect();
    segment(&mut out, 1, 0, None, &dictionary(&shown));

    let mut placed: Vec<Placed> = Vec::new();
    let mut rest = page.clone();
    for (id, (bits, places)) in symbols.iter().enumerate() {
        for shape in places.iter().map(|&i| &shapes[i]) {
            placed.push(Placed {
                left: shape.left,
                bottom: shape.bottom,
                width: bits.width,
                id: id as u32,
            });
            for run in shape.runs.iter().map(|&r| &runs[r as usize]) {
                rest.clear(run.y, run.from, run.to);
            }
        }
    }
    let text = (0..4)
        .map(|strips| text(page, &mut placed, symbols.len() as u32, strips))
        .min_by_key(Vec::len)?;
    segment(&mut out, 2, 6, Some(1), &text);
    if rest.rows.iter().any(|&b| b != 0) {
        region(&mut out, 3, &rest);
    }
    Some(out)
}

/// Every run of black, and the shapes they make, but the large ones and specks. None if there are too many to look at.
fn shapes(page: &Bits) -> Option<(Vec<Run>, Vec<Shape>)> {
    let mut runs: Vec<Run> = Vec::new();
    // Each run's set, by a run in it that came earlier; the first of a set is its own.
    let mut parent: Vec<u32> = Vec::new();
    fn root(parent: &mut [u32], mut i: u32) -> u32 {
        while parent[i as usize] != i {
            parent[i as usize] = parent[parent[i as usize] as usize];
            i = parent[i as usize];
        }
        i
    }
    let mut above = 0;
    for y in 0..page.height {
        let first = runs.len();
        page.runs(y, |from, to| runs.push(Run { y, from, to }));
        if runs.len() > MOST_RUNS {
            return None;
        }
        parent.extend(first as u32..runs.len() as u32);
        let mut up = above;
        for i in first..runs.len() {
            // Touching at a corner counts.
            while up < first && runs[up].to < runs[i].from {
                up += 1;
            }
            let mut over = up;
            while over < first && runs[over].from <= runs[i].to {
                let (a, b) = (root(&mut parent, over as u32), root(&mut parent, i as u32));
                parent[a.max(b) as usize] = a.min(b);
                over += 1;
            }
        }
        above = first;
    }

    // How many runs each set has, by its first; then the set's number.
    let mut sets = vec![0u32; runs.len()];
    for i in 0..runs.len() {
        parent[i] = root(&mut parent, i as u32);
        sets[parent[i] as usize] += 1;
    }
    const NONE: u32 = u32::MAX;
    let mut members: Vec<Vec<u32>> = Vec::new();
    for (i, &root) in parent.iter().enumerate() {
        if root as usize == i {
            let count = sets[i];
            sets[i] = NONE;
            if count >= LEAST {
                sets[i] = members.len() as u32;
                members.push(Vec::with_capacity(count as usize));
            }
        }
        if sets[root as usize] != NONE {
            members[sets[root as usize] as usize].push(i as u32);
        }
    }
    drop((parent, sets));
    let shapes = members.into_iter().filter_map(|members| {
        let of = || members.iter().map(|&i| &runs[i as usize]);
        let (left, right) = (of().map(|r| r.from).min()?, of().map(|r| r.to).max()?);
        // Runs are in the order of their rows.
        let (top, bottom) = (of().next()?.y, of().next_back()?.y);
        let (width, height) = (right - left, bottom - top + 1);
        if width.max(height) > LARGEST {
            return None;
        }
        let mut bits = Bits::white(width, height);
        of().for_each(|r| bits.blacken(r.y - top, r.from - left, r.to - left));
        Some(Shape {
            left,
            bottom,
            bits,
            runs: members,
        })
    });
    let shapes = shapes.collect();
    Some((runs, shapes))
}

/// The data of a symbol dictionary segment (7.4.2) that makes `symbols`, sorted by height.
fn dictionary(symbols: &[&Bits]) -> Vec<u8> {
    // Arithmetic coding, no refinement, template 0.
    let mut data = vec![0, 0];
    data.extend(adaptive(NEAR));
    let count = symbols.len() as u32;
    data.extend(count.to_be_bytes());
    data.extend(count.to_be_bytes());
    let mut coder = Coder::new();
    let mut pixels = vec![0; 1 << 16];
    let (mut heights, mut widths, mut exported) =
        (Integers::new(), Integers::new(), Integers::new());
    let mut height = 0;
    for class in symbols.chunk_by(|a, b| a.height == b.height) {
        heights.code(&mut coder, Some(class[0].height as i32 - height));
        height = class[0].height as i32;
        let mut width = 0;
        for symbol in class {
            widths.code(&mut coder, Some(symbol.width as i32 - width));
            width = symbol.width as i32;
            generic(&mut coder, &mut pixels, symbol, NEAR, false);
        }
        widths.code(&mut coder, None);
    }
    // None kept back, then all given out.
    exported.code(&mut coder, Some(0));
    exported.code(&mut coder, Some(count as i32));
    data.extend(coder.finish());
    data
}

/// A symbol on the page, by its bottom left corner.
struct Placed {
    left: u32,
    bottom: u32,
    width: u32,
    id: u32,
}

/// The data of a text region segment (7.4.3) over the whole page, in strips of 2 to the power of `strips` rows.
fn text(page: &Bits, placed: &mut [Placed], symbols: u32, strips: u32) -> Vec<u8> {
    placed.sort_unstable_by_key(|p| (p.bottom >> strips, p.left, p.bottom, p.id));
    let mut data = whole(page);
    // Arithmetic coding, no refinement, placed by the bottom left corner, black added to black.
    data.extend(((strips as u16) << 2).to_be_bytes());
    data.extend((placed.len() as u32).to_be_bytes());

    let mut coder = Coder::new();
    let [mut down, mut firsts, mut across, mut within] = [(); 4].map(|()| Integers::new());
    let bits = u32::BITS - (symbols - 1).leading_zeros();
    let mut ids = vec![0u8; 1 << (bits + 1)];
    down.code(&mut coder, Some(0));
    let (mut strip, mut first) = (0, 0);
    for row in placed.chunk_by(|a, b| a.bottom >> strips == b.bottom >> strips) {
        down.code(&mut coder, Some((row[0].bottom >> strips) as i32 - strip));
        strip = (row[0].bottom >> strips) as i32;
        // The right edge of the one before.
        let mut at = None;
        for p in row {
            let left = p.left as i32;
            match at {
                None => {
                    firsts.code(&mut coder, Some(left - first));
                    first = left;
                }
                Some(at) => across.code(&mut coder, Some(left - at)),
            }
            if strips > 0 {
                within.code(&mut coder, Some((p.bottom & ((1 << strips) - 1)) as i32));
            }
            // Which symbol (A.3).
            let mut before = 1;
            for k in (0..bits).rev() {
                let bit = p.id >> k & 1;
                coder.bit(&mut ids[before], bit == 1);
                before = before << 1 | bit as usize;
            }
            at = Some(left + p.width as i32 - 1);
        }
        across.code(&mut coder, None);
    }
    data.extend(coder.finish());
    data
}

/// The arithmetic integer coder (annex A.2), with the contexts of one kind of number.
struct Integers(Vec<u8>);

impl Integers {
    fn new() -> Integers {
        Integers(vec![0; 512])
    }

    /// Code a number, or None for what lies out of band: the end of a row.
    fn code(&mut self, coder: &mut Coder, number: Option<i32>) {
        let mut before = 1usize;
        let mut bit = |bit: bool| {
            coder.bit(&mut self.0[before], bit);
            before = match before < 256 {
                true => before << 1 | usize::from(bit),
                false => (before << 1 | usize::from(bit)) & 511 | 256,
            };
        };
        // Out of band is minus nought.
        bit(number.is_none_or(|n| n < 0));
        let size = number.map_or(0, i32::unsigned_abs);
        let ranges = [(0, 2), (4, 4), (20, 6), (84, 8), (340, 12), (4436, 32)];
        let range = ranges.iter().rposition(|r| r.0 <= size).unwrap_or(0);
        (0..range).for_each(|_| bit(true));
        if range < ranges.len() - 1 {
            bit(false);
        }
        let (from, bits) = ranges[range];
        for k in (0..bits).rev() {
            bit((size - from) >> k & 1 == 1);
        }
    }
}

// ---- the arithmetic encoder (annex E)

/// For each state: how likely the less likely bit is, the next state after the likelier bit and after the other, and
/// whether the two then change places (table E.1).
const STATES: [(u32, u8, u8, bool); 47] = [
    (0x5601, 1, 1, true),
    (0x3401, 2, 6, false),
    (0x1801, 3, 9, false),
    (0x0AC1, 4, 12, false),
    (0x0521, 5, 29, false),
    (0x0221, 38, 33, false),
    (0x5601, 7, 6, true),
    (0x5401, 8, 14, false),
    (0x4801, 9, 14, false),
    (0x3801, 10, 14, false),
    (0x3001, 11, 17, false),
    (0x2401, 12, 18, false),
    (0x1C01, 13, 20, false),
    (0x1601, 29, 21, false),
    (0x5601, 15, 14, true),
    (0x5401, 16, 14, false),
    (0x5101, 17, 15, false),
    (0x4801, 18, 16, false),
    (0x3801, 19, 17, false),
    (0x3401, 20, 18, false),
    (0x3001, 21, 19, false),
    (0x2801, 22, 19, false),
    (0x2401, 23, 20, false),
    (0x2201, 24, 21, false),
    (0x1C01, 25, 22, false),
    (0x1801, 26, 23, false),
    (0x1601, 27, 24, false),
    (0x1401, 28, 25, false),
    (0x1201, 29, 26, false),
    (0x1101, 30, 27, false),
    (0x0AC1, 31, 28, false),
    (0x09C1, 32, 29, false),
    (0x08A1, 33, 30, false),
    (0x0521, 34, 31, false),
    (0x0441, 35, 32, false),
    (0x02A1, 36, 33, false),
    (0x0221, 37, 34, false),
    (0x0141, 38, 35, false),
    (0x0111, 39, 36, false),
    (0x0085, 40, 37, false),
    (0x0049, 41, 38, false),
    (0x0025, 42, 39, false),
    (0x0015, 43, 40, false),
    (0x0009, 44, 41, false),
    (0x0005, 45, 42, false),
    (0x0001, 45, 43, false),
    (0x5601, 46, 46, false),
];

/// The registers of figure E.3, under the standard's names. A context is a byte: its state, and its likelier bit in
/// the lowest place.
struct Coder {
    a: u32,
    c: u32,
    ct: u32,
    /// What is written, after a byte that isn't part of it.
    out: Vec<u8>,
}

impl Coder {
    fn new() -> Coder {
        Coder {
            a: 0x8000,
            c: 0,
            ct: 12,
            out: vec![0],
        }
    }

    #[inline]
    fn bit(&mut self, context: &mut u8, bit: bool) {
        let likelier = *context & 1;
        let (qe, after_likelier, after_other, change) = STATES[usize::from(*context >> 1)];
        self.a -= qe;
        if u8::from(bit) == likelier {
            if self.a & 0x8000 != 0 {
                self.c += qe;
                return;
            }
            if self.a < qe {
                self.a = qe;
            } else {
                self.c += qe;
            }
            *context = after_likelier << 1 | likelier;
        } else {
            if self.a < qe {
                self.c += qe;
            } else {
                self.a = qe;
            }
            *context = after_other << 1 | (likelier ^ u8::from(change));
        }
        while self.a & 0x8000 == 0 {
            self.a <<= 1;
            self.c <<= 1;
            self.ct -= 1;
            if self.ct == 0 {
                self.byte();
            }
        }
    }

    /// BYTEOUT (figure E.9): a carry goes into the last byte, and after 0xFF only seven bits follow.
    fn byte(&mut self) {
        let last = self.out.last_mut().expect("there from the start");
        if *last != 0xFF && self.c >= 0x800_0000 {
            *last += 1;
            self.c &= 0x7FF_FFFF;
        }
        let bits = if *last == 0xFF { 7 } else { 8 };
        self.out.push((self.c >> (27 - bits)) as u8);
        self.c &= (1 << (27 - bits)) - 1;
        self.ct = bits;
    }

    /// FLUSH (figure E.11).
    fn finish(mut self) -> Vec<u8> {
        let most = self.c + self.a;
        self.c |= 0xFFFF;
        if self.c >= most {
            self.c -= 0x8000;
        }
        for _ in 0..2 {
            self.c <<= self.ct;
            self.byte();
        }
        if self.out.last() != Some(&0xFF) {
            self.out.push(0xFF);
        }
        self.out.push(0xAC);
        self.out.remove(0);
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test sequence of annex H.2, and what the standard says comes out.
    #[test]
    fn the_arithmetic_encoder_gives_the_standards_own_bytes() {
        let data = [
            0x00, 0x02, 0x00, 0x51, 0x00, 0x00, 0x00, 0xC0, 0x03, 0x52, 0x87, 0x2A, 0xAA, 0xAA,
            0xAA, 0xAA, 0x82, 0xC0, 0x20, 0x00, 0xFC, 0xD7, 0x9E, 0xF6, 0xBF, 0x7F, 0xED, 0x90,
            0x4F, 0x46, 0xA3, 0xBFu8,
        ];
        let mut coder = Coder::new();
        let mut context = 0;
        for bit in data
            .iter()
            .flat_map(|b| (0..8).rev().map(move |k| b >> k & 1))
        {
            coder.bit(&mut context, bit == 1);
        }
        let coded = [
            0x84, 0xC7, 0x3B, 0xFC, 0xE1, 0xA1, 0x43, 0x04, 0x02, 0x20, 0x00, 0x00, 0x41, 0x0D,
            0xBB, 0x86, 0xF4, 0x31, 0x7F, 0xFF, 0x88, 0xFF, 0x37, 0x47, 0x1A, 0xDB, 0x6A, 0xDF,
            0xFF, 0xAC,
        ];
        assert_eq!(coder.finish(), coded);
    }

    /// A white region codes to a few bytes however large it is, and a file can have any number of them.
    #[test]
    fn a_page_of_endless_work_is_given_up() {
        let white = Bits::white(8000, 8000);
        let mut data = whole(&white);
        data.push(0);
        data.extend(adaptive(NEAR));
        let mut coder = Coder::new();
        generic(&mut coder, &mut vec![0; 1 << 16], &white, NEAR, false);
        data.extend(coder.finish());
        let regions = |count| {
            let mut page = start(&Bits::white(100, 100));
            (1..=count).for_each(|n| segment(&mut page, n, 38, None, &data));
            assert!(page.len() < 1000 * count as usize);
            super::super::bits::read_jbig2(&page, None, 100, 100)
        };
        assert_eq!(regions(1), Ok(Bits::white(100, 100).turned()));
        assert_eq!(regions(250), Err(super::super::bits::HUNGRY));
    }
}
