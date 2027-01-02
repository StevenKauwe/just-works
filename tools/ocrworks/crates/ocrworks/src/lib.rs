//! ocrworks: the text in a photo or scan (OCR), with a box for every line and word, natively and in WebAssembly.
//!
//! Two small neural networks find and read the text: PaddleOCR's PP-OCRv6 tiny detector and PP-OCRv5 Latin
//! recogniser (Apache-2.0), run by [rten](https://github.com/robertknight/rten), pure Rust. Their weights are not part
//! of the crate: fetch them pinned by URL, size and SHA-256 ([`DETECTION`], [`RECOGNITION`]) and hand their bytes to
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
//!     println!("{:?} {:.2} {}", line.bbox, line.confidence, line.text);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod find;
mod order;
mod read;
#[cfg(test)]
mod tests;

use find::{Point, Slab};
use read::Piece;
use rten_tensor::{NdTensor, Tensor};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fmt;

pub use jw_device::{Choice, Ran};

/// This crate's version: what it reads can change with it, so keep it beside what was read.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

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

/// The text detection network (ONNX), which marks the lines of text in an image: PP-OCRv6 tiny, Apache-2.0.
pub const DETECTION: Weights = Weights {
    file: "text-detection.onnx",
    url: "https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_det_onnx/resolve/2ba1506c0380b8f0b03dd142459aac66d4421f6c/inference.onnx",
    bytes: 1_780_590,
    sha256: "193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8",
};

/// The text recognition network (ONNX), which reads a line of text in the Latin alphabet: PP-OCRv5 mobile, Apache-2.0.
pub const RECOGNITION: Weights = Weights {
    file: "text-recognition.onnx",
    url: "https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx/resolve/89d3a50e2c27e2e7cceeab0e944c25c807d5db4f/inference.onnx",
    bytes: 8_042_023,
    sha256: "7888113072263cb471b93f66dd5e2ad70548dc526fa1ace760d0d973dd121498",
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
    /// A network failed while reading.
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

    /// The mean colour of the parallelogram from `at` with the sides `along` and `down`, from 0 to 255: red, green, blue.
    /// What lies outside the image has the colour of its edge.
    fn mean(&self, at: Point, along: Point, down: Point) -> [f32; 3] {
        // As many points each way as it is pixels long, so that none is skipped and a smaller one is interpolated.
        let many = |side: Point| (side.0.hypot(side.1) - 0.01).ceil().max(1.0);
        let (nx, ny) = (many(along), many(down));
        let mut sum = [0f32; 3];
        for j in 0..ny as usize {
            for i in 0..nx as usize {
                let (s, t) = ((i as f64 + 0.5) / nx, (j as f64 + 0.5) / ny);
                let pixel = self.between(
                    at.0 + s * along.0 + t * down.0,
                    at.1 + s * along.1 + t * down.1,
                );
                for (sum, c) in sum.iter_mut().zip(pixel) {
                    *sum += c;
                }
            }
        }
        sum.map(|c| c / (nx * ny) as f32)
    }

    /// The colour at a point, between the four pixels whose middles are around it.
    fn between(&self, x: f64, y: f64) -> [f32; 3] {
        let split = |at: f64, side: u32| {
            let at = (at - 0.5).clamp(0.0, f64::from(side - 1));
            let first = at as usize;
            (
                first,
                (first + 1).min(side as usize - 1),
                (at - first as f64) as f32,
            )
        };
        let (x0, x1, fx) = split(x, self.width);
        let (y0, y1, fy) = split(y, self.height);
        let pixels = self.rgb.as_chunks::<3>().0;
        let row = |y: usize| {
            let (a, b) = (
                pixels[y * self.width as usize + x0],
                pixels[y * self.width as usize + x1],
            );
            [0, 1, 2].map(|c| f32::from(a[c]) * (1.0 - fx) + f32::from(b[c]) * fx)
        };
        let (a, b) = (row(y0), row(y1));
        [0, 1, 2].map(|c| a[c] * (1.0 - fy) + b[c] * fy)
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

/// The corners of a piece of text in image pixels, as it reads: top left, top right, bottom right, bottom left. For
/// text turned on its side or upside down the first corner isn't the one at the image's top left.
pub type Corners = [[f32; 2]; 4];

/// The box around `corners`, as far as it is inside `image`; None when nothing of it is.
fn around(corners: &[Point; 4], image: &Image) -> Option<Bbox> {
    let low = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::MAX, f64::min);
    let high = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::MIN, f64::max);
    let (x, y) = (low(|c| c.0).floor().max(0.0), low(|c| c.1).floor().max(0.0));
    let width = high(|c| c.0).ceil().min(image.width.into()) - x;
    let height = high(|c| c.1).ceil().min(image.height.into()) - y;
    (width > 0.0 && height > 0.0).then_some(Bbox {
        x: x as i32,
        y: y as i32,
        width: width as i32,
        height: height as i32,
    })
}

fn rounded(corners: &[Point; 4]) -> Corners {
    // Hundredths of a pixel: no more than is known, and the same on every machine.
    corners.map(|(x, y)| [x, y].map(|n| ((n * 100.0).round() / 100.0) as f32))
}

/// A word: characters between spaces.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Word {
    pub text: String,
    /// How sure the network is of its letters, on average, from 0 to 1.
    pub confidence: f32,
    pub bbox: Bbox,
    pub corners: Corners,
}

/// A line of text, its words in reading order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    pub text: String,
    /// How sure the network is of its letters, on average, from 0 to 1. Lines under [`SURE`] are left out.
    pub confidence: f32,
    pub bbox: Bbox,
    pub corners: Corners,
    pub words: Vec<Word>,
}

/// What [`Engine::read`] found: the lines in reading order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    /// How far most of the text is turned clockwise from upright, in degrees: 0, 90, 180 or 270.
    pub turned: u32,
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

/// A line the network is less sure of than this is left out: noise, or a pattern that isn't text.
pub const SURE: f32 = 0.5;

/// Pieces read both ways up to tell which way a page stands, and how much of each, in heights.
const ASKED: usize = 8;
const ASKED_LONG: f64 = 8.0;
/// A piece this many times as long as high lies clearly one way.
const LIES: f64 = 1.5;
/// One up to this many times as high as wide can also be a single upright letter.
const LETTER: f64 = 3.0;

/// The two networks, loaded once; read as many images as you like with it.
pub struct Engine {
    detection: rten::Model,
    recognition: rten::Model,
}

fn load(which: &'static str, weights: &Weights, data: Vec<u8>) -> Result<rten::Model, Error> {
    check(weights, &data).map_err(|why| Error::Weights { which, why })?;
    // Only what the two networks are made of: the rest of rten would be 1 MB more WebAssembly.
    let ops = rten::op_registry!(
        Add,
        AveragePool,
        BatchNormalization,
        Concat,
        Conv,
        ConvTranspose,
        Div,
        Erf,
        GlobalAveragePool,
        HardSigmoid,
        Identity,
        MatMul,
        MaxPool,
        Mul,
        Pow,
        ReduceMean,
        Relu,
        Reshape,
        Resize,
        Shape,
        Sigmoid,
        Slice,
        Softmax,
        Sqrt,
        Squeeze,
        Sub,
        Transpose,
        Unsqueeze
    );
    rten::ModelOptions::with_ops(ops)
        .prepack_weights(true)
        .load(data)
        .map_err(|e| Error::Model(e.to_string()))
}

/// Run a network with one input and one output of `N` dimensions.
fn run<const N: usize>(
    network: &rten::Model,
    input: Tensor<f32>,
) -> Result<NdTensor<f32, N>, Error> {
    let failed = |e: &dyn fmt::Display| Error::Ocr(e.to_string());
    let out = network
        .run_one(input.into(), None)
        .map_err(|e| failed(&e))?;
    let out: Tensor<f32> = out
        .try_into()
        .map_err(|e: rten::TryFromValueError| failed(&e))?;
    out.try_into()
        .map_err(|_| Error::Ocr("a network's answer has another shape".into()))
}

/// `slab` read in the direction that is this many quarter turns clockwise from upright, or the nearest to it.
fn facing(slab: Slab, quarters: usize) -> Slab {
    let want = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][quarters % 4];
    let toward = |s: &Slab| s.along.0 * want.0 + s.along.1 * want.1;
    (0..4)
        .map(|turn| slab.turned(turn))
        .max_by(|a, b| toward(a).total_cmp(&toward(b)))
        .unwrap_or(slab)
}

impl Engine {
    /// Load the detection and recognition networks from their bytes, checked against [`DETECTION`] and
    /// [`RECOGNITION`].
    pub fn new(detection: Vec<u8>, recognition: Vec<u8>) -> Result<Engine, Error> {
        Ok(Engine {
            detection: load("detection", &DETECTION, detection)?,
            recognition: load("recognition", &RECOGNITION, recognition)?,
        })
    }

    /// Find the text in `image`: lines in reading order, each with its words and boxes, whichever way up the page is.
    pub fn read(&self, image: &Image) -> Result<Page, Error> {
        // On rten's own threads, one for each full-speed core; what it runs inside shares them.
        rten::thread_pool().run(|| self.read_page(image))
    }

    fn read_page(&self, image: &Image) -> Result<Page, Error> {
        let slabs = find::find(&self.detection, image)?;
        let quarters = self.stands(image, &slabs)?;
        let pieces = self.pieces(image, slabs, quarters)?;

        // The page's own direction, tilt and all: that of its text taken together.
        let along = pieces.iter().filter(|p| p.slab == facing(p.slab, quarters));
        let sum = along.fold((0.0, 0.0), |sum, p| {
            let (slab, long) = (p.slab, p.slab.width);
            (sum.0 + slab.along.0 * long, sum.1 + slab.along.1 * long)
        });
        let long = f64::hypot(sum.0, sum.1);
        let along = if long > 0.0 {
            (sum.0 / long, sum.1 / long)
        } else {
            (1.0, 0.0)
        };
        let lines = order::order(pieces, along);
        Ok(Page {
            width: image.width,
            height: image.height,
            turned: 90 * quarters as u32,
            lines: lines.iter().filter_map(|l| line(l, image)).collect(),
        })
    }

    /// How many quarter turns clockwise most of the text is from upright. Which way its lines lie says half of it; the
    /// other half is which way up some of them can be read.
    fn stands(&self, image: &Image, slabs: &[Slab]) -> Result<usize, Error> {
        let upright = |s: &Slab| s.along.0.abs() >= s.along.1.abs();
        let clear = |s: &&Slab| s.width > LIES * s.height;
        let (mut flat, mut side): (Vec<Slab>, Vec<Slab>) =
            slabs.iter().filter(clear).partition(|s| upright(s));
        let long = |all: &[Slab]| all.iter().map(|s| s.width).sum::<f64>();
        let sideways = long(&side) > long(&flat);
        let asked = if sideways { &mut side } else { &mut flat };
        asked.sort_by(|a, b| (b.width / b.height).total_cmp(&(a.width / a.height)));
        asked.truncate(ASKED);
        for slab in asked.iter_mut() {
            slab.width = slab.width.min(ASKED_LONG * slab.height);
        }
        let first = usize::from(sideways);
        let sure = |quarters: usize| -> Result<f32, Error> {
            let slabs: Vec<Slab> = asked.iter().map(|&s| facing(s, quarters)).collect();
            let read = read::read(&self.recognition, image, &slabs)?;
            Ok(read.iter().map(Piece::sure).sum())
        };
        Ok(if sure(first + 2)? > sure(first)? {
            first + 2
        } else {
            first
        })
    }

    /// Every piece read the way the page stands, or whichever way it can be read best if it lies across that.
    fn pieces(
        &self,
        image: &Image,
        slabs: Vec<Slab>,
        quarters: usize,
    ) -> Result<Vec<Piece>, Error> {
        let mut ways: Vec<(usize, Slab)> = Vec::new();
        for (i, &slab) in slabs.iter().enumerate() {
            let with = facing(slab, quarters);
            let high = with.height / with.width;
            if high < LETTER {
                ways.push((i, with));
            }
            if high > LIES {
                ways.extend([1, 3].map(|turn| (i, facing(slab, quarters + turn))));
            }
        }
        let asked: Vec<Slab> = ways.iter().map(|w| w.1).collect();
        let read = read::read(&self.recognition, image, &asked)?;
        let mut best: Vec<Option<Piece>> = vec![None; slabs.len()];
        for ((i, _), piece) in ways.into_iter().zip(read) {
            if best[i].as_ref().is_none_or(|b| b.sure() < piece.sure()) {
                best[i] = Some(piece);
            }
        }
        Ok(best
            .into_iter()
            .flatten()
            .filter(|p| !p.words.is_empty() && p.sure() >= SURE)
            .collect())
    }
}

/// Pieces next to each other as one line. None if it is wholly outside the image.
fn line(pieces: &[Piece], image: &Image) -> Option<Line> {
    let all = || pieces.iter().flat_map(|p| &p.words);
    let words: Vec<Word> = all()
        .filter_map(|w| {
            Some(Word {
                text: w.text.clone(),
                confidence: w.sure / w.letters as f32,
                bbox: around(&w.corners, image)?,
                corners: rounded(&w.corners),
            })
        })
        .collect();
    let (first, last) = (words.first()?, words.last()?);
    // As high as its highest word and as deep as its deepest, in the direction it reads.
    let slab = pieces[0].slab;
    let (ax, ay) = slab.along;
    let down = |c: &Point| c.1 * ax - c.0 * ay;
    let top = all().map(|w| down(&w.corners[0])).fold(f64::MAX, f64::min);
    let bottom = all().map(|w| down(&w.corners[3])).fold(f64::MIN, f64::max);
    let to = |[x, y]: [f32; 2], depth: f64| {
        let (x, y) = (f64::from(x), f64::from(y));
        let by = depth - down(&(x, y));
        (x - by * ay, y + by * ax)
    };
    let (left, right) = (first.corners[0], last.corners[1]);
    let corners = [
        to(left, top),
        to(right, top),
        to(right, bottom),
        to(left, bottom),
    ];
    let (sure, letters) = all().fold((0.0, 0), |sum, w| (sum.0 + w.sure, sum.1 + w.letters));
    Some(Line {
        text: words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        confidence: sure / letters as f32,
        bbox: around(&corners, image)?,
        corners: rounded(&corners),
        words,
    })
}
