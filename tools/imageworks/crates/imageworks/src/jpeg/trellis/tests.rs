use super::*;
use crate::jpeg::{CHROMA, LUMA, scaled};
use crate::score::Original;
use crate::{jpeg, tests::zune_rgb};

/// Numbers from 0 to 1 that look random and are the same every time.
struct Dice(u64);
impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Blocks with the falling-off spectrum of a photo, eight times too large as the DCT leaves them.
fn blocks(count: usize, busy: f32) -> Vec<[i16; 64]> {
    let mut dice = Dice(7);
    (0..count)
        .map(|_| {
            std::array::from_fn(|k| {
                let spread = busy * 4000. / (1. + k as f32).powi(2);
                ((dice.roll() + dice.roll() - 1.) * spread) as i16
            })
        })
        .collect()
}

/// What `block` costs by the definition: weighted squared error, plus the price of each symbol a scan would write.
fn cost(trellis: &Trellis, raw: &[i16; 64], block: &[i16; 64]) -> f64 {
    let error = |k: usize, v: i16| {
        let e = f64::from(raw[k]) - f64::from(v) * f64::from(trellis.step[k]);
        e * e * f64::from(trellis.weight[k])
    };
    let energy: f64 = (1..64).map(|k| error(k, 0)).sum();
    let bit = f64::from(trellis.bit) * (f64::from(FLAT) + energy / 63.).powf(0.25);
    let mut bits = 0.;
    for band in &trellis.bands {
        let mut run = 0;
        for &v in &block[band.first..=band.last] {
            if v == 0 {
                run += 1;
                continue;
            }
            while run > 15 {
                bits += f64::from(band.symbol[0xf0]);
                run -= 16;
            }
            let size = bit_length(v.unsigned_abs().into()) as usize;
            bits += f64::from(band.symbol[run << 4 | size]) + size as f64;
            run = 0;
        }
        if run > 0 {
            bits += f64::from(band.end);
        }
    }
    (1..64).map(|k| error(k, block[k])).sum::<f64>() + bit * bits
}

#[test]
fn no_other_choice_is_cheaper() {
    let table = scaled(&LUMA, 60);
    let raws = blocks(400, 1.5);
    let quant = Quant::new(&table);
    let plain: Vec<_> = raws.iter().map(|b| quant.divide(b)).collect();
    let trellis = Trellis::new(0, &table, &plain);
    let (mut changed, mut tried) = (0, 0);
    for (raw, plain) in raws.iter().zip(&plain) {
        let chosen = trellis.choose(raw, *plain);
        assert_eq!(chosen[0], plain[0], "the mean is only rounded");
        changed += usize::from(chosen != *plain);
        let places: Vec<usize> = (1..64).filter(|&k| plain[k] != 0).collect();
        if places.len() > 8 {
            continue;
        }
        tried += 1;
        // Every mix of zero, the nearest value, the next one down and the largest a bit shorter.
        let options = places.iter().map(|&k| {
            let most = plain[k].abs();
            let shorter = (1 << (bit_length(most as u32) - 1)) - 1;
            [0, most, most - 1, shorter].map(|v| v * plain[k].signum())
        });
        let options: Vec<[i16; 4]> = options.collect();
        let least = (0..1usize << (2 * places.len()))
            .map(|mix| {
                let mut block = *plain;
                for (i, &k) in places.iter().enumerate() {
                    block[k] = options[i][mix >> (2 * i) & 3];
                }
                cost(&trellis, raw, &block)
            })
            .fold(f64::INFINITY, f64::min);
        let ours = cost(&trellis, raw, &chosen);
        assert!(ours <= least * 1.00001, "{ours} where {least} is possible");
    }
    println!("{changed} changed, {tried} compared");
    assert!(changed > 100 && tried > 100);
}

#[test]
fn values_only_shrink_and_keep_their_signs() {
    let raws = blocks(300, 3.);
    for (component, base) in [(0, &LUMA), (1, &CHROMA)] {
        for quality in [1, 30, 80, 100] {
            let table = scaled(base, quality);
            let quant = Quant::new(&table);
            let plain: Vec<_> = raws.iter().map(|b| quant.divide(b)).collect();
            let trellis = Trellis::new(component, &table, &plain);
            for (raw, plain) in raws.iter().zip(&plain) {
                for (new, old) in trellis.choose(raw, *plain).iter().zip(plain) {
                    assert!(
                        new.abs() <= old.abs() && new.signum() * old.signum() >= 0,
                        "{old} to {new}"
                    );
                }
            }
        }
    }
}

#[test]
fn prices_follow_the_symbols() {
    // Two blocks with a 1 after two zeros, two empty ones, and so on. The first 1 of a pair is followed by an end of
    // band for its own block (size 0), the second by one for three blocks (size 1 and a bit more).
    let block = |on: bool| {
        let mut b = [0i16; 64];
        b[5] = i16::from(on);
        b
    };
    let blocks: Vec<_> = (0..4000).map(|n| block(n % 4 < 2)).collect();
    let (count, ends) = Band::count(&blocks, 3, 12);
    assert_eq!((count[0x21], count[0x00], count[0x10]), (2000, 1000, 1000));
    assert_eq!((count.iter().sum::<u32>(), ends), (4000, 4000));
    // One bit for half the symbols, two for a quarter: an end costs (1000 × 2 + 1000 × 3) / 4000 bits a block.
    let band = Band::new(&blocks, 3, 12);
    assert!((band.symbol[0x21] - 1.).abs() < 0.02);
    assert!((band.end - 1.25).abs() < 0.02);
    assert!(band.symbol[0x11] > 10., "never seen, so dear");
}

#[test]
fn logarithms() {
    for x in [0.1f32, 0.5, 1., 1.0001, 1.5, 1.9999, 2., 3., 1000.1, 4e9] {
        let exact = f64::from(x).log2();
        assert!((f64::from(log2(x)) - exact).abs() < 1e-4, "log2 of {x}");
    }
}

/// A made-up scene: a sky that brightens downwards, hills, a textured field and a few hard-edged discs.
fn scene(w: usize, h: usize) -> Vec<u8> {
    let mut dice = Dice(3);
    let grid: Vec<f32> = (0..256 * 256).map(|_| dice.roll()).collect();
    let noise = |x: f32, y: f32| {
        let at = |i: usize, j: usize| grid[(j & 255) * 256 + (i & 255)];
        let (i, j, u, v) = (x as usize, y as usize, x.fract(), y.fract());
        let top = at(i, j) * (1. - u) + at(i + 1, j) * u;
        top * (1. - v) + (at(i, j + 1) * (1. - u) + at(i + 1, j + 1) * u) * v
    };
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32, y as f32);
            let rough: f32 = (0..5)
                .map(|o| noise(fx * 2f32.powi(o) / 40., fy * 2f32.powi(o) / 40.) / 2f32.powi(o))
                .sum();
            let hill = h as f32 * (0.35 + 0.25 * noise(fx / 70., 9.));
            let mut p = if fy < hill {
                [110. + fy * 0.3, 160. + fy * 0.2, 225.]
            } else {
                [40. + 70. * rough, 60. + 80. * rough, 30. + 35. * rough]
            };
            if (fx % 97. - 48.).hypot(fy - 0.8 * h as f32) < 17. {
                p = [205., 60. + fx * 0.2, 50.];
            }
            rgb.extend(p.map(|v| v.clamp(0., 255.) as u8));
        }
    }
    rgb
}

/// At the same SSIMULACRA2 score our files are much smaller than those of an encoder with libjpeg's usual steps, plain
/// rounding, progressive scans and optimal Huffman tables.
#[test]
fn smaller_than_plain_rounding_at_the_same_score() {
    let (w, h) = (512, 384);
    let rgb = scene(w, h);
    let original = Original::new(&rgb, w, h);
    let picture = jpeg::Picture::new(&rgb, w, h, None);
    let theirs = |quality: u8| {
        let mut out = Vec::new();
        let mut e = jpeg_encoder::Encoder::new(&mut out, quality);
        e.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_2_0);
        e.set_chroma_subsampling_method(jpeg_encoder::ChromaSubsamplingMethod::Average);
        e.set_progressive(true);
        e.set_optimized_huffman_tables(true);
        e.encode(&rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        out
    };
    let ours = |quality: u8| picture.write(&picture.code(quality));
    // The smallest file that scores `target`.
    let least = |file: &(dyn Fn(u8) -> Vec<u8> + Sync), target: f64| {
        (1..=100u8)
            .into_par_iter()
            .map(file)
            .filter(|f| original.score(&zune_rgb(f)) >= target)
            .map(|f| f.len())
            .min()
            .expect("a quality that reaches the target")
    };
    for target in [40., 60., 75.] {
        let share = least(&ours, target) as f64 / least(&theirs, target) as f64;
        println!("{target}: {share:.3}");
        assert!(share < 0.75, "{share:.3} of its size at {target}");
    }
}
