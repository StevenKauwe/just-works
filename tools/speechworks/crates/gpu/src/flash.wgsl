// Attention on 8×8 cooperative matrices with f16 operands and f32 sums, for heads of 64 numbers without relative
// positions: the portable kernel's (attention.wgsl, `flash`) results without its f32 products. `pack` lays each head's
// queries, keys and values out as 8×8 f16 matrices; then one subgroup of 32 threads takes 32 queries of one head and walks
// the keys 32 at a time with an online softmax. The sums stay in matrices, and go through shared memory only when a
// query meets a new largest score and what it has summed must shrink.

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

const Q: u32 = 32u;
const K: u32 = 32u;
// Scores, then weights, as [query][key]; and half of the sums at a time as [query][column].
var<workgroup> s: array<f32, 1024>;
var<workgroup> e: array<f16, 1024>;
var<workgroup> half: array<f32, 1024>;
var<workgroup> grew: u32;

@compute @workgroup_size(32)
fn flash(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
  let q0 = wg.x * Q;
  let head = wg.y;
  var o00: CM; var o01: CM; var o02: CM; var o03: CM; var o04: CM; var o05: CM; var o06: CM; var o07: CM;
  var o10: CM; var o11: CM; var o12: CM; var o13: CM; var o14: CM; var o15: CM; var o16: CM; var o17: CM;
  var o20: CM; var o21: CM; var o22: CM; var o23: CM; var o24: CM; var o25: CM; var o26: CM; var o27: CM;
  var o30: CM; var o31: CM; var o32: CM; var o33: CM; var o34: CM; var o35: CM; var o36: CM; var o37: CM;
  var most: array<vec4<f32>, 8>;
  var sum: array<vec4<f32>, 8>;
  var shrink: array<vec4<f32>, 8>;
  for (var i = 0u; i < Q / 4u; i++) { most[i] = vec4(-3.0e38); sum[i] = vec4(0.0); }
  for (var k0 = 0u; k0 < p.t; k0 += K) {
    {
      var s00: CM; var s01: CM; var s02: CM; var s03: CM;
      var s10: CM; var s11: CM; var s12: CM; var s13: CM;
      var s20: CM; var s21: CM; var s22: CM; var s23: CM;
      var s30: CM; var s31: CM; var s32: CM; var s33: CM;
      for (var d = 0u; d < 8u; d++) {
        let a0 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u + 0u, d)], 8u);
        let a1 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u + 1u, d)], 8u);
        let a2 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u + 2u, d)], 8u);
        let a3 = coopLoadT<AM>(&m[at(0u, head, q0 / 8u + 3u, d)], 8u);
        let b0 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 0u, d)], 8u);
        s00 = coopMultiplyAdd(a0, b0, s00);
        s10 = coopMultiplyAdd(a1, b0, s10);
        s20 = coopMultiplyAdd(a2, b0, s20);
        s30 = coopMultiplyAdd(a3, b0, s30);
        let b1 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 1u, d)], 8u);
        s01 = coopMultiplyAdd(a0, b1, s01);
        s11 = coopMultiplyAdd(a1, b1, s11);
        s21 = coopMultiplyAdd(a2, b1, s21);
        s31 = coopMultiplyAdd(a3, b1, s31);
        let b2 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 2u, d)], 8u);
        s02 = coopMultiplyAdd(a0, b2, s02);
        s12 = coopMultiplyAdd(a1, b2, s12);
        s22 = coopMultiplyAdd(a2, b2, s22);
        s32 = coopMultiplyAdd(a3, b2, s32);
        let b3 = coopLoadT<BM>(&m[at(1u, head, k0 / 8u + 3u, d)], 8u);
        s03 = coopMultiplyAdd(a0, b3, s03);
        s13 = coopMultiplyAdd(a1, b3, s13);
        s23 = coopMultiplyAdd(a2, b3, s23);
        s33 = coopMultiplyAdd(a3, b3, s33);
      }
      coopStoreT(s00, &s[0u], K);
      coopStoreT(s01, &s[8u], K);
      coopStoreT(s02, &s[16u], K);
      coopStoreT(s03, &s[24u], K);
      coopStoreT(s10, &s[256u], K);
      coopStoreT(s11, &s[264u], K);
      coopStoreT(s12, &s[272u], K);
      coopStoreT(s13, &s[280u], K);
      coopStoreT(s20, &s[512u], K);
      coopStoreT(s21, &s[520u], K);
      coopStoreT(s22, &s[528u], K);
      coopStoreT(s23, &s[536u], K);
      coopStoreT(s30, &s[768u], K);
      coopStoreT(s31, &s[776u], K);
      coopStoreT(s32, &s[784u], K);
      coopStoreT(s33, &s[792u], K);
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
      coopStoreT(o10, &half[256u], 32u);
      coopStoreT(o11, &half[264u], 32u);
      coopStoreT(o12, &half[272u], 32u);
      coopStoreT(o13, &half[280u], 32u);
      coopStoreT(o20, &half[512u], 32u);
      coopStoreT(o21, &half[520u], 32u);
      coopStoreT(o22, &half[528u], 32u);
      coopStoreT(o23, &half[536u], 32u);
      coopStoreT(o30, &half[768u], 32u);
      coopStoreT(o31, &half[776u], 32u);
      coopStoreT(o32, &half[784u], 32u);
      coopStoreT(o33, &half[792u], 32u);
      workgroupBarrier();
      for (var i = 0u; i < Q; i++) { half[i * 32u + lane] *= shrink[i / 4u][i % 4u]; }
      workgroupBarrier();
      o00 = coopLoadT<CM>(&half[0u], 32u);
      o01 = coopLoadT<CM>(&half[8u], 32u);
      o02 = coopLoadT<CM>(&half[16u], 32u);
      o03 = coopLoadT<CM>(&half[24u], 32u);
      o10 = coopLoadT<CM>(&half[256u], 32u);
      o11 = coopLoadT<CM>(&half[264u], 32u);
      o12 = coopLoadT<CM>(&half[272u], 32u);
      o13 = coopLoadT<CM>(&half[280u], 32u);
      o20 = coopLoadT<CM>(&half[512u], 32u);
      o21 = coopLoadT<CM>(&half[520u], 32u);
      o22 = coopLoadT<CM>(&half[528u], 32u);
      o23 = coopLoadT<CM>(&half[536u], 32u);
      o30 = coopLoadT<CM>(&half[768u], 32u);
      o31 = coopLoadT<CM>(&half[776u], 32u);
      o32 = coopLoadT<CM>(&half[784u], 32u);
      o33 = coopLoadT<CM>(&half[792u], 32u);
      workgroupBarrier();
      coopStoreT(o04, &half[0u], 32u);
      coopStoreT(o05, &half[8u], 32u);
      coopStoreT(o06, &half[16u], 32u);
      coopStoreT(o07, &half[24u], 32u);
      coopStoreT(o14, &half[256u], 32u);
      coopStoreT(o15, &half[264u], 32u);
      coopStoreT(o16, &half[272u], 32u);
      coopStoreT(o17, &half[280u], 32u);
      coopStoreT(o24, &half[512u], 32u);
      coopStoreT(o25, &half[520u], 32u);
      coopStoreT(o26, &half[528u], 32u);
      coopStoreT(o27, &half[536u], 32u);
      coopStoreT(o34, &half[768u], 32u);
      coopStoreT(o35, &half[776u], 32u);
      coopStoreT(o36, &half[784u], 32u);
      coopStoreT(o37, &half[792u], 32u);
      workgroupBarrier();
      for (var i = 0u; i < Q; i++) { half[i * 32u + lane] *= shrink[i / 4u][i % 4u]; }
      workgroupBarrier();
      o04 = coopLoadT<CM>(&half[0u], 32u);
      o05 = coopLoadT<CM>(&half[8u], 32u);
      o06 = coopLoadT<CM>(&half[16u], 32u);
      o07 = coopLoadT<CM>(&half[24u], 32u);
      o14 = coopLoadT<CM>(&half[256u], 32u);
      o15 = coopLoadT<CM>(&half[264u], 32u);
      o16 = coopLoadT<CM>(&half[272u], 32u);
      o17 = coopLoadT<CM>(&half[280u], 32u);
      o24 = coopLoadT<CM>(&half[512u], 32u);
      o25 = coopLoadT<CM>(&half[520u], 32u);
      o26 = coopLoadT<CM>(&half[528u], 32u);
      o27 = coopLoadT<CM>(&half[536u], 32u);
      o34 = coopLoadT<CM>(&half[768u], 32u);
      o35 = coopLoadT<CM>(&half[776u], 32u);
      o36 = coopLoadT<CM>(&half[784u], 32u);
      o37 = coopLoadT<CM>(&half[792u], 32u);
      workgroupBarrier();
    }
    {
      let e0 = coopLoadT<AM>(&e[0u], K);
      let e1 = coopLoadT<AM>(&e[256u], K);
      let e2 = coopLoadT<AM>(&e[512u], K);
      let e3 = coopLoadT<AM>(&e[768u], K);
      let v0 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 0u)], 8u);
      o00 = coopMultiplyAdd(e0, v0, o00);
      o10 = coopMultiplyAdd(e1, v0, o10);
      o20 = coopMultiplyAdd(e2, v0, o20);
      o30 = coopMultiplyAdd(e3, v0, o30);
      let v1 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 1u)], 8u);
      o01 = coopMultiplyAdd(e0, v1, o01);
      o11 = coopMultiplyAdd(e1, v1, o11);
      o21 = coopMultiplyAdd(e2, v1, o21);
      o31 = coopMultiplyAdd(e3, v1, o31);
      let v2 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 2u)], 8u);
      o02 = coopMultiplyAdd(e0, v2, o02);
      o12 = coopMultiplyAdd(e1, v2, o12);
      o22 = coopMultiplyAdd(e2, v2, o22);
      o32 = coopMultiplyAdd(e3, v2, o32);
      let v3 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 3u)], 8u);
      o03 = coopMultiplyAdd(e0, v3, o03);
      o13 = coopMultiplyAdd(e1, v3, o13);
      o23 = coopMultiplyAdd(e2, v3, o23);
      o33 = coopMultiplyAdd(e3, v3, o33);
      let v4 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 4u)], 8u);
      o04 = coopMultiplyAdd(e0, v4, o04);
      o14 = coopMultiplyAdd(e1, v4, o14);
      o24 = coopMultiplyAdd(e2, v4, o24);
      o34 = coopMultiplyAdd(e3, v4, o34);
      let v5 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 5u)], 8u);
      o05 = coopMultiplyAdd(e0, v5, o05);
      o15 = coopMultiplyAdd(e1, v5, o15);
      o25 = coopMultiplyAdd(e2, v5, o25);
      o35 = coopMultiplyAdd(e3, v5, o35);
      let v6 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 6u)], 8u);
      o06 = coopMultiplyAdd(e0, v6, o06);
      o16 = coopMultiplyAdd(e1, v6, o16);
      o26 = coopMultiplyAdd(e2, v6, o26);
      o36 = coopMultiplyAdd(e3, v6, o36);
      let v7 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 0u, 7u)], 8u);
      o07 = coopMultiplyAdd(e0, v7, o07);
      o17 = coopMultiplyAdd(e1, v7, o17);
      o27 = coopMultiplyAdd(e2, v7, o27);
      o37 = coopMultiplyAdd(e3, v7, o37);
    }
    {
      let e0 = coopLoadT<AM>(&e[8u], K);
      let e1 = coopLoadT<AM>(&e[264u], K);
      let e2 = coopLoadT<AM>(&e[520u], K);
      let e3 = coopLoadT<AM>(&e[776u], K);
      let v0 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 0u)], 8u);
      o00 = coopMultiplyAdd(e0, v0, o00);
      o10 = coopMultiplyAdd(e1, v0, o10);
      o20 = coopMultiplyAdd(e2, v0, o20);
      o30 = coopMultiplyAdd(e3, v0, o30);
      let v1 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 1u)], 8u);
      o01 = coopMultiplyAdd(e0, v1, o01);
      o11 = coopMultiplyAdd(e1, v1, o11);
      o21 = coopMultiplyAdd(e2, v1, o21);
      o31 = coopMultiplyAdd(e3, v1, o31);
      let v2 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 2u)], 8u);
      o02 = coopMultiplyAdd(e0, v2, o02);
      o12 = coopMultiplyAdd(e1, v2, o12);
      o22 = coopMultiplyAdd(e2, v2, o22);
      o32 = coopMultiplyAdd(e3, v2, o32);
      let v3 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 3u)], 8u);
      o03 = coopMultiplyAdd(e0, v3, o03);
      o13 = coopMultiplyAdd(e1, v3, o13);
      o23 = coopMultiplyAdd(e2, v3, o23);
      o33 = coopMultiplyAdd(e3, v3, o33);
      let v4 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 4u)], 8u);
      o04 = coopMultiplyAdd(e0, v4, o04);
      o14 = coopMultiplyAdd(e1, v4, o14);
      o24 = coopMultiplyAdd(e2, v4, o24);
      o34 = coopMultiplyAdd(e3, v4, o34);
      let v5 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 5u)], 8u);
      o05 = coopMultiplyAdd(e0, v5, o05);
      o15 = coopMultiplyAdd(e1, v5, o15);
      o25 = coopMultiplyAdd(e2, v5, o25);
      o35 = coopMultiplyAdd(e3, v5, o35);
      let v6 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 6u)], 8u);
      o06 = coopMultiplyAdd(e0, v6, o06);
      o16 = coopMultiplyAdd(e1, v6, o16);
      o26 = coopMultiplyAdd(e2, v6, o26);
      o36 = coopMultiplyAdd(e3, v6, o36);
      let v7 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 1u, 7u)], 8u);
      o07 = coopMultiplyAdd(e0, v7, o07);
      o17 = coopMultiplyAdd(e1, v7, o17);
      o27 = coopMultiplyAdd(e2, v7, o27);
      o37 = coopMultiplyAdd(e3, v7, o37);
    }
    {
      let e0 = coopLoadT<AM>(&e[16u], K);
      let e1 = coopLoadT<AM>(&e[272u], K);
      let e2 = coopLoadT<AM>(&e[528u], K);
      let e3 = coopLoadT<AM>(&e[784u], K);
      let v0 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 0u)], 8u);
      o00 = coopMultiplyAdd(e0, v0, o00);
      o10 = coopMultiplyAdd(e1, v0, o10);
      o20 = coopMultiplyAdd(e2, v0, o20);
      o30 = coopMultiplyAdd(e3, v0, o30);
      let v1 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 1u)], 8u);
      o01 = coopMultiplyAdd(e0, v1, o01);
      o11 = coopMultiplyAdd(e1, v1, o11);
      o21 = coopMultiplyAdd(e2, v1, o21);
      o31 = coopMultiplyAdd(e3, v1, o31);
      let v2 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 2u)], 8u);
      o02 = coopMultiplyAdd(e0, v2, o02);
      o12 = coopMultiplyAdd(e1, v2, o12);
      o22 = coopMultiplyAdd(e2, v2, o22);
      o32 = coopMultiplyAdd(e3, v2, o32);
      let v3 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 3u)], 8u);
      o03 = coopMultiplyAdd(e0, v3, o03);
      o13 = coopMultiplyAdd(e1, v3, o13);
      o23 = coopMultiplyAdd(e2, v3, o23);
      o33 = coopMultiplyAdd(e3, v3, o33);
      let v4 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 4u)], 8u);
      o04 = coopMultiplyAdd(e0, v4, o04);
      o14 = coopMultiplyAdd(e1, v4, o14);
      o24 = coopMultiplyAdd(e2, v4, o24);
      o34 = coopMultiplyAdd(e3, v4, o34);
      let v5 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 5u)], 8u);
      o05 = coopMultiplyAdd(e0, v5, o05);
      o15 = coopMultiplyAdd(e1, v5, o15);
      o25 = coopMultiplyAdd(e2, v5, o25);
      o35 = coopMultiplyAdd(e3, v5, o35);
      let v6 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 6u)], 8u);
      o06 = coopMultiplyAdd(e0, v6, o06);
      o16 = coopMultiplyAdd(e1, v6, o16);
      o26 = coopMultiplyAdd(e2, v6, o26);
      o36 = coopMultiplyAdd(e3, v6, o36);
      let v7 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 2u, 7u)], 8u);
      o07 = coopMultiplyAdd(e0, v7, o07);
      o17 = coopMultiplyAdd(e1, v7, o17);
      o27 = coopMultiplyAdd(e2, v7, o27);
      o37 = coopMultiplyAdd(e3, v7, o37);
    }
    {
      let e0 = coopLoadT<AM>(&e[24u], K);
      let e1 = coopLoadT<AM>(&e[280u], K);
      let e2 = coopLoadT<AM>(&e[536u], K);
      let e3 = coopLoadT<AM>(&e[792u], K);
      let v0 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 0u)], 8u);
      o00 = coopMultiplyAdd(e0, v0, o00);
      o10 = coopMultiplyAdd(e1, v0, o10);
      o20 = coopMultiplyAdd(e2, v0, o20);
      o30 = coopMultiplyAdd(e3, v0, o30);
      let v1 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 1u)], 8u);
      o01 = coopMultiplyAdd(e0, v1, o01);
      o11 = coopMultiplyAdd(e1, v1, o11);
      o21 = coopMultiplyAdd(e2, v1, o21);
      o31 = coopMultiplyAdd(e3, v1, o31);
      let v2 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 2u)], 8u);
      o02 = coopMultiplyAdd(e0, v2, o02);
      o12 = coopMultiplyAdd(e1, v2, o12);
      o22 = coopMultiplyAdd(e2, v2, o22);
      o32 = coopMultiplyAdd(e3, v2, o32);
      let v3 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 3u)], 8u);
      o03 = coopMultiplyAdd(e0, v3, o03);
      o13 = coopMultiplyAdd(e1, v3, o13);
      o23 = coopMultiplyAdd(e2, v3, o23);
      o33 = coopMultiplyAdd(e3, v3, o33);
      let v4 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 4u)], 8u);
      o04 = coopMultiplyAdd(e0, v4, o04);
      o14 = coopMultiplyAdd(e1, v4, o14);
      o24 = coopMultiplyAdd(e2, v4, o24);
      o34 = coopMultiplyAdd(e3, v4, o34);
      let v5 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 5u)], 8u);
      o05 = coopMultiplyAdd(e0, v5, o05);
      o15 = coopMultiplyAdd(e1, v5, o15);
      o25 = coopMultiplyAdd(e2, v5, o25);
      o35 = coopMultiplyAdd(e3, v5, o35);
      let v6 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 6u)], 8u);
      o06 = coopMultiplyAdd(e0, v6, o06);
      o16 = coopMultiplyAdd(e1, v6, o16);
      o26 = coopMultiplyAdd(e2, v6, o26);
      o36 = coopMultiplyAdd(e3, v6, o36);
      let v7 = coopLoadT<BM>(&m[at(2u, head, k0 / 8u + 3u, 7u)], 8u);
      o07 = coopMultiplyAdd(e0, v7, o07);
      o17 = coopMultiplyAdd(e1, v7, o17);
      o27 = coopMultiplyAdd(e2, v7, o27);
      o37 = coopMultiplyAdd(e3, v7, o37);
    }
    workgroupBarrier();
  }
  coopStoreT(o00, &half[0u], 32u);
  coopStoreT(o01, &half[8u], 32u);
  coopStoreT(o02, &half[16u], 32u);
  coopStoreT(o03, &half[24u], 32u);
  coopStoreT(o10, &half[256u], 32u);
  coopStoreT(o11, &half[264u], 32u);
  coopStoreT(o12, &half[272u], 32u);
  coopStoreT(o13, &half[280u], 32u);
  coopStoreT(o20, &half[512u], 32u);
  coopStoreT(o21, &half[520u], 32u);
  coopStoreT(o22, &half[528u], 32u);
  coopStoreT(o23, &half[536u], 32u);
  coopStoreT(o30, &half[768u], 32u);
  coopStoreT(o31, &half[776u], 32u);
  coopStoreT(o32, &half[784u], 32u);
  coopStoreT(o33, &half[792u], 32u);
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
  coopStoreT(o14, &half[256u], 32u);
  coopStoreT(o15, &half[264u], 32u);
  coopStoreT(o16, &half[272u], 32u);
  coopStoreT(o17, &half[280u], 32u);
  coopStoreT(o24, &half[512u], 32u);
  coopStoreT(o25, &half[520u], 32u);
  coopStoreT(o26, &half[528u], 32u);
  coopStoreT(o27, &half[536u], 32u);
  coopStoreT(o34, &half[768u], 32u);
  coopStoreT(o35, &half[776u], 32u);
  coopStoreT(o36, &half[784u], 32u);
  coopStoreT(o37, &half[792u], 32u);
  workgroupBarrier();
  for (var i = 0u; i < Q; i++) {
    if (q0 + i < p.t) {
      out[(q0 + i) * p.ch + head * 64u + 32u + lane] = half[i * 32u + lane] / sum[i / 4u][i % 4u];
    }
  }
  workgroupBarrier();
}
