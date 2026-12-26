//! Pixels a caller already has, for file formats that hold pictures of their own (a PDF): shrunk, and coded as a bare
//! JPEG or as PNG image data.
use crate::score::Original;
use crate::{Error, Judged, MAX_PIXELS, MAX_SIDE, Quality, auto, jpeg, png, resize};
use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};
use rayon::prelude::*;

/// An 8-bit picture: grey, RGB, or RGBA with straight alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    picture: DynamicImage,
}

/// A JPEG, the quality it was coded at, and its score when a target chose that.
pub struct Coded {
    pub bytes: Vec<u8>,
    pub quality: u8,
    pub judged: Option<Judged>,
    /// How far the worst 8 × 8 block is from the pixels, as far as alpha shows it: a root mean square, from 0 to 255.
    /// The score is of the whole picture, and can miss the rough edges of a few letters on white.
    pub worst_block: f64,
}

const BLOCK: usize = 8;

/// See [`Coded::worst_block`].
fn worst_block(a: &[u8], b: &[u8], rgba: Option<&RgbaImage>, width: usize) -> f64 {
    let rows = width * BLOCK;
    let worst = a
        .par_chunks(rows * 3)
        .zip(b.par_chunks(rows * 3))
        .enumerate()
        .map(|(n, (a, b))| {
            let mut sums = vec![0.0f64; width.div_ceil(BLOCK)];
            let pixels = a.as_chunks::<3>().0.iter().zip(b.as_chunks::<3>().0);
            for (i, (a, b)) in pixels.enumerate() {
                let off = |c: usize| (i32::from(a[c]) - i32::from(b[c])).pow(2);
                let shown = rgba.map_or(1.0, |p| {
                    f64::from(p.as_raw()[(n * rows + i) * 4 + 3]) / 255.0
                });
                sums[i % width / BLOCK] += f64::from(off(0) + off(1) + off(2)) * shown * shown;
            }
            sums.into_iter().fold(0.0, f64::max)
        })
        .reduce(|| 0.0, f64::max);
    // A sliver at the edge counts for the part of a block it is.
    (worst / (3 * BLOCK * BLOCK) as f64).sqrt()
}

impl Pixels {
    /// `data` is `width` × `height` pixels of 1 (grey), 3 (RGB) or 4 (RGBA) bytes, rows from the top.
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Result<Self, Error> {
        let area = u64::from(width) * u64::from(height);
        if area > MAX_PIXELS || width.max(height) > MAX_SIDE {
            return Err(Error::TooLarge { width, height });
        }
        let picture = match (data.len() as u64).checked_div(area) {
            Some(1) => GrayImage::from_raw(width, height, data).map(DynamicImage::from),
            Some(3) => RgbImage::from_raw(width, height, data).map(DynamicImage::from),
            Some(4) => RgbaImage::from_raw(width, height, data).map(DynamicImage::from),
            _ => None,
        };
        // `from_raw` lets extra bytes pass.
        picture
            .filter(|p| p.as_bytes().len() as u64 == area * u64::from(p.color().channel_count()))
            .map(|picture| Self { picture })
            .ok_or_else(|| Error::Decode("the pixels don't fill the picture".into()))
    }

    pub fn width(&self) -> u32 {
        self.picture.width()
    }
    pub fn height(&self) -> u32 {
        self.picture.height()
    }
    pub fn channels(&self) -> u8 {
        self.picture.color().channel_count()
    }
    pub fn data(&self) -> &[u8] {
        self.picture.as_bytes()
    }

    /// Lanczos3 to `width` × `height`, each at least 1 and no larger than now. Clear pixels don't bleed into others.
    pub fn shrink(self, width: u32, height: u32) -> Result<Self, Error> {
        if !(1..=self.width()).contains(&width) || !(1..=self.height()).contains(&height) {
            return Err(Error::Options(format!(
                "{width}×{height} is not a smaller size of {}×{}",
                self.width(),
                self.height()
            )));
        }
        let picture = resize(self.picture, width, height)?;
        Ok(Self { picture })
    }

    /// A progressive JPEG with no colour profile: one component for grey, 4:2:0 for RGB. JPEG has no alpha, so the
    /// caller keeps that elsewhere; it counts here only in how a target judges the picture.
    pub fn jpeg(&self, quality: Quality) -> Result<Coded, Error> {
        quality.check()?;
        let (w, h) = (self.width() as usize, self.height() as usize);
        let rgb = self.picture.to_rgb8();
        let codec = if self.channels() == 1 {
            jpeg::Picture::grey(&rgb, w, h)
        } else {
            jpeg::Picture::new(&rgb, w, h, None)
        };
        let (coded, quality, judged) = match (quality, self.picture.as_rgba8()) {
            (Quality::Fixed(q), _) => (codec.code(q), q, None),
            (Quality::Target(t), None) => {
                let (coded, q, judged) = auto::search(&codec, &Original::new(&rgb, w, h), t);
                (coded, q, Some(judged))
            }
            (Quality::Target(t), Some(rgba)) => {
                let codec = Veiled {
                    codec: &codec,
                    rgba,
                };
                let (coded, q, judged) = auto::search(&codec, &Original::new(rgba, w, h), t);
                (coded, q, Some(judged))
            }
        };
        Ok(Coded {
            bytes: codec.write(&coded),
            quality,
            judged,
            worst_block: worst_block(&rgb, &codec.decoded(&coded), self.picture.as_rgba8(), w),
        })
    }

    /// The pixels without loss as a PNG's image data: a zlib stream of rows, each after the number of its filter. A PDF
    /// reads it as `/FlateDecode` with `/Predictor 15`.
    pub fn image_data(&self) -> Vec<u8> {
        let (w, h) = (self.width() as usize, self.height() as usize);
        png::image_data(self.data(), w, h, self.channels().into())
    }
}

/// A JPEG seen through the alpha that is kept beside it.
struct Veiled<'a> {
    codec: &'a jpeg::Picture<'a>,
    rgba: &'a RgbaImage,
}

impl auto::Codec for Veiled<'_> {
    type Coded = jpeg::Coded;
    const USUAL: &[(f64, f64)] = <jpeg::Picture<'_> as auto::Codec>::USUAL;
    fn code(&self, quality: u8) -> jpeg::Coded {
        self.codec.code(quality)
    }
    fn decoded(&self, coded: &mut jpeg::Coded) -> Vec<u8> {
        let rgb = self.codec.decoded(coded);
        rgb.as_chunks::<3>()
            .0
            .iter()
            .zip(self.rgba.pixels())
            .flat_map(|(p, a)| [p[0], p[1], p[2], a[3]])
            .collect()
    }
}
