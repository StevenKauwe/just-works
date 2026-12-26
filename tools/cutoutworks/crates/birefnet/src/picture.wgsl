// Layers over pictures: a pixel's numbers lie side by side, rows top to bottom, as on the CPU (picture.rs). Each kernel
// but the two over whole pixels works out one number of the result an invocation.

struct Params { a: u32, b: u32, c: u32, d: u32, e: u32, f: u32, g: u32, h: u32 }
@group(1) @binding(0) var<uniform> p: Params;

@group(0) @binding(0) var<storage, read> x: array<f32>;
@group(0) @binding(1) var<storage, read> y: array<f32>;
@group(0) @binding(2) var<storage, read> z: array<f32>;
@group(0) @binding(1) var<storage, read_write> out1: array<f32>;
@group(0) @binding(2) var<storage, read_write> out2: array<f32>;
@group(0) @binding(3) var<storage, read_write> out3: array<f32>;

// Groups of a row of a dispatch: a side of one can't pass 65,535 (gpu.rs, `spread`).
const ACROSS: u32 = 32768u;

fn place(group: vec3<u32>, local: u32, size: u32) -> u32 {
  return (group.y * ACROSS + group.x) * size + local;
}

fn sigmoid(v: f32) -> f32 {
  return 1.0 / (1.0 + exp(-v));
}

// As gemm.wgsl's.
fn gelu(v: f32) -> f32 {
  let s = abs(0.70710678 * v);
  let t = 1.0 / (1.0 + 0.3275911 * s);
  let e = 1.0 - (((((1.0614054 * t - 1.4531520) * t) + 1.4214137) * t - 0.28449674) * t + 0.25482959) * t * exp(-s * s);
  return 0.5 * v * (1.0 + sign(v) * e);
}

// Numbers b.. of x to c.. of the result, a of them.
@compute @workgroup_size(256)
fn copy(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 256u);
  if (i < p.a) { out1[p.c + i] = x[p.b + i]; }
}

// The b numbers of each of x's pixels to places d.. of the c of the result's. a numbers in all.
@compute @workgroup_size(256)
fn put(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 256u);
  if (i < p.a) { out1[i / p.b * p.c + p.d + i % p.b] = x[i]; }
}

fn mirror(at: i32, size: u32) -> u32 {
  let last = i32(size) - 1;
  if (at < 0) { return u32(-at); }
  if (at > last) { return u32(2 * last - at); }
  return u32(at);
}

// The picture x, a × b pixels of 3 colours, in squares of c pixels that reach d over. e numbers in all.
@compute @workgroup_size(256)
fn patches(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 256u);
  if (i >= p.e) { return; }
  let whole = p.c + 2u * p.d;
  let square = i / (3u * whole * whole);
  let j = i % (3u * whole * whole);
  let across = p.b / p.c;
  let cell = j % (whole * whole);
  let row = mirror(i32(square / across * p.c + cell / whole) - i32(p.d), p.a);
  let column = mirror(i32(square % across * p.c + cell % whole) - i32(p.d), p.b);
  out1[i] = x[(row * p.b + column) * 3u + j / (whole * whole)];
}

// What a kernel of d × d pixels, e apart, sees of x (a × b pixels of c numbers), from row g: f numbers a pixel, by place
// in the kernel and then by channel, zeros outside of the picture and after the last. h numbers in all.
@compute @workgroup_size(256)
fn around(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 256u);
  if (i >= p.h) { return; }
  let j = i % p.f;
  let cell = j / p.c;
  let pixel = i / p.f;
  let back = i32(p.d / 2u * p.e);
  let row = i32(p.g + pixel / p.b + cell / p.d * p.e) - back;
  let column = i32(pixel % p.b + cell % p.d * p.e) - back;
  var v = 0.0;
  if (cell < p.d * p.d && row >= 0 && row < i32(p.a) && column >= 0 && column < i32(p.b)) {
    v = x[(u32(row) * p.b + u32(column)) * p.c + j % p.c];
  }
  out1[i] = v;
}

// Each channel by its own kernel of d × d pixels, e apart: x is a × b pixels of c numbers, y the weights by place and then
// by channel, z what is added. From row g; h numbers in all.
@compute @workgroup_size(256)
fn depthwise(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 256u);
  if (i >= p.h) { return; }
  let channel = i % p.c;
  let pixel = i / p.c;
  let back = i32(p.d / 2u * p.e);
  let top = i32(p.g + pixel / p.b) - back;
  let left = i32(pixel % p.b) - back;
  var sum = z[channel];
  for (var v = 0u; v < p.d; v++) {
    let row = top + i32(v * p.e);
    if (row < 0 || row >= i32(p.a)) { continue; }
    for (var u = 0u; u < p.d; u++) {
      let column = left + i32(u * p.e);
      if (column < 0 || column >= i32(p.b)) { continue; }
      sum += y[(v * p.d + u) * p.c + channel] * x[(u32(row) * p.b + u32(column)) * p.c + channel];
    }
  }
  out3[i] = sum;
}

struct Between { first: u32, second: u32, along: f32 }

fn between(at: u32, size: u32, wide: u32) -> Between {
  if (size < 2u) { return Between(0u, min(1u, wide - 1u), 0.0); }
  let spot = f32(at) * (f32(wide - 1u) / f32(size - 1u));
  let first = min(u32(spot), wide - 1u);
  return Between(first, min(first + 1u, wide - 1u), spot - f32(first));
}

// x, a × b pixels of c numbers, stretched to d × e, from row g; h numbers in all.
@compute @workgroup_size(256)
fn resize(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 256u);
  if (i >= p.h) { return; }
  let channel = i % p.c;
  let pixel = i / p.c;
  let down = between(p.g + pixel / p.e, p.d, p.a);
  let along = between(pixel % p.e, p.e, p.b);
  let above = mix(
    x[(down.first * p.b + along.first) * p.c + channel],
    x[(down.first * p.b + along.second) * p.c + channel],
    along.along);
  let below = mix(
    x[(down.second * p.b + along.first) * p.c + channel],
    x[(down.second * p.b + along.second) * p.c + channel],
    along.along);
  out1[i] = mix(above, below, down.along);
}

// Layer normalisation of a pixels of b numbers, c (as a float) added to the variance, then GELU if d is 1.
@compute @workgroup_size(64)
fn norm(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 64u);
  if (i >= p.a) { return; }
  let at = i * p.b;
  var mean = 0.0;
  for (var j = 0u; j < p.b; j++) { mean += x[at + j]; }
  mean /= f32(p.b);
  var spread = 0.0;
  for (var j = 0u; j < p.b; j++) {
    let off = x[at + j] - mean;
    spread += off * off;
  }
  let by = inverseSqrt(spread / f32(p.b) + bitcast<f32>(p.c));
  for (var j = 0u; j < p.b; j++) {
    let v = (x[at + j] - mean) * by * y[j] + z[j];
    out3[at + j] = select(v, gelu(v), p.d == 1u);
  }
}

@compute @workgroup_size(256)
fn bend(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 256u);
  if (i < p.a) { out1[i] = gelu(x[i]); }
}

// x + y, x · y, x let through by the gate y, or x lifted by it: b is 0 to 3. a numbers.
@compute @workgroup_size(256)
fn pair(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 256u);
  if (i >= p.a) { return; }
  switch p.b {
    case 0u: { out2[i] = x[i] + y[i]; }
    case 1u: { out2[i] = x[i] * y[i]; }
    case 2u: { out2[i] = x[i] * sigmoid(y[i]); }
    default: { out2[i] = x[i] * (1.0 + sigmoid(y[i])); }
  }
}

// A tenth of x, and of z's two halves of each pixel (b numbers each) what the gate y lets through. a numbers.
@compute @workgroup_size(256)
fn fuse(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 256u);
  if (i >= p.a) { return; }
  let at = i / p.b * 2u * p.b + i % p.b;
  out3[i] = mix(z[at + p.b], z[at], sigmoid(y[i])) + 0.1 * x[i];
}

// The average of a pixels of b numbers.
@compute @workgroup_size(64)
fn average(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let j = place(group, local, 64u);
  if (j >= p.b) { return; }
  var sum = 0.0;
  for (var i = 0u; i < p.a; i++) { sum += x[i * p.b + j]; }
  out1[j] = sum / f32(p.a);
}

const WINDOW: u32 = 16u;
const HEAD: u32 = 16u;

fn four(at: u32) -> vec4<f32> { return vec4(y[at], y[at + 1u], y[at + 2u], y[at + 3u]); }

// Attention of the pixels x (b across, c numbers) to those of y (2c numbers: keys, then values) in their square of 16 × 16,
// in heads of 16 numbers. An invocation is a pixel's head; a of them.
@compute @workgroup_size(64)
fn attend(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 64u);
  if (i >= p.a) { return; }
  let heads = p.c / HEAD;
  let head = i % heads * HEAD;
  let pixel = i / heads;
  let top = pixel / p.b / WINDOW * WINDOW;
  let left = pixel % p.b / WINDOW * WINDOW;
  let start = pixel * p.c + head;
  var query: array<vec4<f32>, 4>;
  for (var j = 0u; j < 4u; j++) {
    let at = start + 4u * j;
    query[j] = vec4(x[at], x[at + 1u], x[at + 2u], x[at + 3u]) * 0.25;
  }
  // Softmax as it goes: all is divided by e to the largest score so far.
  var most = -3.0e38;
  var total = 0.0;
  var sum: array<vec4<f32>, 4>;
  for (var j = 0u; j < WINDOW * WINDOW; j++) {
    let at = ((top + j / WINDOW) * p.b + left + j % WINDOW) * 2u * p.c + head;
    let score = dot(query[0], four(at)) + dot(query[1], four(at + 4u)) + dot(query[2], four(at + 8u))
      + dot(query[3], four(at + 12u));
    if (score > most) {
      let by = exp(max(most - score, -80.0));
      total *= by;
      for (var k = 0u; k < 4u; k++) { sum[k] *= by; }
      most = score;
    }
    let weight = exp(score - most);
    total += weight;
    for (var k = 0u; k < 4u; k++) { sum[k] += weight * four(at + p.c + 4u * k); }
  }
  for (var j = 0u; j < HEAD; j++) { out2[start + j] = sum[j / 4u][j % 4u] / total; }
}

// Turns the queries and keys of a tokens after the first b (rows of c numbers, d of them queries and keys in heads of
// 2e) by the angles in x: for each token e cosines, then e sines. Number i of a head turns with number i + e.
@compute @workgroup_size(256)
fn turn(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
  let i = place(group, local, 256u);
  let pairs = p.d / 2u;
  let token = i / pairs;
  if (token >= p.a) { return; }
  let pair = i % pairs;
  let j = pair % p.e;
  let first = (token + p.b) * p.c + pair / p.e * 2u * p.e + j;
  let cosine = x[token * 2u * p.e + j];
  let sine = x[token * 2u * p.e + p.e + j];
  let u = out1[first];
  let v = out1[first + p.e];
  out1[first] = u * cosine - v * sine;
  out1[first + p.e] = v * cosine + u * sine;
}
