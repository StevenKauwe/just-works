//! Four-tap chroma interpolation with the same rounding as image-webp.
use super::Frame;
use image::{DynamicImage, ImageDecoder};
use rayon::prelude::*;
use std::io::Cursor;

impl Frame {
    pub fn render(&self, alpha: Option<&[u8]>) -> DynamicImage {
        let (w, h) = (self.width as u32, self.height as u32);
        if let Some(a) = alpha {
            let mut img = image::RgbaImage::new(w, h);
            self.rows::<4>(&mut img, Some(a));
            img.into()
        } else {
            let mut img = image::RgbImage::new(w, h);
            self.rows::<3>(&mut img, None);
            img.into()
        }
    }

    fn rows<const N: usize>(&self, out: &mut [u8], alpha: Option<&[u8]>) {
        let [y, u, v] = &self.planes;
        let w = self.width;
        let stride = w.next_multiple_of(16);
        let cw = w.div_ceil(2);
        out.par_chunks_mut(w * N * 16)
            .enumerate()
            .for_each(|(band, rows)| {
                let mut cb = vec![0; cw * 2];
                let mut cr = vec![0; cw * 2];
                for (i, row) in rows.chunks_exact_mut(w * N).enumerate() {
                    let r = band * 16 + i;
                    let near = r / 2;
                    let far = if r % 2 == 0 {
                        near.saturating_sub(1)
                    } else {
                        (near + 1).min(self.height.div_ceil(2) - 1)
                    };
                    let chroma = |src: &[u8], dest: &mut [u8]| {
                        let a = &src[near * (stride / 2)..][..cw];
                        let b = &src[far * (stride / 2)..][..cw];
                        upsample(a, b, dest);
                    };
                    chroma(&u.pixels, &mut cb);
                    chroma(&v.pixels, &mut cr);
                    let pixels = row.as_chunks_mut::<N>().0;
                    for (((px, &l), &b), &c) in pixels
                        .iter_mut()
                        .zip(&y.pixels[r * stride..])
                        .zip(&cb)
                        .zip(&cr)
                    {
                        let mul = |v: u8, k: i32| (i32::from(v) * k) >> 8;
                        let l = mul(l, 19077);
                        let clip = |v: i32| (v >> 6).clamp(0, 255) as u8;
                        px[0] = clip(l + mul(c, 26149) - 14234);
                        px[1] = clip(l - mul(b, 6419) - mul(c, 13320) + 8708);
                        px[2] = clip(l + mul(b, 33050) - 17685);
                    }
                    if let Some(a) = alpha {
                        for (px, &value) in pixels.iter_mut().zip(&a[r * w..]) {
                            px[3] = value;
                        }
                    }
                }
            });
    }
}

fn upsample(a: &[u8], b: &[u8], out: &mut [u8]) {
    let vertical = |x: u8, y: u8| 3 * u16::from(x) + u16::from(y);
    let end = a.len() - 1;
    out[0] = ((vertical(a[0], b[0]) + 2) >> 2) as u8;
    for ((pair, a), b) in out[1..]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(a.windows(2))
        .zip(b.windows(2))
    {
        let left = vertical(a[0], b[0]);
        let right = vertical(a[1], b[1]);
        pair[0] = ((3 * left + right + 8) >> 4) as u8;
        pair[1] = ((left + 3 * right + 8) >> 4) as u8;
    }
    out[2 * end + 1] = ((vertical(a[end], b[end]) + 2) >> 2) as u8;
}

/// Compressed ALPH is the green plane of a VP8L stream with implicit
/// dimensions. Restore its header to reuse image-webp's lossless decoder.
pub(super) fn alpha(
    data: &[u8],
    width: usize,
    height: usize,
    mut limits: image::Limits,
) -> Option<Vec<u8>> {
    let (&flags, body) = data.split_first()?;
    if flags & 0x30 > 0x10 {
        return None;
    }
    limits.reserve_usize(width * height).ok()?;
    let mut samples = match flags & 3 {
        0 => body.get(..width * height)?.to_vec(),
        1 => {
            limits.reserve_usize(body.len().checked_add(26)?).ok()?;
            let len = body.len() as u32 + 5;
            let header = (width as u32 - 1) | ((height as u32 - 1) << 14) | (1 << 28);
            let mut file = Vec::with_capacity(body.len() + 26);
            file.extend(b"RIFF");
            file.extend((12 + len + (len & 1)).to_le_bytes());
            file.extend(b"WEBPVP8L");
            file.extend(len.to_le_bytes());
            file.push(0x2f);
            file.extend(header.to_le_bytes());
            file.extend(body);
            if len & 1 != 0 {
                file.push(0);
            }
            let decoder =
                image::codecs::webp::WebPDecoder::new(Cursor::new(file.as_slice())).ok()?;
            let mut rgba = vec![0; width * height * 4];
            decoder.read_image(&mut rgba).ok()?;
            rgba.as_chunks::<4>().0.iter().map(|p| p[1]).collect()
        }
        _ => return None,
    };
    let filter = (flags >> 2) & 3;
    if filter != 0 {
        for i in 1..width {
            samples[i] = samples[i].wrapping_add(samples[i - 1]);
        }
        for r in 1..height {
            let (above, line) = samples.split_at_mut(r * width);
            let prev = &above[above.len() - width..];
            line[0] = line[0].wrapping_add(prev[0]);
            for x in 1..width {
                let p = match filter {
                    1 => line[x - 1],
                    2 => prev[x],
                    _ => (i16::from(line[x - 1]) + i16::from(prev[x]) - i16::from(prev[x - 1]))
                        .clamp(0, 255) as u8,
                };
                line[x] = line[x].wrapping_add(p);
            }
        }
    }
    Some(samples)
}
