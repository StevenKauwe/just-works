//! Pieces of text in the order people read them: column by column, line by line.
use crate::find::Point;
use crate::read::Piece;

/// Places looked at for the gap between two columns.
const PLACES: usize = 256;
/// A column has this many lines at least, and they are this many times as long as they are high: cells of a table,
/// which are read across, aren't.
const LINES: usize = 3;
const LONG: f64 = 8.0;
/// Two pieces are on one line if their middles are this close, in heights, and one line if the gap between them is
/// also no wider than this.
const LEVEL: f64 = 0.5;
const APART: f64 = 1.2;

/// A piece's box with the page's text level.
#[derive(Clone, Copy, Debug)]
struct Level {
    left: f64,
    right: f64,
    middle: f64,
    height: f64,
}

/// The pieces in lines, in reading order. `along` is the direction most of the text reads in.
pub(crate) fn order(pieces: Vec<Piece>, along: Point) -> Vec<Vec<Piece>> {
    let level: Vec<Level> = pieces.iter().map(|p| level(p, along)).collect();
    let mut all: Vec<usize> = (0..pieces.len()).collect();
    all.sort_by(|&a, &b| level[a].middle.total_cmp(&level[b].middle));
    let mut lines = Vec::new();
    arrange(&level, &all, &mut lines);
    let mut pieces: Vec<Option<Piece>> = pieces.into_iter().map(Some).collect();
    let mut take = |line: Vec<usize>| line.iter().filter_map(|&i| pieces[i].take()).collect();
    lines.into_iter().map(&mut take).collect()
}

fn level(piece: &Piece, (ax, ay): Point) -> Level {
    let slab = piece.slab;
    let (w, h) = (slab.width, slab.height);
    let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| {
        let (x, y) = slab.at(x, y);
        (x * ax + y * ay, y * ax - x * ay)
    });
    let low = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::MAX, f64::min);
    let high = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::MIN, f64::max);
    Level {
        left: low(|c| c.0),
        right: high(|c| c.0),
        middle: (low(|c| c.1) + high(|c| c.1)) / 2.0,
        height: high(|c| c.1) - low(|c| c.1),
    }
}

/// Put `some`, from the top down, in order: what is above two columns, the left one, the right one, what is below.
fn arrange(level: &[Level], some: &[usize], lines: &mut Vec<Vec<usize>>) {
    let Some((from, to, x)) = columns(level, some) else {
        return rows(level, some, lines);
    };
    let (left, right): (Vec<usize>, Vec<usize>) =
        some[from..to].iter().partition(|&&i| level[i].right <= x);
    for part in [&some[..from], &left, &right, &some[to..]] {
        arrange(level, part, lines);
    }
}

/// The longest run of pieces with a gap all the way down between two columns, and where the gap is.
fn columns(level: &[Level], some: &[usize]) -> Option<(usize, usize, f64)> {
    let left = some.iter().map(|&i| level[i].left).fold(f64::MAX, f64::min);
    let right = some
        .iter()
        .map(|&i| level[i].right)
        .fold(f64::MIN, f64::max);
    let mut best = None;
    for place in 1..PLACES {
        let x = left + (right - left) * place as f64 / PLACES as f64;
        let mut from = 0;
        for to in 0..=some.len() {
            let crossed = some
                .get(to)
                .is_none_or(|&i| level[i].left < x && level[i].right > x);
            if crossed {
                let longest = best.map_or(0, |(from, to, _)| to - from);
                if to - from > longest && two(level, &some[from..to], x) {
                    best = Some((from, to, x));
                }
                from = to + 1;
            }
        }
    }
    best
}

/// Whether these are two columns, left and right of `x`: each has lines enough, mostly long ones, and they stand side
/// by side.
fn two(level: &[Level], some: &[usize], x: f64) -> bool {
    let (left, right): (Vec<Level>, Vec<Level>) =
        some.iter().map(|&i| level[i]).partition(|l| l.right <= x);
    let long = |side: &[Level]| {
        let long = |l: &&Level| l.right - l.left > LONG * l.height;
        side.len() >= LINES && 2 * side.iter().filter(long).count() > side.len()
    };
    // Each is from the top down.
    let span = |side: &[Level]| (side[0].middle, side[side.len() - 1].middle);
    long(&left) && long(&right) && {
        let (a, b) = (span(&left), span(&right));
        a.1.min(b.1) - a.0.max(b.0) > 0.5 * (a.1 - a.0).min(b.1 - b.0)
    }
}

fn rows(level: &[Level], some: &[usize], lines: &mut Vec<Vec<usize>>) {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for &i in some {
        let l = level[i];
        let same = |row: &Vec<usize>| {
            let r = level[row[row.len() - 1]];
            l.middle - r.middle < LEVEL * l.height.min(r.height)
        };
        match rows.last_mut() {
            Some(row) if same(row) => row.push(i),
            _ => rows.push(vec![i]),
        }
    }
    for mut row in rows {
        row.sort_by(|&a, &b| level[a].left.total_cmp(&level[b].left));
        let mut before: Option<Level> = None;
        for i in row {
            let l = level[i];
            let one = |b: Level| l.left - b.right < APART * l.height.min(b.height);
            match lines.last_mut() {
                Some(line) if before.is_some_and(one) => line.push(i),
                _ => lines.push(vec![i]),
            }
            before = Some(l);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find::Slab;

    /// Pieces at (left, top) with a width, 10 high, named by their order; what comes back is the lines of those names.
    fn ordered(at: &[(f64, f64, f64)], along: Point) -> Vec<Vec<usize>> {
        let pieces = at
            .iter()
            .map(|&(x, y, w)| {
                let (x, y) = (x + w / 2.0, y + 5.0);
                Piece {
                    slab: Slab {
                        centre: (x * along.0 - y * along.1, x * along.1 + y * along.0),
                        along,
                        width: w,
                        height: 10.0,
                    },
                    words: Vec::new(),
                }
            })
            .collect();
        let name = |p: &Piece| {
            let (x, y) = p.slab.centre;
            let (x, y) = (x * along.0 + y * along.1, y * along.0 - x * along.1);
            at.iter()
                .position(|a| (a.0 + a.2 / 2.0 - x).abs() < 1e-6 && (a.1 + 5.0 - y).abs() < 1e-6)
                .unwrap()
        };
        let lines = order(pieces, along);
        lines.iter().map(|l| l.iter().map(name).collect()).collect()
    }

    fn each(names: impl IntoIterator<Item = usize>) -> Vec<Vec<usize>> {
        names.into_iter().map(|n| vec![n]).collect()
    }

    #[test]
    fn columns_are_read_one_after_the_other_between_what_spans_them() {
        let mut at = vec![(0.0, 0.0, 420.0)];
        for row in 1..=5 {
            at.push((0.0, 14.0 * row as f64, 200.0));
            at.push((220.0, 14.0 * row as f64 + 3.0, 200.0));
        }
        at.push((0.0, 90.0, 420.0));
        let want = each([0, 1, 3, 5, 7, 9, 2, 4, 6, 8, 10, 11]);
        assert_eq!(ordered(&at, (1.0, 0.0)), want);
        // Tilted, upside down and sideways it is the same page.
        let turn = |degrees: f64| (degrees.to_radians().cos(), degrees.to_radians().sin());
        for degrees in [2.0, -3.0, 90.0, 180.0, 271.0] {
            assert_eq!(ordered(&at, turn(degrees)), want, "{degrees}");
        }
    }

    #[test]
    fn a_table_is_read_across() {
        let at: Vec<_> = (0..5)
            .flat_map(|row| (0..3).map(move |c| (150.0 * c as f64, 14.0 * row as f64, 50.0)))
            .collect();
        assert_eq!(ordered(&at, (1.0, 0.0)), each(0..15));
    }

    #[test]
    fn pieces_close_together_are_one_line() {
        let at = [
            (0.0, 0.0, 50.0),
            (58.0, 1.0, 50.0),
            (140.0, 0.0, 50.0),
            (0.0, 20.0, 50.0),
        ];
        assert_eq!(ordered(&at, (1.0, 0.0)), [vec![0, 1], vec![2], vec![3]]);
        assert!(ordered(&[], (1.0, 0.0)).is_empty());
    }
}
