use std::cmp::Reverse;
use std::ops::Range;

use image::RgbImage;
use serde::Serialize;

use crate::colour::{ciede2000, lab, lab_to_xyz, srgb_to_xyz, xyz_to_srgb};
use crate::{hex, raster};

const MAX_CLUSTER_PIXELS: usize = 40_000;

#[derive(Debug, Serialize)]
pub struct SampleReport {
    pub areas: Vec<AreaReport>,
}

#[derive(Debug, Serialize)]
pub struct AreaReport {
    pub area: String,
    pub pixels: usize,
    pub image: SampleStats,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub against: Option<SampleStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta_e: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct SampleStats {
    pub mean: [f64; 3],
    pub mean_hex: String,
    pub l_spread: f64,
    pub chroma: f64,
    pub clusters: Vec<Cluster>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cluster_stride: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid: Option<Vec<Vec<Option<[f64; 3]>>>>,
}

#[derive(Debug, Serialize)]
pub struct Cluster {
    pub share: f64,
    pub lab: [f64; 3],
    pub hex: String,
}

fn coordinates<const N: usize>(text: &str) -> Result<[f64; N], String> {
    let mut fields = text.split(',');
    let wrong_count = || format!("expected {N} comma-separated coordinates in {text:?}");
    let mut point = [0.0; N];
    for v in &mut point {
        let field = fields.next().ok_or_else(wrong_count)?;
        *v = field
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("bad number {field:?}, expected a finite coordinate"))?;
    }
    if fields.next().is_some() {
        return Err(wrong_count());
    }
    Ok(point)
}

// Coordinate along the other axis where the segment crosses this edge.
fn crossing(a: &[f64; 2], b: &[f64; 2], axis: usize, edge: f64) -> f64 {
    let other = 1 - axis;
    let span = b[axis] - a[axis];
    let offset = (edge - a[axis]) * (b[other] - a[other]);
    if span.is_finite() && offset.is_finite() {
        return a[other] + offset / span;
    }
    // A finite segment can still overflow a difference or product before clipping.
    let t = if span.is_infinite() {
        (edge * 0.5 - a[axis] * 0.5) / (b[axis] * 0.5 - a[axis] * 0.5)
    } else {
        (edge - a[axis]) / span
    };
    (1.0 - t) * a[other] + t * b[other]
}

// Clip the outline before finding its bounds, so an off-canvas vertex cannot stretch the grid.
fn clip_polygon(mut points: Vec<[f64; 2]>, [w, h]: [u32; 2]) -> Vec<[f64; 2]> {
    for (axis, edge, lower) in [
        (0, 0.0, true),
        (0, f64::from(w), false),
        (1, 0.0, true),
        (1, f64::from(h), false),
    ] {
        let inside = |p: &[f64; 2]| {
            if lower {
                p[axis] >= edge
            } else {
                p[axis] <= edge
            }
        };
        if points.iter().all(inside) {
            continue;
        }
        let mut clipped = Vec::new();
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            if inside(a) != inside(b) {
                let mut p = *a;
                p[axis] = edge;
                p[1 - axis] = crossing(a, b, axis, edge);
                clipped.push(p);
            }
            if inside(b) {
                clipped.push(*b);
            }
        }
        points = clipped;
    }
    points
}

// The first pixel whose centre is at or beyond a geometric edge.
fn pixel_edge(edge: f64) -> u32 {
    (edge - 0.5).ceil() as u32
}

struct Region {
    bounds: [f64; 4],
    spans: Vec<(u32, Range<u32>)>,
    count: usize,
}

impl Region {
    fn parse(text: &str, size @ [w, h]: [u32; 2]) -> Result<Self, String> {
        let mut spans = Vec::new();
        let bounds = if let Some(vertices) = text.strip_prefix("poly:") {
            let points = vertices
                .split(';')
                .map(coordinates::<2>)
                .collect::<Result<Vec<_>, _>>()?;
            if points.len() < 3 {
                return Err("a polygon needs at least 3 points".into());
            }
            let mut bounds = [f64::from(w), f64::from(h), 0.0, 0.0];
            for [x, y] in clip_polygon(points.clone(), size) {
                bounds = [
                    bounds[0].min(x),
                    bounds[1].min(y),
                    bounds[2].max(x),
                    bounds[3].max(y),
                ];
            }
            // Use the original edges here. Rounding a clipped vertex can move a crossing past a pixel centre.
            let mut crossings = Vec::new();
            for y in pixel_edge(bounds[1])..pixel_edge(bounds[3]) {
                let cy = f64::from(y) + 0.5;
                crossings.clear();
                for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                    if (a[1] > cy) != (b[1] > cy) {
                        crossings.push(pixel_edge(crossing(a, b, 1, cy)).min(w));
                    }
                }
                crossings.sort_unstable();
                for &[left, right] in crossings.as_chunks::<2>().0 {
                    if left < right {
                        spans.push((y, left..right));
                    }
                }
            }
            bounds
        } else {
            let [x0, y0, x1, y1] = coordinates(text)?;
            if x1 <= x0 || y1 <= y0 {
                return Err("a box needs x1 > x0 and y1 > y0".into());
            }
            let bounds = [
                x0.max(0.0),
                y0.max(0.0),
                x1.min(f64::from(w)),
                y1.min(f64::from(h)),
            ];
            let xs = pixel_edge(bounds[0])..pixel_edge(bounds[2]);
            if !xs.is_empty() {
                spans.extend(
                    (pixel_edge(bounds[1])..pixel_edge(bounds[3])).map(|y| (y, xs.clone())),
                );
            }
            bounds
        };
        let count = spans.iter().map(|(_, xs)| xs.len()).sum();
        if count == 0 {
            return Err("contains no pixels".into());
        }
        Ok(Self {
            bounds,
            spans,
            count,
        })
    }

    fn pixels(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.spans
            .iter()
            .flat_map(|(y, xs)| xs.clone().map(|x| (x, *y)))
    }
}

#[derive(Clone, Default)]
struct Sum {
    values: [f64; 3],
    count: usize,
}

impl Sum {
    fn add(&mut self, pixel: [f64; 3]) {
        self.count += 1;
        for (v, p) in self.values.iter_mut().zip(pixel) {
            *v += p;
        }
    }

    fn mean(&self) -> [f64; 3] {
        self.values.map(|v| v / self.count as f64)
    }
}

fn rounded(v: f64) -> f64 {
    let v = (v * 100.0).round() / 100.0;
    if v == 0.0 { 0.0 } else { v }
}

// For an even count, both middle lightnesses are equally near their midpoint.
fn median_pair(lightness: &mut [f64]) -> [f64; 2] {
    let n = lightness.len();
    let (below, &mut upper, _) = lightness.select_nth_unstable_by(n / 2, f64::total_cmp);
    let lower = if n.is_multiple_of(2) {
        below.iter().copied().max_by(f64::total_cmp).unwrap()
    } else {
        upper
    };
    [lower, upper]
}

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

fn farthest_pixel(pixels: &[[f64; 3]], centres: &[[f64; 3]]) -> Option<[f64; 3]> {
    let mut largest = 0.0;
    let mut farthest = None;
    for &p in pixels {
        let nearest = centres
            .iter()
            .map(|&c| distance_squared(p, c))
            .fold(f64::INFINITY, f64::min);
        if nearest > largest {
            largest = nearest;
            farthest = Some(p);
        }
    }
    farthest
}

fn clusters(pixels: &[[f64; 3]], first: [f64; 3], k: usize) -> Vec<Cluster> {
    let mut centres = vec![first];
    while centres.len() < k {
        let Some(next) = farthest_pixel(pixels, &centres) else {
            break;
        };
        centres.push(next);
    }

    let mut labels = vec![usize::MAX; pixels.len()];
    let mut groups = vec![Sum::default(); centres.len()];
    for _ in 0..50 {
        groups.fill(Sum::default());
        let mut changed = false;
        for (&p, label) in pixels.iter().zip(&mut labels) {
            let (nearest, _) = centres
                .iter()
                .map(|&c| distance_squared(p, c))
                .enumerate()
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            changed |= *label != nearest;
            *label = nearest;
            groups[nearest].add(p);
        }
        if !changed {
            break;
        }
        // The full-area median seed can fall off the stride and attract no sampled pixels.
        if groups.iter().any(|g| g.count == 0) {
            let mut occupied: Vec<_> = centres
                .iter()
                .zip(&groups)
                .filter_map(|(&c, g)| (g.count > 0).then_some(c))
                .collect();
            for (c, _) in centres
                .iter_mut()
                .zip(&groups)
                .filter(|(_, g)| g.count == 0)
            {
                let Some(next) = farthest_pixel(pixels, &occupied) else {
                    break;
                };
                *c = next;
                occupied.push(next);
            }
        }
        for (c, group) in centres.iter_mut().zip(&groups) {
            if group.count > 0 {
                *c = group.mean();
            }
        }
    }

    groups.retain(|g| g.count > 0);
    groups.sort_by_key(|g| Reverse(g.count));
    // Allocate the remaining hundredths by largest remainder so the printed shares total one.
    let n = pixels.len();
    let mut shares: Vec<_> = groups.iter().map(|g| 100 * g.count / n).collect();
    let mut order: Vec<_> = (0..groups.len()).collect();
    order.sort_by_key(|&i| Reverse(100 * groups[i].count % n));
    let remaining = 100 - shares.iter().sum::<usize>();
    for i in order.into_iter().take(remaining) {
        shares[i] += 1;
    }
    groups
        .into_iter()
        .zip(shares)
        .map(|(g, percent)| {
            let centre = g.mean();
            Cluster {
                share: percent as f64 / 100.0,
                lab: centre.map(rounded),
                hex: hex(xyz_to_srgb(lab_to_xyz(centre))),
            }
        })
        .collect()
}

// Keep the unrounded mean for the CIEDE2000 calculation between images.
fn measure(
    region: &Region,
    k: usize,
    grid: Option<[usize; 2]>,
    rgb: impl Fn(u32, u32) -> [f64; 3],
) -> (SampleStats, [f64; 3]) {
    let mut total = Sum::default();
    let (mut l_mean, mut l_m2) = (0.0, 0.0);
    let mut cells = grid.map(|[cols, rows]| vec![vec![Sum::default(); cols]; rows]);
    let stride = region.count.div_ceil(MAX_CLUSTER_PIXELS);
    let cluster_pixels = if k > 0 { region.count } else { 0 };
    let mut lightness = Vec::with_capacity(cluster_pixels);
    let mut sampled = Vec::with_capacity(cluster_pixels.div_ceil(stride));
    let [x0, y0, x1, y1] = region.bounds;
    for (i, (x, y)) in region.pixels().enumerate() {
        // XYZ is a linear transform of linear RGB, so their means transform identically.
        let xyz = srgb_to_xyz(rgb(x, y));
        let p = lab(xyz);
        total.add(xyz);
        let dl = p[0] - l_mean;
        l_mean += dl / total.count as f64;
        l_m2 += dl * (p[0] - l_mean);
        if k > 0 {
            lightness.push(p[0]);
            if i.is_multiple_of(stride) {
                sampled.push(p);
            }
        }
        if let Some(cells) = &mut cells {
            let bin = |pos: u32, lo: f64, hi: f64, bins: usize| {
                let position = (f64::from(pos) + 0.5 - lo) * bins as f64 / (hi - lo);
                (position as usize).min(bins - 1)
            };
            let col = bin(x, x0, x1, cells[0].len());
            let row = bin(y, y0, y1, cells.len());
            cells[row][col].add(xyz);
        }
    }
    let clusters = if k == 0 {
        Vec::new()
    } else {
        let [lower, upper] = median_pair(&mut lightness);
        let middle = |p: &[f64; 3]| p[0] == lower || p[0] == upper;
        let first = if stride == 1 {
            sampled.iter().copied().find(middle)
        } else {
            region
                .pixels()
                .map(|(x, y)| lab(srgb_to_xyz(rgb(x, y))))
                .find(middle)
        }
        .unwrap();
        clusters(&sampled, first, k)
    };
    let grid = cells.map(|rows| {
        rows.into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|c| (c.count > 0).then(|| lab(c.mean()).map(rounded)))
                    .collect()
            })
            .collect()
    });
    let xyz = total.mean();
    let mean = lab(xyz);
    let stats = SampleStats {
        mean: mean.map(rounded),
        mean_hex: hex(xyz_to_srgb(xyz)),
        l_spread: rounded((l_m2 / total.count as f64).sqrt()),
        chroma: rounded(mean[1].hypot(mean[2])),
        clusters,
        cluster_stride: (k > 0).then_some(stride),
        grid,
    };
    (stats, mean)
}

/// Measure areas in canvas coordinates, optionally using compare's reference crop and area resizer.
pub fn sample(
    image: &RgbImage,
    areas: &[&str],
    against: Option<&RgbImage>,
    k: usize,
    grid: Option<[usize; 2]>,
) -> Result<SampleReport, String> {
    if areas.is_empty() {
        return Err("sample requires at least one area".into());
    }
    if k > 8 {
        return Err("--clusters must be from 0 to 8".into());
    }
    if grid.is_some_and(|dims| dims.into_iter().any(|d| !(1..=32).contains(&d))) {
        return Err("--grid columns and rows must each be from 1 to 32".into());
    }
    let size = [image.width(), image.height()];
    if size.contains(&0) || against.is_some_and(|other| other.width() == 0 || other.height() == 0) {
        return Err("images must have nonzero dimensions".into());
    }
    let against = if let Some(other) = against {
        let crop = raster::reference_crop([other.width(), other.height()], size)?;
        Some(raster::working_rgb(other, crop, size))
    } else {
        None
    };
    let mut reports = Vec::with_capacity(areas.len());
    for &text in areas {
        let region = Region::parse(text, size).map_err(|e| format!("area {text:?}: {e}"))?;
        let (image, mean) = measure(&region, k, grid, |x, y| {
            image.get_pixel(x, y).0.map(f64::from)
        });
        let other = against.as_ref().map(|pixels| {
            measure(&region, k, grid, |x, y| {
                pixels[y as usize * size[0] as usize + x as usize]
            })
        });
        let delta_e = other
            .as_ref()
            .map(|(_, other_mean)| rounded(ciede2000(mean, *other_mean)));
        reports.push(AreaReport {
            area: text.into(),
            pixels: region.count,
            image,
            against: other.map(|(stats, _)| stats),
            delta_e,
        });
    }
    Ok(SampleReport { areas: reports })
}
