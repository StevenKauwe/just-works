//! cutoutworks: the subject of a photo cut out of its background, natively and in WebAssembly.
//!
//! A neural network, [BiRefNet-V2](https://github.com/ZhengPeng7/BiRefNet-V2) (MIT and the DINOv3 License), says where
//! the subject is, on an engine of its own ([`birefnet`]): on the GPU, or on every core. Its mask is then sharpened
//! against the photo's own pixels and the old background's colour is taken out of the edges.
//!
//! The network's weights are not part of the crate. Fetch its authors' file, pinned by URL, size and SHA-256
//! ([`ORIGINAL`]), and pack it once into 4 bits a weight with a [`Packer`], as it arrives; the result ([`WEIGHTS`]) goes to
//! [`Engine::load`], which checks it against its own pin.
//!
//! ```no_run
//! # async fn cut() -> Result<(), Box<dyn std::error::Error>> {
//! use cutoutworks::{Choice, Engine, Format, Packer, Picture, Quality};
//!
//! let mut packer = Packer::default();
//! packer.push(&std::fs::read("model.safetensors")?)?;
//! let engine = Engine::load(packer.finish()?, Choice::Auto).await?;
//! let photo = Picture::decode(&std::fs::read("photo.jpg")?)?;
//! let cutout = engine.cut(&photo, None, None).await?;
//! std::fs::write("cutout.png", cutout.picture.encode(Format::Png, Quality::Fixed(80))?)?;
//! std::fs::write("mask.png", cutout.mask_png()?)?;
//! # Ok(())
//! # }
//! ```

mod pieces;
mod refine;
#[cfg(test)]
mod tests;

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
pub use imageworks::{Error as PictureError, Format, MAX_PIXELS, Picture, Profile, Quality};
use jw_device::Pick;
pub use jw_device::{Choice, Ran};
use rayon::prelude::*;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;
use std::sync::{Arc, Mutex, PoisonError};

/// A pinned file: its name, its size in bytes and its SHA-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Pin {
    pub file: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// BiRefNet-V2 as its authors publish it: all 312 million weights, at 16 bits.
pub const ORIGINAL: Pin = Pin {
    file: "model.safetensors",
    bytes: 624_812_566,
    sha256: "abf71017d322046558ef1422880b6da4044a6f9d7cda4a623cd678df312e2c51",
};

/// Where to fetch [`ORIGINAL`]: a fixed revision, so the file there never changes.
pub const URL: &str = "https://huggingface.co/ZhengPeng7/BiRefNet-V2-DIS5K/resolve/aac41a2f9b42a1a43b6b386f938c8dfbad41e91f/model.safetensors";

/// What a [`Packer`] makes of [`ORIGINAL`], the same bytes on every machine.
pub const WEIGHTS: Pin = Pin {
    file: "birefnet-v2-fp4.safetensors",
    bytes: 182_157_958,
    sha256: "baa3f081498343e9b646a1851a285c1669eaeef571841cd7c282dbe5319ee839",
};

/// How large a photo the network sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// Squeezed to 512 × 512: about five times as fast, and it misses more of what is thin or small.
    Small,
    /// Squeezed to 1024 × 1024, the size it was trained at.
    Middle,
    /// The photo's full size, for what is thin or small in a large photo: after a look at 1024 × 1024, one at each piece
    /// of the photo of that size with an edge of the subject in it. A photo over 4,096 pixels long is made that long;
    /// one under 2,048 gets the first look alone.
    Full,
}

impl Size {
    /// Side of the square the network sees at a time.
    const fn side(self) -> usize {
        match self {
            Size::Small => 512,
            Size::Middle | Size::Full => 1024,
        }
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Size::Small => "512",
            Size::Middle => "1024",
            Size::Full => "full",
        })
    }
}

impl FromStr for Size {
    type Err = String;
    fn from_str(size: &str) -> Result<Self, String> {
        match size {
            "512" => Ok(Size::Small),
            "1024" => Ok(Size::Middle),
            "full" => Ok(Size::Full),
            _ => Err(format!("{size} is not a size: 512, 1024 or full")),
        }
    }
}

/// The least longest side of a photo looked at closely: under it the pieces are little less than the whole, and changed
/// the mask for the worse as often as for the better.
const CLOSE: usize = 2048;
/// The most; a longer photo is made this long.
const LONGEST: usize = 4096;

/// The least of a picture that must be subject, by the network's mask: one part in 2,000. With less there is none.
const LEAST: f64 = 1. / 2000.;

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

impl Pin {
    /// Check a file of `bytes` bytes and this SHA-256 against this pin.
    fn check(&self, bytes: u64, sha256: Sha256) -> Result<(), Error> {
        if bytes != self.bytes {
            return Err(Error::Weights(format!(
                "{} is {bytes} bytes, not the pinned {}",
                self.file, self.bytes
            )));
        }
        let sha: String = sha256
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if sha != self.sha256 {
            return Err(Error::Weights(format!(
                "{} has SHA-256 {sha}, not the pinned {}",
                self.file, self.sha256
            )));
        }
        Ok(())
    }

    fn check_all(&self, data: &[u8]) -> Result<(), Error> {
        self.check(data.len() as u64, Sha256::new_with_prefix(data))
    }
}

/// Turns [`ORIGINAL`]'s bytes into [`WEIGHTS`]'s, checking both. Give it the file in pieces of any size, as they are
/// read or downloaded: it never holds all of it.
#[derive(Default)]
pub struct Packer {
    packer: birefnet::Packer,
    sha256: Sha256,
    bytes: u64,
}

impl Packer {
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.sha256.update(bytes);
        self.bytes += bytes.len() as u64;
        self.packer.push(bytes).map_err(Error::Weights)
    }

    pub fn finish(self) -> Result<Vec<u8>, Error> {
        ORIGINAL.check(self.bytes, self.sha256)?;
        let packed = self.packer.finish().map_err(Error::Weights)?;
        WEIGHTS.check_all(&packed)?;
        Ok(packed)
    }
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
    /// The longest side the photo had when the network saw it ([`Size`]). Where that is less than its own, the edges
    /// were sharpened on the photo itself.
    pub seen: usize,
}

impl Cutout {
    /// The mask as a grey PNG.
    pub fn mask_png(&self) -> Result<Vec<u8>, imageworks::Error> {
        imageworks::grey_png(&self.mask, self.picture.width, self.picture.height)
    }
}

/// The network, loaded once; cut out as many pictures as you like with it.
pub struct Engine {
    runs: Mutex<Runs>,
    choice: Choice,
}

/// Where the network is.
#[derive(Clone)]
enum Runs {
    /// With the weights' file, to go on on the CPU should the GPU fail.
    Gpu(Arc<birefnet::gpu::Network>, Arc<Vec<u8>>, Ran),
    Cpu(Arc<birefnet::Network>, Ran),
}

impl Runs {
    fn cpu(weights: &[u8], why: String) -> Result<Runs, Error> {
        let network = birefnet::Network::load(weights).map_err(Error::Network)?;
        Ok(Runs::Cpu(
            Arc::new(network),
            Ran::cpu(rayon::current_num_threads(), why),
        ))
    }

    /// How closely the network looks there unless told: in a browser without a GPU, [`Size::Middle`] would take most of a
    /// minute on one thread.
    fn size(&self) -> Size {
        match self {
            Runs::Cpu(..) if cfg!(target_arch = "wasm32") => Size::Small,
            _ => Size::Middle,
        }
    }
}

impl Engine {
    /// Load the network from [`WEIGHTS`]'s bytes, checked against that pin, onto what `choice` says: under `auto` the
    /// GPU if there is a real one, else every core.
    pub async fn load(weights: Vec<u8>, choice: Choice) -> Result<Engine, Error> {
        WEIGHTS.check_all(&weights)?;
        let runs = match choice.pick().await.map_err(Error::Network)? {
            Pick::Cpu(why) => Runs::cpu(&weights, why)?,
            Pick::Gpu(adapter) => {
                let ran = Ran::gpu(&adapter.get_info());
                match birefnet::gpu::Network::load(adapter, &weights).await {
                    Ok(network) => Runs::Gpu(Arc::new(network), Arc::new(weights), ran),
                    Err(e) => Runs::cpu(&weights, choice.fall_back(e).map_err(Error::Network)?)?,
                }
            }
        };
        Ok(Engine {
            runs: Mutex::new(runs),
            choice,
        })
    }

    fn runs(&self) -> Runs {
        self.runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// What the network runs on. Under `auto` a GPU that fails gives way to the CPU.
    pub fn ran(&self) -> Ran {
        match self.runs() {
            Runs::Gpu(_, _, ran) | Runs::Cpu(_, ran) => ran,
        }
    }

    /// Cut out the subject of `photo`, onto `background` (a colour in the photo's own profile) or onto nothing. What
    /// was already transparent stays so. Without a `size` it is [`Size::Middle`], or [`Size::Small`] on the CPU in a
    /// browser.
    pub async fn cut(
        &self,
        photo: &Picture,
        background: Option<[u8; 3]>,
        size: Option<Size>,
    ) -> Result<Cutout, Error> {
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

        let look = |side| resize(&rgb, PixelType::U8x3, (width, height), (side, side));
        let (mut mask, mut seen) = self.look(size, look).await?;
        let mut close = None;
        if size == Some(Size::Full) && width.max(height) >= CLOSE {
            let closer = self.closer(&rgb, (width, height), mask).await?;
            mask = closer.small();
            seen = closer.longest();
            close = Some(closer);
        }
        let found = mask.iter().filter(|&&a| a > 0.5).count();
        if (found as f64) < LEAST * mask.len() as f64 {
            return Err(Error::NoSubject);
        }
        let side = mask.len().isqrt();
        let grid = refine::Grid::new(&rgb, width, height, &mask, side);

        let channels = if background.is_some() { 3 } else { 4 };
        let mut pixels = vec![0u8; count * channels];
        let mut mask = vec![0u8; count];
        pixels
            .par_chunks_exact_mut(width * channels)
            .zip(mask.par_chunks_exact_mut(width))
            .enumerate()
            .for_each(|(y, (out, mask))| {
                let row = &rgb[y * width * 3..][..width * 3];
                let closer = close.as_ref().map(|c| c.row(y, (width, height)));
                grid.row(row, y, height, closer.as_deref(), |x, a, mut colour| {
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
            seen,
        })
    }

    /// Look again at the pieces of the photo with an edge of `whole`, the first look's mask, in them.
    async fn closer(
        &self,
        rgb: &[u8],
        size: (usize, usize),
        whole: Vec<f32>,
    ) -> Result<pieces::Close, Error> {
        let longest = size.0.max(size.1);
        let fit = |n: usize| match longest {
            ..=LONGEST => n,
            _ => (n * LONGEST).div_ceil(longest),
        };
        let (width, height) = (fit(size.0), fit(size.1));
        let photo = match longest {
            ..=LONGEST => Cow::Borrowed(rgb),
            _ => Cow::Owned(resize(rgb, PixelType::U8x3, size, (width, height))),
        };
        let mut pieces = pieces::Pieces::new(whole, width, height);
        for place in pieces.places() {
            let [x, y, w, h] = place;
            let piece = |side| {
                let rows = photo.chunks_exact(width * 3).skip(y).take(h);
                let piece: Vec<u8> = rows.flat_map(|r| &r[x * 3..][..w * 3]).copied().collect();
                resize(&piece, PixelType::U8x3, (w, h), (side, side))
            };
            let (mask, _) = self.look(Some(Size::Full), piece).await?;
            pieces.add(place, &mask);
        }
        Ok(pieces.finish())
    }

    /// Run the network once, on what `see` gives it: an RGB square of the side it is told. The mask, 0 to 1, and its side.
    async fn look(
        &self,
        size: Option<Size>,
        see: impl Fn(usize) -> Vec<u8>,
    ) -> Result<(Vec<f32>, usize), Error> {
        let side = |runs: &Runs| size.unwrap_or(runs.size()).side();
        let see = |side| normalised(&see(side));
        let mut runs = self.runs();
        if let Runs::Gpu(network, weights, _) = &runs {
            let side = side(&runs);
            match network.run(&see(side), side, side).await {
                Ok(logits) => return Ok((sigmoid(&logits), side)),
                Err(e) => {
                    let why = self.choice.fall_back(e).map_err(Error::Network)?;
                    runs = Runs::cpu(weights, why)?;
                    *self.runs.lock().unwrap_or_else(PoisonError::into_inner) = runs.clone();
                }
            }
        }
        let side = side(&runs);
        let Runs::Cpu(network, _) = runs else {
            unreachable!("a GPU that failed gave way to the CPU")
        };
        Ok((sigmoid(&network.run(see(side), side, side)), side))
    }
}

fn sigmoid(logits: &[f32]) -> Vec<f32> {
    logits.iter().map(|v| 1. / (1. + (-v).exp())).collect()
}

/// The pixels as the network was trained to see them: each colour around its average in ImageNet.
fn normalised(rgb: &[u8]) -> Vec<f32> {
    let scale = [(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)];
    rgb.iter()
        .zip(scale.iter().cycle())
        .map(|(&v, (mean, spread))| (f32::from(v) / 255. - mean) / spread)
        .collect()
}

/// Pixels from one size to another, averaging when they shrink.
fn resize(pixels: &[u8], kind: PixelType, from: (usize, usize), to: (usize, usize)) -> Vec<u8> {
    if from == to {
        return pixels.to_vec();
    }
    let source =
        ImageRef::new(from.0 as u32, from.1 as u32, pixels, kind).expect("the pixels were counted");
    let mut out = Image::new(to.0 as u32, to.1 as u32, kind);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
    Resizer::new()
        .resize(&source, &mut out, &options)
        .expect("both pictures are of one kind");
    out.into_vec()
}
