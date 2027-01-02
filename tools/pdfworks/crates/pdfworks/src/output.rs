//! Writes a PDF from nothing but pixels and words: each page is one picture with its words, invisible, on
//! top. No object, stream, name or number of the original file is passed in here, so none can come out.
//!
//! The words use an embedded font made here ([`blank_font`]) whose glyph is blank and an em wide, so any alphabet
//! costs half a kilobyte; its ToUnicode map says which character each two-byte code stands for. What is drawn
//! over the pictures is for marked pages only.
use crate::Error;
use flate2::{Compression, write::ZlibEncoder};
use hayro::kurbo::Rect;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

/// JPEG quality of a page that is mostly photographs.
const JPEG_QUALITY: u8 = 90;
/// A lossless page over this many bytes a pixel is mostly photographs, or a scan. Pages of type and drawings take
/// under 0.1, photographs over 1.
const PHOTO_BYTES_PER_PIXEL: f64 = 0.5;

pub(crate) struct Page {
    /// In points.
    pub size: (f32, f32),
    pub picture: Picture,
    pub words: Vec<Word>,
    /// Drawn over the picture: see [`Over`]. Redaction has nothing here.
    pub over: Vec<Over>,
}

/// A page's pixels, encoded.
pub(crate) struct Picture {
    width: u32,
    height: u32,
    space: &'static str,
    filter: String,
    data: Vec<u8>,
}

/// Something drawn over a page's picture, in points from its top left corner.
pub(crate) enum Over {
    /// A box as from a marker pen: what is dark under it stays dark.
    Mark(Rect, [u8; 3]),
    /// Where a line of text starts. Letters, digits and plain marks only.
    Label(f64, f64, String),
}

/// A word, in whole pixels of its page's picture (from the top left): it says no more about where the word is than the
/// picture does.
pub(crate) struct Word {
    pub text: String,
    /// The two ends of its baseline.
    pub start: (i32, i32),
    pub end: (i32, i32),
    pub size: i32,
}

/// Encode RGB pixels: lossless, or as JPEG when the page is mostly photographs. Grey pages keep one channel.
pub(crate) fn encode(width: u32, height: u32, rgb: Vec<u8>) -> Result<Picture, Error> {
    let failed = |e: &dyn std::fmt::Display| Error::Encode(e.to_string());
    let grey = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .all(|p| p[0] == p[1] && p[1] == p[2]);
    let (pixels, space, channels) = if grey {
        let one = rgb.as_chunks::<3>().0.iter().map(|p| p[0]).collect();
        (one, "/DeviceGray", 1)
    } else {
        (rgb, "/DeviceRGB", 3)
    };

    // PDF's Flate with a PNG predictor is a PNG's image data as it is.
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(if grey {
        png::ColorType::Grayscale
    } else {
        png::ColorType::Rgb
    });
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| failed(&e))?;
    writer.write_image_data(&pixels).map_err(|e| failed(&e))?;
    writer.finish().map_err(|e| failed(&e))?;
    let data = image_data(&png);
    if data.len() as f64 <= PHOTO_BYTES_PER_PIXEL * f64::from(width) * f64::from(height) {
        let filter = format!(
            "/FlateDecode /DecodeParms << /Predictor 15 /Colors {channels} /BitsPerComponent 8 /Columns {width} >>"
        );
        return Ok(Picture {
            width,
            height,
            space,
            filter,
            data,
        });
    }

    let mut jpeg = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut jpeg, JPEG_QUALITY);
    // Full colour resolution: letters keep their edges.
    encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
    let side = |n: u32| u16::try_from(n).map_err(|e| failed(&e));
    let color = if grey {
        jpeg_encoder::ColorType::Luma
    } else {
        jpeg_encoder::ColorType::Rgb
    };
    encoder
        .encode(&pixels, side(width)?, side(height)?, color)
        .map_err(|e| failed(&e))?;
    Ok(Picture {
        width,
        height,
        space,
        filter: "/DCTDecode".into(),
        data: jpeg,
    })
}

/// The joined IDAT chunks of a PNG this crate just wrote.
fn image_data(png: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let mut at = 8;
    while let Some(head) = png.get(at..at + 8) {
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if &head[4..] == b"IDAT" {
            data.extend_from_slice(&png[at + 8..at + 8 + length]);
        }
        at += 12 + length;
    }
    data
}

#[derive(Default)]
struct File {
    /// Objects 1, 2, 3 ...
    objects: Vec<Vec<u8>>,
}

impl File {
    fn add(&mut self, object: String) -> usize {
        self.objects.push(object.into_bytes());
        self.objects.len()
    }

    fn add_stream(&mut self, dict: &str, data: &[u8]) -> usize {
        self.objects.push(stream(dict, data));
        self.objects.len()
    }

    fn finish(self, root: usize) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", self.objects.len() + 1);
        for (i, object) in self.objects.iter().enumerate() {
            table += &format!("{:010} 00000 n \n", out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(object);
            out.extend_from_slice(b"\nendobj\n");
        }
        let at = out.len();
        out.extend_from_slice(table.as_bytes());
        let size = self.objects.len() + 1;
        out.extend_from_slice(
            format!("trailer\n<< /Size {size} /Root {root} 0 R >>\nstartxref\n{at}\n%%EOF\n")
                .as_bytes(),
        );
        out
    }
}

/// A stream as an object of a file.
fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut object = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    object.extend_from_slice(data);
    object.extend_from_slice(b"\nendstream");
    object
}

/// A stream of text, deflated.
pub(crate) fn text_stream(text: &str) -> Result<Vec<u8>, Error> {
    let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
    let data = zlib
        .write_all(text.as_bytes())
        .and_then(|()| zlib.finish())
        .map_err(|e| Error::Encode(e.to_string()))?;
    Ok(stream("/Filter /FlateDecode", &data))
}

/// The code of each character in the font of the invisible words.
pub(crate) type Codes = BTreeMap<char, u16>;

/// Every character gets a code, counted from 1 in the order of the characters, not of the text.
pub(crate) fn codes(chars: impl Iterator<Item = char>) -> Result<Codes, Error> {
    let chars: BTreeSet<char> = chars.collect();
    if chars.len() >= usize::from(u16::MAX) {
        return Err(Error::Encode(
            "more different characters than one font holds".into(),
        ));
    }
    Ok(chars.into_iter().zip(1..).collect())
}

/// A word as the font's codes, in hexadecimal.
pub(crate) fn coded(text: &str, codes: &Codes) -> String {
    text.chars().map(|c| format!("{:04X}", codes[&c])).collect()
}

/// The font of the invisible words, an object at a time to `add`, which gives each its number. Returns the font's.
pub(crate) fn font(codes: &Codes, mut add: impl FnMut(Vec<u8>) -> usize) -> Result<usize, Error> {
    let blank = add(stream("", &blank_font()));
    // Every code shows the blank glyph. Glyph 0 stands for a missing one, which an archive copy (PDF/A) may not use.
    let glyphs = [[0, 0]].into_iter().chain(codes.iter().map(|_| [0, 1]));
    let glyphs = add(stream("", &glyphs.flatten().collect::<Vec<u8>>()));
    let map = add(text_stream(&to_unicode(codes))?);
    let about = add(format!(
        "<< /Type /FontDescriptor /FontName /Blank /Flags 4 /FontBBox [0 -200 1000 800] /ItalicAngle 0 /Ascent 800 \
         /Descent -200 /CapHeight 800 /StemV 80 /FontFile2 {blank} 0 R >>"
    )
    .into_bytes());
    let descendant = add(format!(
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Blank /DW 1000 /CIDToGIDMap {glyphs} 0 R \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {about} 0 R >>"
    )
    .into_bytes());
    Ok(add(format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /Blank /Encoding /Identity-H \
         /DescendantFonts [{descendant} 0 R] /ToUnicode {map} 0 R >>"
    )
    .into_bytes()))
}

/// The whole file.
pub(crate) fn write(pages: &[Page]) -> Result<Vec<u8>, Error> {
    let mut file = File::default();

    let words = pages.iter().flat_map(|p| &p.words);
    let codes = codes(words.flat_map(|w| w.text.chars()))?;
    let font = font(&codes, |object| {
        file.objects.push(object);
        file.objects.len()
    })?;

    let (mut plain, mut pen) = (String::new(), String::new());
    if pages.iter().any(|p| !p.over.is_empty()) {
        let font =
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>";
        plain = format!(" /L {} 0 R", file.add(font.into()));
        pen = " /ExtGState << /M << /BM /Multiply >> >>".into();
    }

    // The page tree comes after the pages: three objects each.
    let tree = file.objects.len() + 3 * pages.len() + 1;
    let mut kids = String::new();
    for page in pages {
        let p = &page.picture;
        let picture = file.add_stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {} /BitsPerComponent 8 /Filter {}",
                p.width, p.height, p.space, p.filter
            ),
            &p.data,
        );
        file.objects.push(text_stream(&content(page, &codes))?);
        let content = file.objects.len();
        let (w, h) = page.size;
        let page = file.add(format!(
            "<< /Type /Page /Parent {tree} 0 R /MediaBox [0 0 {w} {h}] /Contents {content} 0 R \
             /Resources << /XObject << /P {picture} 0 R >> /Font << /F {font} 0 R{plain} >>{pen} >> >>"
        ));
        kids += &format!("{page} 0 R ");
    }
    let tree = file.add(format!(
        "<< /Type /Pages /Count {} /Kids [{}] >>",
        pages.len(),
        kids.trim_end()
    ));
    let root = file.add(format!("<< /Type /Catalog /Pages {tree} 0 R >>"));
    Ok(file.finish(root))
}

/// A page's drawing instructions, in pixels from the bottom left: the picture, then each word, invisible, stretched
/// along its baseline.
fn content(page: &Page, codes: &Codes) -> String {
    let (width, height) = (page.picture.width, page.picture.height);
    let (sx, sy) = (
        f64::from(page.size.0) / f64::from(width),
        f64::from(page.size.1) / f64::from(height),
    );
    let mut out =
        format!("{sx} 0 0 {sy} 0 0 cm\nq {width} 0 0 {height} 0 0 cm /P Do Q\nBT\n3 Tr\n");
    for word in &page.words {
        let (dx, dy) = (
            f64::from(word.end.0 - word.start.0),
            f64::from(word.start.1 - word.end.1),
        );
        let length = dx.hypot(dy).max(1.0);
        let (cos, sin) = if dx == 0.0 && dy == 0.0 {
            (1.0, 0.0)
        } else {
            (dx / length, dy / length)
        };
        let natural = f64::from(word.size) * word.text.chars().count() as f64;
        let text = coded(&word.text, codes);
        out += &format!(
            "/F {} Tf {:.4} Tz {cos:.5} {sin:.5} {:.5} {cos:.5} {} {} Tm <{text}> Tj\n",
            word.size,
            100.0 * length / natural,
            -sin,
            word.start.0,
            height as i32 - word.start.1
        );
    }
    out += "ET\n";
    let (right, down) = (|x: f64| x / sx, |y: f64| f64::from(height) - y / sy);
    for over in &page.over {
        match over {
            Over::Mark(at, color) => {
                let [r, g, b] = color.map(|c| f64::from(c) / 255.0);
                out += &format!(
                    "q /M gs {r:.3} {g:.3} {b:.3} rg {:.2} {:.2} {:.2} {:.2} re f Q\n",
                    right(at.x0),
                    down(at.y1),
                    at.width() / sx,
                    at.height() / sy
                );
            }
            Over::Label(x, y, text) => {
                let plain = |c: &char| c.is_ascii_alphanumeric() || " ,.:".contains(*c);
                let text: String = text.chars().filter(plain).collect();
                let (size, x, y) = (11.0 / sy, right(*x), down(*y));
                out += &format!("BT 0 Tr /L {size:.3} Tf {x:.3} {y:.3} Td ({text}) Tj ET\n");
            }
        }
    }
    out
}

fn to_unicode(codes: &Codes) -> String {
    let mut map = String::from(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Words def /CMapType 2 def\n\
         1 begincodespacerange <0000> <FFFF> endcodespacerange\n",
    );
    let lines: Vec<String> = codes
        .iter()
        .map(|(c, code)| {
            let units: String = c
                .encode_utf16(&mut [0; 2])
                .iter()
                .map(|u| format!("{u:04X}"))
                .collect();
            format!("<{code:04X}> <{units}>\n")
        })
        .collect();
    // At most 100 entries a block.
    for block in lines.chunks(100) {
        map += &format!("{} beginbfchar\n{}endbfchar\n", block.len(), block.concat());
    }
    map + "endcmap CMapName currentdict /CMap defineresource pop end end\n"
}

/// The smallest TrueType font a PDF can embed: the glyph for a missing one, and one more that shows nothing, both an em
/// (1000 units) wide. That one is a line there and back from corner to corner, with no area to fill: PDFium takes how high
/// a letter is from its outline, to mark it when it is selected, and leaves out a vertical line of letters without one.
fn blank_font() -> Vec<u8> {
    let words = |all: &[u16]| -> Vec<u8> { all.iter().flat_map(|n| n.to_be_bytes()).collect() };
    let (up, down) = (800, (-200i16) as u16);
    // Each table's fields are in the order the OpenType specification lists them; sorted by tag.
    let tables: [(&[u8; 4], Vec<u8>); 7] = [
        // One empty subtable: codes go to glyphs through the PDF's CIDToGIDMap.
        (
            b"cmap",
            words(&[
                0, 1, 3, 1, 0, 12, 4, 24, 0, 2, 2, 0, 0, 0xFFFF, 0, 0xFFFF, 1, 0,
            ]),
        ),
        // One contour of two points: their number, the box, the last point, no instructions, both on the curve.
        (
            b"glyf",
            words(&[1, 0, down, 1000, up, 1, 0, 0x0101, 0, 1000, down, 1000]),
        ),
        (
            b"head",
            words(&[
                1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0, 1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, down, 1000,
                up, 0, 8, 2, 0, 0,
            ]),
        ),
        (
            b"hhea",
            words(&[1, 0, up, down, 0, 1000, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1]),
        ),
        (b"hmtx", words(&[1000, 0, 0])),
        (b"loca", words(&[0, 0, 12])),
        (
            b"maxp",
            words(&[1, 0, 2, 2, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
    ];
    let count = tables.len() as u16;
    let mut font = words(&[1, 0, count, 64, 2, count * 16 - 64]);
    let mut data = Vec::new();
    let first = font.len() + 16 * tables.len();
    for (tag, mut table) in tables {
        let length = table.len() as u32;
        table.resize(table.len().next_multiple_of(4), 0);
        let sum = table
            .as_chunks::<4>()
            .0
            .iter()
            .fold(0u32, |sum, n| sum.wrapping_add(u32::from_be_bytes(*n)));
        font.extend(tag);
        for n in [sum, (first + data.len()) as u32, length] {
            font.extend(n.to_be_bytes());
        }
        data.extend(table);
    }
    font.extend(data);
    font
}
