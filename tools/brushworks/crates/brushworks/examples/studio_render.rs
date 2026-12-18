//! Internal CPU renderer for the local Brushwork Studio bridge. Stdin is the bounded
//! STUDIO1 intermediate format, stdout is the PNG. The studio server owns JSON and revisions.

use std::io::{self, Read};
use std::str::{FromStr, SplitAsciiWhitespace};

use brushworks::{Nib, Painting, Picked, Sweep, Tool, Width, sweep_path};
use image::{ExtendedColorType, ImageEncoder, RgbImage, codecs::png::PngEncoder, imageops};

const MAX_INPUT: usize = 3 * 1024 * 1024;
const MAX_MARKS: usize = 512;
const MAX_POINTS: usize = 48;
type Point = [f32; 2];

struct Header {
    canvas: [u32; 2],
    seed: u32,
    ground: [f32; 3],
    rect: [u32; 4],
    max_side: u32,
}

#[derive(PartialEq)]
struct Clip {
    points: Vec<Point>,
    feather: f32,
}

struct Mark {
    tool: Tool,
    color: [f32; 3],
    alt: [f32; 3],
    carry: [f32; 3],
    load: f32,
    opacity: f32,
    pickup: f32,
    nib: Option<Nib>,
    path: Vec<Point>,
    widths: Vec<f32>,
    clip: Option<Clip>,
}

struct Fields<'a>(SplitAsciiWhitespace<'a>);

impl<'a> Fields<'a> {
    fn new(line: &'a str) -> Self {
        Self(line.split_ascii_whitespace())
    }

    fn word(&mut self, name: &'static str) -> Result<&'a str, String> {
        self.0.next().ok_or_else(|| format!("missing {name}"))
    }

    fn number<T: FromStr>(&mut self, name: &'static str) -> Result<T, String> {
        self.word(name)?
            .parse()
            .map_err(|_| format!("invalid {name}"))
    }

    fn scalar(&mut self, name: &'static str, min: f32, max: f32) -> Result<f32, String> {
        let value = self.number(name)?;
        if !(min..=max).contains(&value) {
            return Err(format!("{name} must be finite in [{min}, {max}]"));
        }
        Ok(value)
    }

    fn width(&mut self) -> Result<f32, String> {
        let value = self.scalar("width", 0., 1200.)?;
        if value == 0. {
            return Err("width must be positive".into());
        }
        Ok(value)
    }

    fn point(&mut self) -> Result<Point, String> {
        Ok([
            self.scalar("x", -1200., 2200.)?,
            self.scalar("y", -1200., 2200.)?,
        ])
    }

    fn rgb(&mut self, name: &'static str) -> Result<[f32; 3], String> {
        let value = self.word(name)?;
        if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{name} must be six RGB hex digits"));
        }
        let hex = u32::from_str_radix(value, 16).map_err(|_| format!("invalid {name}"))?;
        Ok([16, 8, 0].map(|shift| ((hex >> shift) & 255) as f32 / 255.))
    }

    fn end(&mut self) -> Result<(), String> {
        if self.0.next().is_some() {
            return Err("extra fields at end of line".into());
        }
        Ok(())
    }
}

impl Header {
    fn parse(line: &str) -> Result<Self, String> {
        let mut f = Fields::new(line);
        if f.word("format")? != "STUDIO1" {
            return Err("expected STUDIO1 format".into());
        }
        let w: u32 = f.number("canvas width")?;
        let h: u32 = f.number("canvas height")?;
        if !(96..=896).contains(&w) || !(96..=896).contains(&h) || w * h > 640_000 {
            return Err("canvas must be 96–896 pixels per side and at most 640000 pixels".into());
        }
        let seed = f.number("seed")?;
        let ground = f.rgb("ground")?;
        let x: u32 = f.number("crop x")?;
        let y: u32 = f.number("crop y")?;
        let cw: u32 = f.number("crop width")?;
        let ch: u32 = f.number("crop height")?;
        if x >= w || y >= h || cw == 0 || ch == 0 || cw > w - x || ch > h - y {
            return Err("crop must be nonempty and wholly inside the canvas".into());
        }
        let max_side = f.number("maximum side")?;
        if !matches!(max_side, 0 | 320) {
            return Err("maximum side must be 0 or 320".into());
        }
        f.end()?;
        Ok(Self {
            canvas: [w, h],
            seed,
            ground,
            rect: [x, y, cw, ch],
            max_side,
        })
    }
}

impl Mark {
    fn parse(line: &str) -> Result<Self, String> {
        let mut f = Fields::new(line);
        let tool = match f.word("tool")? {
            "flat" => Tool::Flat,
            "filbert" => Tool::Filbert,
            "round" => Tool::Round,
            "knife" => Tool::Knife,
            _ => return Err("tool must be flat, filbert, round, or knife".into()),
        };
        let color = f.rgb("color")?;
        let alt = f.rgb("alternate color")?;
        let carry = f.rgb("carried color")?;
        let width = f.width()?;
        let load = f.scalar("load", 0., 2.5)?;
        let opacity = f.scalar("opacity", 0., 1.)?;
        let pickup = f.scalar("pickup", 0., 2.)?;
        let angle = f.scalar("nib angle", -100_000., 100_000.)?;
        let edge = f.scalar("nib edge fraction", 0., 1.)?;
        let nib = (edge > 0.).then_some(Nib { width, angle, edge });
        let count: usize = f.number("path point count")?;
        if !(2..=MAX_POINTS).contains(&count) {
            return Err("a mark needs 2–48 path points".into());
        }
        let mut path = Vec::with_capacity(count);
        let mut widths = Vec::with_capacity(count);
        for _ in 0..count {
            path.push(f.point()?);
            widths.push(f.width()?);
        }
        let count = f.number("clip vertex count")?;
        if count != 0 && !(3..=MAX_POINTS).contains(&count) {
            return Err("a clip needs 3–48 vertices, or 0 when absent".into());
        }
        let feather = f.scalar("clip feather", 0., 128.)?;
        let clip = if count == 0 {
            None
        } else {
            let points = (0..count)
                .map(|_| f.point())
                .collect::<Result<Vec<_>, _>>()?;
            Some(Clip { points, feather })
        };
        f.end()?;
        Ok(Self {
            tool,
            color,
            alt,
            carry,
            load,
            opacity,
            pickup,
            nib,
            path,
            widths,
            clip,
        })
    }

    fn paint(&self, canvas: &mut Painting, seed: u32, mask: Option<&Mask>) {
        let width = self.nib.map_or(Width::Points(&self.widths), Width::Nib);
        let carried =
            |t: f32| std::array::from_fn(|k| self.color[k] + (self.carry[k] - self.color[k]) * t);
        let sweep = Sweep {
            alt: self.alt,
            picked: Picked::Along(&carried),
            load: self.load,
            opacity: self.opacity,
            pickup: self.pickup,
            ..Sweep::new(self.tool, width, self.color, seed)
        };
        for stroke in sweep_path(&self.path, &sweep) {
            canvas.stroke(&stroke, mask.map(|m| (m.data.as_slice(), m.origin, m.size)));
        }
    }
}

struct Mask {
    origin: [i32; 2],
    size: [usize; 2],
    data: Vec<f32>,
}

impl Mask {
    fn new(clip: &Clip, canvas: [u32; 2]) -> Self {
        let start: [usize; 2] = std::array::from_fn(|k| {
            (clip
                .points
                .iter()
                .map(|p| p[k])
                .fold(f32::INFINITY, f32::min)
                - clip.feather)
                .floor()
                .clamp(0., canvas[k] as f32) as usize
        });
        let end: [usize; 2] = std::array::from_fn(|k| {
            (clip
                .points
                .iter()
                .map(|p| p[k])
                .fold(f32::NEG_INFINITY, f32::max)
                + clip.feather)
                .ceil()
                .clamp(0., canvas[k] as f32) as usize
        });
        let size = std::array::from_fn(|k| end[k].saturating_sub(start[k]));
        let origin = start.map(|v| v as i32);
        let mut data = vec![0.; size[0] * size[1]];
        let edges: Vec<_> = clip
            .points
            .iter()
            .zip(clip.points.iter().cycle().skip(1))
            .map(|(&a, &b)| {
                let dx = b[0] - a[0];
                let dy = b[1] - a[1];
                let reciprocal = (dx * dx + dy * dy).recip();
                (a, b, dx, dy, reciprocal)
            })
            .collect();
        let feather = clip.feather;
        for row in 0..size[1] {
            let py = (start[1] + row) as f32 + 0.5;
            // Restrict both intersection and distance work to edges that can affect this row.
            let nearby: Vec<_> = edges
                .iter()
                .filter(|&&(a, b, _, _, _)| {
                    (a[1].min(b[1]) - feather..=a[1].max(b[1]) + feather).contains(&py)
                })
                .collect();
            for col in 0..size[0] {
                let px = (start[0] + col) as f32 + 0.5;
                let mut inside = false;
                let mut near = feather * feather;
                for &&(a, b, dx, dy, reciprocal) in &nearby {
                    if (a[1] > py) != (b[1] > py) && px < a[0] + dx * (py - a[1]) / dy {
                        inside = !inside;
                    }
                    if feather > 0.
                        && (a[0].min(b[0]) - feather..=a[0].max(b[0]) + feather).contains(&px)
                    {
                        let ux = px - a[0];
                        let uy = py - a[1];
                        let t = if reciprocal.is_finite() {
                            ((ux * dx + uy * dy) * reciprocal).clamp(0., 1.)
                        } else {
                            0.
                        };
                        near = near.min((ux - t * dx).powi(2) + (uy - t * dy).powi(2));
                    }
                }
                let coverage = if feather == 0. {
                    if inside { 1. } else { 0. }
                } else {
                    let signed = near.sqrt() * if inside { 1. } else { -1. };
                    let t = (0.5 + signed / (2. * feather)).clamp(0., 1.);
                    t * t * (3. - 2. * t)
                };
                data[row * size[0] + col] = coverage;
            }
        }
        Self { origin, size, data }
    }
}

fn parse(input: &str) -> Result<(Header, Vec<Mark>), String> {
    let mut lines = input.lines();
    let header = Header::parse(lines.next().ok_or("missing header")?)?;
    let mut marks = Vec::new();
    for (index, line) in lines.enumerate() {
        if index == MAX_MARKS {
            return Err("at most 512 marks".into());
        }
        marks.push(Mark::parse(line).map_err(|err| format!("mark {}: {err}", index + 1))?);
    }
    Ok((header, marks))
}

fn render(header: Header, marks: Vec<Mark>) -> Result<RgbImage, String> {
    let [w, h] = header.canvas;
    let mut painting = Painting::with_size(w as usize, h as usize, header.ground);
    painting.varnish = 1.;
    let mut previous: Option<(Clip, Mask)> = None;
    for (index, mut mark) in marks.into_iter().enumerate() {
        let mask = if let Some(clip) = mark.clip.take() {
            if !previous.as_ref().is_some_and(|(cached, _)| *cached == clip) {
                let mask = Mask::new(&clip, header.canvas);
                previous = Some((clip, mask));
            }
            previous.as_ref().map(|(_, mask)| mask)
        } else {
            None
        };
        mark.paint(&mut painting, header.seed.wrapping_add(index as u32), mask);
    }
    let full = RgbImage::from_raw(w, h, painting.lit())
        .ok_or("canvas buffer does not match its dimensions")?;
    let [x, y, cw, ch] = header.rect;
    let crop = if [x, y, cw, ch] == [0, 0, w, h] {
        full
    } else {
        imageops::crop_imm(&full, x, y, cw, ch).to_image()
    };
    let long = cw.max(ch);
    let thumb = header.max_side;
    if thumb != 0 && long > thumb {
        let scale = |v: u32| ((v * thumb + long / 2) / long).max(1);
        Ok(imageops::resize(
            &crop,
            scale(cw),
            scale(ch),
            imageops::FilterType::Triangle,
        ))
    } else {
        Ok(crop)
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = String::new();
    io::stdin()
        .lock()
        .take((MAX_INPUT + 1) as u64)
        .read_to_string(&mut input)?;
    if input.len() > MAX_INPUT {
        return Err("input exceeds 3 MiB".into());
    }
    let (header, marks) = parse(&input)?;
    let rgb = render(header, marks)?;
    PngEncoder::new(io::stdout().lock()).write_image(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        ExtendedColorType::Rgb8,
    )?;
    Ok(())
}

fn main() {
    if let Err(err) = run() {
        eprintln!("studio_render: {err}");
        std::process::exit(1);
    }
}
