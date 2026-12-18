use image::{Rgb, RgbImage};

pub(crate) fn fit([w, h]: [u32; 2], limit: u32) -> [u32; 2] {
    let long = w.max(h);
    if long <= limit {
        return [w, h];
    }
    [w, h].map(|n| {
        ((u64::from(n) * u64::from(limit) + u64::from(long / 2)) / u64::from(long)).max(1) as u32
    })
}

pub(crate) fn reference_crop([rw, rh]: [u32; 2], [pw, ph]: [u32; 2]) -> Result<[u32; 4], String> {
    let reference_aspect = f64::from(rw) / f64::from(rh);
    let painting_aspect = f64::from(pw) / f64::from(ph);
    let w = rw.min((f64::from(rh) * painting_aspect).round().max(1.0) as u32);
    let h = rh.min((f64::from(rw) / painting_aspect).round().max(1.0) as u32);
    let (x, y) = ((rw - w) / 2, (rh - h) / 2);
    // With an odd trim the right or bottom edge loses the extra pixel.
    if u64::from(rw - w - x) * 100 > u64::from(rw) * 6
        || u64::from(rh - h - y) * 100 > u64::from(rh) * 6
    {
        return Err(format!(
            "reference aspect ratio {reference_aspect:.6} ({rw}x{rh}) and painting aspect ratio {painting_aspect:.6} ({pw}x{ph}) require a crop over 6% per edge"
        ));
    }
    Ok([x, y, w, h])
}

/// Exact integral of piecewise-constant source pixels over each output pixel.
/// In units of 1/destination-width and 1/destination-height all overlaps are integers.
pub(crate) fn area_resize<const N: usize>(
    from: [u32; 2],
    to: [u32; 2],
    sample: impl Fn(u32, u32) -> [f64; N],
) -> Vec<[f64; N]> {
    let [sw, sh] = from.map(u64::from);
    let [dw, dh] = to.map(u64::from);
    let mut pixels = Vec::with_capacity((dw * dh) as usize);
    let area = (sw * sh) as f64;
    for y in 0..dh {
        let (top, bottom) = (y * sh, (y + 1) * sh);
        for x in 0..dw {
            if from == to {
                pixels.push(sample(x as u32, y as u32));
                continue;
            }
            let (left, right) = (x * sw, (x + 1) * sw);
            let mut sum = [0.0; N];
            for sy in top / dh..bottom.div_ceil(dh) {
                let dy = bottom.min((sy + 1) * dh) - top.max(sy * dh);
                for sx in left / dw..right.div_ceil(dw) {
                    let dx = right.min((sx + 1) * dw) - left.max(sx * dw);
                    let weight = (dx * dy) as f64;
                    for (acc, v) in sum.iter_mut().zip(sample(sx as u32, sy as u32)) {
                        *acc += weight * v;
                    }
                }
            }
            pixels.push(sum.map(|v| v / area));
        }
    }
    pixels
}

pub(crate) fn working_rgb(
    image: &RgbImage,
    [x, y, w, h]: [u32; 4],
    size: [u32; 2],
) -> Vec<[f64; 3]> {
    area_resize([w, h], size, |sx, sy| {
        image.get_pixel(x + sx, y + sy).0.map(f64::from)
    })
}

fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + t * (b[i] - a[i]))
}

fn rgb8(rgb: [f64; 3]) -> Rgb<u8> {
    Rgb(rgb.map(|v| v.round() as u8))
}

pub(crate) fn diagnostic(
    reference: &[[f64; 3]],
    painting: &[[f64; 3]],
    delta: &[f64],
    [w, h]: [u32; 2],
    cell_ids: &[usize],
) -> RgbImage {
    const PAPER: [f64; 3] = [243.0, 234.0, 214.0];
    const RUST: [f64; 3] = [163.0, 61.0, 36.0];
    const INK: [f64; 3] = [54.0, 36.0, 15.0];
    let mut image = RgbImage::from_pixel(3 * w + 24, h, rgb8(PAPER));
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let line = x == 0
                || y == 0
                || x == w - 1
                || y == h - 1
                || cell_ids[i - 1] != cell_ids[i]
                || cell_ids[i - w as usize] != cell_ids[i];
            let heat = mix(PAPER, RUST, (delta[i] / 20.0).min(1.0));
            for (panel, colour) in [reference[i], painting[i], heat].into_iter().enumerate() {
                image.put_pixel(
                    x + panel as u32 * (w + 12),
                    y,
                    rgb8(if line { mix(colour, INK, 0.4) } else { colour }),
                );
            }
        }
    }
    image
}

/// Resize a reference to canvas coordinates and overlay alternating four-pixel dashes.
pub fn coordinate_grid(image: &RgbImage, width: u32, step: u32) -> Result<RgbImage, String> {
    let (sw, sh) = image.dimensions();
    if sw == 0 || sh == 0 || width == 0 || step == 0 {
        return Err("image dimensions, width and step must be positive".into());
    }
    let height = ((u64::from(width) * u64::from(sh) + u64::from(sw / 2)) / u64::from(sw)).max(1);
    let height = u32::try_from(height).map_err(|_| "output height exceeds PNG dimensions")?;
    if u64::from(width) * u64::from(height) > isize::MAX as u64 / 3 {
        return Err("output dimensions exceed the RGB buffer size".into());
    }
    let on_line = |i: u32| i.is_multiple_of(step) || (i % step == 1 && (i - 1).is_multiple_of(100));
    let draw = |x, y, colour| {
        let along = if on_line(x) {
            y
        } else if on_line(y) {
            x
        } else {
            return rgb8(colour);
        };
        let ink = if (along / 4).is_multiple_of(2) {
            0.0
        } else {
            255.0
        };
        rgb8(mix(colour, [ink; 3], 0.5))
    };
    if width <= sw {
        let pixels = working_rgb(image, [0, 0, sw, sh], [width, height]);
        return Ok(RgbImage::from_fn(width, height, |x, y| {
            draw(x, y, pixels[y as usize * width as usize + x as usize])
        }));
    }
    let position = |i: u32, src: u32, dst: u32| {
        ((f64::from(i) + 0.5) * f64::from(src) / f64::from(dst) - 0.5)
            .clamp(0.0, f64::from(src - 1))
    };
    Ok(RgbImage::from_fn(width, height, |x, y| {
        let (sx, sy) = (position(x, sw, width), position(y, sh, height));
        let (x0, y0) = (sx as u32, sy as u32);
        let (x1, y1) = ((x0 + 1).min(sw - 1), (y0 + 1).min(sh - 1));
        let pixel = |x, y| image.get_pixel(x, y).0.map(f64::from);
        let top = mix(pixel(x0, y0), pixel(x1, y0), sx.fract());
        let bottom = mix(pixel(x0, y1), pixel(x1, y1), sx.fract());
        draw(x, y, mix(top, bottom, sy.fract()))
    }))
}
