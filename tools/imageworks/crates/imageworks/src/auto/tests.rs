use super::*;
use crate::{Format, Options, Quality, fit};
use image::{DynamicImage, GrayImage, ImageFormat, RgbImage, Rgba, RgbaImage};

fn png(picture: DynamicImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn noise(i: usize) -> u8 {
    (i.wrapping_mul(2_654_435_761) >> 13) as u8
}

/// Smooth, with grain on the right half.
fn photo(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| {
        let wave = ((x as f32 / 17.).sin() * (y as f32 / 23.).cos() * 70.) as i32;
        let grain = if x > w / 2 {
            i32::from(noise((y * w + x) as usize) / 12)
        } else {
            0
        };
        let v = 110 + wave + grain;
        image::Rgb([v, v * 3 / 4 + 30, 200 - v / 2].map(|v| v as u8))
    })
}

fn pictures() -> Vec<(&'static str, DynamicImage)> {
    let flat = |v| RgbImage::from_pixel(70, 50, image::Rgb(v));
    vec![
        ("photo", photo(333, 217).into()),
        ("one pixel", photo(1, 1).into()),
        ("one column", photo(1, 90).into()),
        ("one row", photo(90, 1).into()),
        ("tiny", photo(7, 5).into()),
        ("just enough", photo(8, 8).into()),
        ("a macroblock and one", photo(17, 17).into()),
        ("black", flat([0; 3]).into()),
        ("white", flat([255; 3]).into()),
        ("red", flat([255, 0, 0]).into()),
        (
            "grey",
            GrayImage::from_fn(61, 40, |x, y| image::Luma([(x * 3 + y) as u8])).into(),
        ),
        (
            "noise",
            RgbImage::from_fn(99, 65, |x, y| {
                image::Rgb([0, 1, 2].map(|c| noise((y * 297 + x * 3 + c) as usize)))
            })
            .into(),
        ),
        (
            "soft alpha",
            RgbaImage::from_fn(80, 61, |x, y| {
                Rgba([(x * 3) as u8, (y * 4) as u8, 90, (x * y / 19) as u8])
            })
            .into(),
        ),
        (
            "a hole",
            RgbaImage::from_fn(65, 47, |x, y| {
                let a = u8::from((20..40).contains(&x) && (9..30).contains(&y));
                Rgba([
                    200,
                    (x * 3) as u8,
                    noise((y * 65 + x) as usize),
                    255 - 255 * a,
                ])
            })
            .into(),
        ),
        (
            "nothing visible",
            RgbaImage::from_fn(33, 33, |x, y| Rgba([(x * y) as u8, 9, 9, 0])).into(),
        ),
        (
            "alpha in one pixel",
            RgbaImage::from_pixel(1, 1, Rgba([9, 200, 30, 128])).into(),
        ),
    ]
}

fn options(format: Format, quality: Quality) -> Options {
    Options {
        format,
        quality,
        ..Options::default()
    }
}

/// Every awkward picture in both formats: what the search says is what another decoder sees in the file.
#[test]
fn reports_the_file_it_returns() {
    for (name, picture) in pictures() {
        let source = png(picture.clone());
        for format in [Format::Jpeg, Format::Webp] {
            if format == Format::Jpeg && picture.color().has_alpha() {
                continue;
            }
            for target in [0., 40., 70., 90., 100.] {
                let what = format!("{name} as {} for {target}", format.as_str());
                let result = fit(&source, &options(format, Quality::Target(target))).unwrap();
                let (quality, judged) = (result.quality.unwrap(), result.judged.unwrap());
                // The same bytes as asking for that quality.
                let fixed = fit(&source, &options(format, Quality::Fixed(quality))).unwrap();
                assert!(fixed.bytes == result.bytes, "{what}");
                assert_eq!(fixed.quality, Some(quality));
                assert_eq!(fixed.judged, None);

                let decoded = image::load_from_memory(&result.bytes).unwrap();
                assert_eq!(decoded.width(), picture.width(), "{what}");
                assert_eq!(decoded.height(), picture.height(), "{what}");
                let score = |decoded: &DynamicImage| {
                    let (w, h) = (picture.width() as usize, picture.height() as usize);
                    if picture.color().has_alpha() {
                        Original::new(&picture.to_rgba8(), w, h).score(&decoded.to_rgba8())
                    } else {
                        Original::new(&picture.to_rgb8(), w, h).score(&decoded.to_rgb8())
                    }
                };
                let seen = score(&decoded);
                // Our reconstruction is this decoder's to the bit, so the score is too.
                assert_eq!(seen, judged.score, "{what}");
                if judged.met() {
                    if quality > 1 {
                        let below = options(format, Quality::Fixed(quality - 1));
                        let below = image::load_from_memory(&fit(&source, &below).unwrap().bytes);
                        assert!(score(&below.unwrap()) < target, "{what}");
                    }
                } else {
                    assert_eq!(quality, 100, "{what}");
                }
            }
        }
    }
}

#[test]
fn alpha_is_exact() {
    for (name, picture) in pictures() {
        let source = png(picture.clone());
        let result = fit(&source, &options(Format::Webp, Quality::Fixed(30))).unwrap();
        let decoded = image::load_from_memory(&result.bytes).unwrap();
        let picture = picture.to_rgba8();
        let clear = picture.pixels().any(|p| p[3] < 255);
        assert_eq!(decoded.color().has_alpha(), clear, "{name}");
        for (a, b) in picture.pixels().zip(decoded.to_rgba8().pixels()) {
            assert_eq!(a[3], b[3], "{name}");
        }
    }
}

#[test]
fn unreachable_target_says_so() {
    let source = png(pictures().remove(11).1);
    for format in [Format::Jpeg, Format::Webp] {
        let result = fit(&source, &options(format, Quality::Target(95.))).unwrap();
        assert_eq!(result.quality, Some(100));
        assert!(!result.judged.unwrap().met());
    }
}

#[test]
fn quality_is_checked() {
    let source = png(photo(9, 9).into());
    for quality in [
        Quality::Fixed(0),
        Quality::Fixed(101),
        Quality::Target(-0.1),
        Quality::Target(100.1),
        Quality::Target(f64::NAN),
    ] {
        let result = fit(&source, &options(Format::Webp, quality));
        assert!(
            matches!(result, Err(crate::Error::Options(_))),
            "{quality:?}"
        );
    }
    assert_eq!(Quality::target("high"), Ok(Quality::Target(70.)));
    assert_eq!(Quality::target("62.5"), Ok(Quality::Target(62.5)));
    for s in ["", "High", "nan", "inf", "-1", "101", "7O"] {
        assert!(Quality::target(s).is_err(), "{s}");
    }
}

/// A made-up codec whose score is any curve we like.
struct Curve([f64; 101]);
impl Codec for (Curve, Original) {
    type Coded = u8;
    const USUAL: &[(f64, f64)] = &[(0., 1.), (100., 100.)];
    fn code(&self, quality: u8) -> u8 {
        quality
    }
    fn decoded(&self, quality: &mut u8) -> Vec<u8> {
        // A flat picture that is off by more the lower the curve.
        vec![(self.0.0[usize::from(*quality)]) as u8; 192]
    }
}

#[test]
fn search_ends_on_any_curve() {
    let original = || Original::new(&[128; 192], 8, 8);
    let curves: [&dyn Fn(usize) -> f64; 6] = [
        &|_| 128.,
        &|_| 0.,
        &|q| q as f64 * 1.28,
        &|q| if q < 97 { 0. } else { 128. },
        &|q| if q < 2 { 0. } else { 128. },
        // Up and down.
        &|q| 128. - f64::from(noise(q)) / 3.,
    ];
    for (n, curve) in curves.iter().enumerate() {
        let codec = (Curve(std::array::from_fn(curve)), original());
        for target in 0..=100 {
            let target = f64::from(target);
            let score = |q: u8| codec.1.score(&codec.decoded(&mut { q }));
            let (coded, quality, judged) = search(&codec, &codec.1, target);
            assert_eq!(coded, quality);
            assert_eq!(judged.score, score(quality), "curve {n}, {target}");
            if judged.met() {
                assert!(
                    quality == 1 || score(quality - 1) < target,
                    "curve {n}, {target}"
                );
            } else {
                assert_eq!(quality, 100, "curve {n}, {target}");
            }
        }
    }
}

#[test]
fn threads_do_not_change_the_file() {
    let source = png(photo(500, 390).into());
    let make = || {
        [Quality::Fixed(75), Quality::Target(75.)]
            .map(|q| fit(&source, &options(Format::Webp, q)).unwrap())
            .map(|f| (f.bytes, f.quality, f.judged))
    };
    let expected = make();
    for threads in [1, 2, 7] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        assert!(pool.install(make) == expected, "{threads}");
    }
}

/// Faint grain on flat colours, where a low quality can look closer than a middling one, held against every quality
/// there is.
#[test]
fn calm_pictures_against_every_quality() {
    use rayon::prelude::*;
    let (w, h) = (320, 240);
    // Near enough to a normal distribution, from -6 to 6 with a deviation of 1.
    let grain = |x: u32, y: u32, c: usize| {
        let at = ((y * w + x) as usize * 3 + c) * 12;
        (at..at + 12)
            .map(|i| f64::from(noise(i)) / 255.)
            .sum::<f64>()
            - 6.
    };
    let draw = |at: &dyn Fn(u32, u32) -> [f64; 3]| {
        RgbImage::from_fn(w, h, |x, y| image::Rgb(at(x, y).map(|v| v.round() as u8)))
    };
    let pictures = [
        (
            "nearly black",
            draw(&|x, y| [0, 1, 2].map(|c| (1.5 + grain(x, y, c)).clamp(0., 3.))),
        ),
        (
            "grey, coloured grain",
            draw(&|x, y| [0, 1, 2].map(|c| 128. + grain(x, y, c))),
        ),
        (
            "light grey, grey grain",
            draw(&|x, y| [240. + 2. * grain(x, y, 0); 3]),
        ),
        (
            "sky",
            draw(&|x, y| {
                let (down, grain) = (f64::from(y) / f64::from(h), 0.7 * grain(x, y, 0));
                [90. + 90. * down, 140. + 70. * down, 220. + 20. * down].map(|v| v + grain)
            }),
        ),
        (
            "a busy corner",
            draw(&|x, y| {
                let size = if x < 60 && y < 60 { 10. } else { 1.5 };
                [0, 1, 2].map(|c| 90. + size * grain(x, y, c))
            }),
        ),
    ];
    for (name, picture) in pictures {
        let source = png(picture.clone().into());
        let original = Original::new(&picture, w as usize, h as usize);
        assert!(original.calm(), "{name}");
        for format in [Format::Jpeg, Format::Webp] {
            let every: Vec<(f64, usize)> = (1..=100)
                .into_par_iter()
                .map(|q| {
                    let file = fit(&source, &options(format, Quality::Fixed(q))).unwrap();
                    let decoded = image::load_from_memory(&file.bytes).unwrap().to_rgb8();
                    (original.score(&decoded), file.bytes.len())
                })
                .collect();
            for target in [50., 60., 70., 80., 85., 88., 90., 95.] {
                let what = format!("{name} as {} for {target}", format.as_str());
                let result = fit(&source, &options(format, Quality::Target(target))).unwrap();
                let hits = every.iter().filter(|e| e.0 >= target);
                let Some(least) = hits.map(|e| e.1).min() else {
                    assert!(!result.judged.unwrap().met(), "{what}");
                    continue;
                };
                if !result.judged.unwrap().met() {
                    // Only a peak between the steps of the climb can hide, and none here passes by half a point.
                    assert!(every.iter().all(|e| e.0 < target + 0.5), "{what}");
                    continue;
                }
                let times = result.bytes.len() as f64 / least as f64;
                // The worst here is the sky as WebP for 80, at 1.37 times the smallest.
                assert!(times < 1.5, "{what}: {times}");
            }
        }
    }
}

#[test]
fn photos_are_not_calm() {
    let busy = |picture: &DynamicImage| {
        let rgb = picture.to_rgb8();
        !Original::new(&rgb, rgb.width() as usize, rgb.height() as usize).calm()
    };
    assert!(busy(&photo(333, 217).into()));
    assert!(busy(&photo(17, 17).into()));
    assert!(!busy(&RgbImage::new(1, 1).into()));
}
