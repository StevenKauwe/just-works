// Attention on 8×8 cooperative matrices with f16 operands and f32 sums, for heads of 64 numbers without relative
// positions: the portable kernel's (attention.wgsl, `flash`) results without its f32 products. `pack` lays each head's
// queries, keys and values out as 8×8 f16 matrices; then one subgroup of 32 threads takes 8 queries of one head, which
// stay in registers, and walks the keys 32 at a time with an online softmax. The sums stay in matrices, and go through
// shared memory only when a query meets a new largest score and what it has summed must shrink.

enable f16;
enable wgpu_cooperative_matrix;

struct Params {
  t: u32,
  ch: u32,
  head_dim: u32,
  scale: f32,
  stride: u32,
  v_stride: u32,
  v_offset: u32,
  relative: u32,
}

@group(1) @binding(0) var<uniform> p: Params;

alias AM = coop_mat8x8<f16, A>;
alias BM = coop_mat8x8<f16, B>;
alias CM = coop_mat8x8<f32, C>;

@group(0) @binding(0) var<storage, read> qk: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> v: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> packed: array<f16>;

// Rows of a head in `packed`, a multiple of 32.
fn room() -> u32 { return (p.t + 31u) / 32u * 32u; }

// Where matrix `block` (8 rows by 8 columns of the head's 64) of queries (part 0), keys (1) or values (2) is.
fn at(part: u32, head: u32, rows: u32, block: u32) -> u32 {
  return ((part * p.ch / 64u + head) * room() / 8u + rows) * 512u + block * 64u;
}

// Four numbers of a row a thread: queries times the scale, keys turned over, zeros past t.
@compute @workgroup_size(256)
fn pack(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) lid: u32) {
  let i = lid % 16u;
  let row = wg.x * 16u + lid / 16u;
  let head = wg.y;
  if (row >= room()) { return; }
  var x = array<vec4<f32>, 3>(vec4(0.0), vec4(0.0), vec4(0.0));
  if (row < p.t) {
    x[0] = qk[(row * p.stride + head * 64u) / 4u + i] * p.scale;
    x[1] = qk[(row * p.stride + p.ch + head * 64u) / 4u + i];
    x[2] = v[(row * p.v_stride + p.v_offset + head * 64u) / 4u + i];
  }
  let r = row % 8u;
  let c = i % 2u * 4u;
  let q = at(0u, head, row / 8u, i / 2u) + 8u * r + c;
  let k = at(1u, head, row / 8u, i / 2u) + 8u * c + r;
  let w = at(2u, head, row / 8u, i / 2u) + 8u * r + c;
  for (var j = 0u; j < 4u; j++) {
    packed[q + j] = f16(x[0][j]);
    packed[k + 8u * j] = f16(x[1][j]);
    packed[w + j] = f16(x[2][j]);
  }
}

@group(0) @binding(0) var<storage, read> m: array<f16>;
@group(0) @binding(1) var<storage, read_write> out: array<f32>;

const Q: u32 = 8u;
const K: u32 = 32u;
// Scores, then weights, as [query][key]; and half of the sums at a time as [query][column].
var<workgroup> s: array<f32, 256>;
var<workgroup> e: array<f16, 256>;
var<workgroup> half: array<f32, 256>;
var<workgroup> grew: u32;

@compute @workgroup_size(32)
fn flash(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
  let q0 = wg.x * Q;
  let head = wg.y;
  var o00: CM; var o01: CM; var o02: CM; var o03: CM; var o04: CM; var o05: CM; var o06: CM; var o07: CM;
  let a00 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u, 0u)], 8u);
  let a01 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u, 1u)], 8u);
  let a02 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u, 2u)], 8u);
  let a03 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u, 3u)], 8u);
  let a04 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u, 4u)], 8u);
  let a05 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u, 5u)], 8u);
  let a06 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u, 6u)], 8u);
  let a07 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u, 7u)], 8u);
  var most: array<vec4<f32>, 2>;
  var sum: array<vec4<f32>, 2>;
  var shrink: array<vec4<f32>, 2>;
  for (var i = 0u; i < Q / 4u; i++) { most[i] = vec4(-3.0e38); sum[i] = vec4(0.0); }
  for (var k0 = 0u; k0 < p.t; k0 += K) {
    {
      var s00: CM; var s01: CM; var s02: CM; var s03: CM;
      {
        let b0 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 0u, 0u)], 8u);
        s00 = coopMultiplyAdd(a00, b0, s00);
        let b1 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 1u, 0u)], 8u);
        s01 = coopMultiplyAdd(a00, b1, s01);
        let b2 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 2u, 0u)], 8u);
        s02 = coopMultiplyAdd(a00, b2, s02);
        let b3 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 3u, 0u)], 8u);
        s03 = coopMultiplyAdd(a00, b3, s03);
      }
      {
        let b0 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 0u, 1u)], 8u);
        s00 = coopMultiplyAdd(a01, b0, s00);
        let b1 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 1u, 1u)], 8u);
        s01 = coopMultiplyAdd(a01, b1, s01);
        let b2 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 2u, 1u)], 8u);
        s02 = coopMultiplyAdd(a01, b2, s02);
        let b3 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 3u, 1u)], 8u);
        s03 = coopMultiplyAdd(a01, b3, s03);
      }
      {
        let b0 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 0u, 2u)], 8u);
        s00 = coopMultiplyAdd(a02, b0, s00);
        let b1 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 1u, 2u)], 8u);
        s01 = coopMultiplyAdd(a02, b1, s01);
        let b2 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 2u, 2u)], 8u);
        s02 = coopMultiplyAdd(a02, b2, s02);
        let b3 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 3u, 2u)], 8u);
        s03 = coopMultiplyAdd(a02, b3, s03);
      }
      {
        let b0 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 0u, 3u)], 8u);
        s00 = coopMultiplyAdd(a03, b0, s00);
        let b1 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 1u, 3u)], 8u);
        s01 = coopMultiplyAdd(a03, b1, s01);
        let b2 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 2u, 3u)], 8u);
        s02 = coopMultiplyAdd(a03, b2, s02);
        let b3 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 3u, 3u)], 8u);
        s03 = coopMultiplyAdd(a03, b3, s03);
      }
      {
        let b0 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 0u, 4u)], 8u);
        s00 = coopMultiplyAdd(a04, b0, s00);
        let b1 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 1u, 4u)], 8u);
        s01 = coopMultiplyAdd(a04, b1, s01);
        let b2 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 2u, 4u)], 8u);
        s02 = coopMultiplyAdd(a04, b2, s02);
        let b3 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 3u, 4u)], 8u);
        s03 = coopMultiplyAdd(a04, b3, s03);
      }
      {
        let b0 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 0u, 5u)], 8u);
        s00 = coopMultiplyAdd(a05, b0, s00);
        let b1 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 1u, 5u)], 8u);
        s01 = coopMultiplyAdd(a05, b1, s01);
        let b2 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 2u, 5u)], 8u);
        s02 = coopMultiplyAdd(a05, b2, s02);
        let b3 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 3u, 5u)], 8u);
        s03 = coopMultiplyAdd(a05, b3, s03);
      }
      {
        let b0 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 0u, 6u)], 8u);
        s00 = coopMultiplyAdd(a06, b0, s00);
        let b1 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 1u, 6u)], 8u);
        s01 = coopMultiplyAdd(a06, b1, s01);
        let b2 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 2u, 6u)], 8u);
        s02 = coopMultiplyAdd(a06, b2, s02);
        let b3 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 3u, 6u)], 8u);
        s03 = coopMultiplyAdd(a06, b3, s03);
      }
      {
        let b0 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 0u, 7u)], 8u);
        s00 = coopMultiplyAdd(a07, b0, s00);
        let b1 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 1u, 7u)], 8u);
        s01 = coopMultiplyAdd(a07, b1, s01);
        let b2 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 2u, 7u)], 8u);
        s02 = coopMultiplyAdd(a07, b2, s02);
        let b3 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 3u, 7u)], 8u);
        s03 = coopMultiplyAdd(a07, b3, s03);
      }
      coopStoreT(s00, &s[0u], K);
      coopStoreT(s01, &s[8u], K);
      coopStoreT(s02, &s[16u], K);
      coopStoreT(s03, &s[24u], K);
    }
    workgroupBarrier();
    let real = k0 + lane < p.t;
    var more = false;
    for (var i = 0u; i < Q / 4u; i++) {
      let at = 4u * i * K + lane;
      let x = select(vec4(-3.0e38), vec4(s[at], s[at + K], s[at + 2u * K], s[at + 3u * K]), real);
      let top = max(most[i], subgroupMax(x));
      let by = exp(most[i] - top);
      let w = exp(x - top);
      more = more || any(top > most[i]);
      most[i] = top;
      shrink[i] = by;
      sum[i] = sum[i] * by + subgroupAdd(w);
      e[at] = f16(w.x);
      e[at + K] = f16(w.y);
      e[at + 2u * K] = f16(w.z);
      e[at + 3u * K] = f16(w.w);
    }
    // Every thread has the same `more`: it comes of sums over the subgroup.
    if (lane == 0u) { grew = u32(more && k0 > 0u); }
    if (workgroupUniformLoad(&grew) == 1u) {
      coopStoreT(o00, &half[0u], 32u);
      coopStoreT(o01, &half[8u], 32u);
      coopStoreT(o02, &half[16u], 32u);
      coopStoreT(o03, &half[24u], 32u);
      workgroupBarrier();
      for (var i = 0u; i < Q; i++) { half[i * 32u + lane] *= shrink[i / 4u][i % 4u]; }
      workgroupBarrier();
      o00 = coopLoadT<CM>(&half[0u], 32u);
      o01 = coopLoadT<CM>(&half[8u], 32u);
      o02 = coopLoadT<CM>(&half[16u], 32u);
      o03 = coopLoadT<CM>(&half[24u], 32u);
      workgroupBarrier();
      coopStoreT(o04, &half[0u], 32u);
      coopStoreT(o05, &half[8u], 32u);
      coopStoreT(o06, &half[16u], 32u);
      coopStoreT(o07, &half[24u], 32u);
      workgroupBarrier();
      for (var i = 0u; i < Q; i++) { half[i * 32u + lane] *= shrink[i / 4u][i % 4u]; }
      workgroupBarrier();
      o04 = coopLoadT<CM>(&half[0u], 32u);
      o05 = coopLoadT<CM>(&half[8u], 32u);
      o06 = coopLoadT<CM>(&half[16u], 32u);
      o07 = coopLoadT<CM>(&half[24u], 32u);
      workgroupBarrier();
    }
    {
      let e0 = coopLoadT<AM>(&e[0u], K);
      let v0 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 0u)], 8u);
      o00 = coopMultiplyAdd(e0, v0, o00);
      let v1 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 1u)], 8u);
      o01 = coopMultiplyAdd(e0, v1, o01);
      let v2 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 2u)], 8u);
      o02 = coopMultiplyAdd(e0, v2, o02);
      let v3 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 3u)], 8u);
      o03 = coopMultiplyAdd(e0, v3, o03);
      let v4 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 4u)], 8u);
      o04 = coopMultiplyAdd(e0, v4, o04);
      let v5 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 5u)], 8u);
      o05 = coopMultiplyAdd(e0, v5, o05);
      let v6 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 6u)], 8u);
      o06 = coopMultiplyAdd(e0, v6, o06);
      let v7 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 7u)], 8u);
      o07 = coopMultiplyAdd(e0, v7, o07);
    }
    {
      let e0 = coopLoadT<AM>(&e[8u], K);
      let v0 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 0u)], 8u);
      o00 = coopMultiplyAdd(e0, v0, o00);
      let v1 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 1u)], 8u);
      o01 = coopMultiplyAdd(e0, v1, o01);
      let v2 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 2u)], 8u);
      o02 = coopMultiplyAdd(e0, v2, o02);
      let v3 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 3u)], 8u);
      o03 = coopMultiplyAdd(e0, v3, o03);
      let v4 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 4u)], 8u);
      o04 = coopMultiplyAdd(e0, v4, o04);
      let v5 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 5u)], 8u);
      o05 = coopMultiplyAdd(e0, v5, o05);
      let v6 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 6u)], 8u);
      o06 = coopMultiplyAdd(e0, v6, o06);
      let v7 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 7u)], 8u);
      o07 = coopMultiplyAdd(e0, v7, o07);
    }
    {
      let e0 = coopLoadT<AM>(&e[16u], K);
      let v0 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 0u)], 8u);
      o00 = coopMultiplyAdd(e0, v0, o00);
      let v1 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 1u)], 8u);
      o01 = coopMultiplyAdd(e0, v1, o01);
      let v2 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 2u)], 8u);
      o02 = coopMultiplyAdd(e0, v2, o02);
      let v3 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 3u)], 8u);
      o03 = coopMultiplyAdd(e0, v3, o03);
      let v4 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 4u)], 8u);
      o04 = coopMultiplyAdd(e0, v4, o04);
      let v5 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 5u)], 8u);
      o05 = coopMultiplyAdd(e0, v5, o05);
      let v6 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 6u)], 8u);
      o06 = coopMultiplyAdd(e0, v6, o06);
      let v7 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 7u)], 8u);
      o07 = coopMultiplyAdd(e0, v7, o07);
    }
    {
      let e0 = coopLoadT<AM>(&e[24u], K);
      let v0 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 0u)], 8u);
      o00 = coopMultiplyAdd(e0, v0, o00);
      let v1 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 1u)], 8u);
      o01 = coopMultiplyAdd(e0, v1, o01);
      let v2 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 2u)], 8u);
      o02 = coopMultiplyAdd(e0, v2, o02);
      let v3 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 3u)], 8u);
      o03 = coopMultiplyAdd(e0, v3, o03);
      let v4 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 4u)], 8u);
      o04 = coopMultiplyAdd(e0, v4, o04);
      let v5 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 5u)], 8u);
      o05 = coopMultiplyAdd(e0, v5, o05);
      let v6 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 6u)], 8u);
      o06 = coopMultiplyAdd(e0, v6, o06);
      let v7 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 7u)], 8u);
      o07 = coopMultiplyAdd(e0, v7, o07);
    }
    workgroupBarrier();
  }
  coopStoreT(o00, &half[0u], 32u);
  coopStoreT(o01, &half[8u], 32u);
  coopStoreT(o02, &half[16u], 32u);
  coopStoreT(o03, &half[24u], 32u);
  workgroupBarrier();
  for (var i = 0u; i < Q; i++) {
    if (q0 + i < p.t) {
      out[(q0 + i) * p.ch + head * 64u + 0u + lane] = half[i * 32u + lane] / sum[i / 4u][i % 4u];
    }
  }
  workgroupBarrier();
  coopStoreT(o04, &half[0u], 32u);
  coopStoreT(o05, &half[8u], 32u);
  coopStoreT(o06, &half[16u], 32u);
  coopStoreT(o07, &half[24u], 32u);
  workgroupBarrier();
  for (var i = 0u; i < Q; i++) {
    if (q0 + i < p.t) {
      out[(q0 + i) * p.ch + head * 64u + 32u + lane] = half[i * 32u + lane] / sum[i / 4u][i % 4u];
    }
  }
  workgroupBarrier();
}
