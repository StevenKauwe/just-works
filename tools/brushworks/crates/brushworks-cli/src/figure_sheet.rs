//! Rasterize construction overlays in screen pixels after cropping and resizing the underlay.
use std::{collections::BTreeMap, f64::consts::TAU, path::Path};

use image::{RgbImage, imageops};

use brushworks_program::{FigureReport, Mask, Region, luminance};

use crate::{CliResult, png};

type Point = [f64; 2];

struct Sheet {
    image: RgbImage,
    origin: Point,
    zoom: f64,
}

impl Sheet {
    fn screen(&self, [x, y]: Point) -> Point {
        [
            (x - self.origin[0]) * self.zoom,
            (y - self.origin[1]) * self.zoom,
        ]
    }

    fn fill(&mut self, points: &[Point], tint: [u8; 3], alpha: f64) {
        let region = Region {
            points: points.iter().map(|p| p.map(|v| v as f32)).collect(),
            feather: 0.75,
            smooth: false,
        };
        let mask = Mask::new(
            &region,
            [self.image.width() as usize, self.image.height() as usize],
        );
        for (i, &coverage) in mask.data.iter().enumerate() {
            if coverage == 0. {
                continue;
            }
            let x = mask.origin[0] as u32 + (i % mask.size[0]) as u32;
            let y = mask.origin[1] as u32 + (i / mask.size[0]) as u32;
            let pixel = self.image.get_pixel_mut(x, y);
            let a = alpha * f64::from(coverage);
            for (v, c) in pixel.0.iter_mut().zip(tint) {
                *v = ((1. - a) * f64::from(*v) + a * f64::from(c)).round() as u8;
            }
        }
    }

    fn line(&mut self, [x, y]: Point, [u, v]: Point, width: f64, tint: [u8; 3], alpha: f64) {
        let (dx, dy) = (u - x, v - y);
        let length = dx.hypot(dy);
        if length == 0. {
            return;
        }
        let (nx, ny) = (-0.5 * width * dy / length, 0.5 * width * dx / length);
        self.fill(
            &[
                [x + nx, y + ny],
                [u + nx, v + ny],
                [u - nx, v - ny],
                [x - nx, y - ny],
            ],
            tint,
            alpha,
        );
    }

    fn outline(&mut self, points: &[Point], tint: [u8; 3], alpha: f64) {
        for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
            self.line(a, b, 1., tint, alpha);
        }
    }

    fn screen_polygon(&self, points: &[[f32; 2]]) -> Vec<Point> {
        points
            .iter()
            .map(|p| self.screen(p.map(f64::from)))
            .collect()
    }

    fn disc(&mut self, [x, y]: Point) {
        let vertices: [_; 24] = std::array::from_fn(|i| {
            let (s, c) = (TAU * i as f64 / 24.).sin_cos();
            [x + 3. * c, y + 3. * s]
        });
        self.fill(&vertices, [255, 0, 255], 1.);
    }

    fn chip(&mut self, x: f64, y: f64, l: f64) {
        let square = |pad: f64| {
            [
                [x + pad, y + pad],
                [x + 10. - pad, y + pad],
                [x + 10. - pad, y + 10. - pad],
                [x + pad, y + 10. - pad],
            ]
        };
        let y_linear = luminance(l);
        let srgb = if y_linear <= 0.0031308 {
            12.92 * y_linear
        } else {
            1.055 * y_linear.powf(1. / 2.4) - 0.055
        };
        self.fill(&square(0.), [0; 3], 1.);
        self.fill(&square(1.), [(255. * srgb).round() as u8; 3], 1.);
    }
}

pub(crate) fn draw(
    out: &Path,
    under: RgbImage,
    [x0, y0, x1, y1]: [u32; 4],
    zoom: u32,
    reports: &[FigureReport],
    painted: Option<&BTreeMap<String, f64>>,
    drawn: &BTreeMap<String, crate::figure::Drawing>,
) -> CliResult {
    let (w, h) = (x1 - x0, y1 - y0);
    let (width, height) = (
        w.checked_mul(zoom).ok_or("sheet width is too large")?,
        h.checked_mul(zoom).ok_or("sheet height is too large")?,
    );
    if u64::from(width) * u64::from(height) > (isize::MAX as u64) / 3 {
        return Err("sheet dimensions are too large".into());
    }
    let cropped = imageops::crop_imm(&under, x0, y0, w, h).to_image();
    let image = imageops::resize(&cropped, width, height, imageops::FilterType::Lanczos3);
    let mut sheet = Sheet {
        image,
        origin: [f64::from(x0), f64::from(y0)],
        zoom: f64::from(zoom),
    };

    let mut faces: Vec<_> = reports
        .iter()
        .flat_map(|r| &r.faces)
        .filter(|f| f.visible)
        .collect();
    faces.sort_by(|a, b| {
        a.depth
            .partial_cmp(&b.depth)
            .unwrap()
            .then_with(|| a.region.cmp(&b.region))
    });
    for face in &faces {
        let tint = match face.class {
            "light" => [0xff, 0xd2, 0x7a],
            "half-tone" => [0x7f, 0xbf, 0x7f],
            _ => [0x6a, 0x78, 0xd8],
        };
        let points = sheet.screen_polygon(&face.points);
        sheet.fill(&points, tint, 0.18);
        sheet.outline(&points, [0x3a, 0x24, 0x10], 0.8);
    }
    for solid in reports
        .iter()
        .flat_map(|r| &r.solids)
        .filter(|s| matches!(s.kind, "sphere" | "ellipsoid" | "capsule"))
    {
        sheet.outline(
            &sheet.screen_polygon(&solid.outline),
            [0xc8, 0x28, 0x1e],
            0.6,
        );
    }
    for guide in reports.iter().flat_map(|r| &r.guides) {
        for segment in &guide.segments {
            for pair in sheet.screen_polygon(segment).windows(2) {
                sheet.line(pair[0], pair[1], 2., [0xe0, 0x28, 0x1e], 0.9);
            }
        }
    }
    for point in reports.iter().flat_map(|r| &r.landmarks) {
        sheet.disc(sheet.screen(point.at));
    }
    for fit in reports.iter().filter_map(|r| r.fit.as_ref()) {
        for point in &fit.landmarks {
            let [x, y] = sheet.screen(point.placed);
            sheet.line([x, y], sheet.screen(point.fitted), 2., [255, 255, 0], 1.);
            sheet.line([x - 6., y], [x + 6., y], 2., [0, 255, 255], 1.);
            sheet.line([x, y - 6.], [x, y + 6.], 2., [0, 255, 255], 1.);
        }
    }
    // Drawing check: an orange cross where the painting puts a landmark, joined to the construction's point.
    for point in drawn.values().flat_map(|d| &d.landmarks) {
        let [x, y] = sheet.screen(point.drawn);
        sheet.line(
            [x, y],
            sheet.screen(point.construction),
            2.,
            [255, 140, 0],
            1.,
        );
        sheet.line([x - 6., y - 6.], [x + 6., y + 6.], 2., [255, 140, 0], 1.);
        sheet.line([x - 6., y + 6.], [x + 6., y - 6.], 2., [255, 140, 0], 1.);
    }
    if let Some(painted) = painted {
        for face in faces {
            let [x, y] = sheet.screen(face.centroid.map(f64::from));
            if let Some(l) = face.planned_l {
                sheet.chip(x - 10., y - 5., l);
            }
            if let Some(&l) = painted.get(&face.region) {
                sheet.chip(x, y - 5., l);
            }
        }
    }
    png(out, &sheet.image, width, height)?;
    Ok(())
}
