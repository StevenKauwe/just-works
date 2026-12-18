//! Compare viewed colour, value structure and the distribution of marks in each grid cell.

mod colour;
mod filter;
mod handling;
mod raster;
mod sample;
#[cfg(test)]
mod tests;
mod value;

use image::RgbImage;
use serde::Serialize;

pub use colour::ciede2000;
pub use raster::coordinate_grid;
pub use sample::{AreaReport, Cluster, SampleReport, SampleStats, sample};

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Visual angle spanned by the full painting width, in degrees.
    pub view_deg: f64,
    /// Number of grid columns. Each cell must contain at least one working pixel.
    pub grid: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            view_deg: 30.0,
            grid: 6,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub colour: f64,
    pub value: f64,
    pub handling: f64,
    /// Convenience weighted geometric mean. Colour, value and handling are the evidence.
    pub overall: f64,
    pub delta_e_mean: f64,
    /// Nearest-rank 90th percentile of the viewed pixel differences.
    pub delta_e_p90: f64,
    pub lightness_offset: f64,
    pub view_deg: f64,
    pub working_size: [u32; 2],
    /// [x, y, width, height] in original reference pixels.
    pub reference_crop: [u32; 4],
    /// Zero-based coordinates in row-major order.
    pub cells: Vec<Cell>,
    pub worst: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Cell {
    pub col: u32,
    pub row: u32,
    pub ref_hex: String,
    pub paint_hex: String,
    pub delta_e: f64,
    pub l_ref: f64,
    pub l_paint: f64,
    pub a_diff: f64,
    pub b_diff: f64,
    pub dir_ref: f64,
    pub dir_paint: f64,
    pub coherence_ref: f64,
    pub coherence_paint: f64,
    pub scale_ref: usize,
    pub scale_paint: usize,
    /// Painting-to-reference ratio of fine lightness amplitudes. Two zero amplitudes give 1. Positive over zero gives infinity (JSON null).
    pub texture_ratio: f64,
    pub variety_ref: f64,
    pub variety_paint: f64,
    pub handling: f64,
    pub hints: Vec<String>,
}

impl Cell {
    fn hints(&self, d_dir: f64, variety_ratio: f64) -> Vec<String> {
        let mut hints = Vec::new();
        let dl = self.l_paint - self.l_ref;
        if dl.abs() > 5.0 {
            let change = if dl > 0.0 { "lighter" } else { "darker" };
            hints.push(format!("{change} than the reference by {:.0} L*", dl.abs()));
        }
        if self.b_diff.abs() > 4.0 {
            hints.push(
                if self.b_diff > 0.0 {
                    "warmer"
                } else {
                    "cooler"
                }
                .into(),
            );
        }
        if self.a_diff.abs() > 4.0 {
            hints.push(
                if self.a_diff > 0.0 {
                    "redder"
                } else {
                    "greener"
                }
                .into(),
            );
        }
        if d_dir > 0.25 {
            hints.push(format!(
                "marks run at {:.0} deg, the reference's at {:.0} deg",
                self.dir_paint.round() % 180.0,
                self.dir_ref.round() % 180.0
            ));
        }
        if self.scale_ref != self.scale_paint {
            hints.push(
                if self.scale_paint > self.scale_ref {
                    "marks coarser"
                } else {
                    "marks finer"
                }
                .into(),
            );
        }
        if self.texture_ratio > 1.6 {
            hints.push("busier".into());
        } else if self.texture_ratio < 0.6 {
            hints.push("smoother".into());
        }
        if variety_ratio < 0.6 {
            hints.push("fewer hues".into());
        } else if variety_ratio > 1.6 {
            hints.push("more hues".into());
        }
        hints
    }
}

fn cell_means(pixels: &[[f64; 3]], cell_ids: &[usize], counts: &[usize]) -> Vec<[f64; 3]> {
    let mut means = vec![[0.0; 3]; counts.len()];
    for (pixel, &id) in pixels.iter().zip(cell_ids) {
        for (sum, v) in means[id].iter_mut().zip(pixel) {
            *sum += v;
        }
    }
    for (v, &count) in means.iter_mut().zip(counts) {
        *v = v.map(|c| c / count as f64);
    }
    means
}

fn hex(rgb: [f64; 3]) -> String {
    let [r, g, b] = rgb.map(|v| v.round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

pub(crate) fn overall(colour: f64, value: f64, handling: f64) -> f64 {
    colour.powf(0.30) * value.powf(0.25) * handling.powf(0.45)
}

/// Compare two sRGB images at the painting's aspect ratio and viewing distance.
pub fn compare(
    reference: &RgbImage,
    painting: &RgbImage,
    options: &Options,
) -> Result<Report, String> {
    measure(reference, painting, options, None)
}

/// Render the diagnostic from the same pixel differences that produced the report.
pub fn compare_with_diagnostic(
    reference: &RgbImage,
    painting: &RgbImage,
    options: &Options,
) -> Result<(Report, RgbImage), String> {
    let mut image = RgbImage::default();
    let report = measure(reference, painting, options, Some(&mut image))?;
    Ok((report, image))
}

fn measure(
    reference: &RgbImage,
    painting: &RgbImage,
    options: &Options,
    diagnostic: Option<&mut RgbImage>,
) -> Result<Report, String> {
    let (pw, ph) = painting.dimensions();
    let (rw, rh) = reference.dimensions();
    if [pw, ph, rw, rh].contains(&0) {
        return Err("both images must have nonzero dimensions".into());
    }
    if !options.view_deg.is_finite() || options.view_deg <= 0.0 {
        return Err("view-deg must be positive and finite".into());
    }
    let reference_crop = raster::reference_crop([rw, rh], [pw, ph])?;
    let size @ [w, h] = raster::fit([pw, ph], 768);
    let spd = f64::from(w) / options.view_deg;
    let sigma_per_degree = spd / (2.0 * (2.0 * std::f64::consts::LN_2).sqrt());
    if 14.0 * sigma_per_degree + 3.0 >= isize::MAX as f64 {
        return Err("view-deg is too small to represent the spatial filter width".into());
    }
    let cols = options.grid;
    let rows = (f64::from(cols) * f64::from(h) / f64::from(w))
        .round()
        .max(2.0) as u32;
    if cols == 0 || cols > w || rows > h {
        return Err(format!(
            "grid {cols}x{rows} must have at least one pixel per cell at working size {w}x{h}"
        ));
    }
    let cell_ids: Vec<_> = (0..h)
        .flat_map(|y| (0..w).map(move |x| ((y * rows / h) * cols + x * cols / w) as usize))
        .collect();
    let mut counts = vec![0; (cols * rows) as usize];
    for &id in &cell_ids {
        counts[id] += 1;
    }

    let ref_rgb = raster::working_rgb(reference, reference_crop, size);
    let paint_rgb = raster::working_rgb(painting, [0, 0, pw, ph], size);
    let (ref_lab, ref_view) = colour::plain_and_viewed(&ref_rgb, w as usize, sigma_per_degree);
    let (paint_lab, paint_view) =
        colour::plain_and_viewed(&paint_rgb, w as usize, sigma_per_degree);
    let mut delta: Vec<_> = ref_view
        .into_iter()
        .zip(paint_view)
        .map(|(r, p)| ciede2000(r, p))
        .collect();
    if let Some(image) = diagnostic {
        *image = raster::diagnostic(&ref_rgb, &paint_rgb, &delta, size, &cell_ids);
    }
    let mut cell_delta = vec![0.0; counts.len()];
    for (&d, &id) in delta.iter().zip(&cell_ids) {
        cell_delta[id] += d;
    }
    let n = delta.len();
    let delta_e_mean = delta.iter().sum::<f64>() / n as f64;
    let delta_e_p90 = *delta
        .select_nth_unstable_by((9 * n).div_ceil(10) - 1, f64::total_cmp)
        .1;
    let colour = (-delta_e_mean / 10.0).exp();

    let ref_l: Vec<_> = ref_lab.iter().map(|p| p[0]).collect();
    let paint_l: Vec<_> = paint_lab.iter().map(|p| p[0]).collect();
    let value = value::ssim(&ref_l, &paint_l, size);
    let lightness_offset = paint_l.iter().zip(&ref_l).map(|(p, r)| p - r).sum::<f64>() / n as f64;
    let ref_marks = handling::marks(&ref_l, w as usize, &cell_ids, &counts);
    let paint_marks = handling::marks(&paint_l, w as usize, &cell_ids, &counts);
    let ref_variety = handling::colour_variety(&ref_lab, &cell_ids, &counts);
    let paint_variety = handling::colour_variety(&paint_lab, &cell_ids, &counts);
    let ref_lab = cell_means(&ref_lab, &cell_ids, &counts);
    let paint_lab = cell_means(&paint_lab, &cell_ids, &counts);
    let ref_rgb = cell_means(&ref_rgb, &cell_ids, &counts);
    let paint_rgb = cell_means(&paint_rgb, &cell_ids, &counts);
    let mut cells = Vec::with_capacity(counts.len());
    let mut ranks = Vec::with_capacity(counts.len());
    for (i, &count) in counts.iter().enumerate() {
        let r = &ref_marks[i];
        let p = &paint_marks[i];
        let variety_ratio = paint_variety[i] / ref_variety[i];
        let (d_dir, texture_ratio, handling) = r.compare(p, variety_ratio);
        let delta_e = cell_delta[i] / count as f64;
        let mut cell = Cell {
            col: i as u32 % cols,
            row: i as u32 / cols,
            ref_hex: hex(ref_rgb[i]),
            paint_hex: hex(paint_rgb[i]),
            delta_e,
            l_ref: ref_lab[i][0],
            l_paint: paint_lab[i][0],
            a_diff: paint_lab[i][1] - ref_lab[i][1],
            b_diff: paint_lab[i][2] - ref_lab[i][2],
            dir_ref: r.direction(),
            dir_paint: p.direction(),
            coherence_ref: r.coherence,
            coherence_paint: p.coherence,
            scale_ref: r.scale(),
            scale_paint: p.scale(),
            texture_ratio,
            variety_ref: ref_variety[i],
            variety_paint: paint_variety[i],
            handling,
            hints: Vec::new(),
        };
        cell.hints = cell.hints(d_dir, variety_ratio);
        ranks.push((((-delta_e / 10.0).exp() + handling) / 2.0, i));
        cells.push(cell);
    }
    ranks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let worst = ranks
        .iter()
        .take(5)
        .map(|&(_, i)| format!("{},{}", cells[i].col, cells[i].row))
        .collect();
    let handling = cells.iter().map(|c| c.handling).sum::<f64>() / cells.len() as f64;
    Ok(Report {
        colour,
        value,
        handling,
        overall: overall(colour, value, handling),
        delta_e_mean,
        delta_e_p90,
        lightness_offset,
        view_deg: options.view_deg,
        working_size: size,
        reference_crop,
        cells,
        worst,
    })
}
