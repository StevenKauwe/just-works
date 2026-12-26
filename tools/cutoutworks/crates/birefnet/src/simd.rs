//! Loops written plainly, compiled for the processor they run on: each is built three times on x86-64 (for AVX-512,
//! for AVX2 and for any) and picked when it runs. Elsewhere the one build has the vector instructions already.
use crate::fp4;

macro_rules! for_this_processor {
    ($($(#[$doc:meta])* pub fn $name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)? = $plain:path;)*) => {$(
        $(#[$doc])*
        pub fn $name($($arg: $ty),*) $(-> $ret)? {
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512dq,avx2,fma")]
                fn best($($arg: $ty),*) $(-> $ret)? {
                    $plain($($arg),*)
                }
                #[target_feature(enable = "avx2,fma")]
                fn good($($arg: $ty),*) $(-> $ret)? {
                    $plain($($arg),*)
                }
                let avx2 = is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma");
                if avx2
                    && is_x86_feature_detected!("avx512f")
                    && is_x86_feature_detected!("avx512bw")
                    && is_x86_feature_detected!("avx512vl")
                    && is_x86_feature_detected!("avx512dq")
                {
                    // SAFETY: the processor has what `best` is built for.
                    return unsafe { best($($arg),*) };
                }
                if avx2 {
                    // SAFETY: the processor has what `good` is built for.
                    return unsafe { good($($arg),*) };
                }
            }
            $plain($($arg),*)
        }
    )*};
}

for_this_processor! {
    /// FP4 codes to whole numbers (see [`fp4::decode`]).
    pub fn decode(cells: &[u8], out: &mut [i8]) = fp4::decode_plain;
    /// The best multipliers for a row of FP4 weights at one scale, and the error left.
    pub fn multipliers(row: &[f32], scale: f32, chosen: &mut [u8]) -> f32 = fp4::multipliers_plain;
    /// Layer normalisation of one row in place: to mean 0 and variance 1 (`eps` added to it), then `· gain + bias`.
    pub fn layer_norm(row: &mut [f32], gain: &[f32], bias: &[f32], eps: f32) = layer_norm_plain;
    /// GELU of each number, by the error function, as PyTorch's default.
    pub fn gelu(row: &mut [f32]) = gelu_plain;
    /// The logistic function of each number.
    pub fn sigmoid(row: &mut [f32]) = sigmoid_plain;
    /// Softmax of `row` in place.
    pub fn softmax(row: &mut [f32]) = softmax_plain;
    /// Whole numbers from 0 to 127 for a row, and what gives it back: `(number - zero) · scale`.
    pub fn to_u7(row: &[f32], out: &mut [u8]) -> (f32, i32) = to_u7_plain;
    /// As [`to_u7`] with whole numbers from 0 to 16,383, by their upper and lower 7 bits. The scale is `least` or more.
    pub fn to_u14(row: &[f32], least: f32, high: &mut [u8], low: &mut [u8]) -> (f32, i32) = to_u14_plain;
    /// Whole numbers from -127 to 127 for a row, and the scale that gives it back.
    pub fn to_i8(row: &[f32], out: &mut [i8]) -> f32 = to_i8_plain;
    /// `out = (sums - shift) · scale`, number by number, then `+ bias`.
    pub fn rescale(sums: &[i32], shift: &[i32], zero: i32, scale: &[f32], by: f32, bias: &[f32], out: &mut [f32]) = rescale_plain;
    /// `y += x · by`, number by number.
    pub fn add_scaled(y: &mut [f32], x: &[f32], by: &[f32]) = add_scaled_plain;
    /// The sum of `x · y`.
    pub fn dot(x: &[f32], y: &[f32]) -> f32 = dot_plain;
    /// `y += a · x`.
    pub fn axpy(y: &mut [f32], a: f32, x: &[f32]) = axpy_plain;
    /// `y += x · w`, number by number.
    pub fn mul_add(y: &mut [f32], x: &[f32], w: &[f32]) = mul_add_plain;
}

/// Lanes of the running sums: as many as let AVX-512 keep two registers busy.
const LANES: usize = 32;

fn add(a: f32, b: f32) -> f32 {
    a + b
}

// Compared by hand: `f32::min`, `max` and `clamp` also settle what a NaN gives, which keeps WebAssembly's build from
// using its vector instructions.
#[inline(always)]
fn less(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

#[inline(always)]
fn more(a: f32, b: f32) -> f32 {
    if b > a { b } else { a }
}

/// `f` over a row in [`LANES`] lanes, each from `start`, then `join`ed.
#[inline(always)]
fn fold(
    row: &[f32],
    f: impl Fn(f32, f32) -> f32 + Copy,
    start: f32,
    join: fn(f32, f32) -> f32,
) -> f32 {
    let mut lanes = [start; LANES];
    let (chunks, rest) = row.as_chunks::<LANES>();
    for chunk in chunks {
        for (l, v) in lanes.iter_mut().zip(chunk) {
            *l = f(*l, *v);
        }
    }
    for (l, v) in lanes.iter_mut().zip(rest) {
        *l = f(*l, *v);
    }
    lanes.into_iter().reduce(join).unwrap_or(start)
}

#[inline(always)]
fn layer_norm_plain(row: &mut [f32], gain: &[f32], bias: &[f32], eps: f32) {
    let count = row.len() as f32;
    let mean = fold(row, |s, v| s + v, 0., add) / count;
    let variance = fold(row, move |s, v| s + (v - mean) * (v - mean), 0., add) / count;
    let by = 1. / (variance + eps).sqrt();
    for ((v, g), b) in row.iter_mut().zip(gain).zip(bias) {
        *v = (*v - mean) * by * g + b;
    }
}

/// e^x, to about 1e-7 of itself, for x from -87 to 88 (held to that range).
#[inline(always)]
fn exp(x: f32) -> f32 {
    const ROUND: f32 = 12_582_912.;
    let x = less(more(x, -87.), 88.);
    let t = x * std::f32::consts::LOG2_E + ROUND;
    let n = t - ROUND;
    let r = x - n * 0.693_359_4 + n * 2.121_944_4e-4;
    let p = 1.987_569_1e-4 * r + 1.398_199_9e-3;
    let p = ((((p * r + 8.333_452e-3) * r + 4.166_579_6e-2) * r + 0.166_666_65) * r + 0.5) * r * r;
    let power = f32::from_bits((t.to_bits().wrapping_sub(ROUND.to_bits()).wrapping_add(127)) << 23);
    (p + r + 1.) * power
}

#[inline(always)]
fn gelu_plain(row: &mut [f32]) {
    for v in row {
        // The error function by Abramowitz and Stegun's 7.1.26.
        let z = (std::f32::consts::FRAC_1_SQRT_2 * *v).abs();
        let t = 1. / (1. + 0.327_591_1 * z);
        let p = (((1.061_405_4 * t - 1.453_152) * t + 1.421_413_8) * t - 0.284_496_74) * t
            + 0.254_829_6;
        let erf = (1. - p * t * exp(-z * z)).copysign(*v);
        *v *= 0.5 * (1. + erf);
    }
}

#[inline(always)]
fn sigmoid_plain(row: &mut [f32]) {
    for v in row {
        *v = 1. / (1. + exp(-*v));
    }
}

#[inline(always)]
fn softmax_plain(row: &mut [f32]) {
    let top = fold(row, more, f32::NEG_INFINITY, more);
    for v in row.iter_mut() {
        *v = exp(*v - top);
    }
    let by = 1. / fold(row, |s, v| s + v, 0., add);
    for v in row {
        *v *= by;
    }
}

#[inline(always)]
fn to_u7_plain(row: &[f32], out: &mut [u8]) -> (f32, i32) {
    let (scale, zero) = spread(row, 127., f32::MIN_POSITIVE);
    let by = 1. / scale;
    for (o, v) in out.iter_mut().zip(row) {
        *o = less(v * by + zero + 0.5, 127.) as i32 as u8;
    }
    (scale, zero as i32)
}

#[inline(always)]
fn to_u14_plain(row: &[f32], least: f32, high: &mut [u8], low: &mut [u8]) -> (f32, i32) {
    let (scale, zero) = spread(row, 16_383., least);
    let by = 1. / scale;
    for ((h, l), v) in high.iter_mut().zip(low).zip(row) {
        let whole = less(v * by + zero + 0.5, 16_383.) as i32;
        *h = (whole >> 7) as u8;
        *l = (whole & 127) as u8;
    }
    (scale, zero as i32)
}

/// The scale, no smaller than `least`, that spreads a row and 0 over whole numbers from 0 to `top`, and 0's number.
#[inline(always)]
fn spread(row: &[f32], top: f32, least: f32) -> (f32, f32) {
    let bottom = fold(row, less, f32::INFINITY, less).min(0.);
    let most = fold(row, more, f32::NEG_INFINITY, more).max(0.);
    let scale = ((most - bottom) / top).max(least);
    (scale, (-bottom / scale).round())
}

#[inline(always)]
fn to_i8_plain(row: &[f32], out: &mut [i8]) -> f32 {
    let most = fold(row, |m, v| more(m, v.abs()), 0., more).max(f32::MIN_POSITIVE);
    let by = 127. / most;
    for (o, v) in out.iter_mut().zip(row) {
        // Up to 127.5 above zero, cut off, then moved back: rounds to the nearest.
        *o = ((v * by + 127.5) as i32 - 127) as i8;
    }
    most / 127.
}

#[inline(always)]
fn rescale_plain(
    sums: &[i32],
    shift: &[i32],
    zero: i32,
    scale: &[f32],
    by: f32,
    bias: &[f32],
    out: &mut [f32],
) {
    for ((((o, s), shift), scale), b) in out.iter_mut().zip(sums).zip(shift).zip(scale).zip(bias) {
        *o = (s - shift * zero) as f32 * (scale * by) + b;
    }
}

#[inline(always)]
fn add_scaled_plain(y: &mut [f32], x: &[f32], by: &[f32]) {
    for ((y, x), by) in y.iter_mut().zip(x).zip(by) {
        *y += x * by;
    }
}

#[inline(always)]
fn dot_plain(x: &[f32], y: &[f32]) -> f32 {
    let mut lanes = [0.; LANES];
    let ((x, x_rest), (y, y_rest)) = (x.as_chunks::<LANES>(), y.as_chunks::<LANES>());
    for (x, y) in x.iter().zip(y) {
        for ((l, x), y) in lanes.iter_mut().zip(x).zip(y) {
            *l += x * y;
        }
    }
    lanes.iter().sum::<f32>() + x_rest.iter().zip(y_rest).map(|(x, y)| x * y).sum::<f32>()
}

#[inline(always)]
fn axpy_plain(y: &mut [f32], a: f32, x: &[f32]) {
    for (y, x) in y.iter_mut().zip(x) {
        *y += a * x;
    }
}

#[inline(always)]
fn mul_add_plain(y: &mut [f32], x: &[f32], w: &[f32]) {
    for ((y, x), w) in y.iter_mut().zip(x).zip(w) {
        *y += x * w;
    }
}
