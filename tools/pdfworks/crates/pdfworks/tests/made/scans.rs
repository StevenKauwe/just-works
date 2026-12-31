//! Black and white pages made up for the tests and for `just pdfworks scans`: one bit to the pixel, 1 is white.
use super::Pdf;

/// Pixels to the inch.
pub const DPI: u32 = 300;
/// A letter page at that.
pub const PAGE: (u32, u32) = (2550, 3300);

/// Rows of pixels, `true` for black.
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub black: Vec<bool>,
}

impl Page {
    pub fn new(width: u32, height: u32, black: impl Fn(u32, u32) -> bool) -> Page {
        let black = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| black(x, y))
            .collect();
        Page {
            width,
            height,
            black,
        }
    }

    /// The bits as a PDF holds them: `white` for white, and rows of whole bytes.
    pub fn bits(&self, white: bool) -> Vec<u8> {
        self.black
            .chunks(self.width as usize)
            .flat_map(|row| {
                row.chunks(8).map(|eight| {
                    let bit = |(k, &black): (usize, &bool)| u8::from(black != white) << (7 - k);
                    eight.iter().enumerate().map(bit).sum::<u8>()
                })
            })
            .collect()
    }
}

/// Different every time it is asked, and the same every time it is run.
pub struct Chance(pub u32);

impl Chance {
    /// From 0 to 1.
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }
}

const WORDS: &[&str] = &[
    "amber", "basket", "copper", "drift", "ember", "fable", "garden", "harbour", "island",
    "jigsaw", "kettle", "lantern", "meadow", "nutmeg", "orchard", "pebble", "quilt", "ripple",
    "saffron", "thimble", "umbrella", "velvet", "willow", "yonder", "zephyr", "the", "of", "and",
    "to", "in", "a", "is",
];

/// The instructions that write a page of words that mean nothing.
fn words(seed: u32) -> String {
    let mut chance = Chance(seed);
    let mut content = String::from("BT /F1 11 Tf 14 TL 72 716 Td\n");
    for line in 0..46 {
        let mut text = String::new();
        while text.len() < 72 && line % 9 != 8 {
            text += WORDS[(chance.next() * WORDS.len() as f32) as usize];
            text += if chance.next() < 0.1 { ", " } else { " " };
        }
        content += &format!("({text}) Tj T*\n");
    }
    content + "ET"
}

/// A page of text in grey, 0 for black, as it would be printed.
fn grey(seed: u32) -> Vec<u8> {
    let doc = pdfworks::open(Pdf::page(&words(seed)).bytes()).unwrap();
    let png = doc.thumbnail(0, PAGE.0, PAGE.1).unwrap().png;
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut rgb).unwrap();
    assert_eq!(info.width, PAGE.0);
    let mut grey: Vec<u8> = rgb.as_chunks::<3>().0.iter().map(|p| p[1]).collect();
    // The last row can be lost to rounding.
    grey.resize((PAGE.0 * PAGE.1) as usize, 255);
    grey
}

/// Text as a program draws it, where a letter often comes out the same.
pub fn text(seed: u32) -> Page {
    let grey = grey(seed);
    Page::new(PAGE.0, PAGE.1, |x, y| grey[(y * PAGE.0 + x) as usize] < 128)
}

/// The same after a printer and a scanner: a little crooked, soft and grainy, with specks.
pub fn scan(seed: u32) -> Page {
    let grey = grey(seed);
    let at = |x: i32, y: i32| {
        let inside = (0..PAGE.0 as i32).contains(&x) && (0..PAGE.1 as i32).contains(&y);
        if inside {
            f32::from(grey[(y as u32 * PAGE.0 + x as u32) as usize])
        } else {
            255.0
        }
    };
    let mut chance = Chance(seed ^ 0x5CA9);
    let (sin, cos) = 0.006f32.sin_cos();
    let mut black = Vec::with_capacity((PAGE.0 * PAGE.1) as usize);
    for y in 0..PAGE.1 {
        for x in 0..PAGE.0 {
            let (x, y) = (x as f32, y as f32);
            let (fx, fy) = (x * cos - y * sin + 9.0, x * sin + y * cos - 6.0);
            let (ix, iy) = (fx.floor(), fy.floor());
            let mut sum = 0.0;
            for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let weight =
                    (1.0 - (fx - ix - dx as f32).abs()) * (1.0 - (fy - iy - dy as f32).abs());
                sum += weight * at(ix as i32 + dx, iy as i32 + dy);
            }
            let grain = (chance.next() - 0.5) * 90.0;
            black.push(sum + grain < 120.0 || chance.next() < 0.00002);
        }
    }
    Page {
        width: PAGE.0,
        height: PAGE.1,
        black,
    }
}

/// A plan: thin lines, a grid and circles.
pub fn drawing() -> Page {
    Page::new(PAGE.0, PAGE.1, |x, y| {
        let from = |cx: f32, cy: f32| ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
        let near = |a: f32, b: f32| (a - b).abs() < 1.6;
        x % 425 < 3
            || y % 550 < 3
            || near(from(1200.0, 1500.0), 700.0)
            || near(from(900.0, 1100.0), 333.0)
            || near(y as f32, 0.37 * x as f32 + 900.0)
    })
}

/// A soft shape in dots, as a newspaper prints it: the pattern comes back every eight pixels.
pub fn halftone() -> Page {
    const DOTS: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    Page::new(1600, 1200, |x, y| {
        let shade = 0.5 + 0.4 * (x as f32 / 310.0).sin() * (y as f32 / 270.0).cos();
        let dot = DOTS[(y / 2 % 4 * 4 + x / 2 % 4) as usize];
        shade * 16.0 < f32::from(dot) + 0.5
    })
}

/// Pixels that have nothing to do with one another.
pub fn noise(width: u32, height: u32) -> Page {
    let mut chance = Chance(9);
    let black = (0..width * height).map(|_| chance.next() < 0.5).collect();
    Page {
        width,
        height,
        black,
    }
}

/// A file with each page as a picture of the whole of it, deflated.
pub fn pdf(pages: &[Page]) -> Vec<u8> {
    let contents: Vec<String> = (0..pages.len())
        .map(|i| format!("q 612 0 0 792 0 0 cm /P{i} Do Q"))
        .collect();
    let contents: Vec<&str> = contents.iter().map(String::as_str).collect();
    let first = 4 + 2 * pages.len();
    let names: String = (0..pages.len())
        .map(|i| format!("/P{i} {} 0 R ", first + i))
        .collect();
    let mut pdf = Pdf::new(&contents, "", &format!("/XObject << {names} >>"), "");
    for page in pages {
        let dict = format!(
            "/Type /XObject /Subtype /Image /ColorSpace /DeviceGray /BitsPerComponent 1 /Width {} /Height {} \
             /Filter /FlateDecode",
            page.width, page.height
        );
        pdf.stream(&dict, &deflate(&page.bits(true)));
    }
    pdf.bytes()
}

pub fn deflate(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    zlib.write_all(data).unwrap();
    zlib.finish().unwrap()
}
