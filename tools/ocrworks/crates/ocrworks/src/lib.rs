//! ocrworks: the text in a photo or scan (OCR), with a box for every line and word, natively and in WebAssembly.
//!
//! Detection and recognition are [ocrs](https://github.com/robertknight/ocrs) (MIT OR Apache-2.0), two small neural
//! networks run by [rten](https://github.com/robertknight/rten), pure Rust. The networks' weights are not part of the
//! crate: fetch them pinned by URL, size and SHA-256 ([`DETECTION`], [`RECOGNITION`]) and hand their bytes to
//! [`Engine::new`], which checks them against the pins.
//!
//! ```no_run
//! let engine = ocrworks::Engine::new(
//!     std::fs::read("text-detection.onnx")?,
//!     std::fs::read("text-recognition.onnx")?,
//! )?;
//! let image = ocrworks::Image::decode(&std::fs::read("notice.jpg")?)?;
//! let page = engine.read(&image)?;
//! println!("{}", page.text());
//! for line in &page.lines {
//!     println!("{:?} {}", line.bbox, line.text);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#[cfg(test)]
mod tests;

use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use rten::Dimension;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

pub use jw_device::{Choice, Ran};

/// The largest encoded image [`Image::decode`] reads: 64 MiB.
pub const MAX_BYTES: usize = 64 << 20;
/// The most pixels an image may have: 40 million (a 7300 × 5470 photo).
pub const MAX_PIXELS: u64 = 40_000_000;
/// The longest side an image may have, in pixels.
pub const MAX_SIDE: u32 = 16_384;

/// A network's weights, pinned: where to fetch them, their size in bytes and their SHA-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Weights {
    /// The file name to keep them under.
    pub file: &'static str,
    /// Where upstream publishes it. The size and SHA-256 catch a file that changed there.
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// The text detection network (ONNX), which finds the pixels that are text. CC BY-SA 4.0, trained on HierText.
///
/// This is the file ocrs itself downloads. The detection network in ocrs' Hugging Face repository
/// (`text-detection-ssfbcj81`, an immutable URL) is not a substitute: with ocrs 0.14 it finds fragments of lines.
pub const DETECTION: Weights = Weights {
    file: "text-detection.onnx",
    url: "https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx",
    bytes: 2_499_479,
    sha256: "a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe",
};

/// The text recognition network (ONNX), which reads a line of text. CC BY-SA 4.0, trained on HierText and synthetic
/// text.
pub const RECOGNITION: Weights = Weights {
    file: "text-recognition.onnx",
    url: "https://huggingface.co/robertknight/ocrs/resolve/df0edd170279ab971b53e094c627255a87e1a503/text-rec-checkpoint-s52qdbqt.onnx",
    bytes: 9_713_787,
    sha256: "3774cdfe8ba082a17c181d5ab0698f3ff2fd0def07cd2b9134faec9b1a191919",
};

/// Why the networks run on the CPU (see [`device`]).
pub const CPU_WHY: &str = "rten, the network runtime, runs on the CPU only (SIMD, and every full-speed core natively); it has no GPU backend";

/// What runs the networks for a [`Choice`]: the CPU, on rten's own thread pool natively (a thread for each physical
/// core, only the performance cores on a Mac). WebAssembly runs on one thread, or, built with threads, on as many as
/// its pool was started with: rten can't start a pool of its own there and uses rayon's. `gpu` is refused with the
/// reason.
pub fn device(choice: Choice) -> Result<Ran, String> {
    let threads = rten::thread_pool().run(rayon::current_num_threads);
    match choice {
        Choice::Gpu => Err(format!("ocrworks has no GPU path: {CPU_WHY}")),
        Choice::Cpu => Ok(Ran::cpu(threads, "asked for")),
        Choice::Auto => Ok(Ran::cpu(threads, CPU_WHY)),
    }
}

/// Why an image or the weights can't be used.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The weights are not the pinned file: `which` is "detection" or "recognition".
    Weights { which: &'static str, why: String },
    /// rten could not load a network.
    Model(String),
    /// The encoded image is larger than [`MAX_BYTES`].
    TooLarge(usize),
    /// The image has more than [`MAX_PIXELS`] pixels, a side over [`MAX_SIDE`], or none at all.
    Size { width: u32, height: u32 },
    /// The bytes are not a PNG, JPEG or WebP image.
    NotImage(String),
    /// The bytes start as a PNG, JPEG or WebP image but don't decode: cut short, damaged or of a rare kind.
    Damaged(String),
    /// RGBA pixels whose length is not width × height × 4.
    Pixels { len: usize, width: u32, height: u32 },
    /// ocrs failed while reading.
    Ocr(String),
}

impl Error {
    /// A short, fixed name for what went wrong, for a caller that says it in its own words.
    pub fn kind(&self) -> &'static str {
        match self {
            Error::Weights { .. } => "weights",
            Error::Model(_) => "model",
            Error::TooLarge(_) => "bytes",
            Error::Size { .. } => "size",
            Error::NotImage(_) => "not-image",
            Error::Damaged(_) => "damaged",
            Error::Pixels { .. } => "pixels",
            Error::Ocr(_) => "ocr",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Weights { which, why } => write!(f, "{which} weights: {why}"),
            Error::Model(why) => write!(f, "could not load a network: {why}"),
            Error::TooLarge(n) => write!(f, "image is {n} bytes; the most is {MAX_BYTES}"),
            Error::Size { width, height } => write!(
                f,
                "image is {width}×{height}; it needs at least one pixel, sides up to {MAX_SIDE} and at most {MAX_PIXELS} pixels"
            ),
            Error::NotImage(why) => write!(f, "not a PNG, JPEG or WebP image: {why}"),
            Error::Damaged(why) => write!(f, "damaged or unsupported image: {why}"),
            Error::Pixels { len, width, height } => write!(
                f,
                "{len} bytes of pixels for a {width}×{height} RGBA image, which needs {}",
                *width as u64 * *height as u64 * 4
            ),
            Error::Ocr(why) => write!(f, "OCR failed: {why}"),
        }
    }
}

impl std::error::Error for Error {}

/// Check `data` against pinned [`Weights`]: its size and SHA-256.
pub fn check(weights: &Weights, data: &[u8]) -> Result<(), String> {
    if data.len() as u64 != weights.bytes {
        return Err(format!(
            "{} is {} bytes, not the pinned {}",
            weights.file,
            data.len(),
            weights.bytes
        ));
    }
    let sha: String = Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if sha != weights.sha256 {
        return Err(format!(
            "{} has SHA-256 {sha}, not the pinned {}",
            weights.file, weights.sha256
        ));
    }
    Ok(())
}

/// An image to read: RGB pixels, 8 bits a channel, rows top to bottom.
#[derive(Clone)]
pub struct Image {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

fn check_size(width: u32, height: u32) -> Result<(), Error> {
    let pixels = width as u64 * height as u64;
    if pixels == 0 || width > MAX_SIDE || height > MAX_SIDE || pixels > MAX_PIXELS {
        return Err(Error::Size { width, height });
    }
    Ok(())
}

impl Image {
    /// Decode a PNG, JPEG or WebP and turn it upright by its EXIF orientation, as a phone photo needs: boxes are in
    /// the upright image's pixels. Transparent pixels are laid on white. The size is checked from the header, before
    /// any pixels are decoded.
    pub fn decode(bytes: &[u8]) -> Result<Image, Error> {
        if bytes.len() > MAX_BYTES {
            return Err(Error::TooLarge(bytes.len()));
        }
        let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| Error::NotImage(e.to_string()))?;
        use image::ImageFormat::{Jpeg, Png, WebP};
        let refuse = match reader.format() {
            Some(Png | Jpeg | WebP) => Error::Damaged,
            _ => Error::NotImage,
        };
        let refuse = |e: image::ImageError| refuse(e.to_string());
        let mut decoder = reader.into_decoder().map_err(refuse)?;
        let (width, height) = image::ImageDecoder::dimensions(&decoder);
        check_size(width, height)?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_PIXELS * 16);
        image::ImageDecoder::set_limits(&mut decoder, limits).map_err(refuse)?;
        // Metadata that can't be read says nothing about which way is up: the pixels are used as stored.
        let orientation = image::ImageDecoder::orientation(&mut decoder)
            .unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut decoded = image::DynamicImage::from_decoder(decoder).map_err(refuse)?;
        decoded.apply_orientation(orientation);
        Image::from_rgba(
            decoded.width(),
            decoded.height(),
            decoded.into_rgba8().into_raw(),
        )
    }

    /// RGBA pixels, as a canvas's `ImageData` holds them (`width × height × 4` bytes). Transparent pixels are laid on
    /// white.
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Result<Image, Error> {
        check_size(width, height)?;
        if rgba.len() as u64 != width as u64 * height as u64 * 4 {
            return Err(Error::Pixels {
                len: rgba.len(),
                width,
                height,
            });
        }
        let rgb = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = p[3] as u32;
                // over white: c·a + 255·(1 − a), rounded
                [0, 1, 2].map(|i| ((p[i] as u32 * a + 255 * (255 - a) + 127) / 255) as u8)
            })
            .collect();
        Ok(Image { width, height, rgb })
    }

    /// This image grown to at least `width` × `height`, to the right and below, in the average colour of its last
    /// column and row.
    fn extended(&self, width: u32, height: u32) -> Image {
        let (width, height) = (width.max(self.width), height.max(self.height));
        let stride = self.width as usize * 3;
        let rows = self.rgb.chunks_exact(stride);
        let column = rows.clone().filter_map(|row| row.last_chunk::<3>());
        let (bottom, _) = self.rgb[self.rgb.len() - stride..].as_chunks::<3>();
        let mut sum = [0u64; 3];
        for pixel in column.chain(bottom) {
            for (total, &c) in sum.iter_mut().zip(pixel) {
                *total += c as u64;
            }
        }
        let border = sum.map(|total| (total / (self.width as u64 + self.height as u64)) as u8);
        let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
        for row in rows {
            rgb.extend_from_slice(row);
            rgb.extend(border.iter().cycle().take(width as usize * 3 - stride));
        }
        let below = width as usize * 3 * (height - self.height) as usize;
        rgb.extend(border.iter().cycle().take(below));
        Image { width, height, rgb }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }
}

/// An axis-aligned box in image pixels, from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Bbox {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Bbox {
    /// The part of `item`'s box inside `image`; None when nothing of it is.
    fn of(item: &impl TextItem, image: &Image) -> Option<Bbox> {
        let r = item.bounding_rect();
        let (x, y) = (r.left().max(0), r.top().max(0));
        let width = r.right().min(image.width as i32) - x;
        let height = r.bottom().min(image.height as i32) - y;
        (width > 0 && height > 0).then_some(Bbox {
            x,
            y,
            width,
            height,
        })
    }
}

/// A word: characters between spaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Word {
    pub text: String,
    pub bbox: Bbox,
}

/// A line of text, its words in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub text: String,
    pub bbox: Bbox,
    pub words: Vec<Word>,
}

/// What [`Engine::read`] found: the lines in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub lines: Vec<Line>,
}

impl Page {
    /// The lines' text, one a line.
    pub fn text(&self) -> String {
        self.lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// How far to widen a line of text beyond what ocrs does, on every side, in pixels of the detection network's input
/// for each time the image is larger than it. Measured on made-up pages in four fonts, 18 to 80 px: 1.5 to 2.5 read
/// about as well, less clips letters and more takes in the lines next to it.
const LINE_MARGIN: f32 = 2.0;

/// The most line width handed to ocrs at once, in pixels of the recognition network's input. ocrs reads the lines it
/// is given in batches that run side by side, so its memory grows with them: given a whole page of 1,500 words at
/// once it takes 1.8 GB. A page of up to about 500 words is still read in one go.
const WIDTH_AT_ONCE: u32 = 64_000;

/// How wide ocrs draws a line for the recognition network, given its box on the page: scaled to the network's height
/// of 64 px, 10 to 2400 px wide, padded to the next 50.
fn drawn_width(width: f32, height: f32) -> u32 {
    ((64.0 * width / height).clamp(10.0, 2400.0) as u32).next_multiple_of(50)
}

/// Split lines of these drawn widths, in order, into runs of at most [`WIDTH_AT_ONCE`].
fn runs(widths: impl IntoIterator<Item = u32>) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    let mut total = 0;
    for (i, width) in widths.into_iter().enumerate() {
        total += width;
        match runs.last_mut() {
            Some(run) if total <= WIDTH_AT_ONCE => run.end = i + 1,
            _ => {
                runs.push(i..i + 1);
                total = width;
            }
        }
    }
    runs
}

/// The two networks, loaded once; read as many images as you like with it.
pub struct Engine {
    ocr: OcrEngine,
    /// The detection network's input: width, height.
    input: (u32, u32),
}

fn load(which: &'static str, weights: &Weights, data: Vec<u8>) -> Result<rten::Model, Error> {
    check(weights, &data).map_err(|why| Error::Weights { which, why })?;
    rten::Model::load(data).map_err(|e| Error::Model(e.to_string()))
}

impl Engine {
    /// Load the detection and recognition networks from their bytes, checked against [`DETECTION`] and
    /// [`RECOGNITION`].
    pub fn new(detection: Vec<u8>, recognition: Vec<u8>) -> Result<Engine, Error> {
        let detection = load("detection", &DETECTION, detection)?;
        let input = match detection.input_shape(0).as_deref() {
            Some(&[_, _, Dimension::Fixed(height), Dimension::Fixed(width)]) => {
                (width as u32, height as u32)
            }
            other => {
                return Err(Error::Model(format!(
                    "the detection network's input has no fixed size: {other:?}"
                )));
            }
        };
        let ocr = OcrEngine::new(OcrEngineParams {
            detection_model: Some(detection),
            recognition_model: Some(load("recognition", &RECOGNITION, recognition)?),
            ..Default::default()
        })
        .map_err(|e| Error::Ocr(e.to_string()))?;
        Ok(Engine { ocr, input })
    }

    /// Find the text in `image`: lines in reading order, each with its words and boxes. A line that is
    /// nothing but spaces, or wholly outside the image, is left out.
    pub fn read(&self, image: &Image) -> Result<Page, Error> {
        let ocr = |e: ocrs::OcrError| Error::Ocr(e.to_string());
        // ocrs pads an image smaller than the detection network's input with black, and the network reads the edge
        // that makes as letters: extend the image in its border's colour instead.
        let full = if image.width < self.input.0 || image.height < self.input.1 {
            Cow::Owned(image.extended(self.input.0, self.input.1))
        } else {
            Cow::Borrowed(image)
        };
        let source = ImageSource::from_bytes(&full.rgb, (full.width, full.height))
            .map_err(|e| Error::Ocr(e.to_string()))?;
        let input = self.ocr.prepare_input(source).map_err(ocr)?;
        let words = self.ocr.detect_words(&input).map_err(ocr)?;
        let mut rects = self.ocr.find_text_lines(&input, &words);
        // The network marks the middle of each letter on an image scaled to its input, and ocrs widens each word by 3
        // pixels to take in the rest. Those are pixels of the full image, too few on a large one: a "p" loses its
        // tail and reads as an "o". Widen the lines with the image.
        let scale =
            (full.width as f32 / self.input.0 as f32).max(full.height as f32 / self.input.1 as f32);
        let margin = 2.0 * LINE_MARGIN * (scale - 1.0);
        for rect in rects.iter_mut().flatten() {
            rect.resize(rect.width() + margin, rect.height() + margin);
        }
        let widths = rects.iter().map(|line| {
            let corners = line.iter().flat_map(|word| word.corners());
            let (mut left, mut top) = (f32::MAX, f32::MAX);
            let (mut right, mut bottom) = (f32::MIN, f32::MIN);
            for c in corners {
                (left, right) = (left.min(c.x), right.max(c.x));
                (top, bottom) = (top.min(c.y), bottom.max(c.y));
            }
            drawn_width(right - left, bottom - top)
        });
        let mut recognised = Vec::with_capacity(rects.len());
        for run in runs(widths) {
            recognised.extend(self.ocr.recognize_text(&input, &rects[run]).map_err(ocr)?);
        }
        let lines = recognised
            .into_iter()
            .flatten()
            .filter_map(|line| {
                let words: Vec<Word> = line
                    .words()
                    .filter_map(|w| {
                        Some(Word {
                            text: w.to_string(),
                            bbox: Bbox::of(&w, image)?,
                        })
                    })
                    .collect();
                if words.is_empty() {
                    return None;
                }
                let text = words
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                Some(Line {
                    text,
                    bbox: Bbox::of(&line, image)?,
                    words,
                })
            })
            .collect();
        Ok(Page {
            width: image.width,
            height: image.height,
            lines,
        })
    }
}
