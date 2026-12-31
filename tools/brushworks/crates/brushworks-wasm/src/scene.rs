//! A scene of flat shapes and strokes (marks, in drawing order), the film the shapes become, its lights and brushes,
//! and the marks as a flat list of numbers ([`encode`], [`decode`]) for passing to and from JavaScript.

use brushworks::{ALT_SHARE, Tool};
use brushworks_kit::{Col, ell_pts, rgb};
use brushworks_paint::{Film, Lighting, Rec, Role, Shot, wash};
use brushworks_program::{Brush, Brushstroke, StrokeWidth};

/// In drawing order. A stroke or glint's second field keeps it inside the shape under its first point when true.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Shape(Shape),
    Stroke(Brushstroke, bool),
    /// A stroke of light (drawn with Glow on): laid in its own colour, not lit.
    Glint(Brushstroke, bool),
}

/// One flat shape laid down on the page, in canvas pixels (the painted region's own coordinates).
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub col: Col,
    /// A subject: modelled in light, smaller brushes and thicker paint, is looked at.
    pub subject: bool,
    /// Drawn with the film's ink outline (stated on the shadow side, lost towards the light).
    pub outline: bool,
    /// What else the shape is: a cast shadow (where the shadow of the nearest subject falls: painted as a glaze over
    /// what is there, in a colour the painter derives from it and the light), or a glowing light (luminous paint
    /// with a glow round it, and the scene's key light comes from it).
    pub kind: Kind,
    /// Who the shape is: its strokes are seeded from this, never from its place in the list, so removing or adding
    /// another shape repaints nothing else.
    pub id: u32,
    pub pts: Vec<[f64; 2]>,
}

/// What a shape is beyond its colour.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Kind {
    #[default]
    Plain,
    Shadow,
    Glow,
}

/// The lights the page offers.
pub const LIGHTS: [(&str, Lighting); 5] = [
    ("Moonlight", Lighting::MOONLIGHT),
    ("Sunset", Lighting::SUNSET),
    ("Daylight", Lighting::DAYLIGHT),
    ("Firelight", Lighting::FIRELIGHT),
    ("Overcast", Lighting::OVERCAST),
];
/// Where the light comes from, in eight steps round the compass: (name, direction towards the light).
pub const FROM: [(&str, [f64; 2]); 8] = [
    ("upper left", [-0.7, -0.7]),
    ("above", [0.0, -1.0]),
    ("upper right", [0.7, -0.7]),
    ("right", [1.0, 0.0]),
    ("lower right", [0.7, 0.7]),
    ("below", [0.0, 1.0]),
    ("lower left", [-0.7, 0.7]),
    ("left", [-1.0, 0.0]),
];

/// What fills the shadows, the ambient light: the light's own, or a hue the painter chooses, at the light's own
/// value (the shadows change temperature, not depth). None of the hues clips at any preset's value.
pub const SHADES: [(&str, Option<[f64; 3]>); 6] = [
    ("the light's own", None),
    ("blue sky", Some([120.0, 150.0, 210.0])),
    ("violet", Some([104.0, 80.0, 150.0])),
    ("warm bounce", Some([200.0, 140.0, 90.0])),
    ("green", Some([100.0, 140.0, 90.0])),
    ("grey", Some([128.0, 128.0, 128.0])),
];

/// The light the shapes are painted in: one of `LIGHTS`, from one of `FROM` (a glowing shape, if there is one, is
/// the key light instead, from where it is), with ambient hue indexed by `shade` in `SHADES` (0 for the light's own).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Light {
    pub preset: usize,
    pub from: usize,
    pub shade: usize,
}

/// The page's key and ambient light, with the last glowing shape supplying the key when one is drawn.
pub fn lighting(light: Light, glow: Option<(Col, [f64; 2])>) -> Lighting {
    let (_, preset) = LIGHTS[light.preset % LIGHTS.len()];
    let mut lighting = match glow {
        Some((col, centre)) => Lighting {
            key: col,
            ..preset.at(centre)
        },
        None => preset.from_dir(FROM[light.from % FROM.len()].1),
    };
    if let Some(hue) = SHADES[light.shade % SHADES.len()].1 {
        let lum = |[r, g, b]: Col| 0.3 * r + 0.59 * g + 0.11 * b;
        let k = lum(lighting.ambient) / lum(hue);
        lighting.ambient = hue.map(|v| (v * k).clamp(0.0, 255.0));
    }
    lighting
}

/// Even-odd containment in a page outline, in canvas pixels.
pub fn contains(pts: &[[f64; 2]], [x, y]: [f64; 2]) -> bool {
    let mut inside = false;
    for (a, b) in pts.iter().zip(pts.iter().cycle().skip(1)) {
        if (a[1] > y) != (b[1] > y) && x < a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]) {
            inside = !inside;
        }
    }
    inside
}

impl Shape {
    pub(crate) fn has_colour_at(&self, q: [f64; 2]) -> bool {
        self.kind != Kind::Shadow && contains(&self.pts, q)
    }
}

/// The topmost shape that can supply pigment, light or a clip at this point.
pub fn shape_at(marks: &[Mark], q: [f64; 2]) -> Option<&Shape> {
    marks.iter().rev().find_map(|mark| match mark {
        Mark::Shape(shape) if shape.has_colour_at(q) => Some(shape),
        _ => None,
    })
}

/// The topmost drawn pigment at a point. A stroke takes the light of the shape it lies on, so picking a painted
/// pixel would light its colour twice.
pub fn colour_at(marks: &[Mark], q: [f64; 2]) -> Option<Col> {
    for (i, mark) in marks.iter().enumerate().rev() {
        match mark {
            Mark::Shape(shape) if shape.has_colour_at(q) => return Some(shape.col),
            Mark::Stroke(s, inside) | Mark::Glint(s, inside) => {
                let StrokeWidth::Even(width) = s.width else {
                    unreachable!("page strokes have an even width")
                };
                let hit = s.path.array_windows().any(|[a, b]| {
                    let [ax, ay] = a.map(f64::from);
                    let [bx, by] = b.map(f64::from);
                    let (dx, dy) = (bx - ax, by - ay);
                    let len2 = dx * dx + dy * dy;
                    let t = if len2 > 0.0 {
                        (((q[0] - ax) * dx + (q[1] - ay) * dy) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    (q[0] - (ax + t * dx)).hypot(q[1] - (ay + t * dy)) <= f64::from(width) / 2.0
                });
                if hit
                    && (!inside
                        || shape_at(&marks[..i], s.path[0].map(f64::from))
                            .is_none_or(|shape| contains(&shape.pts, q)))
                {
                    return Some(s.color.map(|c| f64::from(c * 255.0)));
                }
            }
            Mark::Shape(_) => {}
        }
    }
    None
}

/// One drag with the page's filbert, in the program format's canvas pixels and 8-bit sRGB colour. Its second bristle
/// colour is the same a little deeper, so the stroke shows its bristles as a loaded brush does (with one colour it
/// lay as a flat ribbon).
pub fn stroke(col: Col, width: f64, seed: u32, path: Vec<[f64; 2]>) -> Brushstroke {
    let eight = |c: f64| f32::from(c.round().clamp(0.0, 255.0) as u8) / 255.0;
    Brushstroke {
        seed,
        path: path.into_iter().map(|p| p.map(|v| v as f32)).collect(),
        width: StrokeWidth::Even(width as f32),
        color: col.map(eight),
        alt: col.map(|c| eight(c.round() * 0.86)),
        carry: None,
        clip: None,
        brush: Brush {
            tool: Tool::Filbert,
            load: 1.0,
            opacity: 1.0,
            pickup: 0.3,
            wet: 0.0,
            tooth: 0.0,
            alt_share: ALT_SHARE,
            bend: 0.0,
            softness: None,
            ridges: None,
            end: None,
        },
    }
}

/// Page marks for postMessage: `r g b flags id n x0 y0 ...` for a shape. With flag bit 4 set,
/// `seed_hi seed_lo width` take the place of `id` for a stroke. Both seed halves are exact in f32.
/// Stroke flags are 16, plus 8 for a glint and 32 to keep either inside its starting shape.
pub fn encode(marks: &[Mark]) -> Vec<f32> {
    let mut v = vec![];
    for mark in marks {
        match mark {
            Mark::Shape(s) => {
                v.extend(s.col.map(|c| c as f32));
                let kind = match s.kind {
                    Kind::Plain => 0,
                    Kind::Shadow => 1,
                    Kind::Glow => 2,
                };
                v.push((s.subject as u8 | (s.outline as u8) << 1 | kind << 2) as f32);
                v.extend([s.id as f32, s.pts.len() as f32]);
                v.extend(s.pts.iter().flatten().map(|&x| x as f32));
            }
            Mark::Stroke(s, inside) | Mark::Glint(s, inside) => {
                let StrokeWidth::Even(width) = s.width else {
                    unreachable!("page strokes have an even width")
                };
                v.extend(s.color.map(|c| (c * 255.0).round()));
                let flags = 16
                    | (u8::from(matches!(mark, Mark::Glint(..))) << 3)
                    | (u8::from(*inside) << 5);
                v.extend([
                    flags as f32,
                    (s.seed >> 16) as f32,
                    (s.seed & 0xffff) as f32,
                    width,
                    s.path.len() as f32,
                ]);
                v.extend(s.path.as_flattened());
            }
        }
    }
    v
}

/// Read a complete page-mark buffer. A malformed record must not silently paint a prefix of the scene.
pub fn decode(mut v: &[f32]) -> Result<Vec<Mark>, String> {
    let mut out = vec![];
    while !v.is_empty() {
        let index = out.len();
        let incomplete = || format!("marks[{index}]: incomplete mark header");
        let flags = *v.get(3).ok_or_else(incomplete)? as u8;
        let is_stroke = flags & (1 << 4) != 0;
        let header = if is_stroke { 8 } else { 6 };
        let (fields, data) = v.split_at_checked(header).ok_or_else(incomplete)?;
        let col = [fields[0], fields[1], fields[2]].map(f64::from);
        let count = fields[header - 1];
        if !count.is_finite() || count < 0.0 || count.fract() != 0.0 {
            return Err(format!(
                "marks[{index}]: expected a nonnegative integer point count"
            ));
        }
        let n = count as usize;
        if n > data.len() / 2 {
            return Err(format!("marks[{index}]: incomplete point data"));
        }
        let (points, tail) = data.split_at(2 * n);
        let pts = points
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| p.map(f64::from))
            .collect();
        let kind = match (flags >> 2) & 3 {
            1 => Kind::Shadow,
            2 => Kind::Glow,
            _ => Kind::Plain,
        };
        if is_stroke {
            let seed = (fields[4] as u32) << 16 | fields[5] as u32;
            let stroke = stroke(col, f64::from(fields[6]), seed, pts);
            let inside = flags & 32 != 0;
            out.push(if kind == Kind::Glow {
                Mark::Glint(stroke, inside)
            } else {
                Mark::Stroke(stroke, inside)
            });
        } else {
            out.push(Mark::Shape(Shape {
                col,
                subject: flags & 1 != 0,
                outline: flags & 2 != 0,
                kind,
                id: fields[4] as u32,
                pts,
            }));
        }
        v = tail;
    }
    Ok(out)
}

thread_local! {
    static SCENE: std::cell::RefCell<Vec<Shape>> = const { std::cell::RefCell::new(Vec::new()) };
    static LIGHT: std::cell::Cell<Light> = const { std::cell::Cell::new(Light { preset: 0, from: 0, shade: 0 }) };
    static SCALE: std::cell::Cell<f64> = const { std::cell::Cell::new(1.0) };
}

/// The one shot of the page's film: the shapes, back to front. Subjects are their own family (the painter's cast).
fn shot(r: &mut Rec, _t: f64, _lt: f64) {
    let centre = |pts: &[[f64; 2]]| {
        let n = pts.len().max(1) as f64;
        [
            pts.iter().map(|q| q[0]).sum::<f64>() / n,
            pts.iter().map(|q| q[1]).sum::<f64>() / n,
        ]
    };
    let k = SCALE.with(|c| c.get());
    SCENE.with(|s| {
        let shapes: Vec<_> = s
            .borrow()
            .iter()
            .map(|s| Shape {
                pts: s.pts.iter().map(|q| [q[0] * k, q[1] * k]).collect(),
                ..s.clone()
            })
            .collect();
        let light = LIGHT.with(|l| l.get());
        let glow = shapes
            .iter()
            .rev()
            .find(|s| s.kind == Kind::Glow)
            .map(|g| (g.col, centre(&g.pts)));
        // The drawing is seen through the film's camera: the world is the drawing k times larger (a film's 1920 px
        // across), and the camera at zoom 1/k shows it at the page's size, in the same top-left region. Every brush,
        // outline and size threshold is chosen for a film frame, then seen at the page's size. (Painted in page
        // pixels, every mark was k times too coarse: 1.875 at 1024 wide, 2.5 on a phone.)
        r.cam_begin(960.0 * k, 540.0 * k, 1.0 / k, 0.0);
        r.light(lighting(light, glow));
        for shape in &shapes {
            r.boil(if shape.subject {
                format!("subject{}", shape.id)
            } else {
                format!("ground{}", shape.id)
            });
            let po = if shape.outline {
                wash(shape.col)
            } else {
                wash(shape.col).no_ink()
            };
            match shape.kind {
                Kind::Plain => r.paint("shape", &shape.pts, po),
                Kind::Shadow => r.paint("shadow", &shape.pts, po.no_ink().role(Role::Shadow)),
                // (a light lights what is round it by itself)
                Kind::Glow => r.paint("light", &shape.pts, po.no_ink().role(Role::Light)),
            }
        }
        r.cam_end();
    });
}

/// A film of the shapes (one still shot) in a light, for `brushworks::paint_frame`. The shapes live on this thread.
/// `w` is the width of the page's painted region.
pub fn film(marks: &[Mark], light: Light, w: f64) -> Film {
    SCENE.with(|s| {
        *s.borrow_mut() = marks
            .iter()
            .filter_map(|m| match m {
                Mark::Shape(shape) => Some(shape.clone()),
                Mark::Stroke(..) | Mark::Glint(..) => None,
            })
            .collect();
    });
    LIGHT.with(|l| l.set(light));
    SCALE.with(|c| c.set(brushworks::WIDTH as f64 / w));
    Film::new(
        "canvas",
        1.0,
        vec![Shot::new(0.0, "canvas", shot)],
        "/brushwork/canvas/film",
    )
}

/// The page's linen: the colour the drawing is shown on and the canvas is primed with.
pub const LINEN: u32 = 0xd8cfc0;

/// The style the page paints with: shapes marked as subjects are the cast.
pub const STYLE: brushworks::Style = brushworks::Style {
    cast: &["subject"],
    ground: Some(rgb(LINEN)),
    ..brushworks::Style::DEFAULT
};

/// The sizes of the brushes the shapes are painted with, as `Style::stroke_scale` (the page's strokes keep their own width).
pub const BRUSHES: [(&str, f32); 5] = [
    ("finer", 0.7),
    ("fine", 0.85),
    ("normal", 1.0),
    ("broad", 1.2),
    ("broader", 1.4),
];

/// The page's style with the shapes' brushes scaled by `brushes` (one of `BRUSHES`; 1 is `STYLE` itself).
pub fn style(brushes: f32) -> brushworks::Style {
    brushworks::Style {
        stroke_scale: brushes,
        ..STYLE
    }
}

/// The scene that loads with the page, laid out for a canvas `w` x `h` (designed at 1024 x 576): an owl on a branch
/// at dusk, under a big moon.
pub fn sample(w: f64, h: f64) -> Vec<Mark> {
    let (sx, sy) = (w / 1024.0, h / 576.0);
    let at = |pts: Vec<[f64; 2]>| {
        pts.into_iter()
            .map(|[x, y]| [x * sx, y * sy])
            .collect::<Vec<_>>()
    };
    let rect =
        |x: f64, y: f64, w: f64, h: f64| at(vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]);
    let ell = |cx: f64, cy: f64, rx: f64, ry: f64, n: usize, rot: f64| {
        at(ell_pts(cx, cy, rx, ry, n, rot))
    };
    let ground = |col: u32, pts: Vec<[f64; 2]>| Shape {
        col: rgb(col),
        subject: false,
        outline: false,
        kind: Kind::Plain,
        id: 0,
        pts,
    };
    let subject = |col: u32, outline: bool, pts: Vec<[f64; 2]>| Shape {
        col: rgb(col),
        subject: true,
        outline,
        kind: Kind::Plain,
        id: 0,
        pts,
    };
    let glow = |col: u32, pts: Vec<[f64; 2]>| Shape {
        col: rgb(col),
        subject: false,
        outline: false,
        kind: Kind::Glow,
        id: 0,
        pts,
    };
    let shadow = |pts: Vec<[f64; 2]>| Shape {
        col: rgb(0x1D1A1F),
        subject: false,
        outline: false,
        kind: Kind::Shadow,
        id: 0,
        pts,
    };
    vec![
        ground(0x22325F, rect(-20.0, -20.0, 1064.0, 260.0)),
        ground(0x4A5C8E, rect(-20.0, 220.0, 1064.0, 140.0)),
        ground(0xC98A6A, rect(-20.0, 340.0, 1064.0, 120.0)),
        glow(0xF2EEDC, ell(790.0, 170.0, 70.0, 70.0, 32, 0.0)),
        ground(
            0x3E4A6E,
            at(vec![
                [-20.0, 420.0],
                [180.0, 360.0],
                [380.0, 400.0],
                [600.0, 350.0],
                [820.0, 395.0],
                [1044.0, 370.0],
                [1044.0, 600.0],
                [-20.0, 600.0],
            ]),
        ),
        ground(
            0x2F3A2A,
            at(vec![
                [-20.0, 500.0],
                [300.0, 470.0],
                [700.0, 490.0],
                [1044.0, 470.0],
                [1044.0, 600.0],
                [-20.0, 600.0],
            ]),
        ),
        ground(
            0x5A4034,
            at(vec![
                [60.0, 330.0],
                [620.0, 300.0],
                [640.0, 322.0],
                [70.0, 352.0],
            ]),
        ),
        // the owl's shadow along the branch, falling away from the moon
        shadow(ell(330.0, 325.0, 70.0, 11.0, 20, -0.06)),
        subject(0xB5652F, true, ell(380.0, 250.0, 62.0, 78.0, 28, 0.0)),
        subject(0xE8D2A8, false, ell(380.0, 268.0, 38.0, 54.0, 24, 0.0)),
        subject(0xB5652F, true, ell(380.0, 175.0, 52.0, 44.0, 24, 0.0)),
        subject(0xE8B866, true, ell(360.0, 172.0, 15.0, 15.0, 16, 0.0)),
        subject(0xE8B866, true, ell(400.0, 172.0, 15.0, 15.0, 16, 0.0)),
        subject(0x1D1A1F, false, ell(360.0, 173.0, 6.0, 6.0, 12, 0.0)),
        subject(0x1D1A1F, false, ell(400.0, 173.0, 6.0, 6.0, 12, 0.0)),
    ]
    .into_iter()
    .zip(1..)
    .map(|(s, id)| Mark::Shape(Shape { id, ..s }))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_s_own_shadows_are_the_presets() {
        let col = rgb(0xf2eedc);
        let centre = [312.0, 164.0];
        for (preset, &(_, old)) in LIGHTS.iter().enumerate() {
            for (from, &(_, dir)) in FROM.iter().enumerate() {
                let light = Light {
                    preset,
                    from,
                    shade: 0,
                };
                assert_eq!(lighting(light, None), old.from_dir(dir));
                assert_eq!(
                    lighting(light, Some((col, centre))),
                    Lighting {
                        key: col,
                        ..old.at(centre)
                    }
                );
            }
        }
    }

    #[test]
    fn a_chosen_shadow_keeps_the_ambients_value() {
        let lum = |[r, g, b]: Col| 0.3 * r + 0.59 * g + 0.11 * b;
        for (preset, &(name, old)) in LIGHTS.iter().enumerate() {
            for (shade, &(hue, _)) in SHADES.iter().enumerate().skip(1) {
                let ambient = lighting(
                    Light {
                        preset,
                        from: 0,
                        shade,
                    },
                    None,
                )
                .ambient;
                assert!(
                    (lum(ambient) - lum(old.ambient)).abs() < 0.5,
                    "{name}, {hue}: {ambient:?}"
                );
                assert!(
                    ambient.iter().all(|&c| c < 255.0),
                    "{name}, {hue}: {ambient:?}"
                );
                assert_eq!(
                    ambient == old.ambient,
                    name == "Daylight" && hue == "blue sky",
                    "{name}, {hue}"
                );
            }
        }
    }

    #[test]
    fn shapes_survive_the_trip_to_the_worker() {
        let s = sample(1024.0, 576.0);
        let back = decode(&encode(&s)).expect("complete scene");
        assert_eq!(back.len(), s.len());
        for (a, b) in s.iter().zip(&back) {
            let (Mark::Shape(a), Mark::Shape(b)) = (a, b) else {
                panic!("expected a shape")
            };
            assert_eq!(
                (a.id, a.kind, a.subject, a.outline, a.pts.len()),
                (b.id, b.kind, b.subject, b.outline, b.pts.len())
            );
            assert!(
                a.pts
                    .iter()
                    .zip(&b.pts)
                    .all(|(p, q)| (p[0] - q[0]).abs() < 1e-3 && (p[1] - q[1]).abs() < 1e-3)
            );
        }
    }

    #[test]
    fn strokes_and_shapes_survive_the_trip_in_order() {
        let shape = Shape {
            col: rgb(0xd9663a),
            subject: true,
            outline: true,
            kind: Kind::Plain,
            id: 23,
            pts: vec![[8.5, 4.0], [12.0, 32.0], [2.0, 5.5]],
        };
        let marks = [
            Mark::Shape(shape.clone()),
            Mark::Stroke(
                stroke(
                    [12.4, 45.6, 200.0],
                    12.0,
                    0xfedc_1235,
                    vec![[1.0, 7.0], [23.4, 10.5], [30.1, 15.2]],
                ),
                false,
            ),
            Mark::Shape(Shape {
                subject: false,
                outline: false,
                kind: Kind::Glow,
                id: 41,
                ..shape
            }),
            Mark::Glint(
                stroke(
                    rgb(0xf2eedc),
                    24.0,
                    0x5eed_0001,
                    vec![[9.0, 3.0], [7.0, 8.0]],
                ),
                false,
            ),
            Mark::Stroke(
                stroke(rgb(0x3e6e9e), 48.0, u32::MAX, vec![[6.0, 2.0], [0.5, 0.25]]),
                false,
            ),
            Mark::Stroke(
                stroke(
                    rgb(0xb5652f),
                    12.0,
                    0xfeed_beef,
                    vec![[8.5, 4.0], [14.0, 16.0]],
                ),
                true,
            ),
            Mark::Glint(
                stroke(
                    rgb(0xe8b866),
                    48.0,
                    0xface_f00d,
                    vec![[5.0, 12.0], [44.0, 44.0]],
                ),
                true,
            ),
        ];
        assert_eq!(decode(&encode(&marks)).expect("complete scene"), marks);
    }

    #[test]
    fn mark_transport_rejects_partial_records_and_invalid_counts() {
        let shape = vec![200., 120., 60., 1., 1., 3., 1., 1., 9., 1., 1., 9.];
        let stroke = vec![240., 240., 240., 16., 1., 2., 4., 2., 2., 2., 8., 8.];
        assert!(decode(&[]).unwrap().is_empty());
        for record in [&shape, &stroke] {
            assert_eq!(decode(record).unwrap().len(), 1);
            for end in 1..record.len() {
                assert!(decode(&record[..end]).unwrap_err().starts_with("marks[0]:"));
                let mut after_shape = shape.clone();
                after_shape.extend_from_slice(&record[..end]);
                assert!(decode(&after_shape).unwrap_err().starts_with("marks[1]:"));
            }
            let mut joined = shape.clone();
            joined.extend(record);
            assert_eq!(decode(&joined).unwrap().len(), 2);
        }
        for count in [-1., 0.5, f32::NAN, f32::INFINITY, f32::MAX] {
            for (record, index) in [(&shape, 5), (&stroke, 7)] {
                let mut malformed = record[..=index].to_vec();
                malformed[index] = count;
                let error = decode(&malformed).unwrap_err();
                assert!(error.starts_with("marks[0]:"), "{error}");
            }
        }
    }

    #[test]
    fn pick_follows_the_visible_width_order_and_clip() {
        let ground = Shape {
            col: rgb(0x3e6e9e),
            subject: false,
            outline: false,
            kind: Kind::Plain,
            id: 1,
            pts: brushworks_kit::rect_pts(0., 0., 30., 30.),
        };
        let shadow = Shape {
            kind: Kind::Shadow,
            id: 2,
            ..ground.clone()
        };
        let pigment = rgb(0xd9663a);
        let path = vec![[15., 10.], [15., 10.], [40., 10.], [40., 25.]];
        let s = stroke(pigment, 4., 1, path);
        let marks = [
            Mark::Shape(ground.clone()),
            Mark::Stroke(s.clone(), true),
            Mark::Shape(shadow),
            Mark::Glint(
                stroke(rgb(0xf2eedc), 2., 2, vec![[23., 5.], [23., 15.]]),
                true,
            ),
        ];
        assert_eq!(colour_at(&marks, [15., 12.]), Some(pigment));
        assert_eq!(colour_at(&marks, [15., 12.1]), Some(ground.col));
        assert_eq!(colour_at(&marks, [23., 10.]), Some(rgb(0xf2eedc)));
        assert_eq!(colour_at(&marks, [40., 20.]), None);
        assert_eq!(
            colour_at(&[Mark::Glint(s, true)], [40., 26.]),
            Some(pigment)
        );
    }

    #[test]
    fn a_page_stroke_is_the_program_formats_stroke() {
        let s = stroke(
            rgb(0xd9663a),
            24.0,
            0x85ab_3217,
            vec![[270.25, 216.5], [380.0, 201.75], [498.0, 216.0]],
        );
        let doc = serde_json::json!({"format": "brushworks-program/1", "canvas": {"width": 768, "height": 432, "ground": "#f2eedc"},
            "passes": [{"name": "page", "items": [serde_json::to_value(&s).unwrap()]}]});
        let program = brushworks_program::Program::from_json(&doc.to_string()).unwrap();
        assert_eq!(program.expand().unwrap().remove(0).strokes, [s]);
    }

    #[test]
    fn the_sample_paints_in_its_region() {
        let (w, h) = (768usize, 432usize);
        brushworks::set_style(STYLE);
        let rgb = brushworks::paint_frame(
            &film(&sample(w as f64, h as f64), Light::default(), w as f64),
            0.0,
            1,
        );
        let blank = brushworks::paint_frame(&film(&[], Light::default(), w as f64), 0.0, 1);
        let px = |img: &[u8], x: usize, y: usize| {
            img[(y * brushworks::WI + x) * 3..(y * brushworks::WI + x) * 3 + 3].to_vec()
        };
        // the owl's middle is painted; far outside the region the canvas is untouched
        assert_ne!(px(&rgb, 285, 187), px(&blank, 285, 187));
        assert_eq!(px(&rgb, 1500, 900), px(&blank, 1500, 900));
    }

    #[test]
    fn removing_a_shape_repaints_no_other() {
        use brushworks_kit::rect_pts;

        let (w, h) = (768usize, 432usize);
        brushworks::set_style(STYLE);
        let left = Shape {
            col: rgb(0x22325F),
            subject: false,
            outline: false,
            kind: Kind::Plain,
            id: 1,
            pts: rect_pts(40.0, 60.0, 200.0, 300.0),
        };
        let right = Shape {
            col: rgb(0x4A5C8E),
            id: 2,
            pts: rect_pts(430.0, 60.0, 300.0, 300.0),
            ..left
        };
        let owl = Shape {
            col: rgb(0xB5652F),
            subject: true,
            outline: true,
            id: 3,
            pts: ell_pts(580.0, 210.0, 90.0, 70.0, 32, 0.0),
            ..right
        };
        let shapes = [Mark::Shape(left), Mark::Shape(right), Mark::Shape(owl)];
        let all = brushworks::paint_frame(&film(&shapes, Light::default(), w as f64), 0.0, 1);
        let without_left =
            brushworks::paint_frame(&film(&shapes[1..], Light::default(), w as f64), 0.0, 1);
        for y in 0..h {
            let start = (y * brushworks::WI + 400) * 3;
            let end = (y * brushworks::WI + w) * 3;
            assert!(
                all[start..end] == without_left[start..end],
                "removing the left shape changed row {y} on the right"
            );
        }
    }
}
