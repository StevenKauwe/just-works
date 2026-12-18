// Time-major F32.
struct Params {
  t: u32, ch: u32, kernel: u32, stride: u32,
  pad: u32, dilation: u32, row0: u32, slope: u32,
}
@group(1) @binding(0) var<uniform> p: Params;
@group(0) @binding(0) var<storage, read> x: array<f32>;
@group(0) @binding(1) var<storage, read_write> y: array<f32>;
@group(0) @binding(2) var<storage, read> w: array<f32>;
@group(0) @binding(3) var<storage, read> b: array<f32>;

fn activate(v: f32, slope: u32) -> f32 {
  return select(v, v * bitcast<f32>(slope), v < 0.0);
}

// Params: t input steps, ch input channels, kernel taps, stride step, pad left padding, dilation tap spacing, row0 first output row, slope leaky ReLU bits.
@compute @workgroup_size(256)
fn conv_cols(@builtin(global_invocation_id) id: vec3<u32>) {
  let width = (p.ch * p.kernel + 31u) / 32u * 32u;
  let e = id.x;
  if (e >= width) { return; }
  let s = p.stride * (p.row0 + id.y) + e % p.kernel * p.dilation;
  var v = 0.0;
  if (e < p.ch * p.kernel && s >= p.pad && s - p.pad < p.t) {
    v = activate(x[(s - p.pad) * p.ch + e / p.kernel], p.slope);
  }
  y[id.y * width + e] = v;
}

// Stats consist of (count, mean, M2) triples then one (scale, shift) pair per channel.
// Params: t input steps, ch channels.
@compute @workgroup_size(256)
fn moments(@builtin(workgroup_id) g: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
  let start = g.x * 256u;
  let end = min(start + 256u, p.t);
  let n = f32(end - start);
  for (var c = lane; c < p.ch; c += 256u) {
    var sum = 0.0;
    for (var r = start; r < end; r++) { sum += x[r * p.ch + c]; }
    let mean = sum / n;
    var m2 = 0.0;
    for (var r = start; r < end; r++) {
      let d = x[r * p.ch + c] - mean;
      m2 += d * d;
    }
    let i = 3u * (g.x * p.ch + c);
    y[i] = n;
    y[i + 1u] = mean;
    y[i + 2u] = m2;
  }
}

// Params: t input steps, ch channels.
@compute @workgroup_size(256)
fn merge(@builtin(global_invocation_id) id: vec3<u32>) {
  let c = id.x;
  if (c >= p.ch) { return; }
  var n = 0.0;
  var mean = 0.0;
  var m2 = 0.0;
  let tail = 3u * ((p.t + 255u) / 256u) * p.ch;
  for (var i = 3u * c; i < tail; i += 3u * p.ch) {
    let count = y[i];
    let delta = y[i + 1u] - mean;
    let ratio = count / (n + count);
    m2 += y[i + 2u] + delta * delta * n * ratio;
    mean += delta * ratio;
    n += count;
  }
  let scale = (1.0 + x[c]) / sqrt(m2 / n + 1e-5);
  y[tail + 2u * c] = scale;
  y[tail + 2u * c + 1u] = x[p.ch + c] - mean * scale;
}

// Cody-Waite reduction and polynomial from kokoro::sin_sq.
fn sin_sq(v: f32) -> f32 {
  let q = round(v * 0.31830988618);
  let r = v - q * 3.140625 - q * 0.00096702576 - q * 6.277114e-7 - q * 1.2154201e-10;
  let z = r * r;
  let poly = ((2.608316e-6 * z - 0.0001981069) * z + 0.008333079) * z - 0.1666666;
  let s = r + r * (z * poly);
  return s * s;
}

const FLAT_WIDTH = 16776960u; // 65535 workgroups of 256 invocations

// Params: t input steps, ch channels, kernel Snake flag, stride leaky ReLU slope bits.
@compute @workgroup_size(256)
fn adain(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x + id.y * FLAT_WIDTH;
  if (i >= p.t * p.ch) { return; }
  let c = i % p.ch;
  let j = 3u * ((p.t + 255u) / 256u) * p.ch + 2u * c;
  let v = x[i] * w[j] + w[j + 1u];
  if (p.kernel == 1u) {
    y[i] = v + sin_sq(b[c] * v) / b[c];
  } else {
    y[i] = activate(v, p.stride);
  }
}

// Params: t input steps, ch output channels, kernel taps, stride step, pad crop per side.
@compute @workgroup_size(256)
fn transpose_gather(@builtin(global_invocation_id) id: vec3<u32>) {
  let idx = id.x + id.y * FLAT_WIDTH;
  let o = idx / p.ch;
  let c = idx % p.ch;
  if (o >= (p.t - 1u) * p.stride + p.kernel - 2u * p.pad) { return; }
  var v = w[c];
  for (var j = (o + p.pad) % p.stride; j < p.kernel && j <= o + p.pad; j += p.stride) {
    let i = (o + p.pad - j) / p.stride;
    if (i < p.t) { v += x[(i * p.kernel + j) * p.ch + c]; }
  }
  y[idx] = v;
}

// Params: t input steps, ch channels.
@compute @workgroup_size(256)
fn depthwise_up(@builtin(global_invocation_id) id: vec3<u32>) {
  let idx = id.x + id.y * FLAT_WIDTH;
  if (idx >= 2u * p.t * p.ch) { return; }
  let c = idx % p.ch;
  let o = idx / p.ch;
  let i = o / 2u * p.ch + c;
  var v = b[c];
  if (o % 2u == 0u) {
    v += x[i] * w[3u * c + 1u];
  } else {
    if (i + p.ch < p.t * p.ch) { v += x[i + p.ch] * w[3u * c]; }
    v += x[i] * w[3u * c + 2u];
  }
  y[idx] = v;
}

// Params: t input steps, ch channels.
@compute @workgroup_size(256)
fn upsample2(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x + id.y * FLAT_WIDTH;
  if (i < p.t * p.ch) {
    let j = i + i / p.ch * p.ch;
    y[j] = x[i];
    y[j + p.ch] = x[i];
  }
}

// Params: t rows, ch source width, kernel destination width, stride destination column.
@compute @workgroup_size(256)
fn put_columns(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x + id.y * FLAT_WIDTH;
  if (i < p.t * p.ch) { y[i / p.ch * p.kernel + p.stride + i % p.ch] = x[i]; }
}

// Params: t values, ch source offset, kernel destination offset, stride accumulate flag.
@compute @workgroup_size(256)
fn move_rows(@builtin(global_invocation_id) id: vec3<u32>) {
  let idx = id.x + id.y * FLAT_WIDTH;
  if (idx >= p.t) { return; }
  let j = p.kernel + idx;
  var v = x[p.ch + idx];
  if (p.stride != 0u) { v += y[j]; }
  y[j] = v;
}

@group(0) @binding(0) var<storage, read_write> inplace: array<f32>;
// Params: t values, ch negative slope bits.
@compute @workgroup_size(256)
fn leaky(@builtin(global_invocation_id) id: vec3<u32>) {
  let idx = id.x + id.y * FLAT_WIDTH;
  if (idx < p.t) { inplace[idx] = activate(inplace[idx], p.ch); }
}

// Params: t values, ch coefficient bits for y, kernel coefficient bits for x.
@compute @workgroup_size(256)
fn axpby(@builtin(global_invocation_id) id: vec3<u32>) {
  let idx = id.x + id.y * FLAT_WIDTH;
  if (idx < p.t) { y[idx] = bitcast<f32>(p.ch) * y[idx] + bitcast<f32>(p.kernel) * x[idx]; }
}

// w holds the 20-element window, cosine and sine tables, in order.
// Params: t spectral frames.
@compute @workgroup_size(256)
fn istft(@builtin(global_invocation_id) id: vec3<u32>) {
  let idx = id.x + id.y * FLAT_WIDTH;
  if (idx >= 5u * (p.t - 1u)) { return; }
  let sample = idx + 10u;
  var sum = 0.0;
  var env = 0.0;
  for (var f = max(sample / 5u, 3u) - 3u; f <= sample / 5u && f < p.t; f++) {
    let k = sample - f * 5u;
    // Add DC and Nyquist first, then the conjugate pairs in CPU order.
    let base = f * 22u;
    let dc = exp(x[base]) * cos(sin(x[base + 11u]));
    let nyquist = exp(x[base + 10u]) * cos(sin(x[base + 21u]));
    var v = dc + select(-nyquist, nyquist, k % 2u == 0u);
    for (var bin = 1u; bin < 10u; bin++) {
      let j = base + bin;
      let mag = exp(x[j]);
      let phase = sin(x[j + 11u]);
      let re = mag * cos(phase);
      let im = mag * sin(phase);
      let i = bin * k % 20u;
      v += 2.0 * (re * w[20u + i] - im * w[40u + i]);
    }
    sum += v / 20.0 * w[k];
    env += w[k] * w[k];
  }
  y[idx] = select(sum, sum / env, env > 1e-11);
}
