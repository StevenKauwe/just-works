//! What needs no weights: decoding, limits, the weights check and the device choice. Reading text with the real
//! networks is tested through the command line (crates/ocrworks-cli/tests), which fetches the pinned weights.
use super::*;

const STRAIGHT: &[u8] = include_bytes!("../tests/data/straight.png");
const TILTED: &[u8] = include_bytes!("../tests/data/tilted.jpg");

#[test]
fn decodes_png_and_jpeg() {
    let png = Image::decode(STRAIGHT).unwrap();
    assert_eq!((png.width(), png.height()), (760, 330));
    assert_eq!(png.rgb.len(), 760 * 330 * 3);
    assert_eq!(&png.rgb[..3], &[255, 255, 255]);
    let jpeg = Image::decode(TILTED).unwrap();
    assert!(jpeg.width() > 760 && jpeg.height() > 330);
}

#[test]
fn a_sideways_photo_is_turned_upright() {
    let as_stored = Image::decode(TILTED).unwrap();
    // An EXIF segment after the JPEG's first marker: one big-endian tag, orientation 6 (turn a quarter clockwise).
    let exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    let mut turned = TILTED[..2].to_vec();
    turned.extend_from_slice(&[0xff, 0xe1]);
    turned.extend_from_slice(&(exif.len() as u16 + 2).to_be_bytes());
    turned.extend_from_slice(exif);
    turned.extend_from_slice(&TILTED[2..]);
    let upright = Image::decode(&turned).unwrap();
    assert_eq!(
        (upright.width(), upright.height()),
        (as_stored.height(), as_stored.width())
    );
    // The stored bottom-left pixel is now the top-left one.
    let bottom_left = (as_stored.height() - 1) as usize * as_stored.width() as usize * 3;
    assert_eq!(
        upright.rgb[..3],
        as_stored.rgb[bottom_left..bottom_left + 3]
    );
}

#[test]
fn refuses_what_is_not_an_image() {
    for bytes in [
        &b""[..],
        b"hello, not an image",
        b"GIF89a\x01\0\x01\0\0\0\0;",
    ] {
        assert!(matches!(Image::decode(bytes), Err(Error::NotImage(_))));
    }
    // Cut short in the header, and in the pixels.
    for bytes in [&STRAIGHT[..20], &STRAIGHT[..200], &TILTED[..20]] {
        assert!(matches!(Image::decode(bytes), Err(Error::Damaged(_))));
    }
    assert_eq!(
        Image::decode(&vec![0; MAX_BYTES + 1]).err(),
        Some(Error::TooLarge(MAX_BYTES + 1))
    );
}

#[test]
fn refuses_sizes_out_of_bounds() {
    for (w, h) in [(0, 10), (10, 0), (MAX_SIDE + 1, 1), (8000, 8000)] {
        assert_eq!(
            Image::from_rgba(w, h, Vec::new()).err(),
            Some(Error::Size {
                width: w,
                height: h
            })
        );
    }
    assert_eq!(
        Image::from_rgba(2, 2, vec![0; 15]).err(),
        Some(Error::Pixels {
            len: 15,
            width: 2,
            height: 2
        })
    );
}

#[test]
fn a_huge_header_is_refused_before_decoding() {
    // A PNG header claiming 16000 × 16000 pixels, with no pixel data at all.
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(b"IHDR");
    ihdr.extend_from_slice(&16_000u32.to_be_bytes());
    ihdr.extend_from_slice(&16_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(&ihdr);
    bytes.extend_from_slice(&crc32(&ihdr).to_be_bytes());
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes.extend_from_slice(b"IDAT");
    bytes.extend_from_slice(&crc32(b"IDAT").to_be_bytes());
    assert_eq!(
        Image::decode(&bytes).err(),
        Some(Error::Size {
            width: 16_000,
            height: 16_000
        })
    );
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn transparency_is_laid_on_white() {
    let img = Image::from_rgba(3, 1, vec![0, 0, 0, 0, 0, 0, 0, 255, 200, 100, 0, 128]).unwrap();
    assert_eq!(img.rgb, vec![255, 255, 255, 0, 0, 0, 227, 177, 127]);
}

#[test]
fn a_mean_covers_every_pixel_and_goes_on_past_the_edge() {
    let img = Image {
        width: 2,
        height: 2,
        rgb: [0, 100, 50, 150].iter().flat_map(|&v| [v, v, 7]).collect(),
    };
    // The whole image, one pixel of it, half way between two, and far outside.
    assert_eq!(
        img.mean((0.0, 0.0), (2.0, 0.0), (0.0, 2.0)),
        [75.0, 75.0, 7.0]
    );
    assert_eq!(
        img.mean((1.0, 0.0), (1.0, 0.0), (0.0, 1.0)),
        [100.0, 100.0, 7.0]
    );
    assert_eq!(img.mean((0.5, 0.0), (1.0, 0.0), (0.0, 1.0))[0], 50.0);
    assert_eq!(img.mean((9.0, 9.0), (1.0, 0.0), (0.0, 1.0))[0], 150.0);
}

#[test]
fn weights_are_checked_against_the_pins() {
    let err = check(&DETECTION, b"not the weights").unwrap_err();
    assert!(err.contains("15 bytes, not the pinned 1780590"), "{err}");
    let fake = Weights {
        file: "w",
        url: "",
        bytes: 3,
        sha256: "0000000000000000000000000000000000000000000000000000000000000000",
    };
    let err = check(&fake, b"abc").unwrap_err();
    assert!(
        err.contains("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        "{err}"
    );
    let abc = Weights {
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ..fake
    };
    assert_eq!(check(&abc, b"abc"), Ok(()));
    assert!(matches!(
        Engine::new(b"x".to_vec(), Vec::new()),
        Err(Error::Weights {
            which: "detection",
            ..
        })
    ));
}

#[test]
fn the_gpu_is_refused_with_the_reason() {
    assert!(device(Choice::Gpu).unwrap_err().contains("no GPU path"));
    assert!(matches!(device(Choice::Auto), Ok(Ran::Cpu { .. })));
}

#[test]
fn a_slab_faces_the_way_asked_or_the_nearest_to_it() {
    let slab = Slab {
        centre: (50.0, 20.0),
        along: (0.999, 0.044),
        width: 40.0,
        height: 10.0,
    };
    assert_eq!(facing(slab, 0), slab);
    assert_eq!(facing(slab, 2).along, (-0.999, -0.044));
    let down = facing(slab, 1);
    assert_eq!((down.along, down.width), ((-0.044, 0.999), 10.0));
    assert_eq!(facing(facing(slab, 3), 0), slab);
}

#[test]
fn a_line_is_as_high_as_its_highest_word_whichever_way_it_reads() {
    let image = Image::from_rgba(200, 200, vec![255; 200 * 200 * 4]).unwrap();
    // Two words in a piece that reads upwards: x is how high a letter stands, y goes down as it reads.
    let slab = Slab {
        centre: (50.0, 100.0),
        along: (0.0, -1.0),
        width: 120.0,
        height: 20.0,
    };
    let word = |text: &str, from: f64, to: f64, top: f64, sure: f32| read::Word {
        text: text.into(),
        sure: sure * text.len() as f32,
        letters: text.len(),
        corners: [
            slab.at(from, top),
            slab.at(to, top),
            slab.at(to, 15.0),
            slab.at(from, 15.0),
        ],
    };
    let words = vec![
        word("one", 0.0, 40.0, 8.0, 1.0),
        word("T", 50.0, 120.0, 4.0, 0.5),
    ];
    let found = line(&[Piece { slab, words }], &image).unwrap();
    assert_eq!(found.text, "one T");
    assert_eq!(found.confidence, 3.5 / 4.0);
    assert_eq!(
        found.corners,
        [[44.0, 160.0], [44.0, 40.0], [55.0, 40.0], [55.0, 160.0]]
    );
    assert_eq!(
        found.bbox,
        Bbox {
            x: 44,
            y: 40,
            width: 11,
            height: 120
        }
    );
    assert_eq!(
        found.words[0].bbox,
        Bbox {
            x: 48,
            y: 120,
            width: 7,
            height: 40
        }
    );
    let outside = Slab {
        centre: (-500.0, 0.0),
        ..slab
    };
    let word = |w: &read::Word| read::Word {
        corners: w.corners.map(|(x, y)| (x - 550.0, y)),
        ..w.clone()
    };
    let words = [word(&read::Word {
        text: "x".into(),
        sure: 1.0,
        letters: 1,
        corners: [slab.at(0.0, 0.0); 4],
    })]
    .to_vec();
    assert_eq!(
        line(
            &[Piece {
                slab: outside,
                words
            }],
            &image
        ),
        None
    );
}
