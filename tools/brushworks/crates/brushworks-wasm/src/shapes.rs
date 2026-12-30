//! Paint flat shapes and strokes on the selected device.
//! Each stroke is laid right after the shape it follows, lit as the shape under it is, and an inside stroke is
//! clipped to that shape.

use std::sync::Arc;

use brushworks::{FormLight, PaintObserver, Painting};
use brushworks_paint::Item;
use brushworks_program::{Brushstroke, Region};

use crate::scene::{self, Mark, Shape};

/// The painted region's RGB pixels with opaque alpha, as a canvas takes them.
pub fn rgba(rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgb.len() / 3 * 4);
    for &[r, g, b] in rgb.as_chunks::<3>().0 {
        out.extend_from_slice(&[r, g, b, 255]);
    }
    out
}

fn clip_bounds(points: &[[f32; 2]], canvas: [usize; 2]) -> Option<([usize; 2], [usize; 2])> {
    let start: [usize; 2] = std::array::from_fn(|k| {
        points
            .iter()
            .map(|p| p[k])
            .fold(f32::INFINITY, f32::min)
            .floor()
            .clamp(0., canvas[k] as f32) as usize
    });
    let end: [usize; 2] = std::array::from_fn(|k| {
        points
            .iter()
            .map(|p| p[k])
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil()
            .clamp(0., canvas[k] as f32) as usize
    });
    (start[0] < end[0] && start[1] < end[1]).then_some((start, end))
}

/// Mirrors brushworks-program's Mask::new and Polygon::coverage_in for a region with zero feather.
fn clip_mask(pts: &[[f64; 2]], canvas: [usize; 2]) -> Option<(Vec<f32>, [i32; 2], [usize; 2])> {
    let points: Vec<_> = pts.iter().map(|p| p.map(|v| v as f32)).collect();
    let (start, end) = clip_bounds(&points, canvas)?;
    let size = [end[0] - start[0], end[1] - start[1]];
    let mut mask = Vec::with_capacity(size[0] * size[1]);
    let mut crossings = Vec::new();
    for y in start[1]..end[1] {
        let y = y as f32 + 0.5;
        crossings.clear();
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            if (a[1] > y) != (b[1] > y) {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                crossings.push(a[0] + dx * (y - a[1]) / dy);
            }
        }
        for x in start[0]..end[0] {
            let x = x as f32 + 0.5;
            mask.push((crossings.iter().filter(|&&edge| x < edge).count() % 2) as f32);
        }
    }
    Some((mask, start.map(|v| v as i32), size))
}

/// The film paints each shape and the observer lays the strokes that follow it.
struct Strokes<'a> {
    remaining: &'a [Mark],
    painted: Vec<(&'a Shape, Option<FormLight>)>,
}

impl<'a> Strokes<'a> {
    /// One shape lights the whole stroke. An inside stroke takes the shape under its first point, so a sweep
    /// started on a form stays in it even when the middle of its path has gone past the edge.
    fn shape_for(
        &self,
        stroke: &Brushstroke,
        inside: bool,
    ) -> Option<&(&'a Shape, Option<FormLight>)> {
        let q = if inside {
            stroke.path.first()
        } else {
            stroke.path.get(stroke.path.len() / 2)
        }?;
        self.painted
            .iter()
            .rev()
            .find(|(shape, _)| shape.has_colour_at(q.map(f64::from)))
    }

    fn lay(&self, painting: &mut Painting, stroke: &Brushstroke, inside: bool, glint: bool) {
        let under = self.shape_for(stroke, inside);
        let light = under
            .and_then(|(_, light)| light.as_ref())
            .filter(|_| !glint);
        let lay = |s: &Brushstroke, painting: &mut Painting| match light {
            Some(light) => s.lay_lit(painting, &|q, col| light.lit(col, q)),
            None => s.lay(painting),
        };
        let Some((shape, _)) = under.filter(|_| inside) else {
            lay(stroke, painting);
            return;
        };
        if let Some(start) = painting.recorded_strokes() {
            let Some((mask, origin, size)) = clip_mask(&shape.pts, painting.size()) else {
                return;
            };
            let clip = painting
                .record_clip(&mask, origin, size)
                .expect("recording painting");
            lay(stroke, painting);
            painting.clip_recorded_since(start, clip);
        } else {
            let points: Vec<_> = shape.pts.iter().map(|p| p.map(|v| v as f32)).collect();
            if clip_bounds(&points, painting.size()).is_some() {
                let clipped = Brushstroke {
                    clip: Some(Arc::new(Region {
                        points,
                        feather: 0.0,
                        smooth: false,
                    })),
                    ..stroke.clone()
                };
                lay(&clipped, painting);
            }
        }
    }
}

impl PaintObserver for Strokes<'_> {
    fn begin(&mut self, painting: &mut Painting) {
        // (a shape of fewer than three points is never recorded, so no item will come for it: pass over it, or the
        // strokes after it would wait for it and never be laid)
        while let Some((mark, rest)) = self.remaining.split_first() {
            match mark {
                Mark::Stroke(stroke, inside) => self.lay(painting, stroke, *inside, false),
                Mark::Glint(stroke, inside) => self.lay(painting, stroke, *inside, true),
                Mark::Shape(shape) if shape.pts.len() < 3 => {}
                Mark::Shape(_) => break,
            }
            self.remaining = rest;
        }
    }

    fn before(&mut self, _painting: &Painting, _item: &Item) {}

    fn after(&mut self, painting: &mut Painting, item: &Item) {
        self.after_lit(painting, item, None);
    }

    fn after_lit(&mut self, painting: &mut Painting, item: &Item, light: Option<&FormLight>) {
        let Some((Mark::Shape(shape), rest)) = self.remaining.split_first() else {
            return;
        };
        let prefix = if shape.subject { "subject" } else { "ground" };
        if item
            .family
            .strip_prefix(prefix)
            .and_then(|id| id.parse().ok())
            == Some(shape.id)
        {
            self.painted.push((shape, light.cloned()));
            self.remaining = rest;
            self.begin(painting);
        }
    }
}

/// Paint `marks` (given in the `w` x `h` region's own pixels) on the CPU and return the region as RGBA.
pub fn paint(marks: Vec<Mark>, light: scene::Light, seed: u32, w: usize, h: usize) -> Vec<u8> {
    paint_revealed(marks, light, 1.0, seed, w, h, 1, &mut |_, _| {}).expect("paint shapes")
}

/// [`paint`] with the region's RGBA shown after each intermediate step through the shapes.
#[allow(clippy::too_many_arguments)]
pub fn paint_revealed(
    marks: Vec<Mark>,
    light: scene::Light,
    brushes: f32,
    seed: u32,
    w: usize,
    h: usize,
    steps: usize,
    reveal: &mut dyn FnMut(usize, &[u8]),
) -> Result<Vec<u8>, String> {
    brushworks::set_style(scene::style(brushes));
    let film = scene::film(&marks, light, w as f64);
    let size = [w.min(brushworks::WI), h.min(brushworks::HI)];
    let mut strokes = Strokes {
        remaining: &marks,
        painted: Vec::new(),
    };
    brushworks::paint_frame_revealed(
        &film,
        0.0,
        seed,
        [0, 0],
        size,
        steps,
        Some(&mut strokes),
        &mut |k, rgb| reveal(k, &rgba(rgb)),
    )
    .map(|rgb| rgba(&rgb))
}

/// Paint on the device chosen by `brushworks::use_device`, awaiting it in the browser.
#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
pub async fn paint_async(
    marks: &[Mark],
    light: scene::Light,
    brushes: f32,
    seed: u32,
    w: usize,
    h: usize,
    steps: usize,
    reveal: &mut dyn FnMut(usize, &[u8]),
) -> Result<Vec<u8>, String> {
    brushworks::set_style(scene::style(brushes));
    let film = scene::film(marks, light, w as f64);
    let size = [w.min(brushworks::WI), h.min(brushworks::HI)];
    let mut strokes = Strokes {
        remaining: marks,
        painted: Vec::new(),
    };
    brushworks::paint_frame_async_revealed(
        &film,
        0.0,
        seed,
        [0, 0],
        size,
        steps,
        Some(&mut strokes),
        &mut |k, rgb| reveal(k, &rgba(rgb)),
    )
    .await
    .map(|rgb| rgba(&rgb))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Kind;
    use brushworks_kit::{ell_pts, rect_pts, rgb};

    const SUBJECT: u32 = 0xE8B866;
    const SUNSET: scene::Light = scene::Light {
        preset: 1,
        from: 7,
        shade: 0,
    };
    const SHORT: [f64; 2] = [1120.0, 1280.0];
    const LONG: [f64; 2] = [620.0, 1300.0];
    const Y: usize = 560;

    fn probe(col: u32, span: [f64; 2]) -> Brushstroke {
        probe_at(col, span, Y)
    }

    fn probe_at(col: u32, [start, end]: [f64; 2], y: usize) -> Brushstroke {
        let path = (0..=40)
            .map(|i| [start + (end - start) * f64::from(i) / 40.0, y as f64])
            .collect();
        let mut stroke = scene::stroke(rgb(col), 48.0, 0x5EED_0001, path);
        stroke.alt = stroke.color;
        stroke.brush.pickup = 0.0;
        stroke
    }

    fn probe_frame(subject_col: u32, mark: Option<Mark>, light: scene::Light) -> Vec<u8> {
        probe_frame_with(subject_col, mark.into_iter().collect(), light)
    }

    fn page_shape(id: u32, col: u32, subject: bool, pts: Vec<[f64; 2]>) -> Shape {
        Shape {
            col: rgb(col),
            subject,
            outline: false,
            kind: Kind::Plain,
            id,
            pts,
        }
    }

    fn probe_marks(subject_col: u32) -> Vec<Mark> {
        vec![
            Mark::Shape(page_shape(
                1,
                0x9DA6C6,
                false,
                rect_pts(-60.0, -60.0, 2040.0, 680.0),
            )),
            Mark::Shape(page_shape(
                2,
                0xB78C50,
                false,
                rect_pts(-60.0, 600.0, 2040.0, 540.0),
            )),
            Mark::Shape(page_shape(
                3,
                subject_col,
                true,
                ell_pts(960.0, Y as f64, 440.0, 340.0, 96, 0.0),
            )),
        ]
    }

    fn test_backend() -> brushworks::Choice {
        if std::env::var("OIL_TEST_WEB_GPU").is_ok_and(|v| v == "1") {
            brushworks::Choice::Gpu
        } else {
            brushworks::Choice::Cpu
        }
    }

    /// The device is global. Run GPU tests serially with
    /// OIL_TEST_WEB_GPU=1 cargo test --release -p brushworks-wasm --lib -- --test-threads=1
    fn probe_frame_with(subject_col: u32, strokes: Vec<Mark>, light: scene::Light) -> Vec<u8> {
        let mut marks = probe_marks(subject_col);
        marks.extend(strokes);
        pollster::block_on(brushworks::use_device(test_backend())).unwrap();
        let pixels = paint(marks, light, 1, 1920, 1080);
        pollster::block_on(brushworks::use_device(brushworks::Choice::Cpu)).unwrap();
        pixels
    }

    /// Mean 8-bit sRGB of the pixels centred within 12 px of this stretch of the horizontal path.
    fn core_mean(pixels: &[u8], span: [f64; 2], from_pct: u32, to_pct: u32) -> [f64; 3] {
        core_mean_at(pixels, span, Y, from_pct, to_pct)
    }

    fn core_mean_at(
        pixels: &[u8],
        [start, end]: [f64; 2],
        row: usize,
        from_pct: u32,
        to_pct: u32,
    ) -> [f64; 3] {
        let x = |pct| (start + (end - start) * f64::from(pct) / 100.0).round() as usize;
        let (left, right) = (x(from_pct), x(to_pct));
        let mut sum = [0u32; 3];
        for y in row - 12..row + 12 {
            let row = &pixels[4 * (y * 1920 + left)..4 * (y * 1920 + right)];
            for p in row.as_chunks::<4>().0 {
                for k in 0..3 {
                    sum[k] += u32::from(p[k]);
                }
            }
        }
        sum.map(|s| f64::from(s) / (24 * (right - left)) as f64)
    }

    /// CIE76 between two mean sRGB colours on the 0–255 scale, with the D65 reference white.
    fn delta_e(a: [f64; 3], b: [f64; 3]) -> f64 {
        let lab = |rgb: [f64; 3]| {
            let [r, g, b] = rgb.map(|v| {
                let s = v / 255.0;
                if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            });
            let x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047;
            let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
            let z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883;
            let [x, y, z] = [x, y, z].map(|t| {
                if t > 216.0 / 24389.0 {
                    t.cbrt()
                } else {
                    ((24389.0 / 27.0) * t + 16.0) / 116.0
                }
            });
            [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
        };
        let (a, b) = (lab(a), lab(b));
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
    }

    #[test]
    fn a_chosen_shadow_turns_the_shadow_side() {
        let blue_minus_red = |shade| {
            let pixels = probe_frame_with(SUBJECT, vec![], scene::Light { shade, ..SUNSET });
            let [r, _, b] = core_mean(&pixels, SHORT, 25, 75);
            b - r
        };
        let (sky, bounce) = (blue_minus_red(1), blue_minus_red(3));
        let difference = sky - bounce;
        // CPU blue sky minus warm bounce was 91.571875 in mean B−R, and 0 with lighting ignoring the shade.
        assert!(
            difference > 45.7859375,
            "shadow-side mean B−R {sky} for blue sky, {bounce} for warm bounce, difference {difference}"
        );
    }

    #[test]
    fn a_picked_colour_is_not_lit_twice() {
        let picked = scene::colour_at(&probe_marks(SUBJECT), [1200.0, Y as f64]).unwrap();
        assert_eq!(picked, rgb(SUBJECT));
        let reference = core_mean(&probe_frame_with(SUBJECT, vec![], SUNSET), SHORT, 25, 75);
        let error = |colour: brushworks_kit::Col| {
            let [r, g, b] = colour.map(|v| v.round() as u8);
            let s = probe(u32::from_be_bytes([0, r, g, b]), SHORT);
            let pixels = probe_frame_with(SUBJECT, vec![Mark::Stroke(s, false)], SUNSET);
            delta_e(core_mean(&pixels, SHORT, 25, 75), reference)
        };
        let (pigment, twice) = (error(picked), error(reference));
        // CPU ΔE from the bare form was 10.262732 for its pigment and 32.395550 for its painted core lit twice.
        assert!(
            pigment <= 0.5 * twice,
            "ΔE {pigment} for pigment, {twice} lit twice"
        );
    }

    #[test]
    fn broader_brushes_paint_the_shapes_differently() {
        // The engine's style is process-wide. Give this test its own process so changing the scale cannot race
        // the other page tests painting at normal size.
        let args = [
            "--exact",
            "shapes::tests::broader_brushes_paint_the_shapes_differently",
            "--nocapture",
        ];
        if !std::env::args().skip(1).eq(args) {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(args)
                .output()
                .unwrap();
            eprint!("{}", String::from_utf8_lossy(&child.stderr));
            assert!(
                child.status.success(),
                "{}",
                String::from_utf8_lossy(&child.stdout)
            );
            return;
        }
        let (w, h) = (768, 432);
        let marks = scene::sample(w as f64, h as f64);
        let light = scene::Light::default();
        let normal = paint(marks.clone(), light, 1, w, h);
        let scaled = |brushes| {
            paint_revealed(marks.clone(), light, brushes, 1, w, h, 1, &mut |_, _| {}).unwrap()
        };
        assert!(scaled(1.0) == normal, "normal brushes differ from paint()");
        // CPU: 0 changed pixels at normal, 329627 at 0.7 and 329288 at 1.4, out of 331776.
        for scale in [0.7, 1.4] {
            let pixels = scaled(scale);
            let changed = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .zip(normal.as_chunks::<4>().0)
                .filter(|(a, b)| a != b)
                .count();
            assert!(
                changed * 100 >= w * h,
                "brush scale {scale}: {changed} changed pixels"
            );
        }
    }

    #[test]
    fn the_shape_a_stroke_takes() {
        let ground = page_shape(1, 0x9DA6C6, false, rect_pts(0., 0., 768., 432.));
        let subject = page_shape(2, SUBJECT, true, rect_pts(300., 150., 168., 132.));
        let shadow = Shape {
            kind: Kind::Shadow,
            ..page_shape(3, 0, false, rect_pts(360., 180., 50., 60.))
        };
        let strokes = Strokes {
            remaining: &[],
            painted: vec![(&ground, None), (&subject, None), (&shadow, None)],
        };
        let shape_id = |strokes: &Strokes<'_>, path, inside| {
            strokes
                .shape_for(&scene::stroke(rgb(SUBJECT), 48., 1, path), inside)
                .map(|(s, _)| s.id)
        };
        assert_eq!(
            shape_id(
                &strokes,
                vec![[200., 216.], [330., 216.], [500., 216.]],
                false
            ),
            Some(subject.id)
        );
        let sweep = vec![[320., 216.], [540., 216.], [640., 216.]];
        assert_eq!(shape_id(&strokes, sweep.clone(), false), Some(ground.id));
        assert_eq!(shape_id(&strokes, sweep, true), Some(subject.id));
        assert_eq!(
            shape_id(
                &strokes,
                vec![[320., 216.], [384., 216.], [400., 216.]],
                false
            ),
            Some(subject.id)
        );
        let no_ground = Strokes {
            remaining: &[],
            painted: vec![(&subject, None), (&shadow, None)],
        };
        assert_eq!(
            shape_id(&no_ground, vec![[32., 30.], [40., 30.]], true),
            None
        );
    }

    struct ClipCase {
        name: &'static str,
        pts: Vec<[f64; 2]>,
        start: [f64; 2],
    }

    const CANVAS: [usize; 2] = [768, 432];
    const RING_LIMIT: u8 = 47;

    fn clip_cases() -> [ClipCase; 3] {
        let star = (0..5)
            .map(|k| {
                let angle = (-90.0 + 144.0 * f64::from(k)).to_radians();
                [400.0 + 110.0 * angle.cos(), 216.0 + 110.0 * angle.sin()]
            })
            .collect();
        [
            ClipCase {
                name: "RECT",
                pts: rect_pts(300., 150., 168., 132.),
                start: [320., 216.],
            },
            ClipCase {
                name: "NOTCH",
                pts: vec![
                    [300., 130.],
                    [370., 130.],
                    [370., 250.],
                    [430., 250.],
                    [430., 130.],
                    [500., 130.],
                    [500., 300.],
                    [300., 300.],
                ],
                start: [320., 216.],
            },
            ClipCase {
                name: "STAR",
                pts: star,
                start: [400., 150.],
            },
        ]
    }

    impl ClipCase {
        /// The complete mask, including the zeroes outside the rasterized box.
        fn mask(&self) -> Vec<f32> {
            let [w, h] = CANVAS;
            let (mask, [x, y], size) = clip_mask(&self.pts, CANVAS).unwrap();
            let mut full = vec![0.0; w * h];
            for (row, data) in mask.chunks_exact(size[0]).enumerate() {
                let start = (y as usize + row) * w + x as usize;
                full[start..start + size[0]].copy_from_slice(data);
            }
            full
        }

        fn frames(&self, backend: brushworks::Choice) -> (Vec<u8>, Vec<u8>) {
            let [w, h] = CANVAS;
            let mut marks = vec![
                Mark::Shape(page_shape(
                    1,
                    0x9DA6C6,
                    false,
                    rect_pts(0., 0., w as f64, h as f64),
                )),
                Mark::Shape(page_shape(2, SUBJECT, true, self.pts.clone())),
            ];
            let stroke = scene::stroke(
                rgb(0xD9663A),
                48.0,
                0x5eed_0001,
                vec![self.start, [640., 216.]],
            );
            pollster::block_on(brushworks::use_device(backend)).unwrap();
            let bare = paint(marks.clone(), scene::Light::default(), 1, w, h);
            marks.push(Mark::Stroke(stroke, true));
            let laid = paint(marks, scene::Light::default(), 1, w, h);
            pollster::block_on(brushworks::use_device(brushworks::Choice::Cpu)).unwrap();
            (bare, laid)
        }
    }

    #[test]
    fn the_clip_mask_is_even_odd_at_pixel_centres() {
        let w = CANVAS[0];
        for case in clip_cases() {
            let mask = case.mask();
            for (i, &value) in mask.iter().enumerate() {
                let q = [(i % w) as f64 + 0.5, (i / w) as f64 + 0.5];
                assert_eq!(
                    value,
                    f32::from(scene::contains(&case.pts, q)),
                    "{} at {q:?}",
                    case.name
                );
            }
            if case.name == "NOTCH" {
                assert_eq!(mask[200 * w + 400], 0.);
                assert_eq!(mask[200 * w + 330], 1.);
            }
            if case.name == "STAR" {
                assert_eq!(mask[216 * w + 400], 0.);
                assert_eq!(mask[116 * w + 400], 1.);
            }
        }
        assert!(clip_mask(&rect_pts(-40., 100., 30., 60.), CANVAS).is_none());
    }

    fn changed_pixels<'a>(bare: &'a [u8], laid: &'a [u8]) -> impl Iterator<Item = bool> + 'a {
        assert_eq!(bare.len(), laid.len());
        bare.as_chunks::<4>()
            .0
            .iter()
            .zip(laid.as_chunks::<4>().0)
            .map(|(a, b)| a != b)
    }

    #[test]
    fn an_inside_stroke_stays_in_its_shape() {
        // The clip keeps the stroke's paint, its colour and its thickness, inside the mask. The picture may still
        // change just outside: Painting::light softens the relief over 3 x 3 and then reads its slope a pixel either
        // side, so paint at the mask's edge relights pixels up to 2 px beyond it. So nothing may change further out
        // than that, and in the 2 px ring the change must be the relief's (a few levels), not the stroke's colour.
        // CPU, clipped / clip dropped, for RECT, NOTCH, STAR: changed beyond the ring 0 / 6021, 0 / 7127, 0 / 7673;
        // largest channel change in the ring 3 / 77, 9 / 110, 17 / 118. RING_LIMIT is halfway between 17 and 77.
        let [w, h] = CANVAS;
        let results = clip_cases().map(|case| {
            let (bare, laid) = case.frames(test_backend());
            let mask = case.mask();
            // the ring: outside the mask, within 2 px (Chebyshev) of it
            let near = |x: usize, y: usize| {
                (y.saturating_sub(2)..(y + 3).min(h)).any(|yy| {
                    (x.saturating_sub(2)..(x + 3).min(w)).any(|xx| mask[yy * w + xx] > 0.0)
                })
            };
            let (mut inside, mut beyond, mut ring_max) = (0, 0, 0u8);
            for (i, (a, b)) in bare
                .as_chunks::<4>()
                .0
                .iter()
                .zip(laid.as_chunks::<4>().0)
                .enumerate()
            {
                if a == b {
                    continue;
                }
                if mask[i] > 0.0 {
                    inside += 1;
                } else if near(i % w, i / w) {
                    ring_max = ring_max.max((0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap_or(0));
                } else {
                    beyond += 1;
                }
            }
            (case.name, inside, beyond, ring_max)
        });
        eprintln!(
            "inside stroke (shape, changed inside, changed beyond the ring, largest change in the ring): {results:?}"
        );
        assert!(
            results.iter().all(|&(_, inside, _, _)| inside >= 200),
            "too few changed pixels inside: {results:?}"
        );
        assert!(
            results.iter().all(|&(_, _, beyond, _)| beyond == 0),
            "changed pixels beyond the ring: {results:?}"
        );
        assert!(
            results.iter().all(|&(_, _, _, ring)| ring <= RING_LIMIT),
            "the stroke's colour reached the ring: {results:?}"
        );
    }

    #[test]
    fn a_stroke_the_gpu_refuses_is_an_error_then_painted_on_the_cpu() {
        use brushworks::{Choice, Ran, use_device};
        if test_backend() != Choice::Gpu {
            eprintln!("needs the GPU (OIL_TEST_WEB_GPU=1)");
            return;
        }
        assert!(matches!(
            pollster::block_on(use_device(Choice::Auto)).unwrap(),
            Ran::Gpu { .. }
        ));
        let mut stroke = probe(SUBJECT, LONG);
        stroke.brush.tooth = 0.5;
        let marks = vec![
            probe_marks(SUBJECT).pop().unwrap(),
            Mark::Stroke(stroke, false),
        ];
        let paint = || paint_revealed(marks.clone(), SUNSET, 1.0, 1, 1920, 1080, 1, &mut |_, _| {});
        assert!(
            paint()
                .unwrap_err()
                .contains("which the GPU does not lay yet")
        );
        assert!(matches!(brushworks::device(), Ran::Cpu { .. }));
        let retry = paint().unwrap();
        pollster::block_on(use_device(Choice::Cpu)).unwrap();
        assert!(retry == paint().unwrap());
    }

    #[test]
    fn inside_strokes_clip_the_same_pixels_on_cpu_and_gpu() {
        if test_backend() != brushworks::Choice::Gpu {
            eprintln!("needs the GPU (OIL_TEST_WEB_GPU=1)");
            return;
        }
        for case in clip_cases() {
            let (cpu_bare, cpu_laid) = case.frames(brushworks::Choice::Cpu);
            let (gpu_bare, gpu_laid) = case.frames(brushworks::Choice::Gpu);
            eprintln!(
                "{} CPU/GPU byte-identical before stroke: {}, after stroke: {}",
                case.name,
                cpu_bare == gpu_bare,
                cpu_laid == gpu_laid
            );
            let differences = changed_pixels(&cpu_bare, &cpu_laid)
                .zip(changed_pixels(&gpu_bare, &gpu_laid))
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(
                differences, 0,
                "{} CPU/GPU stroke footprints differ",
                case.name
            );
        }
    }

    fn swatches_in_shadow_take_the_shadow(light: scene::Light) {
        // Three swatches on the form's shadow side, one row each, under three lights. The reference is the form
        // painted in the swatch: the frame's own light on it there. A frame shape keeps 22 % of its bristles in an
        // unlit, lighter alt colour (ALT_SHARE), which lifts its shadow side, so a stroke lit all through cannot
        // match it exactly; lit, it must be at most half as far off as laid unlit, for every swatch and light.
        // CPU, lit / unlit ΔE for orange, blue, cream: sunset 8.59 / 51.01, 4.77 / 13.81, 12.55 / 32.75; daylight
        // 8.47 / 51.07, 4.75 / 10.42, 10.11 / 24.30; moonlight 9.84 / 63.83, 4.37 / 12.52, 11.31 / 27.65. The largest
        // ratio is 0.456 (blue in daylight).
        const ROWS: [(u32, usize); 3] = [(0xD9663A, 440), (0x3E6E9E, 560), (0xF2EEDC, 680)];
        let laid = |glint: bool| {
            let strokes = ROWS.map(|(col, y)| {
                let stroke = probe_at(col, SHORT, y);
                if glint {
                    Mark::Glint(stroke, false)
                } else {
                    Mark::Stroke(stroke, false)
                }
            });
            probe_frame_with(SUBJECT, strokes.to_vec(), light)
        };
        let (lit, unlit) = (laid(false), laid(true));
        for (col, y) in ROWS {
            let reference = core_mean_at(&probe_frame(col, None, light), SHORT, y, 15, 85);
            let lit_error = delta_e(core_mean_at(&lit, SHORT, y, 15, 85), reference);
            let unlit_error = delta_e(core_mean_at(&unlit, SHORT, y, 15, 85), reference);
            assert!(
                lit_error <= 0.5 * unlit_error,
                "{col:06X} under {light:?}: ΔE {lit_error} lit, {unlit_error} unlit"
            );
        }
    }

    // One test for each light, so that they run side by side.
    #[test]
    fn swatch_strokes_in_shadow_take_the_shadow_at_sunset() {
        swatches_in_shadow_take_the_shadow(SUNSET);
    }

    #[test]
    fn swatch_strokes_in_shadow_take_the_shadow_in_daylight() {
        swatches_in_shadow_take_the_shadow(scene::Light {
            preset: 2,
            from: 7,
            shade: 0,
        });
    }

    #[test]
    fn swatch_strokes_in_shadow_take_the_shadow_in_moonlight() {
        swatches_in_shadow_take_the_shadow(scene::Light {
            preset: 0,
            from: 7,
            shade: 0,
        });
    }

    #[test]
    fn a_stroke_across_a_form_turns_with_it() {
        let col = 0x3E6E9E;
        // (a small shape after the stroke, so the subject's light reaches the observer inside the frame's loop, not
        // only after its last item)
        let after = Mark::Shape(Shape {
            col: rgb(0x9DA6C6),
            subject: false,
            outline: false,
            kind: Kind::Plain,
            id: 9,
            pts: rect_pts(1800.0, 40.0, 60.0, 40.0),
        });
        let painted = probe_frame_with(
            SUBJECT,
            vec![Mark::Stroke(probe(col, LONG), false), after],
            SUNSET,
        );
        let reference = probe_frame(col, None, SUNSET);
        let fifths = [15, 29, 43, 57, 71].map(|from| {
            delta_e(
                core_mean(&painted, LONG, from, from + 14),
                core_mean(&reference, LONG, from, from + 14),
            )
        });
        let worst = fifths.into_iter().fold(0.0, f64::max);
        // Worst fifth on the CPU was 4.961306 lit and 14.606305 unlit. The threshold is their midpoint.
        assert!(worst < 9.783806, "ΔE across the five stretches {fifths:?}");
    }

    #[test]
    fn a_glint_is_not_lit() {
        let stroke = probe(0xF2EEDC, SHORT);
        let change = |mark: Mark| {
            let sunset = probe_frame(SUBJECT, Some(mark.clone()), SUNSET);
            let moonlight = probe_frame(
                SUBJECT,
                Some(mark),
                scene::Light {
                    preset: 0,
                    from: 7,
                    shade: 0,
                },
            );
            delta_e(
                core_mean(&sunset, SHORT, 15, 85),
                core_mean(&moonlight, SHORT, 15, 85),
            )
        };
        let (glint, lit) = (
            change(Mark::Glint(stroke.clone(), false)),
            change(Mark::Stroke(stroke, false)),
        );
        // CPU sunset-to-moonlight ΔE was 0.094087 for the glint and 20.098663 for the lit stroke.
        assert!(glint < 10.096375, "glint ΔE between lights {glint}");
        assert!(
            lit >= 3.0 * glint,
            "sunset to moonlight ΔE {glint} for a glint and {lit} for a stroke"
        );
    }

    #[test]
    fn the_page_gets_rgba_at_each_step_and_the_finished_painting() {
        let (w, h) = (768, 432);
        let shapes = scene::sample(w as f64, h as f64);
        let light = scene::Light::default();
        let expected = paint(shapes.clone(), light, 1, w, h);
        let mut seen = 0;
        let page = paint_revealed(shapes, light, 1.0, 1, w, h, 4, &mut |k, pixels| {
            seen += 1;
            assert_eq!(k, seen);
            assert_eq!(pixels.len(), w * h * 4);
            assert!(pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        })
        .unwrap();
        assert_eq!(seen, 3);
        assert!(page == expected, "the finished RGBA differs from paint's");
    }

    #[test]
    fn the_page_gets_the_region_of_the_whole_frame() {
        brushworks::set_style(scene::STYLE);
        let (w, h) = (768, 432);
        let shapes = scene::sample(w as f64, h as f64);
        let light = scene::Light::default();
        let whole = brushworks::paint_frame(&scene::film(&shapes, light, w as f64), 0.0, 1);
        let page = paint(shapes, light, 1, w, h);
        assert_eq!(page.len(), w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let i = (y * brushworks::WI + x) * 3;
                let j = (y * w + x) * 4;
                assert_eq!(
                    page[j..j + 4],
                    [whole[i], whole[i + 1], whole[i + 2], 255],
                    "page pixel at ({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn a_stroke_between_two_shapes_changes_only_its_path() {
        use brushworks_kit::{rect_pts, rgb};
        let (w, h) = (768, 432);
        let light = scene::Light::default();
        let left = scene::Shape {
            col: rgb(0x22325f),
            subject: false,
            outline: false,
            kind: scene::Kind::Plain,
            id: 11,
            pts: rect_pts(40., 60., 150., 300.),
        };
        let right = Mark::Shape(scene::Shape {
            col: rgb(0xb5652f),
            subject: true,
            id: 77,
            pts: rect_pts(560., 60., 150., 300.),
            ..left
        });
        let left = Mark::Shape(left);
        let width = 24.0;
        let stroke = Mark::Stroke(
            scene::stroke(
                rgb(0xd9663a),
                width,
                0x85ab_3217,
                vec![[270., 216.], [498., 216.]],
            ),
            false,
        );
        let shapes = paint(vec![left.clone(), right.clone()], light, 1, w, h);
        let marks = vec![left, stroke, right];
        let painted = paint(marks.clone(), light, 1, w, h);
        let middle = (216 * w + 384) * 4;
        assert_ne!(painted[middle..middle + 4], shapes[middle..middle + 4]);
        for (i, (a, b)) in painted
            .as_chunks::<4>()
            .0
            .iter()
            .zip(shapes.as_chunks::<4>().0)
            .enumerate()
        {
            let (x, y) = ((i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
            if (x - x.clamp(270., 498.)).hypot(y - 216.) > 3.0 * width {
                assert_eq!(a, b, "pixel ({x}, {y}) away from the stroke");
            }
        }
        let mut seen = vec![];
        let revealed = paint_revealed(marks, light, 1.0, 1, w, h, 4, &mut |k, pixels| {
            seen.push(k);
            // With two shapes the first step ends just after the left one and its stroke.
            assert_eq!(pixels[middle..middle + 4], painted[middle..middle + 4]);
        })
        .unwrap();
        assert_eq!(seen, [1, 2, 3]);
        assert!(revealed == painted);
    }

    #[test]
    fn a_stroke_after_a_shape_too_small_to_paint_is_still_laid() {
        use brushworks_kit::{rect_pts, rgb};
        let (w, h) = (768, 432);
        let light = scene::Light::default();
        let shape = scene::Shape {
            col: rgb(0x22325f),
            subject: true,
            outline: false,
            kind: scene::Kind::Plain,
            id: 5,
            pts: rect_pts(40., 60., 150., 300.),
        };
        // two points: the film records nothing for it
        let sliver = Mark::Shape(scene::Shape {
            id: 6,
            pts: vec![[300., 100.], [320., 110.]],
            ..shape.clone()
        });
        let stroke = Mark::Stroke(
            scene::stroke(
                rgb(0xe8b866),
                24.0,
                0x1234_5678,
                vec![[270., 216.], [498., 216.]],
            ),
            false,
        );
        let alone = paint(vec![Mark::Shape(shape.clone())], light, 1, w, h);
        let painted = paint(vec![Mark::Shape(shape), sliver, stroke], light, 1, w, h);
        let middle = (216 * w + 384) * 4;
        assert_ne!(painted[middle..middle + 4], alone[middle..middle + 4]);
    }

    #[test]
    fn a_shape_covers_an_earlier_stroke_and_a_later_stroke_paints_over_it() {
        use brushworks_kit::{rect_pts, rgb};
        let (w, h) = (768, 432);
        let light = scene::Light::default();
        let shape = Mark::Shape(scene::Shape {
            col: rgb(0x22325f),
            subject: true,
            outline: false,
            kind: scene::Kind::Plain,
            id: 23,
            pts: rect_pts(248., 116., 272., 200.),
        });
        let stroke = Mark::Stroke(
            scene::stroke(
                rgb(0xe8b866),
                24.0,
                0xfedc_9871,
                vec![[120., 216.], [648., 216.]],
            ),
            false,
        );
        let alone = paint(vec![shape.clone()], light, 1, w, h);
        let under = paint(vec![stroke.clone(), shape.clone()], light, 1, w, h);
        let over = paint(vec![shape, stroke], light, 1, w, h);
        let outside = (216 * w + 180) * 4;
        assert_ne!(under[outside..outside + 4], alone[outside..outside + 4]);
        let middle = (216 * w + 384) * 4;
        assert_eq!(under[middle..middle + 4], alone[middle..middle + 4]);
        assert_ne!(over[middle..middle + 4], alone[middle..middle + 4]);
    }
}
