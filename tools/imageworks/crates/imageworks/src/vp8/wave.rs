//! Macroblock rows that depend on the row above, advanced together.
use rayon::Scope;
use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};

/// Run `f(row, columns, line)` over every row from left to right, `step` columns at a time, many rows at once.
///
/// `line` has one entry per column for what a row leaves the row below. `f` may use the entries from the one before
/// its columns to the one after: the row above is always done with those, and the row below hasn't come to them. So
/// the result never depends on the number of threads, and no lock is ever waited for.
pub(super) fn advance<R: Send, T: Send>(
    rows: Vec<R>,
    line: Vec<T>,
    step: usize,
    f: impl Fn(&mut R, Range<usize>, &[Mutex<T>]) + Sync,
) {
    let (cols, steps) = (line.len(), line.len().div_ceil(step));
    let wave = Wave {
        cols,
        step,
        steps,
        // A step waits for the one before it, and for the one above and to the right.
        waits: (0..rows.len() * steps)
            .map(|i| AtomicU8::new(u8::from(i >= steps) + u8::from(i % steps > 0)))
            .collect(),
        rows: rows.into_iter().map(Mutex::new).collect(),
        line: line.into_iter().map(Mutex::new).collect(),
        f,
    };
    rayon::scope(|scope| wave.run(scope, 0, 0));
}

struct Wave<R, T, F> {
    cols: usize,
    step: usize,
    steps: usize,
    waits: Vec<AtomicU8>,
    rows: Vec<Mutex<R>>,
    line: Vec<Mutex<T>>,
    f: F,
}

impl<R: Send, T: Send, F: Fn(&mut R, Range<usize>, &[Mutex<T>]) + Sync> Wave<R, T, F> {
    fn run<'s>(&'s self, scope: &Scope<'s>, row: usize, mut at: usize) {
        let ready = |row: usize, at: usize| {
            self.waits[row * self.steps + at].fetch_sub(1, Ordering::AcqRel) == 1
        };
        loop {
            let columns = at * self.step..((at + 1) * self.step).min(self.cols);
            (self.f)(&mut self.rows[row].lock().unwrap(), columns, &self.line);
            let last = at + 1 == self.steps;
            if row + 1 < self.rows.len() {
                // The last step has none to its right, so it frees two.
                for below in at.saturating_sub(1)..at + usize::from(last) {
                    if ready(row + 1, below) {
                        scope.spawn(move |scope| self.run(scope, row + 1, below));
                    }
                }
            }
            if last || !ready(row, at + 1) {
                return;
            }
            at += 1;
        }
    }
}
