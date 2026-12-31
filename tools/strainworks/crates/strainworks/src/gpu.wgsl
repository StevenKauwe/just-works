// The solver of solve.rs on a graphics card. Vectors hold x, y and z of each node in turn. One entry point is one of
// that file's loops; what it is bound to is listed beside its name in gpu.rs.

const NONE = 0xffffffffu;

// `nodes` counts a level's nodes, `size` its numbers to a node (3 on the finest, 6 on the others), `from_size` those
// of the level a product comes from.
struct Step { keep: f32, add: f32, nodes: u32, span: u32, size: u32, from_size: u32 }

@group(0) @binding(0) var<storage, read_write> out: array<f32>;
@group(0) @binding(1) var<storage, read_write> other: array<f32>;
@group(0) @binding(2) var<storage, read> a: array<f32>;
@group(0) @binding(3) var<storage, read> b: array<f32>;
@group(0) @binding(4) var<storage, read> c: array<f32>;
@group(0) @binding(5) var<storage, read> list: array<u32>;
@group(0) @binding(6) var<storage, read> d: array<f32>;
@group(0) @binding(7) var<uniform> step: Step;

// out: each box's forces, a: movements, b: free, c: turns, and how much is solid and infill (11 to a
// box), list: corners, d: the matrix of each.
var<private> u: array<f32, 24>;

@compute @workgroup_size(64)
fn boxes(@builtin(global_invocation_id) id: vec3u) {
    let e = id.x;
    if (e >= step.nodes) { return; }
    var turn: array<f32, 9>;
    for (var i = 0u; i < 9u; i++) { turn[i] = c[e * 11u + i]; }
    let solid = c[e * 11u + 9u];
    let infill = c[e * 11u + 10u];
    // From the first corner's movement (solve.rs says why).
    var first = vec3f(0.0);
    for (var n = 0u; n < 8u; n++) {
        let at = list[e * 8u + n] * 3u;
        var v = vec3f(a[at] * b[at], a[at + 1u] * b[at + 1u], a[at + 2u] * b[at + 2u]);
        if (n == 0u) { first = v; }
        v -= first;
        for (var i = 0u; i < 3u; i++) {
            u[n * 3u + i] = dot(vec3f(turn[i], turn[3u + i], turn[6u + i]), v);
        }
    }
    for (var n = 0u; n < 8u; n++) {
        var f = vec3f(0.0);
        for (var j = 0u; j < 24u; j++) {
            let k = (n * 3u) * 24u + j;
            f += vec3f(d[k], d[k + 24u], d[k + 48u]) * u[j];
        }
        f *= solid;
        if (infill > 0.0) {
            var g = vec3f(0.0);
            for (var j = 0u; j < 24u; j++) {
                let k = 576u + (n * 3u) * 24u + j;
                g += vec3f(d[k], d[k + 24u], d[k + 48u]) * u[j];
            }
            f += infill * g;
        }
        for (var i = 0u; i < 3u; i++) {
            out[e * 24u + n * 3u + i] = dot(vec3f(turn[i * 3u], turn[i * 3u + 1u], turn[i * 3u + 2u]), f);
        }
    }
}

// out: the force on each node, a: each box's forces, b: free, list: the boxes around each node.
@compute @workgroup_size(64)
fn nodes(@builtin(global_invocation_id) id: vec3u) {
    let n = id.x;
    if (n >= step.nodes) { return; }
    var sum = vec3f(0.0);
    for (var s = 0u; s < 8u; s++) {
        let e = list[n * 8u + s];
        if (e != NONE) {
            let at = e * 24u + s * 3u;
            sum += vec3f(a[at], a[at + 1u], a[at + 2u]);
        }
    }
    for (var k = 0u; k < 3u; k++) { out[n * 3u + k] = sum[k] * b[n * 3u + k]; }
}

// out: small blocks (b) times a, list: where each row's blocks begin, then (from nodes + 1 on) their columns.
@compute @workgroup_size(64)
fn product(@builtin(global_invocation_id) id: vec3u) {
    let n = id.x;
    if (n >= step.nodes) { return; }
    let rows = step.size;
    let columns = step.from_size;
    var sum = array<f32, 6>();
    for (var m = list[n]; m < list[n + 1u]; m++) {
        let from_ = list[step.nodes + 1u + m] * columns;
        var at = m * rows * columns;
        for (var i = 0u; i < rows; i++) {
            for (var j = 0u; j < columns; j++) {
                sum[i] += b[at] * a[from_ + j];
                at++;
            }
        }
    }
    for (var i = 0u; i < rows; i++) { out[n * rows + i] = sum[i]; }
}

// out: the smoother's step, a: what is left to balance, b: each node's own inverse.
@compute @workgroup_size(64)
fn smooth_step(@builtin(global_invocation_id) id: vec3u) {
    let n = id.x;
    if (n >= step.nodes) { return; }
    let size = step.size;
    for (var i = 0u; i < size; i++) {
        var z = 0.0;
        for (var j = 0u; j < size; j++) { z += b[(n * size + i) * size + j] * a[n * size + j]; }
        out[n * size + i] = step.keep * out[n * size + i] + step.add * z;
    }
}

// out: movements, other: what is left, a: a step, b: the force it makes.
@compute @workgroup_size(64)
fn take(@builtin(global_invocation_id) id: vec3u) {
    if (id.x >= step.nodes) { return; }
    for (var i = id.x * step.size; i < (id.x + 1u) * step.size; i++) {
        out[i] += a[i];
        other[i] -= b[i];
    }
}

// out: what is left, other: movements, a: the force to balance.
@compute @workgroup_size(64)
fn begin(@builtin(global_invocation_id) id: vec3u) {
    if (id.x >= step.nodes) { return; }
    for (var i = id.x * step.size; i < (id.x + 1u) * step.size; i++) {
        out[i] = a[i];
        other[i] = 0.0;
    }
}

// out: the last level's movements, a: what is left there, b: the inverse matrix. Here `nodes` counts numbers.
@compute @workgroup_size(64)
fn last(@builtin(global_invocation_id) id: vec3u) {
    let n = step.nodes;
    if (id.x >= n) { return; }
    var sum = 0.0;
    for (var j = 0u; j < n; j++) { sum += b[id.x * n + j] * a[j]; }
    out[id.x] = sum;
}

// out: 256 parts of the sum of a times b.
var<workgroup> parts: array<f32, 64>;

@compute @workgroup_size(64)
fn multiply(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) local: u32) {
    let from_ = (group.x * 64u + local) * step.span;
    var sum = 0.0;
    for (var i = from_; i < min(from_ + step.span, step.nodes * 3u); i++) { sum += a[i] * b[i]; }
    parts[local] = sum;
    workgroupBarrier();
    if (local == 0u) {
        var all = 0.0;
        for (var i = 0u; i < 64u; i++) { all += parts[i]; }
        out[group.x] = all;
    }
}

// What conjugate gradients keep: 0 the product before, 1 this one, 2 how far to go, 3 how much of the last way to
// keep, 4 the first product. Bound as `other`; a: the 256 parts.
fn whole() -> f32 {
    var sum = 0.0;
    for (var i = 0u; i < 256u; i++) { sum += a[i]; }
    return sum;
}

@compute @workgroup_size(1)
fn turn_way() {
    let now = whole();
    let before = other[1];
    other[0] = before;
    other[1] = now;
    other[3] = select(0.0, now / before, before != 0.0);
    if (before == 0.0) { other[4] = now; }
}

@compute @workgroup_size(1)
fn how_far() {
    let force = whole();
    other[2] = select(0.0, other[1] / force, force != 0.0);
}

// out: the way to go, a: the round's movements, b: the numbers above.
@compute @workgroup_size(64)
fn way(@builtin(global_invocation_id) id: vec3u) {
    if (id.x >= step.nodes) { return; }
    for (var i = id.x * step.size; i < (id.x + 1u) * step.size; i++) { out[i] = a[i] + b[3] * out[i]; }
}

// out: movements, other: what is left, a: the way, b: the force it makes, c: the numbers above.
@compute @workgroup_size(64)
fn go(@builtin(global_invocation_id) id: vec3u) {
    if (id.x >= step.nodes) { return; }
    for (var i = id.x * step.size; i < (id.x + 1u) * step.size; i++) {
        out[i] += c[2] * a[i];
        other[i] -= c[2] * b[i];
    }
}
