use crate::filter::gaussian;

// sRGB primaries scaled to the D65 white (0.95047, 1, 1.08883).
const SRGB_TO_XYZ: [[f64; 3]; 3] = [
    [0.4124564390896922, 0.357576077643909, 0.1804374832663989],
    [0.2126728514056225, 0.715152155287818, 0.0721749933065596],
    [0.0193338955823293, 0.119192025881303, 0.9503040785363677],
];
// CIE 1931 2-degree xyz2opp in cmatrix.m. The Z coefficient in row two is positive.
// https://github.com/wandell/SCIELAB-1996/blob/master/cmatrix.m
const XYZ_TO_OPP: [[f64; 3]; 3] = [
    [0.2787336, 0.7218031, -0.1065520],
    [-0.4487736, 0.2898056, 0.0771569],
    [0.0859513, -0.5899859, 0.5011089],
];
const OPP_TO_XYZ: [[f64; 3]; 3] = inverse(XYZ_TO_OPP);

const fn inverse([[a, b, c], [d, e, f], [g, h, i]]: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let det = a * (e * i - f * h) + b * (f * g - d * i) + c * (d * h - e * g);
    [
        [
            (e * i - f * h) / det,
            (c * h - b * i) / det,
            (b * f - c * e) / det,
        ],
        [
            (f * g - d * i) / det,
            (a * i - c * g) / det,
            (c * d - a * f) / det,
        ],
        [
            (d * h - e * g) / det,
            (b * g - a * h) / det,
            (a * e - b * d) / det,
        ],
    ]
}

fn transform(matrix: [[f64; 3]; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    matrix.map(|[a, b, c]| a * x + b * y + c * z)
}

pub(crate) fn linear_rgb_to_xyz(linear: [f64; 3]) -> [f64; 3] {
    transform(SRGB_TO_XYZ, linear)
}

pub(crate) fn srgb_to_xyz(rgb: [f64; 3]) -> [f64; 3] {
    let linear = rgb.map(|v| {
        let s = v / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    });
    linear_rgb_to_xyz(linear)
}

pub(crate) fn lab([x, y, z]: [f64; 3]) -> [f64; 3] {
    let [fx, fy, fz] = [x / 0.95047, y, z / 1.08883].map(|t| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            ((24389.0 / 27.0) * t + 16.0) / 116.0
        }
    });
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

pub(crate) fn lab_to_xyz([l, a, b]: [f64; 3]) -> [f64; 3] {
    let fy = (l + 16.0) / 116.0;
    let [x, y, z] = [fy + a / 500.0, fy, fy - b / 200.0].map(|t| {
        if t > 6.0 / 29.0 {
            t.powi(3)
        } else {
            (116.0 * t - 16.0) / (24389.0 / 27.0)
        }
    });
    [x * 0.95047, y, z * 1.08883]
}

pub(crate) fn xyz_to_srgb(xyz: [f64; 3]) -> [f64; 3] {
    const XYZ_TO_SRGB: [[f64; 3]; 3] = inverse(SRGB_TO_XYZ);
    transform(XYZ_TO_SRGB, xyz).map(|v| {
        255.0
            * if v <= 0.0031308 {
                12.92 * v
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            }
    })
}

pub(crate) fn plain_and_viewed(
    rgb: &[[f64; 3]],
    width: usize,
    sigma_per_degree: f64,
) -> (Vec<[f64; 3]>, Vec<[f64; 3]>) {
    // (weight, FWHM in degrees), from separableFilters.m and gauss.m.
    const FILTERS: [&[(f64, f64)]; 3] = [
        &[(1.00327, 0.05), (0.114416, 0.225), (-0.117686, 7.0)], // luminance
        &[(0.616725, 0.0685), (0.383275, 0.826)],                // red-green
        &[(0.567885, 0.092), (0.432115, 0.6451)],                // blue-yellow
    ];
    let mut plain = Vec::with_capacity(rgb.len());
    let mut planes = [(); 3].map(|_| Vec::with_capacity(rgb.len()));
    for &pixel in rgb {
        let xyz = srgb_to_xyz(pixel);
        plain.push(lab(xyz));
        for (plane, sample) in planes.iter_mut().zip(transform(XYZ_TO_OPP, xyz)) {
            plane.push(sample);
        }
    }
    for (plane, terms) in planes.iter_mut().zip(FILTERS) {
        let mut sum = vec![0.0; plane.len()];
        for &(weight, fwhm_deg) in terms {
            let filtered = gaussian(plane, width, fwhm_deg * sigma_per_degree);
            for (out, sample) in sum.iter_mut().zip(filtered) {
                *out += weight * sample;
            }
        }
        *plane = sum;
    }
    let viewed = (0..rgb.len())
        .map(|i| {
            lab(transform(
                OPP_TO_XYZ,
                [planes[0][i], planes[1][i], planes[2][i]],
            ))
        })
        .collect();
    (plain, viewed)
}

/// CIEDE2000 for two CIELAB triples with unit lightness, chroma and hue factors.
/// Sharma, Wu and Dalal (2005), equations 2–22.
pub fn ciede2000([l1, a1, b1]: [f64; 3], [l2, a2, b2]: [f64; 3]) -> f64 {
    let chroma_factor = |c: f64| {
        let power = (c / 25.0).powi(7);
        (power / (1.0 + power)).sqrt()
    };
    let g = 0.5 * (1.0 - chroma_factor((a1.hypot(b1) + a2.hypot(b2)) / 2.0));
    let (ap1, ap2) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (c1, c2) = (ap1.hypot(b1), ap2.hypot(b2));
    let hue = |a: f64, b: f64| {
        if a == 0.0 && b == 0.0 {
            0.0
        } else {
            b.atan2(a).to_degrees().rem_euclid(360.0)
        }
    };
    let (h1, h2) = (hue(ap1, b1), hue(ap2, b2));
    let span = h2 - h1;
    let (dh, h_bar) = if c1 * c2 == 0.0 {
        (0.0, h1 + h2)
    } else if span.abs() <= 180.0 {
        (span, (h1 + h2) / 2.0)
    } else {
        (
            span - 360.0 * span.signum(),
            ((h1 + h2 + 360.0) / 2.0).rem_euclid(360.0),
        )
    };
    let cos = |d: f64| d.to_radians().cos();
    let sin = |d: f64| d.to_radians().sin();
    let t =
        1.0 - 0.17 * cos(h_bar - 30.0) + 0.24 * cos(2.0 * h_bar) + 0.32 * cos(3.0 * h_bar + 6.0)
            - 0.20 * cos(4.0 * h_bar - 63.0);
    let l_bar = (l1 + l2) / 2.0;
    let c_bar = (c1 + c2) / 2.0;
    let l_sq = (l_bar - 50.0).powi(2);
    let sl = 1.0 + 0.015 * l_sq / (20.0 + l_sq).sqrt();
    let sc = 1.0 + 0.045 * c_bar;
    let sh = 1.0 + 0.015 * c_bar * t;
    let rt = -2.0 * chroma_factor(c_bar) * sin(60.0 * (-((h_bar - 275.0) / 25.0).powi(2)).exp());
    let dl = (l2 - l1) / sl;
    let dc = (c2 - c1) / sc;
    let dh = 2.0 * (c1 * c2).sqrt() * sin(dh / 2.0) / sh;
    (dl * dl + dc * dc + dh * dh + rt * dc * dh).sqrt()
}
