//! The command line on drawn pictures with the real network (fetched and packed into the store's cache, once).
use cutoutworks::{Format, Picture, Profile, Quality};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const WIDTH: usize = 640;
const HEIGHT: usize = 400;

/// A folder of this test's own, holding `photo.png`: a red disc to the left of the middle of a grey wall.
fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&dir).unwrap();
    let pixels = (0..WIDTH * HEIGHT)
        .flat_map(|i| {
            if disc(i % WIDTH, i / WIDTH) {
                [200, 40, 30]
            } else {
                [170, 175, 180]
            }
        })
        .collect();
    let photo = Picture {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        pixels,
        icc: None,
        profile: Profile::None,
    };
    for (file, format) in [("photo.png", Format::Png), ("photo.jpg", Format::Jpeg)] {
        let bytes = photo.encode(format, Quality::Fixed(95)).unwrap();
        fs::write(dir.join(file), bytes).unwrap();
    }
    dir
}

fn disc(x: usize, y: usize) -> bool {
    (x as f32 - 220.).hypot(y as f32 - 200.) < 120.
}

/// Never through the store, which would hand back an earlier build's result.
fn cut(input: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cutoutworks"))
        .arg("cut")
        .arg(input)
        .arg("--no-store")
        .args(args)
        .output()
        .unwrap()
}

fn cut_to(input: &Path, out: &Path, args: &[&str]) -> Value {
    let done = cut(
        input,
        &[&["--json", "--out", out.to_str().unwrap()], args].concat(),
    );
    let said = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{said}");
    serde_json::from_slice(&done.stdout).unwrap()
}

fn refusal(input: &Path, args: &[&str]) -> String {
    let done = cut(input, args);
    assert!(!done.status.success());
    String::from_utf8(done.stderr).unwrap()
}

#[test]
fn a_smaller_picture_for_the_network() {
    let dir = folder("size");
    let photo = dir.join("photo.png");
    let report = cut_to(&photo, &dir.join("small.png"), &["--size", "512"]);
    assert_eq!(report["seen"], 512);
    assert!(refusal(&photo, &["--size", "640"]).contains("512, 1024 or 2048"));
}

#[test]
fn every_format_and_the_mask() {
    let dir = folder("formats");
    let photo = dir.join("photo.png");
    for (file, args) in [
        ("cut.png", &[][..]),
        ("cut.webp", &["--format", "webp-lossless"]),
        ("lossy.webp", &["--format", "webp", "--quality", "80"]),
        (
            "white.jpg",
            &["--format", "jpeg", "--background", "ffffff"][..],
        ),
        ("mask.png", &["--mask"]),
    ] {
        let to = dir.join(file);
        let report = cut_to(&photo, &to, args);
        let ran = report["device"]["kind"].as_str();
        assert!(matches!(ran, Some("cpu" | "gpu")), "{report}");
        assert_eq!(
            (&report["width"], &report["height"]),
            (&640.into(), &400.into())
        );
        let written = Picture::decode(&fs::read(&to).unwrap()).unwrap();
        assert_eq!((written.width, written.height), (640, 400));
        let channels = if args.is_empty() || file.ends_with("webp") {
            4
        } else {
            3
        };
        assert_eq!(written.pixels.len(), WIDTH * HEIGHT * channels, "{file}");
        let at = |x: usize, y: usize| &written.pixels[(y * WIDTH + x) * channels..][..channels];
        let (inside, outside) = (at(220, 200), at(600, 30));
        match file {
            "mask.png" => assert_eq!((inside, outside), (&[255; 3][..], &[0; 3][..])),
            "white.jpg" => assert!(inside[1] < 80 && outside.iter().all(|&v| v > 250)),
            _ => assert_eq!((inside[3], outside[3]), (255, 0), "{file}"),
        }
    }
}

/// A phone's photo lies on its side with a note in its EXIF: the cutout must stand up and match the photo as seen.
#[test]
fn turns_a_phone_photo_upright() {
    let dir = folder("upright");
    let mut jpeg = fs::read(dir.join("photo.jpg")).unwrap();
    // Orientation 6: turn a quarter clockwise to show it.
    let mut exif = b"\xff\xe1\0\x22Exif\0\0MM\0*\0\0\0\x08\0\x01".to_vec();
    exif.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
    jpeg.splice(2..2, exif);
    let turned = dir.join("turned.jpg");
    fs::write(&turned, jpeg).unwrap();
    let report = cut_to(&turned, &dir.join("turned.png"), &[]);
    assert_eq!(
        (&report["width"], &report["height"]),
        (&400.into(), &640.into())
    );
    let cutout = Picture::decode(&fs::read(dir.join("turned.png")).unwrap()).unwrap();
    let wrong = (0..WIDTH * HEIGHT)
        .filter(|i| {
            let (x, y) = (i % 400, i / 400);
            disc(y, 399 - x) != (cutout.pixels[i * 4 + 3] > 127)
        })
        .count();
    println!("{wrong} pixels wrong");
    assert!(wrong < 100, "{wrong}");
}

#[test]
fn refuses_with_a_reason_and_writes_nothing() {
    let dir = folder("refusals");
    let photo = dir.join("photo.png");
    let out = dir.join("never.png");
    let to = ["--out", out.to_str().unwrap()];
    let with = |args: &[&str]| refusal(&photo, &[&to[..], args].concat());
    assert!(with(&["--device", "tpu"]).contains("invalid value"));
    assert!(with(&["--format", "jpeg"]).contains("can't be transparent"));
    assert!(with(&["--quality", "50"]).contains("takes no quality"));
    assert!(with(&["--format", "webp", "--quality", "0"]).contains("between 1 and 100"));
    assert!(with(&["--background", "white"]).contains("six hexadecimal digits"));
    assert!(with(&["--mask", "--background", "ffffff"]).contains("cannot be used with"));

    let good = fs::read(&photo).unwrap();
    // A header that claims 60,000 × 60,000 pixels (and has the right checksum), a file cut short, no picture at all, and one with no subject.
    let mut huge = good.clone();
    huge[16..24].copy_from_slice(&[0, 0, 0xea, 0x60, 0, 0, 0xea, 0x60]);
    huge[29..33].copy_from_slice(&[0xf, 0xb0, 0xe2, 0x15]);
    let wall = Picture {
        width: 300,
        height: 200,
        pixels: vec![200; 300 * 200 * 3],
        icc: None,
        profile: Profile::None,
    };
    for (name, bytes, reason) in [
        ("huge.png", huge, "over the 50-megapixel limit"),
        ("short.png", good[..good.len() / 2].to_vec(), ""),
        ("empty.png", vec![], "not a JPEG, PNG or WebP file"),
        (
            "text.jpg",
            b"hello".to_vec(),
            "not a JPEG, PNG or WebP file",
        ),
        (
            "wall.png",
            wall.encode(Format::Png, Quality::Fixed(90)).unwrap(),
            "no clear subject",
        ),
    ] {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        let said = refusal(&path, &to);
        assert!(said.starts_with("cutoutworks: "), "{name}: {said}");
        assert!(said.contains(reason), "{name}: {said}");
    }
    assert!(!out.exists());
}
