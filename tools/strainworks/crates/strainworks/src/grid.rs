//! Boxes that share corners.
use rayon::prelude::*;

/// No such neighbour.
pub const NONE: u32 = u32::MAX;

/// Sorts by z, then y, then x.
fn key([x, y, z]: [u32; 3]) -> u64 {
    u64::from(z) << 42 | u64::from(y) << 21 | u64::from(x)
}

fn bit(n: usize, k: usize) -> u32 {
    (n >> k & 1) as u32
}

/// Boxes and their corners.
pub struct Grid {
    /// Where the corners are, sorted.
    pub nodes: Vec<[u32; 3]>,
    /// The eight corners of each box.
    pub corners: Vec<[u32; 8]>,
    /// The boxes around each node: in place `c`, the one whose corner `c` it is.
    pub around: Vec<[u32; 8]>,
}

impl Grid {
    pub fn new(boxes: &[[u32; 3]]) -> Grid {
        let mut nodes: Vec<[u32; 3]> = boxes
            .par_iter()
            .flat_map_iter(|b| (0..8).map(move |c| std::array::from_fn(|k| b[k] + bit(c, k))))
            .collect();
        nodes.par_sort_unstable_by_key(|n| key(*n));
        nodes.dedup();
        let find = |n: [u32; 3]| {
            nodes
                .binary_search_by_key(&key(n), |m| key(*m))
                .map_or(NONE, |i| i as u32)
        };
        let corners: Vec<[u32; 8]> = boxes
            .par_iter()
            .map(|b| std::array::from_fn(|c| find(std::array::from_fn(|k| b[k] + bit(c, k)))))
            .collect();
        let mut around = vec![[NONE; 8]; nodes.len()];
        for (e, corners) in corners.iter().enumerate() {
            for (c, &n) in corners.iter().enumerate() {
                around[n as usize][c] = e as u32;
            }
        }
        Grid {
            nodes,
            corners,
            around,
        }
    }
}
