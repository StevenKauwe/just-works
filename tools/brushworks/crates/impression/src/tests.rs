use std::sync::OnceLock;

use image::{Rgb, RgbImage};

use super::*;

fn srgb(linear: f64) -> u8 {
    let encoded = if linear <= 0.0031308 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}

#[test]
fn identity_preserves_all_three_scores_and_has_zero_pixel_difference() {
    let scene = RgbImage::from_fn(93, 71, |x, y| {
        Rgb([(3 * x) as u8, (5 * y) as u8, (x ^ y) as u8])
    });
    let flat = RgbImage::from_pixel(37, 41, Rgb([140, 120, 80]));
    for image in [scene, flat] {
        let report = compare(&image, &image, &Options::default()).unwrap();
        assert_eq!(
            (report.colour, report.value, report.handling, report.overall),
            (1.0, 1.0, 1.0, 1.0)
        );
        assert_eq!(
            (
                report.delta_e_mean,
                report.delta_e_p90,
                report.lightness_offset
            ),
            (0.0, 0.0, 0.0)
        );
        assert!(report.cells.iter().all(|c| c.delta_e == 0.0
            && c.texture_ratio == 1.0
            && c.variety_paint == c.variety_ref
            && c.hints.is_empty()));
    }
}

#[test]
fn any_zero_component_gives_zero_overall() {
    assert_eq!(overall(1.0, 1.0, 0.0), 0.0);
    assert_eq!(overall(1.0, 0.0, 1.0), 0.0);
    assert_eq!(overall(0.0, 1.0, 1.0), 0.0);
}

#[test]
fn optical_mixture_approaches_the_linear_light_average_at_a_distance() {
    let a = [200, 80, 60];
    let b = [60, 120, 200];
    let linear = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    let mixture = std::array::from_fn(|i| srgb((linear(a[i]) + linear(b[i])) / 2.0));
    let flat = RgbImage::from_pixel(512, 512, Rgb(mixture));
    let checks = RgbImage::from_fn(512, 512, |x, y| {
        Rgb(if (x + y).is_multiple_of(2) { a } else { b })
    });
    let delta_at = |view_deg| {
        compare(
            &checks,
            &flat,
            &Options {
                view_deg,
                ..Options::default()
            },
        )
        .unwrap()
        .delta_e_mean
    };
    let as_lab = |v: [u8; 3]| colour::lab(colour::srgb_to_xyz(v.map(f64::from)));
    // Exactly half the pixels have each of the two unfiltered differences.
    let plain =
        (ciede2000(as_lab(a), as_lab(mixture)) + ciede2000(as_lab(b), as_lab(mixture))) / 2.0;
    let (far, near) = (delta_at(8.0), delta_at(60.0));
    assert!(
        far < 2.0 && plain > 15.0 && near > far,
        "far {far}, near {near}, unfiltered {plain}"
    );
}

fn stroke_scene(dabs: usize, mix_ink: impl Fn(Rgb<u8>, u32, u32) -> Rgb<u8>) -> RgbImage {
    // Draw at the working resolution so that three pixels span 3/768 of the canvas.
    let (w, h) = (768, 512);
    let mut scene = RgbImage::from_fn(w, h, |x, y| {
        let tone = 9.0 * (f64::from(y) / 98.0).sin() + 8.0 * (f64::from(x) / 148.0).cos();
        Rgb([141.0, 128.0, 107.0].map(|v| (v + tone).round() as u8))
    });
    let mut seed = 0xc93e_0b71_u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as u32
    };
    for _ in 0..dabs {
        let (x, y) = (random() % w, random() % h);
        let length = 2 * (6 + random() % 10);
        let thickness = 2 * (1 + random() % 2);
        let angle = f64::from(random()) / f64::from(u32::MAX) * std::f64::consts::TAU;
        let (dy, dx) = angle.sin_cos();
        let ink = mix_ink(*scene.get_pixel(x, y), random(), random());
        for k in 0..length {
            for t in 0..thickness {
                let px = x as i32 + (f64::from(k) * dx - f64::from(t) * dy).round() as i32;
                let py = y as i32 + (f64::from(k) * dy + f64::from(t) * dx).round() as i32;
                if (0..w as i32).contains(&px) && (0..h as i32).contains(&py) {
                    scene.put_pixel(px as u32, py as u32, ink);
                }
            }
        }
    }
    scene
}

fn short_strokes() -> RgbImage {
    stroke_scene(950, |base, strength, sign| {
        let change = (10 + strength % 8) as i32 * if sign.is_multiple_of(2) { 1 } else { -1 };
        Rgb(base.0.map(|v| (i32::from(v) + change).clamp(0, 255) as u8))
    })
}

// Eight sRGB inks with L* between 63 and 68 before jitter.
const DAB_COLOURS: [[u8; 3]; 8] = [
    [222, 133, 153],
    [183, 146, 208],
    [137, 152, 211],
    [107, 172, 178],
    [132, 168, 106],
    [179, 165, 96],
    [221, 148, 99],
    [202, 142, 181],
];

fn broken_colour() -> RgbImage {
    stroke_scene(6000, |_, choice, noise| {
        let base = DAB_COLOURS[choice as usize % DAB_COLOURS.len()];
        let jitter = noise.to_le_bytes();
        Rgb(std::array::from_fn(|c| {
            base[c].saturating_add_signed((jitter[c] % 11) as i8 - 5)
        }))
    })
}

fn shift_fixture() -> &'static (RgbImage, Report) {
    static FIXTURE: OnceLock<(RgbImage, Report)> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let scene = short_strokes();
        let shifted = RgbImage::from_fn(scene.width(), scene.height(), |x, y| {
            *scene.get_pixel(if x < 3 { 2 - x } else { x - 3 }, y)
        });
        let report = compare(&scene, &shifted, &Options::default()).unwrap();
        (scene, report)
    })
}

#[test]
fn moving_short_strokes_three_pixels_preserves_the_impression() {
    let (_, r) = shift_fixture();
    assert!(
        r.colour > 0.9 && r.value > 0.9 && r.handling > 0.9,
        "colour {}, value {}, handling {}",
        r.colour,
        r.value,
        r.handling
    );
}

#[test]
fn rotating_stripes_changes_the_mark_direction() {
    let baseline = shift_fixture().1.handling;
    let cases = [
        (768, 30.0, [[150, 128, 117], [147, 129, 128]]),
        (512, 8.0, [[162, 128, 102], [102, 142, 165]]),
    ];
    for (width, view_deg, inks) in cases {
        let ink = |v: u32| Rgb(inks[(v / 2 % 2) as usize]);
        let horizontal = RgbImage::from_fn(width, 512, |_, y| ink(y));
        let vertical = RgbImage::from_fn(width, 512, |x, _| ink(x));
        let r = compare(
            &horizontal,
            &vertical,
            &Options {
                view_deg,
                ..Options::default()
            },
        )
        .unwrap();
        assert!(
            r.colour > 0.9 && baseline - r.handling >= 0.2,
            "colour {}, handling {}, shifted {baseline}",
            r.colour,
            r.handling
        );
        assert!(r.cells.iter().all(|c| c.dir_ref.abs() < 1e-8
            && (c.dir_paint - 90.0).abs() < 1e-8
            && c.hints.iter().any(|hint| hint.contains("marks run at"))));
    }
}

fn gaussian_blur(scene: &RgbImage, sigma: f64) -> RgbImage {
    let channels = [0, 1, 2].map(|c| {
        let samples: Vec<_> = scene.pixels().map(|p| f64::from(p[c])).collect();
        filter::gaussian(&samples, scene.width() as usize, sigma)
    });
    RgbImage::from_fn(scene.width(), scene.height(), |x, y| {
        let i = (y * scene.width() + x) as usize;
        Rgb(std::array::from_fn(|c| channels[c][i].round() as u8))
    })
}

#[test]
fn blurring_strokes_reduces_handling_and_gives_a_smoother_hint() {
    let (scene, shift) = shift_fixture();
    let r = compare(scene, &gaussian_blur(scene, 4.0), &Options::default()).unwrap();
    assert!(
        r.colour > 0.85 && shift.handling - r.handling >= 0.15,
        "colour {}, handling {}, shifted {}",
        r.colour,
        r.handling,
        shift.handling
    );
    assert!(
        r.cells
            .iter()
            .any(|c| c.hints.iter().any(|s| s == "smoother"))
    );
}

fn displaced_colour_fixture() -> &'static (RgbImage, Report) {
    static FIXTURE: OnceLock<(RgbImage, Report)> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let scene = broken_colour();
        let (w, h) = scene.dimensions();
        let displaced = RgbImage::from_fn(w, h, |x, y| {
            let a = (f64::from(x) / 110.0).sin();
            let b = (f64::from(y) / 81.0).sin();
            // At the four-pixel horizontal extremes the vertical shifts cancel.
            let sx = (f64::from(x) + 2.0 * (a + b))
                .round()
                .clamp(0.0, f64::from(w - 1));
            let sy = (f64::from(y) + a - b).round().clamp(0.0, f64::from(h - 1));
            *scene.get_pixel(sx as u32, sy as u32)
        });
        let report = compare(&scene, &displaced, &Options::default()).unwrap();
        (scene, report)
    })
}

#[test]
fn displacing_broken_colour_preserves_handling() {
    let (_, r) = displaced_colour_fixture();
    println!(
        "displaced handling {:.6}, overall {:.6}",
        r.handling, r.overall
    );
    assert!(r.handling > 0.85, "displaced handling {}", r.handling);
}

#[test]
fn blurring_broken_colour_loses_handling_and_overall() {
    let (scene, displaced) = displaced_colour_fixture();
    let r = compare(scene, &gaussian_blur(scene, 3.0), &Options::default()).unwrap();
    println!(
        "blurred handling {:.6}, overall {:.6}",
        r.handling, r.overall
    );
    assert!(
        r.handling < 0.6 && displaced.handling - r.handling >= 0.25,
        "blurred handling {}, displaced {}",
        r.handling,
        displaced.handling
    );
    assert!(
        displaced.overall - r.overall >= 0.1,
        "blurred overall {}, displaced {}",
        r.overall,
        displaced.overall
    );
}

#[test]
fn posterising_broken_colour_loses_hues_handling_and_overall() {
    let (scene, displaced) = displaced_colour_fixture();
    let palette = [
        [141, 128, 107],
        DAB_COLOURS[0],
        DAB_COLOURS[1],
        DAB_COLOURS[2],
        DAB_COLOURS[4],
        DAB_COLOURS[6],
    ];
    let posterised = RgbImage::from_fn(scene.width(), scene.height(), |x, y| {
        let p = scene.get_pixel(x, y);
        let nearest = palette
            .iter()
            .min_by_key(|ink| {
                (0..3)
                    .map(|c| u32::from(p[c].abs_diff(ink[c])).pow(2))
                    .sum::<u32>()
            })
            .unwrap();
        Rgb(*nearest)
    });
    let r = compare(scene, &posterised, &Options::default()).unwrap();
    let n = r.cells.len();
    let ratios = r.cells.iter().map(|c| c.variety_paint / c.variety_ref);
    let mean_d_variety = ratios
        .clone()
        .map(|ratio| (ratio.ln().abs() / 4.0_f64.ln()).min(1.0))
        .sum::<f64>()
        / n as f64;
    let low_variety = ratios.filter(|&ratio| ratio < 0.4).count();
    let fewer_hues = r
        .cells
        .iter()
        .filter(|c| c.hints.iter().any(|s| s == "fewer hues"))
        .count();
    println!(
        "posterised handling {:.6}, overall {:.6}, mean d_variety {mean_d_variety:.6}, ratio < 0.4 in {low_variety}/{n}, fewer hues in {fewer_hues}/{n}",
        r.handling, r.overall
    );
    assert!(r.handling < 0.75, "posterised handling {}", r.handling);
    assert!(mean_d_variety > 0.6, "mean d_variety {mean_d_variety}");
    assert!(
        low_variety > n / 2 && fewer_hues > n / 2,
        "ratio < 0.4 in {low_variety}/{n}, fewer hues in {fewer_hues}/{n}"
    );
    // Six flat inks keep the fixture's colour and value closely (they are its own inks), so the gap on the total is
    // smaller than the blur's; it must still be clear of good paint by more than 0.05.
    assert!(
        displaced.overall - r.overall >= 0.05,
        "posterised overall {}, displaced {}",
        r.overall,
        displaced.overall
    );
}

#[test]
fn inverted_lightness_breaks_the_value_pattern() {
    // Two neutral Lab fields (a* = b* = 0), encoded to RGB8 after inversion.
    let field = |invert| {
        RgbImage::from_fn(256, 192, |x, y| {
            let l = 50.0 + 27.0 * (f64::from(x) / 11.0).cos() + 13.0 * (f64::from(y) / 8.0).sin();
            let l = if invert { 100.0 - l } else { l };
            Rgb([srgb(((l + 16.0) / 116.0).powi(3)); 3])
        })
    };
    let r = compare(&field(false), &field(true), &Options::default()).unwrap();
    assert!(r.value < 0.3, "value {}", r.value);
}

#[test]
fn centre_crop_is_measured_in_original_reference_pixels() {
    let paint = RgbImage::from_pixel(100, 100, Rgb([10, 20, 30]));
    let wide = RgbImage::new(120, 100);
    let error = compare(&wide, &paint, &Options::default()).unwrap_err();
    assert!(error.contains("1.200000") && error.contains("1.000000"));
    let wider = RgbImage::from_fn(103, 100, |x, _| {
        if (1..101).contains(&x) {
            Rgb([10, 20, 30])
        } else {
            Rgb([255; 3])
        }
    });
    let r = compare(&wider, &paint, &Options::default()).unwrap();
    assert_eq!(r.reference_crop, [1, 0, 100, 100]);
    assert_eq!(r.delta_e_mean, 0.0);
}

#[test]
fn exact_area_average_includes_fractional_boundary_pixels() {
    let rows = [
        [0.0, 0.0, 100.0, 200.0, 200.0],
        [30.0, 30.0, 130.0, 230.0, 230.0],
    ];
    let small = raster::area_resize([5, 2], [2, 1], |x, y| [rows[y as usize][x as usize]]);
    assert_eq!(small, [[35.0], [195.0]]);
    assert_eq!(raster::fit([1000, 650], 768), [768, 499]);
}

#[test]
fn coordinate_grid_blends_each_dash_once_and_uses_canvas_coordinates() {
    let base = Rgb([100; 3]);
    let image = RgbImage::from_pixel(160, 120, base);
    let grid = coordinate_grid(&image, 160, 50).unwrap();
    assert_eq!(grid.get_pixel(50, 2).0, [50; 3]);
    assert_eq!(grid.get_pixel(50, 6).0, [178; 3]);
    assert_eq!(*grid.get_pixel(51, 2), base);
    assert_eq!(grid.get_pixel(100, 2).0, [50; 3]);
    assert_eq!(grid.get_pixel(101, 2).0, [50; 3]);
    assert_eq!(*grid.get_pixel(102, 2), base);
    assert_eq!(grid.get_pixel(100, 100).0, [178; 3]);

    let ramp = RgbImage::from_fn(4, 3, |x, _| Rgb([(x * 40) as u8; 3]));
    let enlarged = coordinate_grid(&ramp, 8, 50).unwrap();
    assert_eq!(enlarged.dimensions(), (8, 6));
    assert_eq!(enlarged.get_pixel(3, 2).0, [50; 3]);
    let stripes = RgbImage::from_fn(10, 6, |x, _| Rgb([if x == 6 { 200 } else { 0 }; 3]));
    let smaller = coordinate_grid(&stripes, 4, 50).unwrap();
    assert_eq!(smaller.dimensions(), (4, 2));
    // At y=0 a black/white dash covers the whole row. x=2 gets black at 50%.
    assert_eq!(smaller.get_pixel(2, 0).0, [40; 3]);
}

#[test]
fn diagnostic_uses_pixel_differences_and_the_report_ranks_cells() {
    let reference = RgbImage::from_pixel(60, 40, Rgb([20; 3]));
    let painting = RgbImage::from_fn(60, 40, |x, y| {
        if x > 5 && x < 15 && y < 20 {
            Rgb([250, 166, 70])
        } else {
            Rgb([20; 3])
        }
    });
    let (r, diag) = compare_with_diagnostic(
        &reference,
        &painting,
        &Options {
            grid: 3,
            view_deg: 360.0,
        },
    )
    .unwrap();
    assert_eq!(diag.dimensions(), (204, 40));
    assert_eq!(diag.get_pixel(65, 10).0, [243, 234, 214]); // gap
    assert_eq!(diag.get_pixel(72 + 10, 10).0, [250, 166, 70]);
    assert_eq!(diag.get_pixel(144 + 10, 10).0, [163, 61, 36]);
    assert_eq!(diag.get_pixel(144 + 16, 10).0, [243, 234, 214]); // same cell
    assert_eq!(diag.get_pixel(144 + 20, 10).0, [167, 155, 134]); // grid at 40%
    assert_eq!(
        (r.cells[0].ref_hex.as_str(), r.cells[0].paint_hex.as_str()),
        ("#141414", "#7c562b")
    );
    assert!(r.cells[0].hints.iter().any(|s| s == "busier"));
    assert!(r.cells[0].texture_ratio.is_infinite());
    assert!(serde_json::to_value(&r).unwrap()["cells"][0]["texture_ratio"].is_null());
    assert_eq!(r.worst[0], "0,0");
    assert_eq!(r.worst.len(), 5);
}

#[test]
fn broad_gaussian_matches_three_reflected_boxes_even_on_a_small_plane() {
    let (w, h) = (5, 3);
    let plane: Vec<_> = (0..w * h).map(|i| f64::from(i * i)).collect();
    let mirror = |i: i32, n| {
        let j = i.rem_euclid(2 * n);
        j.min(2 * n - 1 - j) as usize
    };
    let mut expected = plane.clone();
    // Kovesi's three odd widths for sigma 16 are 31, 31 and 33.
    for radius in [15, 15, 16] {
        let mut next = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0.0;
                for dy in -radius..=radius {
                    for dx in -radius..=radius {
                        sum += expected[mirror(y + dy, h) * w as usize + mirror(x + dx, w)];
                    }
                }
                next.push(sum / f64::from((2 * radius + 1).pow(2)));
            }
        }
        expected = next;
    }
    let actual = filter::gaussian(&plane, w as usize, 16.0);
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-10)
    );
    assert_eq!(filter::gaussian(&plane, w as usize, 0.49), plane);
}

fn assert_sample_lab(actual: [f64; 3], expected: [f64; 3]) {
    assert!(
        actual
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() <= 0.005001),
        "Lab {actual:?}, expected {expected:?}"
    );
}

#[test]
fn uniform_sample_has_one_cluster_and_zero_spread() {
    let image = RgbImage::from_pixel(12, 10, Rgb([68, 136, 119]));
    let report = sample(&image, &["0,0,12,10"], None, 3, None).unwrap();
    let area = &report.areas[0];
    assert_eq!(area.pixels, 120);
    assert_eq!(area.image.mean_hex, "#448877");
    assert_eq!(area.image.l_spread, 0.0);
    assert_eq!(area.image.clusters.len(), 1);
    let cluster = &area.image.clusters[0];
    assert_eq!(
        (cluster.share, cluster.hex.as_str(), cluster.lab),
        (1.0, "#448877", area.image.mean)
    );
    assert_eq!(area.image.cluster_stride, Some(1));
}

#[test]
fn red_and_blue_stripes_keep_both_inks_and_mix_in_linear_light() {
    let red = [255, 0, 0];
    let blue = [0, 0, 255];
    let stripes = RgbImage::from_fn(80, 40, |x, _| {
        Rgb(if (x / 4).is_multiple_of(2) { red } else { blue })
    });
    let report = sample(&stripes, &["0,0,80,40"], None, 2, Some([1, 1])).unwrap();
    let stats = &report.areas[0].image;
    let mix = colour::lab(colour::linear_rgb_to_xyz([0.5, 0.0, 0.5]));
    assert_sample_lab(stats.mean, mix);
    assert_eq!(stats.mean_hex, "#bc00bc");
    assert_eq!(stats.grid.as_ref().unwrap()[0][0], Some(stats.mean));
    assert!((stats.chroma - mix[1].hypot(mix[2])).abs() < 0.005);
    assert_eq!(stats.clusters.len(), 2);
    let [red_lab, blue_lab] =
        [red, blue].map(|c| colour::lab(colour::srgb_to_xyz(c.map(f64::from))));
    assert!((stats.l_spread - (red_lab[0] - blue_lab[0]) / 2.0).abs() < 0.005);
    for (cluster, (ink, expected)) in stats
        .clusters
        .iter()
        .zip([("#ff0000", red_lab), ("#0000ff", blue_lab)])
    {
        assert_eq!(cluster.share, 0.5);
        assert_eq!(cluster.hex, ink);
        assert_sample_lab(cluster.lab, expected);
    }
    println!(
        "red/blue mean {:?} {}, spread {}, clusters {:?}",
        stats.mean, stats.mean_hex, stats.l_spread, stats.clusters
    );
}

#[test]
fn triangle_and_fractional_box_select_pixel_centres() {
    let image = RgbImage::from_pixel(100, 100, Rgb([25, 35, 45]));
    let triangle = "poly:0,0;100,0;0,100";
    let fractional = "-2,0.5,2.5,3.5";
    let report = sample(&image, &[triangle, fractional], None, 0, Some([2, 2])).unwrap();
    let inside = (0..100)
        .flat_map(|y| (0..100).map(move |x| (f64::from(x) + 0.5, f64::from(y) + 0.5)))
        .filter(|(cx, cy)| cx + cy < 100.0)
        .count();
    let [a, b] = report.areas.as_slice() else {
        panic!("expected two areas")
    };
    assert_eq!((a.area.as_str(), a.pixels), (triangle, inside));
    assert_eq!(a.image.grid.as_ref().unwrap()[1][1], None);
    assert_eq!((b.area.as_str(), b.pixels), (fractional, 6));
    assert!(a.image.clusters.is_empty() && a.image.cluster_stride.is_none());
    println!(
        "triangle {} pixels, clipped fractional box {} pixels",
        a.pixels, b.pixels
    );
}

#[test]
fn grid_uses_clipped_geometric_bounds_and_even_odd_membership() {
    let bands = RgbImage::from_fn(8, 8, |x, _| if x < 4 { Rgb([0; 3]) } else { Rgb([255; 3]) });
    // The clipped triangle has horizontal bounds [1, 7]. All white pixels fall in column 2.
    let report = sample(
        &bands,
        &[
            "poly:-5,-4;7,-4;7,4",
            "poly:0,0;4,4;0,4;4,0",
            "poly:-2,7;5,6;-2,3",
        ],
        None,
        0,
        Some([2, 1]),
    )
    .unwrap();
    let grid = report.areas[0].image.grid.as_ref().unwrap();
    assert_eq!(grid[0], [Some([0.0; 3]), Some([100.0, 0.0, 0.0])]);
    assert_eq!(report.areas[1].pixels, 8);
    // On the last triangle both rows at y=4.5 and 6.5 end at x=1.5, exclusive.
    assert_eq!(report.areas[2].pixels, 6);
}

#[test]
fn reference_sampling_uses_compares_crop_resizer_and_refusal() {
    let paint = RgbImage::from_pixel(50, 50, Rgb([0, 0, 255]));
    let reference = RgbImage::from_fn(112, 100, |x, _| {
        if x < 6 {
            Rgb([0, 255, 0])
        } else {
            Rgb([255, 0, 0])
        }
    });
    let measure = |reference: &RgbImage| sample(&paint, &["0,0,50,50"], Some(reference), 2, None);
    let report = measure(&reference).unwrap();
    let area = &report.areas[0];
    let other = area.against.as_ref().unwrap();
    assert_eq!(area.pixels, 2500);
    assert_eq!(other.mean_hex, "#ff0000");
    assert_sample_lab(
        other.mean,
        colour::lab(colour::srgb_to_xyz([255.0, 0.0, 0.0])),
    );
    assert_eq!(other.l_spread, 0.0);
    assert_eq!(area.delta_e, Some(52.88));

    // Each destination pixel covers two different sRGB columns. Preserve their fractional mean.
    let stripes = RgbImage::from_fn(112, 100, |x, _| {
        Rgb([if x.is_multiple_of(2) { 0 } else { 255 }; 3])
    });
    let resampled = measure(&stripes).unwrap();
    assert_sample_lab(
        resampled.areas[0].against.as_ref().unwrap().mean,
        colour::lab(colour::srgb_to_xyz([127.5; 3])),
    );
    let too_wide = RgbImage::new(120, 100);
    let error = measure(&too_wide).unwrap_err();
    assert_eq!(
        error,
        compare(&too_wide, &paint, &Options::default()).unwrap_err()
    );
    assert!(error.contains("over 6% per edge"));
}

#[test]
fn quadrant_grid_reports_four_ink_colours_in_row_order() {
    let inks = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255; 3]];
    let image = RgbImage::from_fn(8, 8, |x, y| Rgb(inks[(y / 4 * 2 + x / 4) as usize]));
    let report = sample(&image, &["0,0,8,8"], None, 0, Some([2, 2])).unwrap();
    let grid = report.areas[0].image.grid.as_ref().unwrap();
    assert_eq!(grid.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2]);
    for (cell, ink) in grid.iter().flatten().zip(inks) {
        assert_sample_lab(
            cell.unwrap(),
            colour::lab(colour::srgb_to_xyz(ink.map(f64::from))),
        );
    }
    println!("quadrant grid {grid:?}");
}

#[test]
fn three_equal_clusters_apportion_one_hundred_hundredths() {
    let image = RgbImage::from_fn(9, 1, |x, _| {
        Rgb([[255, 0, 0], [0, 255, 0], [0, 0, 255]][x as usize % 3])
    });
    let report = sample(&image, &["0,0,9,1"], None, 8, None).unwrap();
    let clusters = &report.areas[0].image.clusters;
    assert_eq!(
        clusters.iter().map(|c| c.share).collect::<Vec<_>>(),
        [0.34, 0.33, 0.33]
    );
    assert_eq!(
        clusters.iter().map(|c| c.hex.as_str()).collect::<Vec<_>>(),
        ["#ff0000", "#0000ff", "#00ff00"]
    );
}

#[test]
fn lloyd_moves_a_grey_to_its_new_nearest_centre() {
    let inks = [0, 24, 72, 120, 192];
    let image = RgbImage::from_fn(5, 1, |x, _| Rgb([inks[x as usize]; 3]));
    let report = sample(&image, &["0,0,5,1"], None, 2, None).unwrap();
    let groups = &report.areas[0].image.clusters;
    // 120 starts nearer the median seed (72), then moves to the group seeded by 192.
    for (group, members) in groups.iter().zip([&inks[..3], &inks[3..]]) {
        let ls = members
            .iter()
            .map(|&v| colour::lab(colour::srgb_to_xyz([f64::from(v); 3]))[0]);
        assert_sample_lab(
            group.lab,
            [ls.sum::<f64>() / members.len() as f64, 0.0, 0.0],
        );
        assert_eq!(group.share, members.len() as f64 / 5.0);
    }
    assert_eq!(groups.len(), 2);
}

#[test]
fn fixed_stride_only_subsamples_the_clusters() {
    let stripes = RgbImage::from_fn(402, 100, |x, _| {
        Rgb(if x.is_multiple_of(2) {
            [255, 0, 0]
        } else {
            [0, 0, 255]
        })
    });
    let report = sample(&stripes, &["0,0,402,100"], None, 3, Some([1, 1])).unwrap();
    let area = &report.areas[0];
    let stats = &area.image;
    assert_eq!(area.pixels, 40_200);
    assert_eq!(stats.cluster_stride, Some(2));
    assert_eq!(stats.clusters.len(), 1);
    assert_eq!(
        (stats.clusters[0].hex.as_str(), stats.clusters[0].share),
        ("#ff0000", 1.0)
    );
    assert_eq!(stats.mean_hex, "#bc00bc");
    assert_eq!(stats.l_spread, 10.47);
    assert_eq!(stats.grid.as_ref().unwrap()[0][0], Some(stats.mean));
}

#[test]
fn an_off_stride_median_leaves_room_for_all_three_sampled_inks() {
    let inks = [[255, 0, 0], [0, 0, 255], [255, 0, 255]];
    let image = RgbImage::from_fn(900, 90, |x, _| {
        Rgb(if x.is_multiple_of(3) {
            inks[(x / 3 % 3) as usize]
        } else {
            [0, 255, 0]
        })
    });
    let report = sample(&image, &["0,0,900,90"], None, 3, None).unwrap();
    let stats = &report.areas[0].image;
    assert_eq!(stats.cluster_stride, Some(3));
    let mut hexes: Vec<_> = stats.clusters.iter().map(|c| c.hex.as_str()).collect();
    hexes.sort_unstable();
    assert_eq!(hexes, ["#0000ff", "#ff0000", "#ff00ff"]);
    assert_eq!(
        stats.clusters.iter().map(|c| c.share).collect::<Vec<_>>(),
        [0.34, 0.33, 0.33]
    );
}
