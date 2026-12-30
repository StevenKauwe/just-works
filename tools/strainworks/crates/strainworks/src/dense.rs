//! Small full matrices, row by row.

/// The inverse of a symmetric positive definite matrix of `n` rows, or `None` when it isn't one.
pub fn inverse(mut a: Vec<f64>, n: usize) -> Option<Vec<f64>> {
    // Gauss-Jordan in place; a positive definite matrix needs no pivoting.
    let mut row = vec![0.0; n];
    for k in 0..n {
        let d = a[k * n + k];
        if d <= 0.0 || !d.is_finite() {
            return None;
        }
        row.copy_from_slice(&a[k * n..(k + 1) * n]);
        row[k] = 1.0;
        row.iter_mut().for_each(|v| *v /= d);
        for (i, line) in a.chunks_exact_mut(n).enumerate() {
            if i == k {
                line.copy_from_slice(&row);
                continue;
            }
            let f = std::mem::replace(&mut line[k], 0.0);
            if f != 0.0 {
                line.iter_mut().zip(&row).for_each(|(v, r)| *v -= f * r);
            }
        }
    }
    Some(a)
}

/// The same for a matrix that may let some directions go free: those are left out, and come out as zero.
pub fn loose(mut a: Vec<f64>, n: usize, least: f64) -> Vec<f64> {
    let first: Vec<f64> = (0..n).map(|k| a[k * n + k]).collect();
    let most = first.iter().copied().fold(0.0, f64::max);
    let mut row = vec![0.0; n];
    let mut out = vec![false; n];
    for k in 0..n {
        let d = a[k * n + k];
        if d.is_nan() || d <= least * first[k].max(most * 1e-6) {
            out[k] = true;
            // Out of the way of the others: its row and column take no part.
            (0..n).for_each(|i| {
                a[i * n + k] = 0.0;
                a[k * n + i] = 0.0;
            });
            continue;
        }
        row.copy_from_slice(&a[k * n..(k + 1) * n]);
        row[k] = 1.0;
        row.iter_mut().for_each(|v| *v /= d);
        let step = |(i, line): (usize, &mut [f64])| {
            if i == k {
                line.copy_from_slice(&row);
                return;
            }
            let f = std::mem::replace(&mut line[k], 0.0);
            if f != 0.0 {
                line.iter_mut().zip(&row).for_each(|(v, r)| *v -= f * r);
            }
        };
        if n > 200 {
            use rayon::prelude::*;
            a.par_chunks_exact_mut(n)
                .enumerate()
                .with_min_len(32)
                .for_each(step);
        } else {
            a.chunks_exact_mut(n).enumerate().for_each(step);
        }
    }
    for k in (0..n).filter(|k| out[*k]) {
        (0..n).for_each(|i| {
            a[i * n + k] = 0.0;
            a[k * n + i] = 0.0;
        });
    }
    a
}
