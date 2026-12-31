//! One picture of one bit to the pixel, such as a black and white scan: the smallest way to store exactly the same bits.
//!
//! The bits are taken as the filters give them, before a `Decode` array, a colour table or a stencil's paint make
//! colours of them. So none of those have to change, nor be understood.
use super::graph::New;
use super::{Filter, deflate, filters, jbig2, picture};
use fax::{Color, VecWriter, encoder::Encoder};
use hayro::hayro_syntax::object::stream::ImageDecodeParams;
use hayro::hayro_syntax::object::{Array, Dict, Object, ObjectIdentifier as Id, Stream};
use hayro_ccitt::EncodingMode;

/// The most pixels: 128 MiB of bits.
const MOST: u64 = 1 << 30;
/// The widest the fax encoder counts to.
const WIDEST_FAX: u32 = i16::MAX as u32;

/// Rows of bits from the top, each filled up with noughts to a whole byte.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Bits {
    pub width: u32,
    pub height: u32,
    pub rows: Vec<u8>,
}

impl Bits {
    pub fn white(width: u32, height: u32) -> Bits {
        let rows = vec![0; width.div_ceil(8) as usize * height as usize];
        Bits {
            width,
            height,
            rows,
        }
    }

    /// `rows` with whatever fills them up made nought. There have to be as many bytes as that takes.
    fn new(width: u32, height: u32, rows: Vec<u8>) -> Option<Bits> {
        let mut bits = Bits {
            width,
            height,
            rows,
        };
        if bits.rows.len() != bits.stride() * height as usize {
            return None;
        }
        bits.trim();
        Some(bits)
    }

    fn stride(&self) -> usize {
        self.width.div_ceil(8) as usize
    }

    fn trim(&mut self) {
        let (stride, kept) = (self.stride(), 0xFF << ((8 - self.width % 8) % 8));
        for row in self.rows.chunks_exact_mut(stride) {
            row[stride - 1] &= kept;
        }
    }

    /// Each bit the other way round.
    fn turned(&self) -> Bits {
        let mut turned = self.clone();
        turned.rows.iter_mut().for_each(|b| *b = !*b);
        turned.trim();
        turned
    }

    fn row(&self, y: u32) -> &[u8] {
        let start = y as usize * self.stride();
        &self.rows[start..start + self.stride()]
    }

    /// A row as a byte to each pixel.
    pub fn unpack(&self, y: u32, into: &mut [u8]) {
        for (pixels, byte) in into.chunks_mut(8).zip(self.row(y)) {
            for (k, pixel) in pixels.iter_mut().enumerate() {
                *pixel = byte >> (7 - k) & 1;
            }
        }
    }

    /// Calls `f` with where each run of ones in a row begins and where it has ended.
    pub fn runs(&self, y: u32, mut f: impl FnMut(u32, u32)) {
        let mut from = None;
        for (i, &byte) in self.row(y).iter().enumerate() {
            if byte == if from.is_some() { 0xFF } else { 0 } {
                continue;
            }
            for k in 0..8 {
                let at = i as u32 * 8 + k;
                match (from, byte >> (7 - k) & 1) {
                    (None, 1) => from = Some(at),
                    (Some(start), 0) => {
                        f(start, at);
                        from = None;
                    }
                    _ => {}
                }
            }
        }
        if let Some(start) = from {
            f(start, self.width);
        }
    }

    pub fn blacken(&mut self, y: u32, from: u32, to: u32) {
        self.each(y, from, to, |byte, mask| *byte |= mask);
    }

    pub fn clear(&mut self, y: u32, from: u32, to: u32) {
        self.each(y, from, to, |byte, mask| *byte &= !mask);
    }

    /// Calls `f` with each byte that pixels `from` to `to` of a row are in, and which of its bits they are.
    fn each(&mut self, y: u32, from: u32, to: u32, f: impl Fn(&mut u8, u8)) {
        let start = y as usize * self.stride();
        for i in from / 8..to.div_ceil(8) {
            let (left, right) = (from.max(i * 8) % 8, to.min(i * 8 + 8) - i * 8);
            let mask = (0xFFu32 >> left & 0xFF00 >> right) as u8;
            f(&mut self.rows[start + i as usize], mask);
        }
    }
}

/// Whether a stream is a picture with one bit to a number: a stencil, one that says so, or a fax that needn't.
pub(super) fn is(stream: &Stream<'_>) -> bool {
    let dict = stream.dict();
    let has = |kinds: [Filter; 2]| {
        let filters = filters(stream).unwrap_or_default();
        filters.iter().any(|f| kinds.contains(f))
    };
    picture::is(dict)
        && (dict.get::<bool>("ImageMask") == Some(true)
            || match dict.get::<u8>("BitsPerComponent") {
                // Those have bits of their own, whatever is said here.
                Some(1) => !has([Filter::Jpeg, Filter::Jpeg2000]),
                None => has([Filter::Fax, Filter::Jbig2]),
                _ => false,
            })
}

/// The bits as the file holds them, or why they are left alone.
pub(super) fn read(stream: &Stream<'_>) -> Result<Bits, &'static str> {
    let dict = stream.dict();
    let filters = filters(stream).ok_or("an unknown filter")?;
    if filters
        .iter()
        .any(|f| matches!(f, Filter::Jpeg | Filter::Jpeg2000))
        || dict.get::<bool>("ImageMask") != Some(true) && !one_channel(dict)
    {
        return Err("1-bit colours");
    }
    let side = |key: &str| dict.get::<u32>(key).filter(|&n| n > 0);
    let (width, height) = side("Width").zip(side("Height")).ok_or(picture::MISFIT)?;
    if u64::from(width) * u64::from(height) > MOST {
        return Err("over 1,000 megapixels");
    }
    // A fax says again how wide it is, and room is made for that before anything is read.
    if filters.contains(&Filter::Fax) && columns(dict) != width {
        return Err(picture::MISFIT);
    }
    let read = stream
        .decoded_image(&ImageDecodeParams {
            // Which has hayro give the bits as they are.
            is_indexed: true,
            bpc: Some(1),
            num_components: Some(1),
            width,
            height,
            ..Default::default()
        })
        .map_err(|_| "damaged")?;
    if read
        .image_data
        .is_some_and(|d| (d.width, d.height) != (width, height))
    {
        return Err(picture::MISFIT);
    }
    let mut data = read.data.into_owned();
    let size = width.div_ceil(8) as usize * height as usize;
    // Some writers leave a line end after the pixels.
    if data.len() > size && data.len() <= size + 2 {
        data.truncate(size);
    }
    Bits::new(width, height, data).ok_or(picture::MISFIT)
}

/// Whether the colour space takes one number to a pixel.
fn one_channel(dict: &Dict<'_>) -> bool {
    match dict.get::<Object<'_>>("ColorSpace") {
        Some(space) => matches!(
            picture::channels(&space),
            Ok(1) | Err(picture::INDEXED | picture::SPOT)
        ),
        None => false,
    }
}

/// How many pixels wide the fax in a stream says it is.
fn columns(dict: &Dict<'_>) -> u32 {
    let one = dict.get::<Dict<'_>>("DecodeParms");
    let last = || {
        let all = dict.get::<Array<'_>>("DecodeParms")?;
        all.iter::<Object<'_>>().last()?.into_dict()
    };
    let parameters = one.or_else(last);
    parameters
        .and_then(|p| p.get::<u32>("Columns"))
        .unwrap_or(1728)
}

/// The smallest of Deflate, CCITT Group 4 and JBIG2 for these bits. Each is read back first, by a reader that shares
/// nothing with what wrote it, and is dropped unless every bit is the same.
pub(super) fn make(bits: &Bits) -> Option<New> {
    let ones: u64 = bits.rows.iter().map(|b| u64::from(b.count_ones())).sum();
    let turned = bits.turned();
    // Both codings are made for black on white, so what there is less of is black in a fax. JBIG2 in a PDF has no such
    // choice: black is nought.
    let (fax, black_is) = match ones * 2 < u64::from(bits.width) * u64::from(bits.height) {
        true => (bits, "true"),
        false => (&turned, "false"),
    };
    let new = |with: String, data| New {
        data,
        without: &["Filter", "DecodeParms"],
        with,
    };
    let mut ways = vec![
        (
            Way::Plain,
            new("/Filter/FlateDecode".into(), deflate(&bits.rows)),
        ),
        (
            Way::Jbig2,
            new("/Filter/JBIG2Decode".into(), jbig2::encode(&turned)),
        ),
    ];
    if bits.width <= WIDEST_FAX {
        let (w, h) = (bits.width, bits.height);
        let with = format!(
            "/Filter/CCITTFaxDecode/DecodeParms<</K -1/Columns {w}/Rows {h}/BlackIs1 {black_is}>>"
        );
        ways.push((Way::Fax, new(with, group_4(fax))));
    }
    ways.sort_by_key(|(_, new)| cost(new));
    let same = |(way, new): &(Way, New)| match way {
        Way::Plain => true,
        Way::Fax => read_group_4(&new.data, fax.width, fax.height).as_ref() == Some(fax),
        Way::Jbig2 => read_jbig2(&new.data).as_ref() == Some(&turned),
    };
    ways.into_iter().find(same).map(|way| way.1)
}

enum Way {
    Plain,
    Fax,
    Jbig2,
}

/// The bytes a new picture takes, over what any filter's name does.
pub(super) fn cost(new: &New) -> usize {
    new.data.len() + new.with.len().saturating_sub("/Filter/FlateDecode".len())
}

/// CCITT Group 4 (ITU-T T.6), ones as black.
fn group_4(bits: &Bits) -> Vec<u8> {
    let mut encoder = Encoder::new(VecWriter::new());
    let mut row = vec![0; bits.width as usize];
    for y in 0..bits.height {
        bits.unpack(y, &mut row);
        let colours = row.iter().map(|&p| match p {
            0 => Color::White,
            _ => Color::Black,
        });
        let Ok(()) = encoder.encode_line(colours, bits.width);
    }
    let Ok(writer) = encoder.finish();
    writer.finish()
}

fn read_group_4(data: &[u8], width: u32, height: u32) -> Option<Bits> {
    struct Rows(Bits, u32);
    impl hayro_ccitt::Decoder for Rows {
        fn push_row(&mut self, changes: &[u32]) {
            if self.1 < self.0.height {
                for run in changes.chunks(2) {
                    let end = run.get(1).copied().unwrap_or(self.0.width);
                    self.0.blacken(self.1, run[0], end);
                }
            }
            self.1 += 1;
        }
    }
    let mut rows = Rows(Bits::white(width, height), 0);
    let settings = hayro_ccitt::DecodeSettings {
        columns: width,
        rows: height,
        end_of_block: true,
        end_of_line: false,
        rows_are_byte_aligned: false,
        encoding: EncodingMode::Group4,
        strict: true,
        cancel: None,
    };
    hayro_ccitt::decode(data, &mut rows, &settings).ok()?;
    (rows.1 == height).then_some(rows.0)
}

fn read_jbig2(data: &[u8]) -> Option<Bits> {
    let settings = hayro_jbig2::DecodeSettings {
        strict: true,
        ..Default::default()
    };
    let page = hayro_jbig2::Page::new_embedded(data, None, &settings).ok()?;
    let page = page.decode().ok()?;
    let stride = page.width().div_ceil(8) as usize;
    let rows = page.rows().flat_map(|row| {
        let bytes = row.iter().flat_map(|word| word.to_be_bytes());
        bytes.take(stride)
    });
    Bits::new(page.width(), page.height(), rows.collect())
}

/// The stream of shapes a JBIG2 picture shares with others, if it has one.
pub(super) fn shared(stream: &Stream<'_>) -> Option<Id> {
    let dict = stream.dict();
    let from = |p: Dict<'_>| Some(p.get_ref("JBIG2Globals")?.into());
    if let Some(one) = dict.get::<Dict<'_>>("DecodeParms") {
        return from(one);
    }
    let all = dict.get::<Array<'_>>("DecodeParms")?;
    all.iter::<Object<'_>>()
        .filter_map(|p| p.into_dict())
        .find_map(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(rows: &[&str]) -> Bits {
        let mut bits = Bits::white(rows[0].len() as u32, rows.len() as u32);
        for (y, row) in (0..).zip(rows) {
            for (x, _) in (0..).zip(row.chars()).filter(|(_, c)| *c == '#') {
                bits.blacken(y, x, x + 1);
            }
        }
        bits
    }

    /// Pixels that are black by chance, `share` of 256 of them.
    fn chance(width: u32, height: u32, share: u32) -> Bits {
        let mut bits = Bits::white(width, height);
        let mut n = width * 31 + height;
        for y in 0..height {
            for x in 0..width {
                n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if n >> 24 < share {
                    bits.blacken(y, x, x + 1);
                }
            }
        }
        bits
    }

    fn comes_back(bits: &Bits) {
        let jbig2 = jbig2::encode(bits);
        assert_eq!(read_jbig2(&jbig2).as_ref(), Some(bits));
        let fax = group_4(bits);
        let read = read_group_4(&fax, bits.width, bits.height);
        assert_eq!(read.as_ref(), Some(bits));
    }

    /// Worked out by hand from the tables of T.6 and T.4.
    #[test]
    fn a_fax_is_written_as_the_standard_says() {
        // White like the row above, 1, then twice the end of a line, 000000000001.
        assert_eq!(group_4(&bits(&["........"])), [0x80, 0x08, 0x00, 0x80]);
        // Across, 001: three white, 1000, two black, 11. White to the end like the row above, 1. Then the end.
        let end = [0x31, 0xC0, 0x04, 0x00, 0x40];
        assert_eq!(group_4(&bits(&["...##..."])), end);
    }

    #[test]
    fn runs_begin_and_end_where_they_do() {
        let row = bits(&["#..####.########.#########..#"]);
        let mut runs = Vec::new();
        row.runs(0, |from, to| runs.push((from, to)));
        assert_eq!(runs, [(0, 1), (3, 7), (8, 16), (17, 26), (28, 29)]);
        let mut again = Bits::white(row.width, 1);
        runs.iter().for_each(|r| again.blacken(0, r.0, r.1));
        assert_eq!(again, row);
        again.clear(0, 3, 26);
        assert_eq!(again, bits(&["#...........................#"]));
        assert_eq!(row.turned().turned(), row);
    }

    #[test]
    fn every_width_comes_back() {
        for width in (1..=70).chain([127, 128, 129, 1000]) {
            for height in [1, 2, 9] {
                for share in [0, 20, 128, 250, 256] {
                    comes_back(&chance(width, height, share));
                }
            }
        }
        comes_back(&chance(1, 3000, 128));
        comes_back(&chance(30_000, 2, 128));
    }

    #[test]
    fn a_picture_too_wide_for_a_fax_is_still_coded() {
        let wide = chance(70_000, 3, 3);
        let made = make(&wide).unwrap();
        assert!(!made.with.contains("CCITT"), "{}", made.with);
    }

    /// Shapes that come back are drawn once, and one that differs in a single pixel is not taken for them.
    #[test]
    fn like_shapes_share_only_when_they_are_the_same() {
        let letters = [
            [
                "######..", "##...##.", "##...##.", "######..", "##...##.", "##...###", "######..",
            ],
            [
                ".#####..", "##...##.", "##......", "##......", "##......", "##...##.", ".#####..",
            ],
            // The first with a pixel more.
            [
                "######..", "##...##.", "##.#.##.", "######..", "##...##.", "##...###", "######..",
            ],
        ];
        let mut page = Bits::white(700, 500);
        let mut n = 0;
        for top in (3..480).step_by(13) {
            for left in (5..680).step_by(11) {
                let letter = &letters[(n * n + n / 7) % 3];
                for (y, row) in (top + n as u32 % 2..).zip(letter) {
                    for (x, _) in (left..).zip(row.chars()).filter(|(_, c)| *c == '#') {
                        page.blacken(y, x, x + 1);
                    }
                }
                n += 1;
            }
        }
        comes_back(&page);
        let coded = jbig2::encode(&page);
        // After the page information (11 bytes of header and 19 of data), a symbol dictionary with all three.
        assert_eq!((coded[4], coded[30 + 4]), (48, 0));
        assert_eq!(coded[30 + 11 + 10..][..4], [0, 0, 0, 3]);
        // Something else on the page, and something too large to look for again.
        for y in 0..500 {
            page.blacken(y, 690, 691 + y % 3);
        }
        page.blacken(495, 3, 77);
        comes_back(&page);
    }

    #[test]
    fn damaged_bits_are_not_read() {
        let page = chance(99, 40, 60);
        let (fax, jbig2) = (group_4(&page), jbig2::encode(&page));
        for end in 0..fax.len() - 4 {
            assert_ne!(read_group_4(&fax[..end], 99, 40).as_ref(), Some(&page));
        }
        for end in 0..jbig2.len() - 2 {
            assert_ne!(read_jbig2(&jbig2[..end]).as_ref(), Some(&page));
        }
        assert_eq!(read_group_4(&fax, 98, 40).filter(|b| *b == page), None);
    }
}
