use super::*;
use crate::{Error, Input, Options, decode_other, fit, preflight, tests::riff};
use image_webp::{ColorType, EncoderParams, WebPEncoder, vp8::Vp8Decoder};
use rayon::ThreadPoolBuilder;

const ODD: &[u8] = include_bytes!("../../tests/data/odd.webp");
const SIMPLE: &[u8] = include_bytes!("../../tests/data/simple.webp");
const NARROW: &[u8] = include_bytes!("../../tests/data/narrow.webp");
const EIGHT: &[u8] = include_bytes!("../../tests/data/eight.webp");
const FADE: &[u8] = include_bytes!("../../tests/data/fade.webp");

fn lossy(file: &[u8]) -> (&[u8], Option<&[u8]>) {
    let Input::Lossy { data, alpha } = preflight(file).unwrap() else {
        panic!("expected VP8")
    };
    (data, alpha)
}

fn compare(file: &[u8], partitions: usize) {
    let (data, _) = lossy(file);
    let reference = Vp8Decoder::decode_frame(data).unwrap();
    let (w, h) = (reference.width as usize, reference.height as usize);
    let decoder = Decoder::new(data, w, h).unwrap();
    assert_eq!(decoder.tokens.len(), partitions);
    if file == SIMPLE {
        assert!(decoder.header.simple);
        assert!(decoder.header.segments[0].level[0] > 0);
    }
    let frame = decoder.decode().unwrap();
    for (plane, expected) in
        frame
            .planes
            .iter()
            .zip([reference.ybuf, reference.ubuf, reference.vbuf])
    {
        // VP8 is bit-exact, including the padded macroblock edges.
        assert_eq!(plane.pixels.len(), expected.len());
        assert!(
            plane.pixels == expected,
            "different YUV samples for {w}×{h}"
        );
    }
    let expected = image::load_from_memory(file).unwrap();
    let actual = decode_other(file, preflight(file).unwrap(), 2048, 2048)
        .unwrap()
        .0;

    assert_eq!(actual.color(), expected.color());
    assert_eq!(actual.width(), expected.width());
    assert_eq!(actual.height(), expected.height());
    let mut worst = 0;
    for (i, (&a, &b)) in actual
        .as_bytes()
        .iter()
        .zip(expected.as_bytes())
        .enumerate()
    {
        if actual.color().has_alpha() && i % 4 == 3 {
            assert_eq!(a, b, "alpha at pixel {}", i / 4);
        } else {
            worst = worst.max(a.abs_diff(b));
        }
    }
    // Largest RGB error measured on the fixtures and four photos was 0. Allow one level.
    assert!(worst <= 1, "RGB differed by {worst}");
}

#[test]
fn partitions() {
    for n in [1, 4] {
        ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| {
                compare(ODD, 1);
                compare(SIMPLE, 2);
                compare(NARROW, 4); // Fewer macroblock columns than partitions.
                compare(EIGHT, 8);
                compare(FADE, 1);
            });
    }
}

#[test]
fn edges() {
    for (w, h, q) in [
        (1, 1, 0),
        (1, 19, 50),
        (31, 1, 100),
        (16, 16, 80),
        (17, 32, 90),
        (32, 17, 1),
        (33, 401, 75),
    ] {
        let rgb: Vec<_> = (0..w * h * 3).map(|i| (i * 79 + i / 13) as u8).collect();
        let mut file = Vec::new();
        let mut encoder = WebPEncoder::new(&mut file);
        let mut params = EncoderParams::default();
        params.use_lossy = true;
        params.lossy_quality = q;
        encoder.set_params(params);
        encoder.encode(&rgb, w, h, ColorType::Rgb8).unwrap();
        compare(&file, 1);
    }
}

fn with_alpha(alpha: &[u8]) -> Vec<u8> {
    let (data, _) = lossy(FADE);
    let mut body = FADE[8..30].to_vec();
    body.extend(riff(b"ALPH", alpha));
    body.extend(riff(b"VP8 ", data));
    riff(b"RIFF", &body)
}

#[test]
fn alpha_filters() {
    let (_, compressed) = lossy(FADE);
    let compressed = compressed.unwrap();
    assert_eq!(compressed[0], 1);
    for filter in 0..4 {
        let mut packed = compressed.to_vec();
        packed[0] |= filter << 2;
        compare(&with_alpha(&packed), 1);
        let mut raw = vec![filter << 2];
        raw.extend((0..47 * 33).map(|i| (i * 113) as u8));
        compare(&with_alpha(&raw), 1);
    }
    assert!(matches!(
        fit(FADE, &Options::default()),
        Err(Error::Transparent)
    ));
    for broken in [vec![], vec![0, 1], vec![1], vec![2], vec![32]] {
        assert!(matches!(
            fit(&with_alpha(&broken), &Options::default()),
            Err(Error::Decode(_))
        ));
    }
}

#[test]
fn damaged() {
    // Keep the outer lengths and dimensions valid to exercise the actual entropy readers.
    for (file, w, h) in [(FADE, 47, 33), (EIGHT, 258, 194)] {
        let (data, _) = lossy(file);
        let decode = |d: &[u8]| Decoder::new(d, w, h).and_then(Decoder::decode);
        for n in (0..data.len()).step_by((data.len() / 40).max(1)) {
            let _ = decode(&data[..n]);
        }
        let mut bad = data.to_vec();
        for i in (0..data.len()).step_by((data.len() / 80).max(1)) {
            bad[i] ^= 0xa5;
            let _ = decode(&bad);
            bad[i] ^= 0xa5;
        }
        assert!(decode(&data[..10]).is_none());
        if file == EIGHT {
            let lengths = 10 + (le24(data) >> 5);
            bad[lengths..lengths + 3].fill(255);
            assert!(decode(&bad).is_none());
        }
    }
    for n in 0..FADE.len() {
        let _ = fit(&FADE[..n], &Options::default());
    }
    let mut oversized = ODD.to_vec();
    oversized[26..30].copy_from_slice(&[0xff, 0x3f, 0xff, 0x3f]);
    assert!(matches!(
        fit(&oversized, &Options::default()),
        Err(Error::TooLarge { .. })
    ));
    let mut mismatch = FADE.to_vec();
    mismatch[24] += 1;
    assert!(matches!(
        fit(&mismatch, &Options::default()),
        Err(Error::Decode(_))
    ));
}

#[test]
fn our_files_decode_to_the_encoders_own_picture() {
    for (w, h, channels) in [
        (1, 1, 3),
        (16, 16, 3),
        (17, 33, 3),
        (640, 17, 3),
        (3, 300, 4),
        (900, 700, 3),
    ] {
        let pixels: Vec<u8> = (0..w * h * channels)
            .map(|i| (i * 79 + i / 13 + (i / w / 40) * (i / 7 % 60)) as u8)
            .collect();
        let source = encode::Source::new(&pixels, w, h);
        for quality in [1, 40, 80, 100] {
            let mut coding = encode::encode(&source, quality, true);
            let data = coding.write();
            let ours = coding.picture(None);
            let theirs = Vp8Decoder::decode_frame(&*data).unwrap();
            let frame = Decoder::new(&data, w, h).unwrap().decode().unwrap();
            for (plane, expected) in
                frame
                    .planes
                    .iter()
                    .zip([theirs.ybuf, theirs.ubuf, theirs.vbuf])
            {
                assert!(plane.pixels == expected);
            }
            assert!(frame.render(None) == ours, "{w}×{h} at {quality}");
        }
    }
}
