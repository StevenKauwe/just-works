//! On drawn pictures, whose true mask and colours are known, with the real network (which `cutoutworks weights` puts in
//! the store's cache). Bars are measured values with room to spare; each test prints what it measured.
use super::*;
use pollster::block_on;
use std::sync::LazyLock;

static ENGINE: LazyLock<Engine> =
    LazyLock::new(|| block_on(Engine::load(weights(), Choice::Cpu)).unwrap());

fn weights() -> Vec<u8> {
    let path = jw_store::Store::open().cache_path(WEIGHTS.sha256);
    let missing = |e| panic!("{e}: run `just cutoutworks cli weights` once first");
    std::fs::read(path).unwrap_or_else(missing)
}

fn cut(photo: &Picture, background: Option<[u8; 3]>) -> Result<Cutout, Error> {
    block_on(ENGINE.cut(photo, background, None))
}

fn picture(width: usize, height: usize, pixels: Vec<u8>) -> Picture {
    Picture {
        width: width as u32,
        height: height as u32,
        pixels,
        icc: None,
        profile: Profile::None,
    }
}

const PLAIN: [f32; 3] = [0.45, 0.55, 0.62];

/// A lit orange ball a little left of and above the middle, on a wall of one colour, and how much of each pixel it is.
fn ball(width: usize, height: usize, wall: [f32; 3]) -> (Picture, Vec<f32>) {
    let (w, h) = (width as f32, height as f32);
    let (cx, cy, radius) = (w * 0.42, h * 0.45, w.min(h) * 0.3);
    let (mut pixels, mut truth) = (Vec::new(), Vec::new());
    for y in 0..height {
        for x in 0..width {
            let (dx, dy) = (
                (x as f32 + 0.5 - cx) / radius,
                (y as f32 + 0.5 - cy) / radius,
            );
            let out = dx.hypot(dy);
            let a = ((1. - out) * radius + 0.5).clamp(0., 1.);
            let z = (1. - out * out).max(0.).sqrt();
            let light = (0.6 * z - 0.45 * dx - 0.6 * dy).max(0.);
            let shine = light.powi(30) * 0.6;
            for (c, own) in [0.95, 0.42, 0.1].into_iter().enumerate() {
                let own = own * (0.25 + 0.75 * light) + shine;
                let v = own * a + wall[c] * (1. - a);
                pixels.push((v.min(1.) * 255.).round() as u8);
            }
            truth.push(a);
        }
    }
    (picture(width, height, pixels), truth)
}

/// The average difference between a mask and the true one, 0 to 1.
fn off(mask: &[u8], truth: &[f32]) -> f32 {
    assert_eq!(mask.len(), truth.len());
    let sum: f32 = mask
        .iter()
        .zip(truth)
        .map(|(&m, t)| (f32::from(m) / 255. - t).abs())
        .sum();
    sum / truth.len() as f32
}

/// The GPU keeps what it multiplies in 16-bit floats where the CPU rounds it to 7 bits: the masks are not the same, but
/// they are the same cutout.
#[test]
fn the_gpu_agrees() {
    let engine = match block_on(Engine::load(weights(), Choice::Gpu)) {
        Ok(engine) => engine,
        Err(why) => return eprintln!("skipped: {why}"),
    };
    let (photo, truth) = ball(900, 600, PLAIN);
    let gpu = block_on(engine.cut(&photo, None, None)).unwrap();
    assert!(matches!(engine.ran(), Ran::Gpu { .. }));
    let cpu = cut(&photo, None).unwrap();
    let wide: Vec<f32> = cpu.mask.iter().map(|&m| f32::from(m) / 255.).collect();
    let (apart, wrong) = (off(&gpu.mask, &wide), off(&gpu.mask, &truth));
    println!(
        "{}: {apart} from the CPU's mask, {wrong} from the true one",
        engine.ran()
    );
    assert!(apart < 0.002, "{apart}");
    assert!(wrong < 0.004, "{wrong}");
}

#[test]
fn cuts_a_ball_out() {
    for (name, w, h, wall) in [
        ("plain", 900, 600, PLAIN),
        ("white", 600, 600, [1.; 3]),
        ("large", 2400, 3000, PLAIN),
        ("tiny", 48, 40, PLAIN),
    ] {
        let (photo, truth) = ball(w, h, wall);
        let cutout = cut(&photo, None).unwrap();
        let wrong = off(&cutout.mask, &truth);
        let share = truth.iter().sum::<f32>() / truth.len() as f32;
        println!("{name}: mask off by {wrong}, coverage {}", cutout.coverage);
        assert!(wrong < 0.004, "{name}: {wrong}");
        assert!((cutout.coverage as f32 - share).abs() < 0.004, "{name}");
        assert_eq!(cutout.picture.pixels.len(), w * h * 4);
        // The mask is the picture's transparency, and nothing of the wall is left where there is no ball.
        for (p, &m) in cutout
            .picture
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .zip(&cutout.mask)
        {
            assert_eq!(p[3], m);
            assert!(m > 0 || *p == [0; 4]);
        }
    }
}

#[test]
fn puts_it_on_a_colour() {
    let (mut photo, _) = ball(600, 400, PLAIN);
    photo.icc = Some(vec![1, 2, 3]);
    photo.profile = Profile::Kept;
    let on_nothing = cut(&photo, None).unwrap();
    let on_green = cut(&photo, Some([0, 200, 80])).unwrap();
    assert_eq!(on_green.mask, on_nothing.mask);
    assert_eq!(on_green.picture.icc, photo.icc);
    assert_eq!(on_green.picture.profile, Profile::Kept);
    assert_eq!(on_green.picture.pixels.len(), 600 * 400 * 3);
    let pixels = on_green.picture.pixels.as_chunks::<3>().0;
    let was = photo.pixels.as_chunks::<3>().0;
    for ((p, was), &m) in pixels.iter().zip(was).zip(&on_green.mask) {
        match m {
            0 => assert_eq!(*p, [0, 200, 80]),
            255 => assert_eq!(p, was),
            _ => {}
        }
    }
}

/// What was see-through stays so, whatever its hidden colour, and the ball around it is still found.
#[test]
fn keeps_what_was_transparent() {
    let (photo, truth) = ball(600, 400, PLAIN);
    let given = |x: usize| match x {
        0..200 => 0,
        200..260 => 128,
        _ => 255,
    };
    let pixels = photo
        .pixels
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .flat_map(|(i, &[r, g, b])| match given(i % 600) {
            0 => [255, 0, 255, 0],
            a => [r, g, b, a],
        })
        .collect();
    let cutout = cut(&picture(600, 400, pixels), None).unwrap();
    let truth: Vec<f32> = truth
        .iter()
        .enumerate()
        .map(|(i, a)| a * f32::from(given(i % 600)) / 255.)
        .collect();
    let wrong = off(&cutout.mask, &truth);
    println!("mask off by {wrong}");
    assert!(wrong < 0.001, "{wrong}");
    for (i, p) in cutout.picture.pixels.as_chunks::<4>().0.iter().enumerate() {
        assert!(p[3] <= given(i % 600));
        assert!(p[3] > 0 || *p == [0; 4]);
    }
    let nothing = picture(300, 200, vec![0; 300 * 200 * 4]);
    assert!(matches!(cut(&nothing, None), Err(Error::NoSubject)));
}

#[test]
fn says_when_there_is_no_subject() {
    let mut seed = 7u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    };
    let count = 640 * 480;
    for (name, pixels) in [
        ("white", vec![255; count * 3]),
        ("black", vec![0; count * 3]),
        ("noise", (0..count * 3).map(|_| noise()).collect()),
        (
            "gradient",
            (0..count).flat_map(|i| [(i / 640 / 2) as u8; 3]).collect(),
        ),
    ] {
        let result = cut(&picture(640, 480, pixels), None);
        let found = result.as_ref().map(|c| c.coverage).ok();
        assert!(matches!(result, Err(Error::NoSubject)), "{name}: {found:?}");
    }
}

/// Any shape gives a picture of its own size or a plain refusal.
#[test]
fn extreme_shapes() {
    for (w, h) in [(1, 1), (2, 1), (1, 4000), (4000, 1), (16_384, 3), (5, 9000)] {
        for channels in [3, 4] {
            let pixels = (0..w * h * channels).map(|i| (i * 37 % 251) as u8);
            match cut(&picture(w, h, pixels.collect()), None) {
                Ok(cutout) => {
                    assert_eq!(cutout.mask.len(), w * h);
                    assert_eq!(cutout.picture.pixels.len(), w * h * 4);
                }
                Err(e) => assert!(matches!(e, Error::NoSubject), "{w}×{h}: {e}"),
            }
        }
    }
}

#[test]
fn refuses_pixels_that_do_not_fit() {
    for (w, h, len) in [
        (0, 0, 0),
        (10, 0, 0),
        (10, 10, 299),
        (10, 10, 100),
        (u32::MAX, u32::MAX, 12),
        // 2^32 pixels: none, if counted in 32 bits.
        (65_536, 65_536, 0),
        (65_536, 65_536, 3),
    ] {
        let photo = Picture {
            width: w,
            height: h,
            ..picture(0, 0, vec![0; len])
        };
        let result = cut(&photo, None);
        assert!(matches!(result, Err(Error::Pixels { .. })), "{w}×{h} {len}");
    }
}

#[test]
fn refuses_other_weights() {
    let refused = |data| match block_on(Engine::load(data, Choice::Cpu)) {
        Err(Error::Weights(why)) => why,
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("loaded"),
    };
    assert!(refused(vec![]).contains("0 bytes, not the pinned"));
    let mut data = weights();
    data[50_000_000] ^= 1;
    assert!(refused(data.clone()).contains("SHA-256"));
    data.pop();
    assert!(refused(data).contains("not the pinned"));
}

#[test]
fn colours() {
    assert_eq!(colour("0aFF80"), Ok([10, 255, 128]));
    assert_eq!(colour("#ffffff"), Ok([255; 3]));
    for wrong in [
        "", "#", "fff", "fffffff", "+fffff", "##ffff", "gggggg", "ééé",
    ] {
        assert!(colour(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_smaller_picture_for_the_network() {
    let (photo, truth) = ball(900, 600, PLAIN);
    let small = block_on(ENGINE.cut(&photo, None, Some(Size::Small))).unwrap();
    assert_eq!((small.seen, cut(&photo, None).unwrap().seen), (512, 1024));
    let wrong = off(&small.mask, &truth);
    println!("mask off by {wrong}");
    assert!(wrong < 0.004, "{wrong}");
    assert!("640".parse::<Size>().is_err());
}

/// A small wheel in a corner of a large photo, on a ground as rough as gravel, so that colours alone can't find it: at 1024 its spokes are three quarters of a pixel, full size three pixels.
#[test]
fn a_closer_look_finds_thin_things() {
    const SIDE: usize = 4096;
    let (tyre, wall) = ([0.12f32, 0.12, 0.14], [0.62f32, 0.68, 0.7]);
    let truth: Vec<f32> = (0..SIDE * SIDE)
        .map(|i| {
            let (x, y) = ((i % SIDE) as f32 - 500., (i / SIDE) as f32 - 500.);
            let far = x.hypot(y);
            let rim = (30. - (far - 350.).abs()).clamp(0., 1.);
            let hub = (50. - far).clamp(0., 1.);
            // Eight lines through the hub, three pixels wide.
            let spoke = (0..8)
                .map(|i| (i as f32 * std::f32::consts::PI / 8. + 0.1).sin_cos())
                .map(|(sin, cos)| (2. - (x * sin - y * cos).abs()).clamp(0., 1.))
                .fold(0., f32::max);
            rim.max(hub).max(if far < 350. { spoke } else { 0. })
        })
        .collect();
    let pixels = truth.iter().enumerate().flat_map(|(i, a)| {
        // Stones of five pixels, each as light or dark as its place says.
        let stone = (i % SIDE / 5) as u32 * 7919 + (i / SIDE / 5) as u32 * 104_729;
        let light = 0.35 + (stone.wrapping_mul(2_654_435_761) >> 24) as f32 / 255. * 0.65;
        [0, 1, 2].map(|c| ((tyre[c] * a + wall[c] * light * (1. - a)) * 255.).round() as u8)
    });
    let photo = picture(SIDE, SIDE, pixels.collect());
    let look = |size| block_on(ENGINE.cut(&photo, None, Some(size))).unwrap();
    let (whole, close) = (look(Size::Middle), look(Size::Full));
    assert_eq!((whole.seen, close.seen), (1024, 4096));
    let (whole, close) = (off(&whole.mask, &truth), off(&close.mask, &truth));
    println!("mask off by {whole} at 1024, {close} full size");
    assert!(close < whole * 0.2, "{close} {whole}");
}

#[test]
fn a_closer_look_adds_only_what_hangs_together() {
    use pieces::{PIECE, Pieces};
    let (width, height) = (3000, 2000);
    // Subject in the first look's left upper corner, a tenth of the photo each way.
    let whole: Vec<f32> = (0..PIECE * PIECE)
        .map(|i| f32::from(i % PIECE < 102 && i / PIECE < 102))
        .collect();
    let mut pieces = Pieces::new(whole, width, height);
    let places = pieces.places();
    assert_eq!(places, [[0, 0, PIECE, PIECE]]);
    // The piece sees no subject right of 280, but a wire from it to the right, broken for two pixels, and another wire
    // with nothing to hang from.
    let wire = |x: usize, y: usize| match y {
        100..103 => x < 600 || (602..900).contains(&x),
        500..503 => (300..900).contains(&x),
        _ => x < 280 && y < 200,
    };
    let seen: Vec<f32> = (0..PIECE * PIECE)
        .map(|i| f32::from(wire(i % PIECE, i / PIECE)))
        .collect();
    pieces.add(places[0], &seen);
    let close = pieces.finish();
    let at = |x: usize, y: usize| close.row(y, (width, height))[x].0;
    assert_eq!([at(20, 20), at(290, 50), at(2000, 1000)], [1., 0., 0.]);
    assert_eq!([at(500, 101), at(800, 101), at(601, 101)], [1., 1., 0.]);
    assert_eq!(at(800, 501), 0.);
    // Nothing in the picture, or nothing but subject: no edge to look at.
    for all in [0., 1.] {
        let pieces = Pieces::new(vec![all; PIECE * PIECE], width, height);
        assert!(pieces.places().is_empty());
    }
}

#[test]
fn pieces_cover_a_photo_of_any_shape() {
    use pieces::{PIECE, Pieces};
    let edge: Vec<f32> = (0..PIECE * PIECE).map(|i| (i % 2) as f32).collect();
    for (width, height) in [(4096, 3000), (1025, 1024), (3000, 40), (1, 1)] {
        let mut pieces = Pieces::new(edge.clone(), width, height);
        let places = pieces.places();
        let covers = |at: usize, axis: usize| {
            let inside = |p: &[usize; 4]| (p[axis]..p[axis] + p[axis + 2]).contains(&at);
            places.iter().any(inside)
        };
        assert!((0..width).all(|x| covers(x, 0)) && (0..height).all(|y| covers(y, 1)));
        for &place in &places {
            assert!(place[0] + place[2] <= width && place[1] + place[3] <= height);
            pieces.add(place, &vec![0.5; PIECE * PIECE]);
        }
        let close = pieces.finish();
        assert_eq!(close.small().len(), PIECE * PIECE);
        assert!(close.small().iter().all(|m| (m - 0.5).abs() < 1e-3));
    }
}

/// Strands three pixels wide, which the network's mask can only blur: the photo's own pixels must sharpen the mask,
/// and the wall's colour must come out of their edges.
#[test]
fn refines_fine_edges() {
    let (w, h) = (1536, 1536);
    let (hair, wall) = ([0.2f32, 0.12, 0.08], [0.55f32, 0.75, 0.9]);
    let truth: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            // A solid head to the left, and strands out of it that sway.
            let solid = (500. - x + 0.5).clamp(0., 1.);
            let line = (y + 6. * (x / 60.).sin()).rem_euclid(24.) - 12.;
            let strand = if x < 700. {
                (2. - line.abs()).clamp(0., 1.)
            } else {
                0.
            };
            solid.max(strand)
        })
        .collect();
    let rgb: Vec<u8> = truth
        .iter()
        .flat_map(|a| {
            let v = |c: usize| ((hair[c] * a + wall[c] * (1. - a)) * 255.).round() as u8;
            [v(0), v(1), v(2)]
        })
        .collect();
    // The network's mask at its best: the true one, averaged down to its size.
    const SMALL: usize = 512;
    let n = w / SMALL;
    let mask: Vec<f32> = (0..SMALL * SMALL)
        .map(|i| {
            let (x, y) = (i % SMALL * n, i / SMALL * n);
            let cell = (0..n * n).map(|j| truth[(y + j / n) * w + x + j % n]);
            cell.sum::<f32>() / (n * n) as f32
        })
        .collect();
    let grid = refine::Grid::new(&rgb, w, h, &mask, SMALL);
    let (mut before, mut after, mut halo, mut cleaned, mut edges) = (0., 0., 0., 0., 0.);
    for y in 0..h {
        grid.row(&rgb[y * w * 3..][..w * 3], y, h, None, |x, a, colour| {
            let t = truth[y * w + x];
            before += (mask[y / n * SMALL + x / n] - t).abs();
            after += (a - t).abs();
            if t > 0.1 && t < 0.9 && x < 690 {
                edges += 1.;
                for c in 0..3 {
                    halo += (f32::from(rgb[(y * w + x) * 3 + c]) / 255. - hair[c]).abs() / 3.;
                    cleaned += (colour[c] - hair[c]).abs() / 3.;
                }
            }
        });
    }
    let count = (w * h) as f32;
    println!(
        "mask off by {} before, {} after; edge colours off by {} before, {} after",
        before / count,
        after / count,
        halo / edges,
        cleaned / edges
    );
    assert!(after < before * 0.1);
    assert!(cleaned < halo * 0.2);
}
