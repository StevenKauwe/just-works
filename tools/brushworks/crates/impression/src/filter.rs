//! Separable filters with the repeated edge pixel of S-CIELAB's pad4conv.m.

fn reflect(index: isize, length: usize) -> usize {
    let period = 2 * length;
    let i = index.rem_euclid(period as isize) as usize;
    i.min(period - 1 - i)
}

// Each pass writes the transpose, so both passes read contiguous scanlines.
fn gaussian_rows(input: &[f64], width: usize, weights: &[f64]) -> Vec<f64> {
    let height = input.len() / width;
    let radius = weights.len() - 1;
    let indices: Vec<_> = (0..width + 2 * radius)
        .map(|i| reflect(i as isize - radius as isize, width))
        .collect();
    let mut padded = vec![0.0; indices.len()];
    let mut output = vec![0.0; input.len()];
    for (y, row) in input.chunks_exact(width).enumerate() {
        for (v, &i) in padded.iter_mut().zip(&indices) {
            *v = row[i];
        }
        for (x, &centre) in row.iter().enumerate() {
            let mut change = 0.0;
            for (d, &weight) in weights.iter().enumerate().skip(1) {
                // Subtract the centre before summation to preserve a flat field exactly.
                change += weight
                    * ((padded[x + radius - d] - centre) + (padded[x + radius + d] - centre));
            }
            output[x * height + y] = centre + change;
        }
    }
    output
}

fn box_rows(input: &[f64], width: usize, diameter: usize) -> Vec<f64> {
    let height = input.len() / width;
    let radius = (diameter / 2) as isize;
    let period = 2 * width;
    let cycles = diameter / period;
    // Count complete mirror periods separately, even when the box spans many image widths.
    let first: Vec<_> = (0..diameter % period)
        .map(|i| reflect(i as isize - radius, width))
        .collect();
    let ends: Vec<_> = (0..width)
        .map(|x| {
            (
                reflect(x as isize - radius, width),
                reflect(x as isize + radius + 1, width),
            )
        })
        .collect();
    let mut output = vec![0.0; input.len()];
    for (y, row) in input.chunks_exact(width).enumerate() {
        let base = row[0];
        let mut sum: f64 = first.iter().map(|&i| row[i] - base).sum();
        if cycles != 0 {
            sum += (2 * cycles) as f64 * row.iter().map(|v| v - base).sum::<f64>();
        }
        for (x, &(leaving, entering)) in ends.iter().enumerate() {
            output[x * height + y] = base + sum / diameter as f64;
            sum += row[entering] - row[leaving];
        }
    }
    output
}

pub(crate) fn gaussian(input: &[f64], width: usize, sigma: f64) -> Vec<f64> {
    let height = input.len() / width;
    // This tool uses continuous FWHM and the specified half-pixel cutoff.
    // gauss.m counts sampled endpoints in its width, and separableFilters.m
    // resamples the kernels at low samples per degree.
    if sigma < 0.5 {
        return input.to_vec();
    }
    if sigma <= 12.0 {
        let radius = (3.0 * sigma).ceil() as usize;
        let mut weights: Vec<_> = (0..=radius)
            .map(|d| (-0.5 * (d as f64 / sigma).powi(2)).exp())
            .collect();
        let sum = weights[0] + 2.0 * weights[1..].iter().sum::<f64>();
        for weight in &mut weights {
            *weight /= sum;
        }
        return gaussian_rows(&gaussian_rows(input, width, &weights), height, &weights);
    }

    // Kovesi, Fast Almost-Gaussian Filtering, eqs. 3 and 5 with three boxes.
    // https://www.peterkovesi.com/papers/FastGaussianSmoothing.pdf
    let ideal = (4.0 * sigma * sigma + 1.0).sqrt();
    let lower = ((ideal.floor() as usize - 1) / 2) * 2 + 1;
    let w = lower as f64;
    let count_lower =
        ((12.0 * sigma * sigma - 3.0 * w * w - 12.0 * w - 9.0) / (-4.0 * w - 4.0)).round() as usize;
    let mut result = input.to_vec();
    for i in 0..3 {
        let diameter = if i < count_lower { lower } else { lower + 2 };
        result = box_rows(&box_rows(&result, width, diameter), height, diameter);
    }
    result
}
