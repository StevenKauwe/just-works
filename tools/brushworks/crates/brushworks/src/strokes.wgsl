// The oil painter's stroke, for one pixel at a time: the GPU half of studio-oil (see gpu.rs). Every line here
// mirrors the pixel loop of `Painting::stroke` in lib.rs, in the same order; keep the two in step.

struct Cmd {
    cx: f32, cy: f32, sn: f32, cs: f32, len: f32, width: f32, bend: f32, along: f32,
    span0: f32, span1: f32, opacity: f32, pickup: f32, load: f32,
    col_r: f32, col_g: f32, col_b: f32, alt_r: f32, alt_g: f32, alt_b: f32, und_r: f32, und_g: f32, und_b: f32,
    nb: f32, marks: f32, lips: f32, edge_soft: f32, whole_len: f32, end_w: f32, slant_k: f32, slant_c: f32,
    ridge_k: f32, size_k: f32, knife_k: f32, z: f32, half_max: f32,
    id: u32, tool: u32, pigment: u32, worked: u32,
    mask_off: u32, mask_ox: i32, mask_oy: i32, mask_w: u32, mask_h: u32,
    x0: i32, x1: i32, y0: i32, y1: i32,
    kind: u32,
    clip_off: u32, clip_ox: i32, clip_oy: i32, clip_w: u32, clip_h: u32,
    end_cut: u32, end_k: f32,
    ridges: f32, pad1: u32, pad2: u32, pad3: u32, pad4: u32, pad5: u32, pad6: u32, pad7: u32,
};

@group(0) @binding(0) var<storage, read> cmds: array<Cmd>;
@group(0) @binding(1) var<storage, read> masks: array<u32>;
@group(0) @binding(2) var<storage, read> worked: array<f32>;
@group(0) @binding(3) var<storage, read> offsets: array<u32>;
@group(0) @binding(4) var<storage, read> entries: array<u32>;
@group(0) @binding(5) var<storage, read_write> col: array<f32>;
@group(0) @binding(6) var<storage, read_write> thick: array<f32>;

override WI: u32 = 1920u;
override HI: u32 = 1080u;
const PI: f32 = 3.14159265358979323846;
const STEADY_PICKUP: f32 = 0.18;
// Level thickness per unit of load, as in lib.rs's LEVEL.
const LEVEL: f32 = 0.56;

fn h32(x0: u32) -> u32 {
    var x = x0;
    x = x ^ (x >> 16u);
    x = x * 0x7FEB352Du;
    x = x ^ (x >> 15u);
    x = x * 0x846CA68Bu;
    return x ^ (x >> 16u);
}
fn hf(a: u32, b: u32) -> f32 {
    return f32(h32((a * 0x9E3779B1u) ^ h32(b + 0x85EBCA6Bu)) >> 8u) / 16777216.0;
}
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    return noise_d(x, y, seed).x;
}
fn grain(x: f32, y: f32) -> f32 {
    let fine = noise(x / 1.4, y / 1.4, 0x7A11u);
    let mid = noise(x / 3.3, y / 3.3, 0x3EF7u);
    let coarse = noise(x / 23.0, y / 23.0, 0x51B5u);
    let g = (0.55 * fine + 0.45 * mid - 0.5) * (0.7 + 0.6 * coarse);
    return clamp(0.5 + 1.8 * g, 0.0, 1.0);
}
// value noise and its derivatives along x and y (noise_d in lib.rs)
fn noise_d(x: f32, y: f32, seed: u32) -> vec3<f32> {
    let ix = floor(x);
    let iy = floor(y);
    let tx = x - ix;
    let ty = y - iy;
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);
    let dsx = 6.0 * tx * (1.0 - tx);
    let dsy = 6.0 * ty * (1.0 - ty);
    let s = seed * 977u;
    let xi = i32(ix);
    let yi = i32(iy);
    let g00 = hf(u32(xi) ^ s, u32(yi));
    let g10 = hf(u32(xi + 1) ^ s, u32(yi));
    let g01 = hf(u32(xi) ^ s, u32(yi + 1));
    let g11 = hf(u32(xi + 1) ^ s, u32(yi + 1));
    let a = g00 + (g10 - g00) * sx;
    let b = g01 + (g11 - g01) * sx;
    return vec3<f32>(a + (b - a) * sy, ((g10 - g00) + (g11 - g01 - g10 + g00) * sy) * dsx, (b - a) * dsy);
}
fn smoothk(a: f32, b: f32, x: f32) -> f32 {
    let t = clamp((x - a) / (b - a), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}
// smoothk for an x that changes by dx per pixel: the fade is kept at least 1.5 px wide (smooth_aa in lib.rs)
fn smooth_aa(a: f32, b: f32, x: f32, dx: f32) -> f32 {
    let c = 0.5 * (a + b);
    let h = max(0.5 * (b - a), 0.75 * dx);
    return smoothk(c - h, c + h, x);
}

// the shape mask's value at a pixel (-1 outside its box); masks are stored in 16 x 16 blocks: 0 all outside, 1 all
// inside, n >= 2 the block's values at n - 2
fn region_at(off: u32, ox: i32, oy: i32, w: u32, h: u32, x: i32, y: i32) -> f32 {
    let mx = x - ox;
    let my = y - oy;
    if (mx < 0 || my < 0 || u32(mx) >= w || u32(my) >= h) {
        return -1.0;
    }
    let bw = (w + 15u) / 16u;
    let blk = masks[off + (u32(my) / 16u) * bw + u32(mx) / 16u];
    if (blk == 0u) {
        return 0.0;
    } else if (blk == 1u) {
        return 1.0;
    }
    return bitcast<f32>(masks[blk - 2u + (u32(my) % 16u) * 16u + u32(mx) % 16u]);
}
fn mask_at(s: Cmd, x: i32, y: i32) -> f32 {
    return region_at(s.mask_off, s.mask_ox, s.mask_oy, s.mask_w, s.mask_h, x, y);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
    if (gid.x >= WI || gid.y >= HI) {
        return;
    }
    let x = i32(gid.x);
    let y = i32(gid.y);
    let i = gid.y * WI + gid.x;
    var c0 = vec3<f32>(col[i * 3u], col[i * 3u + 1u], col[i * 3u + 2u]);
    var th = thick[i];
    let tile = wid.y * ((WI + 15u) / 16u) + wid.x;
    let e0 = offsets[tile];
    let e1 = offsets[tile + 1u];
    for (var e = e0; e < e1; e = e + 1u) {
        let s = cmds[entries[e]];
        // Geometric visibility is resolved once by the caller. Every semantic operation,
        // including glazes and halos, obeys that region before touching paint or thickness.
        if (s.clip_w > 0u && region_at(s.clip_off, s.clip_ox, s.clip_oy, s.clip_w, s.clip_h, x, y) <= 0.0) {
            continue;
        }
        if (s.kind == 1u) {
            // a full-frame glaze
            let k = s.opacity;
            c0 = c0 + (vec3<f32>(s.col_r, s.col_g, s.col_b) - c0) * k;
            th = th * (1.0 - k);
            continue;
        }
        if (x < s.x0 || x > s.x1 || y < s.y0 || y > s.y1) {
            continue;
        }
        if (s.kind == 2u) {
            // a glaze over a shape: the paint below, seen through a thin layer of colour (Painting::glaze_area)
            let m = mask_at(s, x, y);
            if (m <= 0.0) {
                continue;
            }
            let gx = f32(x) + 0.5 - s.cx;
            let gy = f32(y) + 0.5 - s.cy;
            let gu = gx * s.cs + gy * s.sn;
            let gv = -gx * s.sn + gy * s.cs;
            let tex = max(th, 0.0) / (max(th, 0.0) + 0.12);
            if (s.tool == 1u) {
                // light falling on the paint (light_on in lib.rs)
                let g = clamp(s.opacity * m * (0.45 + 1.1 * tex), 0.0, 1.0);
                let inner = vec3<f32>(s.col_r, s.col_g, s.col_b);
                let outer = vec3<f32>(s.alt_r, s.alt_g, s.alt_b);
                // its own colour mixed lighter (lift in lib.rs), with a little of the light's colour
                let lw = vec3<f32>(0.3, 0.59, 0.11);
                let v = dot(c0, lw);
                let lifted = clamp(c0 * ((v + (1.0 - v) * 0.55) / max(v, 0.02)), vec3<f32>(0.0), vec3<f32>(1.0));
                let lightc = outer + (inner - outer) * m;
                c0 = c0 + (lifted + (lightc - lifted) * 0.35 - c0) * g;
            } else if (s.tool == 2u) {
                let g = m * (0.82 + 0.25 * tex);
                {
                    // a shadow: the paint here taken down by its own shadow colour (shade_paint in lib.rs)
                    let lw = vec3<f32>(0.3, 0.59, 0.11);
                    let v = dot(c0, lw);
                    let mm = c0 + (vec3<f32>(s.col_r, s.col_g, s.col_b) - c0) * s.bend;
                    let l = max(dot(mm, lw), 1e-4);
                    let sh = clamp(mm * (v * (1.0 - s.along) / l), vec3<f32>(0.0), vec3<f32>(1.0));
                    c0 = c0 + (sh - c0) * g;
                }
            } else {
                let g = m * (0.74 + 0.16 * noise(gu / (90.0 * s.z), gv / (28.0 * s.z), s.id ^ 5u) + 0.1 * noise(gu / (16.0 * s.z), gv / (3.4 * s.z), s.id));
                c0 = c0 * (vec3<f32>(1.0) - g * (vec3<f32>(1.0) - vec3<f32>(s.col_r, s.col_g, s.col_b)));
            }
            continue;
        }
        if (s.kind != 0u) {
            continue;
        }
        let dx = f32(x) + 0.5 - s.cx;
        let dy = f32(y) + 0.5 - s.cy;
        let u = dx * s.cs + dy * s.sn;
        let pos = u / s.len + 0.5;
        if (!(pos >= 0.0 && pos <= 1.0)) {
            continue;
        }
        let v = -dx * s.sn + dy * s.cs - s.bend * (u * u) / s.len;
        if (abs(v) > s.half_max) {
            continue;
        }
        let whole = s.span0 + (s.span1 - s.span0) * pos;
        let across = (v / s.width + 0.5) * s.nb;
        let b = i32(floor(across));
        let bu = u32(b);
        let r1 = hf(s.id, bu);
        let r2 = hf(s.id ^ 0x55u, bu);
        let r3 = hf(s.id ^ 0xAAu, bu);
        let r4 = hf(s.id ^ 0x3Cu, bu);
        let r5 = hf(s.id ^ 0x77u, bu);
        let t = clamp(across / s.nb, 0.0, 1.0);
        let big = smoothk(28.0, 80.0, s.width / s.z);
        var dry_at: f32;
        var landed: f32;
        var lift_k: f32;
        if (s.end_cut != 0u) {
            // cut ends: one straight line at each end, parallel, as soft as the sides
            let o = s.end_k * (t - 0.5) * s.width;
            let inset = 0.06 * s.end_w + 0.5 * abs(s.end_k) * s.width;
            let land_at = (inset + o) / s.whole_len;
            dry_at = 1.0 - (inset - o) / s.whole_len;
            landed = smoothk(land_at, land_at + s.edge_soft / s.whole_len, whole);
            lift_k = 1.0 - smoothk(dry_at - s.edge_soft / s.whole_len, dry_at, whole);
        } else {
            let slant = (s.slant_k * (t - 0.5) + s.slant_c) * s.end_w;
            let tt = 2.0 * t - 1.0;
            let round = (0.38 + 0.9 * big) * (tt * tt) * s.end_w;
            // each bristle's tips blend into its neighbour's across the bristle
            let bn = u32(b + 1);
            let n1 = hf(s.id, bn);
            let n2 = hf(s.id ^ 0x55u, bn);
            let n5 = hf(s.id ^ 0x77u, bn);
            let weight = smoothk(0.0, 1.0, across - f32(b));
            let land_b = max((0.06 + 0.38 * r5) * s.end_w + slant + round, 0.0) / s.whole_len;
            let land_n = max((0.06 + 0.38 * n5) * s.end_w + slant + round, 0.0) / s.whole_len;
            let land_at = land_b + weight * (land_n - land_b);
            let end_b = 1.0 - max((0.30 + 0.85 * (1.0 - r1)) * s.end_w - slant + round, 0.18 * s.end_w) / s.whole_len;
            let end_n = 1.0 - max((0.30 + 0.85 * (1.0 - n1)) * s.end_w - slant + round, 0.18 * s.end_w) / s.whole_len;
            dry_at = end_b + weight * (end_n - end_b);
            let landing = 0.25 + 0.35 * (r2 + weight * (n2 - r2));
            landed = smoothk(land_at, land_at + landing * s.end_w / s.whole_len, whole) * 1.0;
            lift_k = 1.0 - smoothk(dry_at - 0.10 * s.end_w / s.whole_len, dry_at + 0.12 * s.end_w / s.whole_len, whole);
        }
        var m_k = 1.0;
        if (s.mask_w > 0u) {
            let mx = x - s.mask_ox;
            let my = y - s.mask_oy;
            if (mx < 0 || my < 0 || u32(mx) >= s.mask_w || u32(my) >= s.mask_h) {
                continue;
            }
            // masks are stored in 16 x 16 blocks: 0 all outside, 1 all inside, n >= 2 the block's values at n - 2
            let bw = (s.mask_w + 15u) / 16u;
            let blk = masks[s.mask_off + (u32(my) / 16u) * bw + u32(mx) / 16u];
            if (blk == 0u) {
                m_k = 0.0;
            } else if (blk == 1u) {
                m_k = 1.0;
            } else {
                m_k = bitcast<f32>(masks[blk - 2u + (u32(my) % 16u) * 16u + u32(mx) % 16u]);
            }
        }
        if (landed * lift_k * m_k <= 0.004) {
            continue;
        }
        let arc = max(sin(whole * PI), 0.0);
        var taper = (0.94 - 0.2 * big) + (0.06 + 0.2 * big) * pow(arc, 0.5);
        if (s.tool == 1u) {
            taper = 0.70 + 0.30 * pow(arc, 0.5);
        } else if (s.tool == 2u) {
            taper = 0.35 + 0.65 * pow(arc, 0.7);
        }
        let ua = u + s.along;
        let half = s.width / 2.0 * taper * (0.94 + 0.12 * noise(ua / (9.0 * s.z), 0.0, s.id));
        if (abs(v) > half) {
            continue;
        }
        let dry_k = smoothk(dry_at - min(0.18, 2.5 * s.width / s.whole_len), dry_at, whole);
        var skip = 0.0;
        if (dry_k != 0.0) {
            skip = dry_k * (0.35 + 0.65 * noise(ua / (10.0 * s.z), across, s.id ^ 9u));
        }
        let side = smoothk(0.0, s.edge_soft, half - abs(v));
        var a = landed * side * (1.0 - smoothk(0.45, 0.8, skip)) * lift_k * 1.0;
        if (s.tool == 3u) {
            let kd = noise_d(ua / (14.0 * s.z), v / (2.5 * s.z), s.id ^ 77u);
            a = a * smooth_aa(0.25, 0.45, kd.x + 0.35 * (1.0 - whole), length(vec2<f32>(kd.y / (14.0 * s.z), kd.z / (2.5 * s.z))));
        }
        a = a * m_k;
        if (a <= 0.004) {
            continue;
        }
        let ridge = 1.0 - s.marks + s.marks * sin((across - f32(b)) * PI);
        let lq = (half - abs(v)) / (0.10 * s.width + s.z);
        let lip = exp(-(lq * lq));
        // each bristle's colour fades into its neighbour's over the bristle's last 2 px
        let bc = u32(b + 1);
        let n2 = hf(s.id ^ 0x55u, bc);
        let n3 = hf(s.id ^ 0xAAu, bc);
        let n4 = hf(s.id ^ 0x3Cu, bc);
        let edge_w = smoothk(1.0 - 2.0 * s.nb / s.width, 1.0, across - f32(b));
        var streak_b = 0.0;
        if (r3 < 0.22) {
            streak_b = 0.6;
        }
        streak_b = streak_b * (0.5 + 0.5 * r4);
        var streak_n = 0.0;
        if (n3 < 0.22) {
            streak_n = 0.6;
        }
        streak_n = streak_n * (0.5 + 0.5 * n4);
        let streak = streak_b + edge_w * (streak_n - streak_b);
        let r2c = r2 + edge_w * (n2 - r2);
        let r4c = r4 + edge_w * (n4 - r4);
        let pick = clamp(s.pickup * STEADY_PICKUP * (0.4 + 1.2 * r2c) * (0.5 + whole), 0.0, 0.85);
        let tone = 1.0 + 0.07 * (r4c - 0.5) + 0.03 * lip;
        var c = vec3<f32>(0.0);
        if (s.pigment != 0u) {
            let at = pick / 0.85 * 8.0;
            let fl = floor(at);
            let i0 = min(u32(fl), 7u);
            let f = at - min(fl, 7.0);
            let w0 = s.worked * 3u;
            for (var k = 0u; k < 3u; k = k + 1u) {
                let a0 = worked[w0 + i0 * 3u + k];
                let a1 = worked[w0 + (i0 + 1u) * 3u + k];
                let b0 = worked[w0 + 27u + i0 * 3u + k];
                let b1 = worked[w0 + 27u + (i0 + 1u) * 3u + k];
                let aa = a0 + (a1 - a0) * f;
                let bb = b0 + (b1 - b0) * f;
                c[k] = clamp((aa + (bb - aa) * streak) * tone, 0.0, 1.0);
            }
        } else {
            let sc = vec3<f32>(s.col_r, s.col_g, s.col_b);
            let sa = vec3<f32>(s.alt_r, s.alt_g, s.alt_b);
            let su = vec3<f32>(s.und_r, s.und_g, s.und_b);
            let own = sc + (sa - sc) * streak;
            c = clamp((own + (su - own) * pick) * tone, vec3<f32>(0.0), vec3<f32>(1.0));
        }
        let cover = a * s.opacity;
        c0 = c0 + (c - c0) * cover;
        let ridged = s.load * ((0.6 + 0.4 * r1) * ridge * (1.0 - 0.6 * whole) + s.lips * lip) * s.knife_k * s.size_k * s.ridge_k;
        let lay = ridged + (1.0 - s.ridges) * (s.load * LEVEL * s.knife_k * s.ridge_k - ridged);
        th = th + (lay - th) * cover;
    }
    col[i * 3u] = c0.x;
    col[i * 3u + 1u] = c0.y;
    col[i * 3u + 2u] = c0.z;
    thick[i] = th;
}

struct Lighting {
    canvas: vec2<u32>, origin: vec2<u32>, size: vec2<u32>, offset: vec2<u32>,
    weave: f32, body: f32, view: f32, varnish: f32,
    weave_grain: u32, pad0: u32, pad1: u32, pad2: u32,
};
@group(0) @binding(7) var<uniform> lighting: Lighting;
@group(0) @binding(8) var<storage, read_write> lit: array<u32>;

fn soft(p: vec2<u32>) -> f32 {
    var acc = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let q = vec2<u32>(clamp(vec2<i32>(p) + vec2<i32>(dx, dy),
                vec2<i32>(0), vec2<i32>(lighting.canvas) - 1));
            acc += thick[q.y * lighting.canvas.x + q.x];
        }
    }
    return acc / 9.0;
}

fn hgt(x: u32, y: u32) -> f32 {
    let f = vec2<f32>(vec2<u32>(x, y) + lighting.offset);
    var weave: f32;
    if (lighting.weave_grain != 0u) {
        weave = lighting.weave * 0.951 * (2.0 * grain(f.x, f.y) - 1.0);
    } else {
        weave = lighting.weave * (sin(f.x * 1.55) * sin(f.y * 1.55));
    }
    let t = soft(min(vec2<u32>(x, y), lighting.canvas - 1u));
    return t + weave * clamp(1.0 - t, 0.15, 1.0);
}

// Mirrors Painting::light's non-watercolour path line by line, in the same order.
@compute @workgroup_size(16, 16)
fn light(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (any(gid.xy >= lighting.size)) { return; }
    let x = lighting.origin.x + gid.x;
    let y = lighting.origin.y + gid.y;
    let l = normalize(vec3<f32>(-0.52, -0.62, 0.59));
    let hv = normalize(vec3<f32>(l.xy, l.z + 1.0));
    let i = (y * lighting.canvas.x + x) * 3u;
    let c = vec3<f32>(col[i], col[i + 1u], col[i + 2u]);
    let gx = (hgt(x + 1u, y) - hgt(max(x, 1u) - 1u, y)) * 1.9 * lighting.body * lighting.view;
    let gy = (hgt(x, y + 1u) - hgt(x, max(y, 1u) - 1u)) * 1.9 * lighting.body * lighting.view;
    let inv = 1.0 / sqrt(gx * gx + gy * gy + 1.0);
    let n = vec3<f32>(-gx * inv, -gy * inv, inv);
    let diff = dot(n, l) / l.z;
    let spec = pow(max(dot(n, hv), 0.0), 26.0) - pow(hv.z, 26.0);
    let shade = 0.74 + 0.26 * diff;
    let grey = 0.3 * c.x + 0.59 * c.y + 0.11 * c.z;
    let v = (grey + (c - grey) * lighting.varnish) * shade + max(spec, 0.0) * 0.30 * lighting.body;
    let rgb = vec3<u32>(clamp(v, vec3<f32>(0.0), vec3<f32>(1.0)) * 255.0 + 0.5);
    lit[gid.y * lighting.size.x + gid.x] = rgb.x | (rgb.y << 8u) | (rgb.z << 16u);
}
