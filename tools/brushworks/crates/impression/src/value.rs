use crate::filter::gaussian;
use crate::raster::{area_resize, fit};

pub(crate) fn ssim(reference: &[f64], painting: &[f64], size: [u32; 2]) -> f64 {
    let small = fit(size, 64);
    let downsample = |plane: &[f64]| {
        area_resize(size, small, |x, y| [plane[(y * size[0] + x) as usize]])
            .into_iter()
            .map(|[v]| v)
            .collect::<Vec<_>>()
    };
    let a = downsample(reference);
    let b = downsample(painting);
    let [w, h] = small.map(|n| n as usize);
    let window = |v: &[f64]| gaussian(v, w, 1.5); // 11 x 11
    let mean_a = window(&a);
    let mean_b = window(&b);
    let moment =
        |x: &[f64], y: &[f64]| window(&x.iter().zip(y).map(|(x, y)| x * y).collect::<Vec<_>>());
    let aa = moment(&a, &a);
    let bb = moment(&b, &b);
    let ab = moment(&a, &b);
    // Wang et al. average the map of valid windows. Reflect a short axis to
    // fit the window when even its central samples are within 5 px of an edge.
    let mx = 5.min((w - 1) / 2);
    let my = 5.min((h - 1) / 2);
    let mut sum = 0.0;
    for y in my..h - my {
        for x in mx..w - mx {
            let i = y * w + x;
            let (u, v) = (mean_a[i], mean_b[i]);
            let (var_a, var_b, cov) = (aa[i] - u * u, bb[i] - v * v, ab[i] - u * v);
            // C1 = (0.01 * 100)^2, C2 = (0.03 * 100)^2 on L*.
            sum += ((2.0 * u * v + 1.0) * (2.0 * cov + 9.0))
                / ((u * u + v * v + 1.0) * (var_a + var_b + 9.0));
        }
    }
    (sum / ((w - 2 * mx) * (h - 2 * my)) as f64).clamp(0.0, 1.0)
}
