//! Partition the continuous relaxation, leaving integer search and validation
//! on the caller. Coupling through guarded or non-linear constraints is safe:
//! those constraints were relaxed, and all candidates still face the checker.
use super::{Certificate, Row, SCALE, Simplex, Status};
use crate::{Domain, Stats};
use rayon::prelude::*;

#[derive(Default)]
struct Block {
    columns: Vec<usize>,
    rows: Vec<usize>,
}
fn find(parents: &mut [usize], mut v: usize) -> usize {
    while parents[v] != v {
        parents[v] = parents[parents[v]];
        v = parents[v];
    }
    v
}
fn partition(n: usize, rows: &[Row]) -> Option<Vec<Block>> {
    // Avoid starting a pool or copying tiny LPs. A row with no variables
    // may itself be a contradiction. Leave those to the ordinary path.
    if n < 256 || rows.len() < 2 {
        return None;
    }
    let mut parents: Vec<_> = (0..n).collect();
    for row in rows {
        let (&(first, _), rest) = row.terms.split_first()?;
        let root = find(&mut parents, first);
        for &(v, _) in rest {
            let other = find(&mut parents, v);
            parents[other] = root;
        }
    }
    let mut ids = vec![usize::MAX; n];
    let mut blocks = Vec::<Block>::new();
    let mut owner = vec![0; n];
    for (v, slot) in owner.iter_mut().enumerate() {
        let r = find(&mut parents, v);
        if ids[r] == usize::MAX {
            ids[r] = blocks.len();
            blocks.push(Block::default());
        }
        *slot = ids[r];
        blocks[*slot].columns.push(v);
    }
    if blocks.len() < 2 {
        return None;
    }
    for (i, row) in rows.iter().enumerate() {
        blocks[owner[row.terms[0].0]].rows.push(i)
    }
    // Pack small independent blocks together to amortize allocations.
    let mut tiny = Block::default();
    blocks.retain(|b| {
        if b.columns.len() >= 64 {
            return true;
        }
        tiny.columns.extend(&b.columns);
        tiny.rows.extend(&b.rows);
        false
    });
    if !tiny.columns.is_empty() {
        blocks.push(tiny)
    }
    if blocks.len() < 2 {
        return None;
    }
    blocks.sort_by_key(|b| std::cmp::Reverse(b.columns.len()));
    Some(blocks)
}

pub(crate) fn solve(
    vars: &[Domain],
    rows: &[Row],
    cost: &[i128],
    threads: Option<usize>,
    stats: &mut Stats,
    expired: impl Fn() -> bool + Sync,
) -> Option<(Certificate, Vec<i64>)> {
    let blocks = partition(vars.len(), rows)?;
    let mut local = vec![0; vars.len()];
    for b in &blocks {
        for (j, &v) in b.columns.iter().enumerate() {
            local[v] = j
        }
    }
    let run = |b: &Block| {
        let bounds: Vec<_> = b.columns.iter().map(|&v| vars[v]).collect();
        let objective: Vec<_> = b.columns.iter().map(|&v| cost[v]).collect();
        let sub: Vec<_> = b
            .rows
            .iter()
            .map(|&i| {
                let r = &rows[i];
                Row {
                    lo: r.lo,
                    hi: r.hi,
                    terms: r.terms.iter().map(|&(v, c)| (local[v], c)).collect(),
                }
            })
            .collect();
        let mut lp = Simplex::new(&bounds, &sub, &objective)?;
        let mut counters = Stats::default();
        if lp.optimize(&bounds, &sub, &mut counters, &expired) != Status::Optimal {
            return None;
        }
        Some((lp.certify(&sub)?, lp.candidate(), counters))
    };
    let jobs = if threads == Some(1) {
        1
    } else {
        threads
            .unwrap_or(usize::MAX)
            .min(blocks.len())
            .min(rayon::current_num_threads())
    };
    stats.workers = stats.workers.max(jobs);
    // Bound work even in a larger host pool. Keeping the input order fixed
    // makes the merged hints and proof independent of completion order.
    let mut results: Vec<_> = (0..blocks.len()).map(|_| None).collect();
    if jobs <= 1 {
        for (r, b) in results.iter_mut().zip(&blocks) {
            *r = run(b);
        }
    } else if jobs == rayon::current_num_threads() {
        results
            .par_iter_mut()
            .zip(&blocks)
            .for_each(|(r, b)| *r = run(b));
    } else {
        let width = blocks.len().div_ceil(jobs);
        results
            .par_chunks_mut(width)
            .zip(blocks.par_chunks(width))
            .for_each(|(rs, bs)| {
                for (r, b) in rs.iter_mut().zip(bs) {
                    *r = run(b);
                }
            });
    }
    let mut x = vec![0; vars.len()];
    let mut prices = vec![0; vars.len() + rows.len()];
    let mut scaled = 0i128;
    for (b, result) in blocks.iter().zip(results) {
        let (cert, values, counters) = result?;
        stats.pivots += counters.pivots;
        stats.lp_solves += counters.lp_solves;
        for (j, &v) in b.columns.iter().enumerate() {
            x[v] = values[j];
            prices[v] = cert.cost[j];
        }
        for (k, &i) in b.rows.iter().enumerate() {
            prices[vars.len() + i] = cert.cost[b.columns.len() + k];
        }
        scaled = scaled.checked_add(cert.scaled)?;
    }
    if scaled.unsigned_abs() > (i128::MAX / 2) as u128 {
        return None;
    }
    Some((
        Certificate {
            bound: -(-scaled).div_euclid(SCALE),
            cost: prices,
            scaled,
        },
        x,
    ))
}
