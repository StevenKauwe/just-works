//! The two innermost loops, everything heavy goes through one of them: a few rows times a panel of 16 columns, in
//! 32-bit floats ([`tile_f32`]) or in integers ([`tile_i8`]).
//!
//! The integer one takes 7-bit unsigned numbers on the left (0 to 127) and signed ones of at most ±127 on the right.
//! That one bit less on the left is what makes it exact everywhere: the pairs of products that AVX2 and WebAssembly
//! add in 16 bits never reach 32,768 (2 × 127 × 127 = 32,258), so every processor and every browser gives the same
//! integers.
//!
//! WebAssembly's relaxed SIMD leaves two things of its `i32x4.relaxed_dot_i8x16_i7x16_add_s` to the processor: how it
//! reads a second operand with its high bit set, and whether a pair's 16-bit sum past 32,767 saturates or wraps. The
//! numbers on the left, which are that operand, never have the bit, and the sums never get there, so it too gives the
//! same integers everywhere.

/// Columns of a panel.
pub const NR: usize = 16;
/// Rows a tile takes at once.
pub const MR: usize = if cfg!(target_arch = "x86_64") { 8 } else { 4 };

/// `out[r][c]` = the sum over k of `a[r][k] · panel[k][c]`, for a panel of `k` rows of [`NR`].
#[inline]
pub fn tile_f32(a: [&[f32]; MR], panel: &[f32], k: usize, out: &mut [[f32; NR]; MR]) {
    assert!(a.iter().all(|a| a.len() >= k) && panel.len() >= k * NR);
    #[cfg(target_arch = "x86_64")]
    {
        if x86::avx512() {
            // SAFETY: the processor has AVX-512F, and the lengths were checked above.
            return unsafe { x86::tile_f32_512(a, panel, k, out) };
        }
        if x86::avx2() {
            // SAFETY: the processor has AVX2 and FMA, and the lengths were checked above.
            return unsafe { x86::tile_f32_256(a, panel, k, out) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: NEON is part of aarch64, and the lengths were checked above.
    return unsafe { neon::tile_f32(a, panel, k, out) };
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    // SAFETY: the lengths were checked above.
    return unsafe { wasm::tile_f32(a, panel, k, out) };
    #[allow(unreachable_code)]
    plain_f32(a, panel, k, out)
}

/// `out[r][c]` = the sum over k of `a[r][k] · panel[k / 4][c][k % 4]`: a panel is `k / 4` groups of [`NR`] columns
/// of 4 numbers. `k` is a multiple of 4, `a` holds 0 to 127 and the panel -127 to 127.
#[inline]
pub fn tile_i8(a: [&[u8]; MR], panel: &[i8], k: usize, out: &mut [[i32; NR]; MR]) {
    assert!(k.is_multiple_of(4) && a.iter().all(|a| a.len() >= k) && panel.len() >= k * NR);
    #[cfg(target_arch = "x86_64")]
    {
        if x86::vnni() {
            // SAFETY: the processor has AVX-512 VNNI, and the lengths were checked above.
            return unsafe { x86::tile_i8_512(a, panel, k, out) };
        }
        if x86::avx2() {
            // SAFETY: the processor has AVX2, and the lengths were checked above.
            return unsafe { x86::tile_i8_256(a, panel, k, out) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    if neon::dotprod() {
        // SAFETY: the processor has the dot product instructions, and the lengths were checked above.
        return unsafe { neon::tile_i8(a, panel, k, out) };
    }
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    // SAFETY: the lengths were checked above.
    return unsafe { wasm::tile_i8(a, panel, k, out) };
    #[allow(unreachable_code)]
    plain_i8(a, panel, k, out)
}

/// [`tile_i8`] for rows of 14-bit numbers, given as their upper and lower 7 bits. The sums must fit 32 bits.
#[inline]
pub fn tile_14(rows: [[&[u8]; MR]; 2], panel: &[i8], k: usize, out: &mut [[i32; NR]; MR]) {
    let mut low = [[0; NR]; MR];
    tile_i8(rows[0], panel, k, out);
    tile_i8(rows[1], panel, k, &mut low);
    for (out, low) in out.iter_mut().zip(&low) {
        for (o, l) in out.iter_mut().zip(low) {
            *o = *o * 128 + l;
        }
    }
}

fn plain_f32(a: [&[f32]; MR], panel: &[f32], k: usize, out: &mut [[f32; NR]; MR]) {
    *out = [[0.; NR]; MR];
    for (i, row) in panel.as_chunks::<NR>().0.iter().take(k).enumerate() {
        for (out, a) in out.iter_mut().zip(a) {
            for (o, w) in out.iter_mut().zip(row) {
                *o += a[i] * w;
            }
        }
    }
}

fn plain_i8(a: [&[u8]; MR], panel: &[i8], k: usize, out: &mut [[i32; NR]; MR]) {
    *out = [[0; NR]; MR];
    for (g, group) in panel
        .as_chunks::<{ 4 * NR }>()
        .0
        .iter()
        .take(k / 4)
        .enumerate()
    {
        for (out, a) in out.iter_mut().zip(a) {
            for (o, w) in out.iter_mut().zip(group.as_chunks::<4>().0) {
                for (w, a) in w.iter().zip(&a[4 * g..4 * g + 4]) {
                    *o += i32::from(*w) * i32::from(*a);
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{MR, NR};
    use std::arch::x86_64::*;

    pub fn avx2() -> bool {
        is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
    }
    pub fn avx512() -> bool {
        is_x86_feature_detected!("avx512f")
    }
    pub fn vnni() -> bool {
        avx512() && is_x86_feature_detected!("avx512vnni")
    }

    #[target_feature(enable = "avx512f")]
    pub unsafe fn tile_f32_512(a: [&[f32]; MR], p: &[f32], k: usize, out: &mut [[f32; NR]; MR]) {
        let a = a.map(<[f32]>::as_ptr);
        let mut acc = [_mm512_setzero_ps(); MR];
        for i in 0..k {
            // SAFETY: row i < k of the panel, and number i of each row, as the caller checked.
            unsafe {
                let w = _mm512_loadu_ps(p.as_ptr().add(i * NR));
                for (acc, a) in acc.iter_mut().zip(a) {
                    *acc = _mm512_fmadd_ps(_mm512_set1_ps(*a.add(i)), w, *acc);
                }
            }
        }
        for (out, acc) in out.iter_mut().zip(acc) {
            // SAFETY: 16 floats.
            unsafe { _mm512_storeu_ps(out.as_mut_ptr(), acc) };
        }
    }

    #[target_feature(enable = "avx512f,avx512vnni")]
    pub unsafe fn tile_i8_512(a: [&[u8]; MR], p: &[i8], k: usize, out: &mut [[i32; NR]; MR]) {
        let a = a.map(<[u8]>::as_ptr);
        let mut acc = [_mm512_setzero_si512(); MR];
        for g in 0..k / 4 {
            // SAFETY: group g < k / 4 of the panel, and four numbers of each row, as the caller checked.
            unsafe {
                let w = _mm512_loadu_si512(p.as_ptr().add(g * 4 * NR).cast());
                for (acc, a) in acc.iter_mut().zip(a) {
                    let v = _mm512_set1_epi32(a.add(4 * g).cast::<i32>().read_unaligned());
                    *acc = _mm512_dpbusd_epi32(*acc, v, w);
                }
            }
        }
        for (out, acc) in out.iter_mut().zip(acc) {
            // SAFETY: 16 integers.
            unsafe { _mm512_storeu_si512(out.as_mut_ptr().cast(), acc) };
        }
    }

    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn tile_f32_256(a: [&[f32]; MR], p: &[f32], k: usize, out: &mut [[f32; NR]; MR]) {
        for (a, out) in a.as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<4>().0) {
            let mut acc = [[_mm256_setzero_ps(); 2]; 4];
            for i in 0..k {
                // SAFETY: as in `tile_f32_512`.
                unsafe {
                    let w0 = _mm256_loadu_ps(p.as_ptr().add(i * NR));
                    let w1 = _mm256_loadu_ps(p.as_ptr().add(i * NR + 8));
                    for (acc, a) in acc.iter_mut().zip(a) {
                        let v = _mm256_set1_ps(*a.get_unchecked(i));
                        acc[0] = _mm256_fmadd_ps(v, w0, acc[0]);
                        acc[1] = _mm256_fmadd_ps(v, w1, acc[1]);
                    }
                }
            }
            for (out, acc) in out.iter_mut().zip(acc) {
                // SAFETY: 16 floats.
                unsafe {
                    _mm256_storeu_ps(out.as_mut_ptr(), acc[0]);
                    _mm256_storeu_ps(out.as_mut_ptr().add(8), acc[1]);
                }
            }
        }
    }

    #[target_feature(enable = "avx2")]
    pub unsafe fn tile_i8_256(a: [&[u8]; MR], p: &[i8], k: usize, out: &mut [[i32; NR]; MR]) {
        let ones = _mm256_set1_epi16(1);
        for (a, out) in a.as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<4>().0) {
            let mut acc = [[_mm256_setzero_si256(); 2]; 4];
            for g in 0..k / 4 {
                // SAFETY: as in `tile_i8_512`.
                unsafe {
                    let w0 = _mm256_loadu_si256(p.as_ptr().add(g * 4 * NR).cast());
                    let w1 = _mm256_loadu_si256(p.as_ptr().add(g * 4 * NR + 32).cast());
                    for (acc, a) in acc.iter_mut().zip(a) {
                        let v = a.as_ptr().add(4 * g).cast::<i32>().read_unaligned();
                        let v = _mm256_set1_epi32(v);
                        let pairs = [_mm256_maddubs_epi16(v, w0), _mm256_maddubs_epi16(v, w1)];
                        for (acc, pairs) in acc.iter_mut().zip(pairs) {
                            *acc = _mm256_add_epi32(*acc, _mm256_madd_epi16(pairs, ones));
                        }
                    }
                }
            }
            for (out, acc) in out.iter_mut().zip(acc) {
                // SAFETY: 16 integers.
                unsafe {
                    _mm256_storeu_si256(out.as_mut_ptr().cast(), acc[0]);
                    _mm256_storeu_si256(out.as_mut_ptr().add(8).cast(), acc[1]);
                }
            }
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod neon {
    use super::{MR, NR};
    use std::arch::aarch64::*;

    pub fn dotprod() -> bool {
        std::arch::is_aarch64_feature_detected!("dotprod")
    }

    pub unsafe fn tile_f32(a: [&[f32]; MR], p: &[f32], k: usize, out: &mut [[f32; NR]; MR]) {
        let a = a.map(<[f32]>::as_ptr);
        // SAFETY: row i < k of the panel and number i of each row, as the caller checked; 16 floats a row of `out`.
        unsafe {
            let mut acc = [[vdupq_n_f32(0.); 4]; MR];
            for i in 0..k {
                let at = p.as_ptr().add(i * NR);
                let w: [_; 4] = std::array::from_fn(|c| vld1q_f32(at.add(4 * c)));
                for (acc, a) in acc.iter_mut().zip(a) {
                    let v = vld1q_dup_f32(a.add(i));
                    for (acc, w) in acc.iter_mut().zip(w) {
                        *acc = vfmaq_f32(*acc, w, v);
                    }
                }
            }
            for (out, acc) in out.iter_mut().zip(acc) {
                for (c, acc) in acc.into_iter().enumerate() {
                    vst1q_f32(out.as_mut_ptr().add(4 * c), acc);
                }
            }
        }
    }

    #[target_feature(enable = "dotprod")]
    pub unsafe fn tile_i8(a: [&[u8]; MR], p: &[i8], k: usize, out: &mut [[i32; NR]; MR]) {
        let a = a.map(<[u8]>::as_ptr);
        // SAFETY: group g < k / 4 of the panel and four numbers of each row, as the caller checked.
        unsafe {
            let mut acc = [[vdupq_n_s32(0); 4]; MR];
            for g in 0..k / 4 {
                let at = p.as_ptr().add(g * 4 * NR);
                let w: [_; 4] = std::array::from_fn(|c| vld1q_s8(at.add(16 * c)));
                for (acc, a) in acc.iter_mut().zip(a) {
                    let v = a.add(4 * g).cast::<i32>().read_unaligned();
                    let v = vreinterpretq_s8_s32(vdupq_n_s32(v));
                    for (acc, w) in acc.iter_mut().zip(w) {
                        *acc = vdotq_s32(*acc, w, v);
                    }
                }
            }
            for (out, acc) in out.iter_mut().zip(acc) {
                for (c, acc) in acc.into_iter().enumerate() {
                    vst1q_s32(out.as_mut_ptr().add(4 * c), acc);
                }
            }
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod wasm {
    use super::{MR, NR};
    use std::arch::wasm32::*;

    pub unsafe fn tile_f32(a: [&[f32]; MR], p: &[f32], k: usize, out: &mut [[f32; NR]; MR]) {
        let a = a.map(<[f32]>::as_ptr);
        // SAFETY: row i < k of the panel and number i of each row, as the caller checked; 16 floats a row of `out`.
        unsafe {
            let mut acc = [[f32x4_splat(0.); 4]; MR];
            for i in 0..k {
                let at = p.as_ptr().add(i * NR);
                let w: [_; 4] = std::array::from_fn(|c| v128_load(at.add(4 * c).cast()));
                for (acc, a) in acc.iter_mut().zip(a) {
                    let v = v128_load32_splat(a.add(i).cast());
                    for (acc, w) in acc.iter_mut().zip(w) {
                        *acc = f32x4_add(*acc, f32x4_mul(w, v));
                    }
                }
            }
            for (out, acc) in out.iter_mut().zip(acc) {
                for (c, acc) in acc.into_iter().enumerate() {
                    v128_store(out.as_mut_ptr().add(4 * c).cast(), acc);
                }
            }
        }
    }

    /// Four products an instruction, as the processor's own dot product does: several times as fast as the sums
    /// written out below.
    ///
    /// Relaxed SIMD is switched on for this function alone: switched on for the whole build, libraries use their own
    /// relaxed instructions, whose answers do differ between processors.
    #[cfg(feature = "relaxed-simd")]
    #[target_feature(enable = "relaxed-simd")]
    pub unsafe fn tile_i8(a: [&[u8]; MR], p: &[i8], k: usize, out: &mut [[i32; NR]; MR]) {
        let a = a.map(<[u8]>::as_ptr);
        let mut acc = [[i32x4_splat(0); 4]; MR];
        for g in 0..k / 4 {
            // SAFETY: group g < k / 4 of the panel and four numbers of each row, as the caller checked.
            unsafe {
                let at = p.as_ptr().add(g * 4 * NR);
                // Written out: a closure's loads would not be built into this function.
                let w = [
                    v128_load(at.cast()),
                    v128_load(at.add(16).cast()),
                    v128_load(at.add(32).cast()),
                    v128_load(at.add(48).cast()),
                ];
                for (acc, a) in acc.iter_mut().zip(a) {
                    let v = v128_load32_splat(a.add(4 * g).cast());
                    for (acc, w) in acc.iter_mut().zip(w) {
                        // `v`, 0 to 127, is the operand that must not have its high bit set.
                        *acc = i32x4_relaxed_dot_i8x16_i7x16_add(w, v, *acc);
                    }
                }
            }
        }
        for (out, acc) in out.iter_mut().zip(acc) {
            for (c, acc) in acc.into_iter().enumerate() {
                // SAFETY: 4 integers, at column 4c < NR.
                unsafe { v128_store(out.as_mut_ptr().add(4 * c).cast(), acc) };
            }
        }
    }

    /// Eight columns at a time, so that their sums stay in registers: two for every four columns, each lane the first
    /// or the second half of a column's products, added up at the end.
    #[cfg(not(feature = "relaxed-simd"))]
    pub unsafe fn tile_i8(a: [&[u8]; MR], p: &[i8], k: usize, out: &mut [[i32; NR]; MR]) {
        let a = a.map(<[u8]>::as_ptr);
        for half in 0..2 {
            let mut acc = [[[i32x4_splat(0); 2]; 2]; MR];
            // SAFETY: groups g and, if there is one, g + 1 < k / 4 of the panel, and four numbers of each row for
            // each, as the caller checked.
            unsafe {
                for g in (0..k / 4).step_by(2) {
                    let next = usize::from(g + 1 < k / 4);
                    let at = |c| p.as_ptr().add((g * 4 + 2 * half + c) * 16);
                    let w = [0, 1].map(|c| {
                        let after = v128_load(at(c + 4 * next).cast());
                        [v128_load(at(c).cast()), after]
                    });
                    for (acc, a) in acc.iter_mut().zip(a) {
                        let v = v128_load32_splat(a.add(4 * g).cast());
                        let after = v128_load32_splat(a.add(4 * (g + next)).cast());
                        // Past the last group there is nothing to add.
                        let after = v128_and(after, i8x16_splat(-(next as i8)));
                        for (acc, w) in acc.iter_mut().zip(w) {
                            // Two products fit 16 bits.
                            let low = i16x8_add(
                                i16x8_extmul_low_i8x16(w[0], v),
                                i16x8_extmul_low_i8x16(w[1], after),
                            );
                            let high = i16x8_add(
                                i16x8_extmul_high_i8x16(w[0], v),
                                i16x8_extmul_high_i8x16(w[1], after),
                            );
                            acc[0] = i32x4_add(acc[0], i32x4_extadd_pairwise_i16x8(low));
                            acc[1] = i32x4_add(acc[1], i32x4_extadd_pairwise_i16x8(high));
                        }
                    }
                }
            }
            for (out, acc) in out.iter_mut().zip(acc) {
                let columns = out[half * 8..].as_chunks_mut::<4>().0;
                for (out, [low, high]) in columns.iter_mut().zip(acc) {
                    let first = i32x4_shuffle::<0, 2, 4, 6>(low, high);
                    let second = i32x4_shuffle::<1, 3, 5, 7>(low, high);
                    // SAFETY: 4 integers.
                    unsafe { v128_store(out.as_mut_ptr().cast(), i32x4_add(first, second)) };
                }
            }
        }
    }
}

/// Panics unless this build's kernels give what the plain ones do, on odd and even numbers of groups and on the
/// largest numbers there are, which come nearest to overflowing. Public so that the WebAssembly builds can run it too
/// (scripts/test-kernel.mjs).
#[doc(hidden)]
pub fn check() {
    for k in [4, 8, 12, 64, 1028] {
        let mixed = |i: usize| (i * 37 % 128) as u8;
        for pick in [mixed, |_| 127] {
            let rows: Vec<u8> = (0..MR * k).map(pick).collect();
            let panel: Vec<i8> = (0..NR * k)
                .map(|i| {
                    if rows[0] == 127 {
                        -127
                    } else {
                        (i * 73 % 255) as i8
                    }
                })
                .map(|v: i8| v.max(-127))
                .collect();
            let a = std::array::from_fn(|r| &rows[r * k..][..k]);
            let (mut got, mut want) = ([[1; NR]; MR], [[2; NR]; MR]);
            tile_i8(a, &panel, k, &mut got);
            plain_i8(a, &panel, k, &mut want);
            assert_eq!(got, want, "{k}");

            // Small whole numbers, which floats hold exactly in any order.
            let rows: Vec<f32> = rows.iter().map(|&v| f32::from(v)).collect();
            let panel: Vec<f32> = panel.iter().map(|&v| f32::from(v)).collect();
            let a = std::array::from_fn(|r| &rows[r * k..][..k]);
            let (mut got, mut want) = ([[1.; NR]; MR], [[2.; NR]; MR]);
            tile_f32(a, &panel, k, &mut got);
            plain_f32(a, &panel, k, &mut want);
            assert_eq!(got, want, "{k}");
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_kernel_is_the_plain_one() {
        super::check();
    }
}
