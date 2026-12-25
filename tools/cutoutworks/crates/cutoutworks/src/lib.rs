//! cutoutworks: the subject of a photo cut out of its background, natively and in WebAssembly.
//!
//! A neural network, [BiRefNet_lite](https://github.com/ZhengPeng7/BiRefNet) (MIT), says where the subject is; its
//! mask is then sharpened against the photo's own pixels and the old background's colour is taken out of the edges.
//! The network's weights are not part of the crate: fetch them pinned by URL, size and SHA-256 ([`WEIGHTS`]) and hand
//! their bytes to [`Engine::new`], which checks them against the pin.
//!
//! ```no_run
//! use cutoutworks::{Engine, Format, Picture, Quality};
//!
//! let engine = Engine::new(std::fs::read("birefnet-lite-512.onnx")?)?;
//! let photo = Picture::decode(&std::fs::read("photo.jpg")?)?;
//! let cutout = engine.cut(&photo, None)?;
//! std::fs::write("cutout.png", cutout.picture.encode(Format::Png, Quality::Fixed(80))?)?;
//! std::fs::write("mask.png", cutout.mask_png()?)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod network;
mod refine;
#[cfg(test)]
mod tests;

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
pub use imageworks::{Format, Picture, Profile, Quality};
pub use jw_device::{Choice, Ran};
use network::{Network, SIDE};
use rayon::prelude::*;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::fmt;

/// The network's weights, pinned: where to fetch them, their size in bytes and their SHA-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Weights {
    /// The file name to keep them under.
    pub file: &'static str,
    /// A fixed revision: the file there never changes.
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// BiRefNet_lite (MIT) as ONNX, for 512 × 512 pixels, its numbers halved to 16 bits. The export is a third party's:
/// each of its weights was compared with the author's own file (see the README).
pub const WEIGHTS: Weights = Weights {
    file: "birefnet-lite-512.onnx",
    url: "https://huggingface.co/studioludens/birefnet-lite-512/resolve/962e67969ec6acec9c19fab76acee4f5e22e990c/onnx/model_fp16.onnx",
    bytes: 98_484_532,
    sha256: "eff9216bb2f9d3f023d9c2b7196845a7485739ab1f231593633e4d2344ffc516",
};

/// The least of a picture that must be subject, by the network's mask: one part in 2,000. With less there is none.
const LEAST: f64 = 1. / 2000.;

/// Why the network runs on the CPU (see [`device`]).
pub const CPU_WHY: &str = "rten, the network runtime, runs on the CPU only (SIMD, and every full-speed core natively); it has no GPU backend";

/// What runs the network for a [`Choice`]: the CPU, on rten's own thread pool natively (a thread for each physical
/// core, only the performance cores on a Mac). WebAssembly runs on one thread, or, built with threads, on as many as
/// its pool was started with. `gpu` is refused with the reason.
pub fn device(choice: Choice) -> Result<Ran, String> {
    let threads = rten::thread_pool().run(rayon::current_num_threads);
    match choice {
        Choice::Gpu => Err(format!("cutoutworks has no GPU path: {CPU_WHY}")),
        Choice::Cpu => Ok(Ran::cpu(threads, "asked for")),
        Choice::Auto => Ok(Ran::cpu(threads, CPU_WHY)),
    }
}

/// Why a picture can't be cut out.
#[derive(Debug)]
pub enum Error {
    /// The weights are not the pinned file.
    Weights(String),
    /// The network could not be loaded or run.
    Network(String),
    /// The picture's pixels are not width × height RGB or RGBA, or there are none.
    Pixels { len: usize, width: u32, height: u32 },
    /// Nothing in the picture stands out as its subject.
    NoSubject,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Weights(why) => write!(f, "weights: {why}"),
            Error::Network(why) => write!(f, "the network failed: {why}"),
            Error::Pixels { len, width, height } => write!(
                f,
                "{len} bytes are not the pixels of a {width}×{height} RGB or RGBA picture"
            ),
            Error::NoSubject => {
                f.write_str("no clear subject found: nothing stands out from the background")
            }
        }
    }
}

impl std::error::Error for Error {}

/// Check `data` against the pinned [`WEIGHTS`]: its size and SHA-256.
pub fn check(data: &[u8]) -> Result<(), String> {
    let Weights {
        file,
        bytes,
        sha256,
        ..
    } = WEIGHTS;
    if data.len() as u64 != bytes {
        return Err(format!(
            "{file} is {} bytes, not the pinned {bytes}",
            data.len()
        ));
    }
    let sha: String = Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if sha != sha256 {
        return Err(format!("{file} has SHA-256 {sha}, not the pinned {sha256}"));
    }
    Ok(())
}

/// A background colour from six hexadecimal digits (`ffffff`, or `#ffffff`).
pub fn colour(digits: &str) -> Result<[u8; 3], String> {
    let hex = digits.strip_prefix('#').unwrap_or(digits);
    // from_str_radix alone would take a sign.
    match u32::from_str_radix(hex, 16) {
        Ok(value) if hex.len() == 6 && !hex.starts_with('+') => {
            let [_, rgb @ ..] = value.to_be_bytes();
            Ok(rgb)
        }
        _ => Err("a colour is six hexadecimal digits, such as ffffff".into()),
    }
}

/// A picture's subject.
pub struct Cutout {
    /// The subject on nothing (RGBA), or on the background colour asked for (RGB), in the photo's size and colour
    /// profile. A pixel with none of the subject in it is clear black: the old background is not left in the file.
    pub picture: Picture,
    /// How much of each pixel is subject, 0 to 255, rows top to bottom.
    pub mask: Vec<u8>,
    /// How much of the picture is subject, 0 to 1.
    pub coverage: f64,
}

impl Cutout {
    /// The mask as a grey PNG.
    pub fn mask_png(&self) -> Result<Vec<u8>, imageworks::Error> {
        imageworks::grey_png(&self.mask, self.picture.width, self.picture.height)
    }
}

/// The network, loaded once; cut out as many pictures as you like with it.
pub struct Engine(Network);

impl Engine {
    /// Load the network from its bytes, checked against [`WEIGHTS`].
    pub fn new(weights: Vec<u8>) -> Result<Engine, Error> {
        check(&weights).map_err(Error::Weights)?;
        Network::load(weights).map(Engine).map_err(Error::Network)
    }

    /// Cut out the subject of `photo`, onto `background` (a colour in the photo's own profile) or onto nothing. What
    /// was already transparent stays so.
    pub fn cut(&self, photo: &Picture, background: Option<[u8; 3]>) -> Result<Cutout, Error> {
        // In 64 bits: a made-up size must not wrap round to match in WebAssembly's 32.
        let count = u64::from(photo.width) * u64::from(photo.height);
        let bytes = photo.pixels.len() as u64;
        let clear = count.checked_mul(4) == Some(bytes);
        if bytes == 0 || !(clear || count.checked_mul(3) == Some(bytes)) {
            return Err(Error::Pixels {
                len: photo.pixels.len(),
                width: photo.width,
                height: photo.height,
            });
        }
        let (width, height) = (photo.width as usize, photo.height as usize);
        let count = width * height;
        // A see-through pixel's hidden colour is nothing anyone saw: lay it on mid grey.
        let rgb: Cow<[u8]> = if clear {
            let over = |p: &[u8; 4]| {
                let a = u32::from(p[3]);
                [p[0], p[1], p[2]].map(|c| ((u32::from(c) * a + 128 * (255 - a) + 127) / 255) as u8)
            };
            photo
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(over)
                .collect()
        } else {
            Cow::Borrowed(&photo.pixels)
        };

        let mask = self.mask(&rgb, width, height)?;
        let found = mask.iter().filter(|&&a| a > 0.5).count();
        if (found as f64) < LEAST * mask.len() as f64 {
            return Err(Error::NoSubject);
        }
        let grid = refine::Grid::new(&rgb, width, height, &mask, SIDE);

        let channels = if background.is_some() { 3 } else { 4 };
        let mut pixels = vec![0u8; count * channels];
        let mut mask = vec![0u8; count];
        pixels
            .par_chunks_exact_mut(width * channels)
            .zip(mask.par_chunks_exact_mut(width))
            .enumerate()
            .for_each(|(y, (out, mask))| {
                let row = &rgb[y * width * 3..][..width * 3];
                grid.row(row, y, height, |x, a, mut colour| {
                    let mut a = a;
                    if clear {
                        let p = &photo.pixels[(y * width + x) * 4..][..4];
                        a *= f32::from(p[3]) / 255.;
                        if p[3] < 255 {
                            colour = [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.);
                        }
                    }
                    let byte = |v: f32| (v * 255.).round() as u8;
                    mask[x] = byte(a);
                    let to = &mut out[x * channels..][..channels];
                    match background {
                        Some(behind) => {
                            for c in 0..3 {
                                let b = f32::from(behind[c]) / 255.;
                                to[c] = byte(colour[c] * a + b * (1. - a));
                            }
                        }
                        None if mask[x] > 0 => {
                            to[..3].copy_from_slice(&colour.map(byte));
                            to[3] = mask[x];
                        }
                        None => {}
                    }
                });
            });
        let total: u64 = mask.par_iter().map(|&a| u64::from(a)).sum();
        Ok(Cutout {
            picture: Picture {
                width: photo.width,
                height: photo.height,
                pixels,
                icc: photo.icc.clone(),
                profile: photo.profile,
            },
            mask,
            coverage: total as f64 / 255. / count as f64,
        })
    }

    /// The network's own mask, a square of [`SIDE`] over the whole picture, 0 to 1.
    fn mask(&self, rgb: &[u8], width: usize, height: usize) -> Result<Vec<f32>, Error> {
        let logits = self
            .0
            .run(normalised(rgb, width, height))
            .map_err(Error::Network)?;
        Ok(logits.iter().map(|v| 1. / (1. + (-v).exp())).collect())
    }
}

/// The picture as the network was trained to see it: squeezed into a square, each colour around its average in
/// ImageNet, colours one after another.
fn normalised(rgb: &[u8], width: usize, height: usize) -> Vec<f32> {
    let small = resize(rgb, (width, height), (SIDE, SIDE));
    let scale = [(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)];
    let plane = |(c, (mean, spread)): (usize, (f32, f32))| {
        let values = small.iter().skip(c).step_by(3);
        values.map(move |&v| (f32::from(v) / 255. - mean) / spread)
    };
    scale.into_iter().enumerate().flat_map(plane).collect()
}

/// RGB pixels from one size to another, averaging when they shrink.
fn resize(rgb: &[u8], from: (usize, usize), to: (usize, usize)) -> Vec<u8> {
    if from == to {
        return rgb.to_vec();
    }
    let source = ImageRef::new(from.0 as u32, from.1 as u32, rgb, PixelType::U8x3)
        .expect("the pixels were counted");
    let mut out = Image::new(to.0 as u32, to.1 as u32, PixelType::U8x3);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
    Resizer::new()
        .resize(&source, &mut out, &options)
        .expect("both pictures are RGB");
    out.into_vec()
}
