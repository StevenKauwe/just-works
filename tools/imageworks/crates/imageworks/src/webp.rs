//! Lossy WebP files: a VP8 frame, its alpha and its colour profile in a RIFF container.
use crate::vp8::encode::{Coding, Source, encode};
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder};
use rayon::prelude::*;

/// A picture ready to be coded at any quality.
pub(crate) struct Picture<'a> {
    source: Source,
    alpha: Option<Alpha>,
    icc: Option<&'a [u8]>,
    width: usize,
    height: usize,
}

struct Alpha {
    samples: Vec<u8>,
    /// The body of the `ALPH` chunk.
    coded: Vec<u8>,
}

impl<'a> Picture<'a> {
    /// `pixels` has 3 channels, or 4 with alpha last. Alpha is kept exactly.
    pub fn new(pixels: &[u8], width: usize, height: usize, icc: Option<&'a [u8]>) -> Self {
        let (source, alpha) = rayon::join(
            || Source::new(pixels, width, height),
            || {
                (pixels.len() == width * height * 4).then(|| {
                    let samples: Vec<u8> =
                        pixels.as_chunks::<4>().0.par_iter().map(|p| p[3]).collect();
                    let coded = alpha_chunk(&samples, width, height);
                    Alpha { samples, coded }
                })
            },
        );
        Self {
            source,
            alpha,
            icc,
            width,
            height,
        }
    }

    /// Code it at `quality` (1 to 100). `keep` what [`Self::decoded`] needs.
    pub fn code(&self, quality: u8, keep: bool) -> Coding<'_> {
        encode(&self.source, quality, keep)
    }

    /// The pixels a decoder makes of `coding`.
    pub fn decoded(&self, coding: &mut Coding<'_>) -> Vec<u8> {
        let alpha = self.alpha.as_ref().map(|a| &a.samples[..]);
        coding.picture(alpha).into_bytes()
    }

    pub fn write(&self, coding: &Coding<'_>) -> Vec<u8> {
        let frame = coding.write();
        let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
        if self.alpha.is_some() || self.icc.is_some() {
            let flags = u8::from(self.icc.is_some()) << 5 | u8::from(self.alpha.is_some()) << 4;
            let mut body = vec![flags, 0, 0, 0];
            for side in [self.width, self.height] {
                body.extend_from_slice(&(side as u32 - 1).to_le_bytes()[..3]);
            }
            chunk(&mut out, b"VP8X", &body);
        }
        if let Some(icc) = self.icc {
            chunk(&mut out, b"ICCP", icc);
        }
        if let Some(alpha) = &self.alpha {
            chunk(&mut out, b"ALPH", &alpha.coded);
        }
        chunk(&mut out, b"VP8 ", &frame);
        let size = out.len() as u32 - 8;
        out[4..8].copy_from_slice(&size.to_le_bytes());
        out
    }
}

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(name);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
}

/// Alpha as a lossless WebP picture without its header, or as it is when that is no smaller.
fn alpha_chunk(samples: &[u8], width: usize, height: usize) -> Vec<u8> {
    // RIFF, size, WEBP, VP8L, size; then one byte of signature and four of width, height, alpha and version.
    const HEADER: usize = 20 + 5;
    let mut file = Vec::new();
    WebPEncoder::new_lossless(&mut file)
        .write_image(samples, width as u32, height as u32, ExtendedColorType::L8)
        .expect("a grey picture within WebP's limits");
    let size = u32::from_le_bytes(file[16..20].try_into().unwrap()) as usize;
    let packed = &file[HEADER..20 + size];
    let (method, body) = if packed.len() < samples.len() {
        (1, packed)
    } else {
        (0, samples)
    };
    let mut out = Vec::with_capacity(body.len() + 1);
    out.push(method);
    out.extend_from_slice(body);
    out
}
