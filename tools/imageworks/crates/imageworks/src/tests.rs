use super::*;
use Format::*;
use image::{Rgb, RgbImage, Rgba, RgbaImage, codecs::jpeg::JpegEncoder, load_from_memory};
use jpeg_encoder::{ColorType, Encoder};
use std::fs;

fn options(format: Format, side: u32) -> Options {
    Options {
        format,
        max_width: side,
        max_height: side,
        ..Options::default()
    }
}
fn file(picture: DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, format).unwrap();
    out.into_inner()
}

fn random(seed: &mut u32) -> u32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed
}

fn gradient(w: u32, h: u32, noise: u32) -> RgbImage {
    let mut seed = 12345;
    RgbImage::from_fn(w, h, |x, y| {
        let n = random(&mut seed) % (noise + 1);
        Rgb([
            (x * (255 - noise) / (w - 1) + n) as u8,
            (y * (255 - noise) / (h - 1) + n) as u8,
            (80 + n / 2) as u8,
        ])
    })
}
fn alpha(radius: u32) -> Vec<u8> {
    let pixels = RgbaImage::from_fn(200, 150, |x, y| {
        let clear = x.abs_diff(100).pow(2) + y.abs_diff(75).pow(2) < radius.pow(2);
        Rgba([x as u8, y as u8, 128, if clear { 0 } else { 255 }])
    });
    file(pixels.into(), ImageFormat::Png)
}

fn profile(space: &[u8; 4]) -> Vec<u8> {
    let mut p = vec![0; 132];
    p[..4].copy_from_slice(&132u32.to_be_bytes());
    p[12..16].copy_from_slice(b"mntr");
    p[16..20].copy_from_slice(space);
    p[36..40].copy_from_slice(b"acsp");
    p
}

fn tiff(o: u8) -> Vec<u8> {
    let mut t = b"MM\0*\0\0\0\x08\0\x02".to_vec();
    t.extend([1, 14, 0, 2, 0, 0, 0, 12, 0, 0, 0, 38]); // ImageDescription
    t.extend([1, 18, 0, 3, 0, 0, 0, 1, 0, o, 0, 0]);
    t.extend([0; 4]);
    t.extend(b"GPS PLANTED\0");
    t
}
fn segment(code: u8, data: &[u8]) -> Vec<u8> {
    let mut s = vec![255, code];
    s.extend(((data.len() + 2) as u16).to_be_bytes());
    s.extend(data);
    s
}
fn jpeg(rgb: &RgbImage, o: u8, icc: Option<Vec<u8>>) -> Vec<u8> {
    let mut data = vec![];
    let mut encoder = JpegEncoder::new_with_quality(&mut data, 90);
    if let Some(p) = icc {
        encoder.set_icc_profile(p).unwrap();
    }
    encoder.encode_image(rgb).unwrap();
    let mut exif = b"Exif\0\0".to_vec();
    exif.extend(tiff(o));
    data.splice(2..2, segment(0xe1, &exif));
    data
}

#[test]
#[ignore]
fn write_fixtures() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    fs::create_dir_all(&dir).unwrap();
    for (name, data) in [
        (
            "oriented.jpg",
            jpeg(&gradient(320, 240, 32), 6, Some(profile(b"RGB "))),
        ),
        ("alpha.png", alpha(30)),
        (
            "photo.webp",
            file(gradient(200, 150, 0).into(), ImageFormat::WebP),
        ),
    ] {
        assert!(data.len() < 60000, "{name} {}", data.len());
        fs::write(dir.join(name), data).unwrap();
    }
}

#[test]
fn sizes() {
    for (w, h, b, expected) in [
        (4000, 3000, 2048, (2048, 1536)),
        (3000, 4000, 2048, (1536, 2048)),
        (1000, 10, 100, (100, 1)),
        (10, 1000, 100, (1, 100)),
        (640, 480, 2048, (640, 480)),
        (1, 1, 2048, (1, 1)),
        (997, 991, 500, (500, 497)),
    ] {
        assert_eq!(target(w, h, b, b), expected);
    }
}

#[test]
fn orientations() {
    let colors = [[255u8, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]];
    let rgb = RgbImage::from_fn(64, 32, |x, y| Rgb(colors[(x / 32 + 2 * (y / 16)) as usize]));
    for (i, corners) in [
        [0, 1, 2, 3],
        [1, 0, 3, 2],
        [3, 2, 1, 0],
        [2, 3, 0, 1],
        [0, 2, 1, 3],
        [2, 0, 3, 1],
        [3, 1, 2, 0],
        [1, 3, 0, 2],
    ]
    .into_iter()
    .enumerate()
    {
        let o = i as u8 + 1;
        let data = jpeg(&rgb, o, None);
        let result = fit(&data, &options(Png, 2048)).unwrap();
        assert_eq!(result.orientation, u16::from(o));
        let (w, h) = if o >= 5 { (32, 64) } else { (64, 32) };
        assert_eq!((result.source_width, result.source_height), (w, h));
        let pixels = load_from_memory(&result.bytes).unwrap().into_rgb8();
        assert_eq!(pixels.dimensions(), (w, h));
        for ((x, y), index) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)]
            .into_iter()
            .zip(corners)
        {
            for (a, b) in pixels[(x, y)].0.into_iter().zip(colors[index]) {
                assert!(a.abs_diff(b) <= 40, "orientation {o}");
            }
        }
        if o == 6 {
            for (width, expected) in [(16, (8, 16)), (6, (6, 12))] {
                let small = fit(
                    &data,
                    &Options {
                        max_width: width,
                        ..options(Png, 16)
                    },
                )
                .unwrap();
                assert_eq!((small.width, small.height), expected);
            }
        }
    }
}

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut c = (data.len() as u32).to_be_bytes().to_vec();
    c.extend(kind);
    c.extend(data);
    let mut crc = !0u32;
    for &b in &c[4..] {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & (crc & 1).wrapping_neg());
        }
    }
    c.extend((!crc).to_be_bytes());
    c
}

pub(super) fn riff(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut c = kind.to_vec();
    c.extend((data.len() as u32).to_le_bytes());
    c.extend(data);
    if data.len() % 2 == 1 {
        c.push(0);
    }
    c
}
fn planted_webp() -> Vec<u8> {
    let base = file(gradient(24, 16, 0).into(), ImageFormat::WebP);
    assert_eq!(&base[12..16], b"VP8L");
    let mut body = b"WEBP".to_vec();
    body.extend(riff(b"VP8X", &[12, 0, 0, 0, 23, 0, 0, 15, 0, 0]));
    body.extend(&base[12..]);
    body.extend(riff(b"EXIF", &tiff(1)));
    body.extend(riff(b"XMP ", b"PLANTED"));
    riff(b"RIFF", &body)
}
fn decoder(bytes: &[u8]) -> impl ImageDecoder + '_ {
    ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .unwrap()
        .into_decoder()
        .unwrap()
}

#[test]
fn metadata() {
    let rgb = gradient(24, 16, 0);
    let mut jpg = jpeg(&rgb, 1, None);
    jpg.splice(
        2..2,
        [
            segment(0xe1, b"http://ns.adobe.com/xap/1.0/\0PLANTED"),
            segment(0xfe, b"PLANTED"),
        ]
        .concat(),
    );
    let mut png = file(rgb.into(), ImageFormat::Png);
    png.splice(
        33..33,
        [
            chunk(b"tEXt", b"Author\0PLANTED"),
            chunk(b"iTXt", b"Note\0\0\0\0\0PLANTED"),
            chunk(b"eXIf", &tiff(1)),
        ]
        .concat(),
    );
    for input in [jpg, png, planted_webp()] {
        for format in [Jpeg, Png, Webp] {
            let result = fit(&input, &options(format, 2048)).unwrap();
            assert!(!result.bytes.windows(7).any(|w| w == b"PLANTED"));
            assert_eq!(decoder(&result.bytes).exif_metadata().unwrap(), None);
        }
    }
}

#[test]
fn profiles() {
    for (icc, status) in [
        (Some(profile(b"RGB ")), Profile::Kept),
        (Some(profile(b"GRAY")), Profile::Dropped),
        (None, Profile::None),
    ] {
        let input = jpeg(&gradient(24, 16, 0), 1, icc.clone());
        for format in [Jpeg, Png, Webp] {
            let result = fit(&input, &options(format, 2048)).unwrap();
            assert_eq!(result.profile, status);
            assert_eq!(
                decoder(&result.bytes).icc_profile().unwrap(),
                icc.clone().filter(|_| status == Profile::Kept)
            );
        }
    }
}

#[test]
fn refused() {
    let opts = Options::default();
    let mut jpg = vec![];
    Encoder::new(&mut jpg, 80)
        .encode(&[0; 256], 8, 8, ColorType::Cmyk)
        .unwrap();
    assert!(matches!(fit(&jpg, &opts), Err(Error::Cmyk)));
    let mut png = file(RgbImage::new(1, 1).into(), ImageFormat::Png);
    let mut apng = png.clone();
    apng.splice(33..33, chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]));
    assert!(matches!(fit(&apng, &opts), Err(Error::Animated)));
    let mut webp = planted_webp();
    webp[20] |= 2;
    assert!(matches!(fit(&webp, &opts), Err(Error::Animated)));
    let mut header = png[16..29].to_vec();
    header[..8].copy_from_slice(&60000u32.to_be_bytes().repeat(2));
    png.splice(8..33, chunk(b"IHDR", &header));
    assert!(matches!(
        fit(&png, &opts),
        Err(Error::TooLarge {
            width: 60000,
            height: 60000
        })
    ));
}

#[test]
fn transparency() {
    let clear = alpha(1);
    assert!(matches!(
        fit(&clear, &Options::default()),
        Err(Error::Transparent)
    ));
    for format in [Png, Webp] {
        let result = fit(&clear, &options(format, 100)).unwrap();
        let pixels = load_from_memory(&result.bytes).unwrap();
        assert!(pixels.as_rgba8().unwrap().pixels().any(|p| p[3] < 255));
    }
    let opaque = alpha(0);
    fit(&opaque, &Options::default()).unwrap();
    let result = fit(&opaque, &options(Png, 100)).unwrap();
    assert!(load_from_memory(&result.bytes).unwrap().as_rgb8().is_some());
}

#[test]
fn damaged_files() {
    let mut seed = 918273;
    for format in [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::WebP] {
        let rgb = if format == ImageFormat::Png {
            gradient(32, 20, 255)
        } else {
            gradient(48, 40, 255)
        };
        let data = file(rgb.into(), format);
        let opts = options(Png, 2048);
        for n in 0..=data.len() {
            let _ = fit(&data[..n], &opts);
        }
        for _ in 0..2000 {
            let mut corrupt = data.clone();
            let at = random(&mut seed) as usize % data.len();
            corrupt[at] ^= (random(&mut seed) % 255 + 1) as u8;
            let _ = fit(&corrupt, &opts);
        }
    }
}

#[test]
fn quality() {
    let source = file(gradient(1600, 1200, 0).into(), ImageFormat::Png);
    let result = fit(&source, &options(Png, 400)).unwrap();
    let rgb = load_from_memory(&result.bytes).unwrap().into_rgb8();
    assert_eq!(rgb.dimensions(), (400, 300));
    let mut sum = [0.; 3];
    for (x, y, p) in rgb.enumerate_pixels() {
        let expected = [
            (4. * f64::from(x) + 1.5) * 255. / 1599.,
            (4. * f64::from(y) + 1.5) * 255. / 1199.,
            80.,
        ];
        for i in 0..3 {
            let error = (f64::from(p[i]) - expected[i]).abs();
            assert!(error < 6.);
            sum[i] += error;
        }
    }
    assert!(sum.iter().all(|s| s / 120000. < 1.5));
    let noise = file(gradient(800, 600, 255).into(), ImageFormat::Png);
    let len = |quality| {
        fit(
            &noise,
            &Options {
                quality: Quality::Fixed(quality),
                ..Options::default()
            },
        )
        .unwrap()
        .bytes
        .len()
    };
    assert!(len(40) < len(90));
}

#[test]
fn devices() {
    assert!(device(Choice::Gpu).unwrap_err().contains("no GPU path"));
    for choice in [Choice::Auto, Choice::Cpu] {
        assert!(matches!(device(choice), Ok(Ran::Cpu { threads: 1.., .. })));
    }
}

#[test]
fn forged_lengths() {
    // A WebP whose EXIF chunk claims 3 GB: refused before the decoder allocates it.
    let mut webp = planted_webp();
    let exif = webp.windows(4).position(|w| w == b"EXIF").unwrap();
    webp[exif + 4..exif + 8].copy_from_slice(&3_000_000_000u32.to_le_bytes());
    assert!(matches!(preflight(&webp), Err(Error::Decode(_))));
    // A PNG whose compressed colour profile could inflate past the budget: refused.
    let mut png = file(RgbImage::new(1, 1).into(), ImageFormat::Png);
    let mut iccp = b"p\0\0".to_vec();
    iccp.resize(MAX_PROFILE_PACKED + 1, 0);
    png.splice(33..33, chunk(b"iCCP", &iccp));
    assert!(matches!(
        fit(&png, &Options::default()),
        Err(Error::Decode(_))
    ));
    // An RGB profile with bytes riding after its declared size, or a tag outside it, is not passed on.
    let mut padded = profile(b"RGB ");
    padded.extend(b"GPS PLANTED");
    assert!(!rgb_profile(&padded));
    let mut stray = profile(b"RGB ");
    stray[128..132].copy_from_slice(&1u32.to_be_bytes());
    assert!(!rgb_profile(&stray));
    assert!(rgb_profile(&profile(b"RGB ")));
    let input = jpeg(&gradient(24, 16, 0), 1, Some(padded));
    let result = fit(&input, &options(Png, 2048)).unwrap();
    assert_eq!(result.profile, Profile::Dropped);
    assert!(!result.bytes.windows(7).any(|w| w == b"PLANTED"));
}

/// Noise over a gradient, any size.
fn noisy(w: u32, h: u32) -> RgbImage {
    let mut seed = 99;
    RgbImage::from_fn(w, h, |x, y| {
        let n = random(&mut seed) % 48;
        Rgb([(x * 7 + n) as u8, (y * 5 + n) as u8, (x + y + n) as u8])
    })
}
pub(crate) fn zune_rgb(bytes: &[u8]) -> Vec<u8> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    JpegDecoder::new_with_options(ZCursor::new(bytes), options)
        .decode()
        .unwrap()
}
/// A baseline JPEG with a restart marker every `interval` MCUs.
fn restarted(
    rgb: &RgbImage,
    sampling: jpeg_encoder::SamplingFactor,
    gray: bool,
    interval: u16,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, 85);
    encoder.set_sampling_factor(sampling);
    encoder.set_restart_interval(interval);
    if gray {
        let luma: Vec<u8> = rgb.pixels().map(|p| p[1]).collect();
        encoder
            .encode(
                &luma,
                rgb.width() as u16,
                rgb.height() as u16,
                ColorType::Luma,
            )
            .unwrap();
    } else {
        encoder
            .encode(rgb, rgb.width() as u16, rgb.height() as u16, ColorType::Rgb)
            .unwrap();
    }
    out
}

#[test]
fn bands_match_one_decode() {
    use jpeg_encoder::SamplingFactor::*;
    // MCU widths of 8 (4:4:4, gray) and 16 (4:2:2, 4:2:0); widths that end part-way through an MCU.
    let rgb = noisy(301, 237);
    for (sampling, gray, per_row) in [
        (R_4_4_4, false, 38),
        (R_4_2_2, false, 19),
        (R_4_2_0, false, 19),
        (R_4_4_4, true, 38),
    ] {
        // A row, two rows, and an interval that meets a row start only now and then.
        for interval in [per_row, 2 * per_row, per_row - 1] {
            let data = restarted(&rgb, sampling, gray, interval);
            let Some(bands::Plan::Restarted(plan)) = bands::plan(&data, threads()) else {
                assert!(interval == per_row - 1 || rayon::current_num_threads() < 2);
                continue;
            };
            let banded = plan.decode(&data, 301 * 237 * 3).unwrap();
            // Measured: identical, since each band sees the same neighbours a whole decode does.
            assert!(
                banded == zune_rgb(&data),
                "{sampling:?} gray {gray} interval {interval}"
            );
        }
    }
}

fn check_continuous(data: &[u8], chunks: usize) {
    let Some(bands::Plan::Continuous(scan)) = bands::plan(data, 4) else {
        panic!("expected an uninterrupted baseline scan");
    };
    let mut decoder = JpegDecoder::new(ZCursor::new(data));
    decoder.decode_headers().unwrap();
    let pixels = scan.decode(&mut decoder, chunks).expect("parallel decode");
    let reference = zune_rgb(data);
    assert_eq!(pixels.len(), reference.len());
    let worst = pixels
        .iter()
        .zip(reference)
        .map(|(&p, r)| p.abs_diff(r))
        .max()
        .unwrap();
    // Measured maximum RGB channel error 0. Allow one rounding level.
    assert!(worst <= 1, "{chunks} chunks, worst channel off by {worst}");
}

#[test]
fn continuous_matches_one_decode() {
    use jpeg_encoder::SamplingFactor::*;

    for (w, h) in [(301, 237), (640, 480), (17, 33), (3, 141), (4, 23), (1, 1)] {
        let rgb = noisy(w, h);
        for (sampling, gray) in [
            (R_4_4_4, false),
            (R_4_2_2, false),
            (R_4_2_0, false),
            (R_4_4_4, true),
        ] {
            let mut data = restarted(&rgb, sampling, gray, 0);
            check_continuous(&data, 11);
            let sof = data.windows(2).position(|s| s == [255, 192]).unwrap();
            data[sof + 1] = 193;
            check_continuous(&data, 4);
        }
    }
}

#[test]
fn continuous_tiny_chunks() {
    use jpeg_encoder::SamplingFactor::R_4_2_0;
    // Six MCUs, so most starts are guesses in the middle of a block.
    let data = restarted(&noisy(33, 23), R_4_2_0, false, 0);
    check_continuous(&data, 257);
    assert!(bands::plan(&data, 1).is_none());
}

#[test]
fn optimized_single_symbol_tables() {
    // Constant grey has a one-bit DC code and a one-bit EOB. Starting one bit late
    // can stay out of sync all the way to the end of the chunk.
    let mut data = Vec::new();
    let mut enc = Encoder::new(&mut data, 85);
    enc.set_optimized_huffman_tables(true);
    enc.encode(&[128; 99 * 35], 99, 35, ColorType::Luma)
        .unwrap();
    check_continuous(&data, 8);
}

#[test]
fn separate_and_progressive_scans_stay_serial() {
    let rgb = noisy(61, 47);
    // jpeg-encoder optimizes colour tables by writing a scan per component.
    let mut separate = Vec::new();
    let mut enc = Encoder::new(&mut separate, 85);
    enc.set_optimized_huffman_tables(true);
    enc.encode(&rgb, 61, 47, ColorType::Rgb).unwrap();

    let picture = jpeg::Picture::new(&rgb, 61, 47, None);
    for data in [separate, picture.write(&picture.code(85))] {
        assert!(bands::plan(&data, 4).is_none());
        decode_jpeg(&data, 2048, 2048).unwrap();
    }
}

#[test]
fn damaged_continuous_scan() {
    let data = restarted(
        &noisy(61, 47),
        jpeg_encoder::SamplingFactor::R_4_2_0,
        false,
        0,
    );
    let sos = data.windows(2).position(|s| s == [255, 218]).unwrap();
    let start = sos + 2 + usize::from(u16::from_be_bytes([data[sos + 2], data[sos + 3]]));
    let mut seed = 48291;

    for n in (start..data.len()).step_by(19) {
        let _ = decode_jpeg(&data[..n], 2048, 2048);
        let mut cut = data[..n].to_vec();
        cut.extend([255, 217]);
        let _ = decode_jpeg(&cut, 2048, 2048);
        let mut corrupt = data.clone();
        corrupt[n] ^= random(&mut seed) as u8;
        let _ = decode_jpeg(&corrupt, 2048, 2048);
    }
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let mse = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2))
        .sum::<f64>()
        / a.len() as f64;
    10.0 * (255.0 * 255.0 / mse.max(1e-9)).log10()
}

#[test]
fn jpeg_encoder() {
    for (w, h) in [(1, 1), (17, 9), (33, 31), (640, 480)] {
        let rgb = noisy(w, h);
        let picture = jpeg::Picture::new(&rgb, w as usize, h as usize, None);
        let coded = picture.code(90);
        let one = picture.write_in(&coded, 1);
        let decoded = zune_rgb(&one);
        // Bands only end runs of empty blocks early: the coefficients, so the pixels, are the same.
        for bands in [2, 7, 64] {
            let many = picture.write_in(&coded, bands);
            assert!(zune_rgb(&many) == decoded, "{w}×{h} in {bands} bands");
        }
        // As good as jpeg-encoder averaging its chroma: measured equal to 0.01 dB (17.6 to 138 dB on this noise).
        let mut theirs = Vec::new();
        let mut reference = Encoder::new(&mut theirs, 90);
        reference.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_2_0);
        reference.set_chroma_subsampling_method(jpeg_encoder::ChromaSubsamplingMethod::Average);
        reference
            .encode(&rgb, w as u16, h as u16, ColorType::Rgb)
            .unwrap();
        let (ours, theirs) = (psnr(&decoded, &rgb), psnr(&zune_rgb(&theirs), &rgb));
        assert!(
            ours > theirs - 0.05,
            "{w}×{h}: {ours:.2} dB against {theirs:.2}"
        );
    }
}

#[test]
fn png_encoder() {
    let rgb = noisy(301, 237);
    let rgba = RgbaImage::from_fn(301, 237, |x, y| {
        let p = rgb.get_pixel(x, y);
        Rgba([p[0], p[1], p[2], (x ^ y) as u8])
    });
    let icc = profile(b"RGB ");
    for (pixels, channels) in [(rgb.as_raw(), 3), (rgba.as_raw(), 4)] {
        for bands in [1, 2, 5, 237] {
            let data = png::encode_in(pixels, 301, 237, channels, Some(&icc), bands);
            let mut decoder = decoder(&data);
            assert_eq!(decoder.icc_profile().unwrap(), Some(icc.clone()));
            let decoded = load_from_memory(&data).unwrap();
            assert_eq!(
                decoded.as_bytes(),
                &pixels[..],
                "{channels} channels in {bands} bands"
            );
        }
    }
}

#[test]
fn lossy_webp_metadata() {
    let mut bytes = Vec::new();
    let mut encoder = image_webp::WebPEncoder::new(&mut bytes);
    let mut params = image_webp::EncoderParams::default();
    params.use_lossy = true;
    encoder.set_params(params);
    encoder.set_exif_metadata(tiff(6));
    encoder.set_icc_profile(profile(b"RGB "));
    encoder
        .encode(&gradient(39, 23, 0), 39, 23, image_webp::ColorType::Rgb8)
        .unwrap();
    let result = fit(&bytes, &options(Png, 64)).unwrap();
    assert_eq!(
        (result.width, result.height, result.orientation),
        (23, 39, 6)
    );
    assert_eq!(result.profile, Profile::Kept);
    assert_eq!(
        decoder(&result.bytes).icc_profile().unwrap(),
        Some(profile(b"RGB "))
    );
    assert_eq!(decoder(&result.bytes).exif_metadata().unwrap(), None);
    bytes[20] |= 2;
    assert!(matches!(
        fit(&bytes, &Options::default()),
        Err(Error::Animated)
    ));
}

#[test]
fn picture_in_memory() {
    let rgb = gradient(39, 23, 0);
    let stored = jpeg(&rgb, 6, Some(profile(b"RGB ")));
    let picture = Picture::decode(&stored).unwrap();
    assert_eq!((picture.width, picture.height), (23, 39));
    assert_eq!(picture.pixels.len(), 23 * 39 * 3);
    assert_eq!(picture.profile, Profile::Kept);
    // Written again it is what `fit` makes of the same file.
    for format in [Png, WebpLossless, Jpeg, Webp] {
        let written = picture.encode(format, Quality::Fixed(80)).unwrap();
        assert_eq!(written, fit(&stored, &options(format, 64)).unwrap().bytes);
    }
    let clear = Picture {
        pixels: [10, 20, 30, 40].repeat(23 * 39),
        ..picture.clone()
    };
    assert!(matches!(
        clear.encode(Jpeg, Quality::Fixed(80)),
        Err(Error::Transparent)
    ));
    let again = Picture::decode(&clear.encode(Png, Quality::Fixed(80)).unwrap()).unwrap();
    assert_eq!(again.pixels, clear.pixels);
    let short = Picture {
        pixels: vec![0; 5],
        ..picture
    };
    assert!(matches!(
        short.encode(Png, Quality::Fixed(80)),
        Err(Error::Options(_))
    ));
}

#[test]
fn grey_masks() {
    let grey: Vec<u8> = (0..301 * 237).map(|i| (i * 7 % 256) as u8).collect();
    let decoded = load_from_memory(&grey_png(&grey, 301, 237).unwrap()).unwrap();
    assert_eq!(decoded.color(), image::ColorType::L8);
    assert_eq!(decoded.as_bytes(), grey);
    assert!(grey_png(&grey, 300, 237).is_err());
    assert!(grey_png(&[], 0, 0).is_err());
}

/// What another decoder makes of a JPEG, as RGB.
fn seen(jpeg: &[u8]) -> RgbImage {
    load_from_memory(jpeg).unwrap().to_rgb8()
}
fn furthest(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
}

#[test]
fn a_grey_jpeg_has_one_component_and_the_same_pixels() {
    // Sides that fill their blocks and sides that don't, and enough rows for several bands.
    for (w, h) in [(1, 1), (7, 9), (16, 16), (17, 33), (40, 300)] {
        let mut seed = 7;
        let grey: Vec<u8> = (0..w * h)
            .map(|i| (i % w * 5 + random(&mut seed) % 20) as u8)
            .collect();
        let rgb: Vec<u8> = grey.iter().flat_map(|&v| [v; 3]).collect();
        let one = Pixels::new(w, h, grey).unwrap();
        let coded = one.jpeg(Quality::Fixed(85)).unwrap();
        let sof = coded.bytes.windows(2).position(|b| b == [0xff, 0xc2]);
        assert_eq!(coded.bytes[sof.unwrap() + 9], 1, "{w}×{h}: components");
        assert_eq!(
            load_from_memory(&coded.bytes).unwrap().color(),
            image::ColorType::L8
        );
        let three = Pixels::new(w, h, rgb)
            .unwrap()
            .jpeg(Quality::Fixed(85))
            .unwrap();
        assert_eq!(seen(&coded.bytes), seen(&three.bytes), "{w}×{h}");
        assert!(coded.bytes.len() < three.bytes.len());
    }
}

#[test]
fn alpha_decides_what_a_jpeg_has_to_get_right() {
    // Noise that nobody sees takes a far lower quality than noise in the open.
    let (w, h) = (160, 120);
    let noise = gradient(w, h, 120);
    let with = |clear: bool| {
        let rgba = RgbaImage::from_fn(w, h, |x, y| {
            let p = noise.get_pixel(x, y);
            Rgba([p[0], p[1], p[2], if clear && x > 20 { 0 } else { 255 }])
        });
        let coded = Pixels::new(w, h, rgba.into_raw()).unwrap();
        coded.jpeg(Quality::Target(80.)).unwrap()
    };
    let (open, hidden) = (with(false), with(true));
    assert!(hidden.judged.unwrap().met());
    assert!(
        hidden.quality < open.quality,
        "{} {}",
        hidden.quality,
        open.quality
    );
    let plain = Pixels::new(w, h, noise.into_raw()).unwrap();
    let plain = plain.jpeg(Quality::Target(80.)).unwrap();
    assert_eq!(plain.bytes, open.bytes, "opaque alpha changes nothing");
}

#[test]
fn image_data_is_what_a_png_holds() {
    for channels in [1u32, 3, 4] {
        let data: Vec<u8> = (0..61 * 47 * channels).map(|i| (i * 7 / 3) as u8).collect();
        let packed = Pixels::new(61, 47, data.clone()).unwrap().image_data();
        let mut png = png::encode(&data, 61, 47, channels as usize, None);
        assert_eq!(load_from_memory(&png).unwrap().as_bytes(), data);
        let at = png.windows(4).position(|w| w == b"IDAT").unwrap() + 4;
        assert_eq!(png.split_off(at)[..packed.len()], packed);
    }
}

#[test]
fn pixels_are_checked_and_only_shrink() {
    assert!(Pixels::new(0, 5, vec![]).is_err());
    assert!(Pixels::new(4, 4, vec![0; 32]).is_err(), "two channels");
    assert!(Pixels::new(4, 4, vec![0; 50]).is_err(), "bytes left over");
    assert!(matches!(
        Pixels::new(20_000, 20_000, vec![]),
        Err(Error::TooLarge { .. })
    ));
    let flat = || Pixels::new(40, 30, vec![90; 1200]).unwrap();
    assert!(flat().shrink(41, 30).is_err() && flat().shrink(0, 3).is_err());
    let small = flat().shrink(7, 5).unwrap();
    assert_eq!((small.width(), small.height(), small.channels()), (7, 5, 1));
    assert_eq!(furthest(small.data(), &[90; 35]), 0);
    assert!(flat().jpeg(Quality::Fixed(0)).is_err());
}
