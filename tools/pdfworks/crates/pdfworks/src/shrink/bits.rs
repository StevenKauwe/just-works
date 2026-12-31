//! One picture of one bit to the pixel, such as a black and white scan: the smallest way to store exactly the same bits.
//!
//! The bits are taken as the filters give them, before a `Decode` array, a colour table or a stencil's paint make
//! colours of them. So none of those have to change, nor be understood.
use super::graph::New;
use super::{Filter, deflate, filters, jbig2, picture};
use hayro::hayro_syntax::object::stream::ImageDecodeParams;
use hayro::hayro_syntax::object::{Array, Dict, Object, ObjectIdentifier as Id, Stream};
use hayro_ccitt::EncodingMode;
use std::sync::atomic::{AtomicU64, Ordering};

/// The most pixels: 256 MiB of bits, as much as any stream may unpack to.
const MOST: u64 = 1 << 31;

/// Why a JBIG2 picture isn't read that asks for more memory or work than one of its size has a use for.
pub(super) const HUNGRY: &str = "far more in it than its size needs";
/// What reading a JBIG2 picture may take: this many bytes for its shapes, and as many for those it shares, beside a few
/// times the page's own...
const ROOM: usize = 16 << 20;
const PAGES: usize = 4;
/// ... and the work of decoding this many pixels, beside a few times the page's own.
const WORK: u64 = 1 << 27;
const TIMES: u64 = 16;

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
    pub fn turned(&self) -> Bits {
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
        return Err("over 2,000 megapixels");
    }
    // These are read strictly: what a damaged one shows is up to each reader, and must stay so.
    if let [coded @ (Filter::Fax | Filter::Jbig2)] = filters[..] {
        let data = stream.raw_data();
        let read = match coded {
            Filter::Fax if columns(stream) != Some(width) => return Err(picture::MISFIT),
            Filter::Fax => read_fax(&data, width, height, &Fax::of(dict)),
            _ => {
                let shapes = shared(stream).map(|_| shapes(dict).ok_or("damaged"));
                return read_jbig2(&data, shapes.transpose()?.as_deref(), width, height);
            }
        };
        return read.ok_or("damaged");
    }
    if filters
        .iter()
        .any(|f| matches!(f, Filter::Fax | Filter::Jbig2))
    {
        return Err("1-bit in several filters");
    }
    let read = stream
        .decoded_image(&ImageDecodeParams {
            bpc: Some(1),
            num_components: Some(1),
            width,
            height,
            ..Default::default()
        })
        .map_err(|_| "damaged")?;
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

/// How many pixels wide a fax says it is, if the stream is one.
pub(super) fn columns(stream: &Stream<'_>) -> Option<u32> {
    if !filters(stream)?.contains(&Filter::Fax) {
        return None;
    }
    let columns = parameters(stream.dict()).find_map(|p| p.get::<u32>("Columns"));
    Some(columns.unwrap_or(1728))
}

/// What the filters of a stream are told, for those that are told something.
fn parameters<'a>(dict: &Dict<'a>) -> impl Iterator<Item = Dict<'a>> {
    let one = dict.get::<Dict<'_>>("DecodeParms");
    let all = dict.get::<Array<'_>>("DecodeParms");
    let all = all.map(|all| {
        all.iter::<Object<'_>>()
            .filter_map(Object::into_dict)
            .collect::<Vec<_>>()
    });
    one.into_iter().chain(all.unwrap_or_default())
}

/// The smaller of Deflate and JBIG2 for these bits. JBIG2 is read back first, by a reader that shares nothing with what
/// wrote it, and is dropped unless every bit is the same.
///
/// Not CCITT Group 4: with what a PDF has to say beside it, it gains no more than some 20 bytes on a few small pictures,
/// and is larger than JBIG2 on every page.
pub(super) fn make(bits: &Bits) -> New {
    let new = |with: &str, data| New {
        data,
        without: &["Filter", "DecodeParms"],
        with: with.into(),
    };
    let plain = new("/Filter/FlateDecode", deflate(&bits.rows));
    let jbig2 = new("/Filter/JBIG2Decode", jbig2::encode(&bits.turned()));
    let smaller = jbig2.data.len() < plain.data.len();
    match smaller && read_jbig2(&jbig2.data, None, bits.width, bits.height).as_ref() == Ok(bits) {
        true => jbig2,
        false => plain,
    }
}

/// What a fax's reader has to be told, by the names PDF has for it.
struct Fax {
    k: i32,
    end_of_line: bool,
    encoded_byte_align: bool,
    end_of_block: bool,
    black_is_1: bool,
}

impl Fax {
    fn of(dict: &Dict<'_>) -> Fax {
        let told = parameters(dict).next().unwrap_or_default();
        let is = |key: &str, unsaid| told.get::<bool>(key).unwrap_or(unsaid);
        Fax {
            k: told.get("K").unwrap_or(0),
            end_of_line: is("EndOfLine", false),
            encoded_byte_align: is("EncodedByteAlign", false),
            end_of_block: is("EndOfBlock", true),
            black_is_1: is("BlackIs1", false),
        }
    }
}

/// The bits of a fax, if every row of it is there and sound.
fn read_fax(data: &[u8], width: u32, height: u32, how: &Fax) -> Option<Bits> {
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
    let settings = hayro_ccitt::DecodeSettings {
        columns: width,
        rows: height,
        end_of_block: how.end_of_block,
        end_of_line: how.end_of_line,
        rows_are_byte_aligned: how.encoded_byte_align,
        encoding: match how.k {
            ..0 => EncodingMode::Group4,
            0 => EncodingMode::Group3_1D,
            1.. => EncodingMode::Group3_2D,
        },
        strict: true,
        cancel: None,
    };
    let mut rows = Rows(Bits::white(width, height), 0);
    hayro_ccitt::decode(data, &mut rows, &settings).ok()?;
    let Rows(black, read) = rows;
    match read == height {
        true if how.black_is_1 => Some(black),
        true => Some(black.turned()),
        false => None,
    }
}

/// The bits of a JBIG2 picture as PDF has them, black as nought, if all of it is sound and it is as large as it should
/// be. Any size in it can be made up, of the page as of what is drawn on it, so none is trusted.
pub(super) fn read_jbig2(
    data: &[u8],
    shapes: Option<&[u8]>,
    width: u32,
    height: u32,
) -> Result<Bits, &'static str> {
    use hayro_jbig2::{CancelHandle, DecodeError, DecodeSettings, Globals, Page};
    let area = u64::from(width) * u64::from(height);
    // The reader asks whether to go on after each 2^16 pixels or so.
    let (asked, most) = (AtomicU64::new(0), (WORK + TIMES * area) >> 16);
    let settings = DecodeSettings {
        strict: true,
        memory_limit: Some(ROOM + PAGES * width.div_ceil(8) as usize * height as usize),
        cancel: Some(CancelHandle::new(move || {
            asked.fetch_add(1, Ordering::Relaxed) >= most
        })),
    };
    let why = |e| match e {
        DecodeError::MemoryLimitExceeded | DecodeError::Cancelled => HUNGRY,
        _ => "damaged",
    };
    // Its size first: nothing is made room for until that is right.
    let page = Page::new_embedded(data, None, &settings).map_err(why)?;
    if (page.width(), page.height()) != (width, height) {
        return Err(picture::MISFIT);
    }
    let shapes = shapes.map(|shapes| Globals::new(shapes, &settings).map_err(why));
    let shapes = shapes.transpose()?;
    let page = Page::new_embedded(data, shapes.as_ref(), &settings).map_err(why)?;
    let page = page.decode().map_err(why)?;
    let stride = width.div_ceil(8) as usize;
    let rows = page.rows().flat_map(|row| {
        let bytes = row.iter().flat_map(|word| word.to_be_bytes());
        bytes.take(stride)
    });
    let black = Bits::new(width, height, rows.collect()).ok_or("damaged")?;
    Ok(black.turned())
}

/// How many pixels a fax or a JBIG2 picture says it has in its own data, which is what reading it makes room for.
pub(super) fn claimed(stream: &Stream<'_>) -> Option<u64> {
    if let Some(columns) = columns(stream) {
        let height = stream.dict().get::<u32>("Height").unwrap_or_default();
        return Some(u64::from(columns).saturating_mul(height.into()));
    }
    if filters(stream)? != [Filter::Jbig2] {
        return None;
    }
    let data = stream.raw_data();
    let page = hayro_jbig2::Page::new_embedded(&data, None, &Default::default()).ok()?;
    Some(u64::from(page.width()) * u64::from(page.height()))
}

/// What is in the stream of shapes a JBIG2 picture shares with others.
fn shapes(dict: &Dict<'_>) -> Option<Vec<u8>> {
    let shapes = parameters(dict).find_map(|p| p.get::<Stream<'_>>("JBIG2Globals"))?;
    Some(shapes.decoded_data().ok()?.into_owned())
}

/// The stream of shapes a JBIG2 picture shares with others, if it has one.
pub(super) fn shared(stream: &Stream<'_>) -> Option<Id> {
    parameters(stream.dict()).find_map(|p| Some(p.get_ref("JBIG2Globals")?.into()))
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
        let read = read_jbig2(&jbig2, None, bits.width, bits.height);
        assert_eq!(read, Ok(bits.turned()));
    }

    /// Worked out by hand from the tables of T.6 and T.4.
    #[test]
    fn a_fax_is_read_as_the_standard_says() {
        let how = Fax {
            k: -1,
            end_of_line: false,
            encoded_byte_align: false,
            end_of_block: true,
            black_is_1: true,
        };
        // White like the row above, 1, then twice the end of a line, 000000000001.
        let white = [0x80, 0x08, 0x00, 0x80];
        assert_eq!(read_fax(&white, 8, 1, &how), Some(bits(&["........"])));
        // Across, 001: three white, 1000, two black, 11. White to the end like the row above, 1. Then the end.
        let two = [0x31, 0xC0, 0x04, 0x00, 0x40];
        assert_eq!(read_fax(&two, 8, 1, &how), Some(bits(&["...##..."])));
        // A row that isn't there, and one that runs over the edge.
        assert_eq!(read_fax(&two, 8, 2, &how), None);
        assert_eq!(read_fax(&two, 4, 1, &how), None);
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
        comes_back(&chance(70_000, 2, 128));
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
        let jbig2 = jbig2::encode(&page);
        for end in 0..jbig2.len() - 2 {
            let read = read_jbig2(&jbig2[..end], None, page.width, page.height);
            assert_ne!(read, Ok(page.turned()), "{end}");
        }
    }
}
