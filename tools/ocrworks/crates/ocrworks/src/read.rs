//! What a piece of text says. The recognition network takes it drawn level and 48 pixels high and gives, for each few
//! columns, how likely every character is; the best of each run of columns are the letters. Where each word starts and
//! ends is then looked up in the ink, which says it more exactly than the network does.
use crate::find::{Point, Slab};
use crate::{Error, Image, run};
use rayon::prelude::*;
use rten::Model;
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};
use std::sync::LazyLock;

/// The height the network takes, in pixels.
const HIGH: usize = 48;
/// How wide a piece is drawn for its height. The network's work grows with the columns: 15% fewer read as well on our
/// test pages (96.9% of the words of the ten hardest, either way), 30% fewer lose 5 words in 100.
const NARROWED: f64 = 0.85;
/// The most columns a piece is drawn with: some 200 letters. A longer one is squeezed.
const WIDEST: usize = 4800;
/// Columns read at once, those that fill up the shorter pieces included: the memory a batch takes grows with them.
const TOGETHER: usize = 12_000;
/// Blank rows inside a letter: under the dot of an i, or an accent on a capital.
const INSIDE: usize = 4;

/// The recognition network's characters, a line each: its class 0 is no letter at all, the last one a space.
static ALPHABET: LazyLock<Vec<&str>> =
    LazyLock::new(|| include_str!("alphabet.txt").lines().collect());

/// A word as it stands in its piece.
#[derive(Clone, Debug)]
pub(crate) struct Word {
    pub text: String,
    /// The sum over its letters of how sure the network is, from 0 to 1.
    pub sure: f32,
    pub letters: usize,
    /// Its corners in the image: top left, top right, bottom right, bottom left, as it reads.
    pub corners: [Point; 4],
}

/// A piece of text, read.
#[derive(Clone, Debug)]
pub(crate) struct Piece {
    pub slab: Slab,
    pub words: Vec<Word>,
}

impl Piece {
    /// How sure the network is of a letter here, on average; 0 when there is none.
    pub fn sure(&self) -> f32 {
        let letters: usize = self.words.iter().map(|w| w.letters).sum();
        self.words.iter().map(|w| w.sure).sum::<f32>() / letters.max(1) as f32
    }
}

/// A piece drawn level: `HIGH` rows of blue, green and red.
struct Drawn {
    width: usize,
    pixels: Vec<[f32; 3]>,
}

/// The columns a piece is drawn with.
fn columns(slab: &Slab) -> usize {
    let width = HIGH as f64 * NARROWED * slab.width / slab.height;
    (width.ceil() as usize).clamp(16, WIDEST)
}

fn draw(image: &Image, slab: &Slab) -> Drawn {
    let width = columns(slab);
    let step = (slab.width / width as f64, slab.height / HIGH as f64);
    let (ax, ay) = slab.along;
    let mut pixels = Vec::with_capacity(width * HIGH);
    for y in 0..HIGH {
        for x in 0..width {
            let at = slab.at(x as f64 * step.0, y as f64 * step.1);
            let [r, g, b] = image.mean(at, (ax * step.0, ay * step.0), (-ay * step.1, ax * step.1));
            pixels.push([b, g, r]);
        }
    }
    Drawn { width, pixels }
}

/// A letter the network saw: the character, how sure it is, and the column it is strongest at.
#[derive(Clone, Copy)]
struct Letter {
    text: &'static str,
    sure: f32,
    column: f32,
}

/// Read each of `slabs`, which face the way their text reads.
pub(crate) fn read(network: &Model, image: &Image, slabs: &[Slab]) -> Result<Vec<Piece>, Error> {
    let mut order: Vec<usize> = (0..slabs.len()).collect();
    order.sort_by_key(|&i| columns(&slabs[i]));
    // Pieces of like width go together, as a batch is as wide as its widest.
    let mut batches: Vec<Vec<usize>> = Vec::new();
    for i in order {
        let columns = columns(&slabs[i]);
        match batches.last_mut() {
            Some(batch) if (batch.len() + 1) * columns <= TOGETHER => batch.push(i),
            _ => batches.push(vec![i]),
        }
    }
    let read: Vec<Vec<(usize, Piece)>> = batches
        .par_iter()
        .map(|batch| {
            let drawn: Vec<Drawn> = batch.iter().map(|&i| draw(image, &slabs[i])).collect();
            let letters = recognise(network, &drawn)?;
            let pieces = batch.iter().zip(drawn).zip(letters);
            Ok(pieces
                .map(|((&i, drawn), letters)| {
                    let words = words(&drawn, &slabs[i], &letters);
                    (
                        i,
                        Piece {
                            slab: slabs[i],
                            words,
                        },
                    )
                })
                .collect())
        })
        .collect::<Result<_, Error>>()?;
    let mut pieces: Vec<(usize, Piece)> = read.into_iter().flatten().collect();
    pieces.sort_by_key(|p| p.0);
    Ok(pieces.into_iter().map(|p| p.1).collect())
}

fn recognise(network: &Model, drawn: &[Drawn]) -> Result<Vec<Vec<Letter>>, Error> {
    let width = drawn.iter().map(|d| d.width).max().unwrap_or(1);
    // What fills up the shorter ones is a middle grey, which is 0 here.
    let mut data = vec![0f32; drawn.len() * 3 * HIGH * width];
    for (piece, d) in data.chunks_mut(3 * HIGH * width).zip(drawn) {
        for (c, channel) in piece.chunks_mut(HIGH * width).enumerate() {
            for (row, from) in channel.chunks_mut(width).zip(d.pixels.chunks(d.width)) {
                for (to, pixel) in row.iter_mut().zip(from) {
                    *to = pixel[c] / 127.5 - 1.0;
                }
            }
        }
    }
    let input = Tensor::from_data(&[drawn.len(), 3, HIGH, width], data);
    let out: NdTensor<f32, 3> = run(network, input)?;
    let [_, steps, classes] = out.shape();
    if classes != ALPHABET.len() + 2 {
        return Err(Error::Ocr(format!("the network has {classes} characters")));
    }
    let out = out.to_vec();
    let step = width as f32 / steps as f32;
    Ok(out
        .chunks(steps * classes)
        .map(|piece| letters(piece, classes, step))
        .collect())
}

/// The letters in a piece's columns: the best class of each, those that repeat counted once.
fn letters(piece: &[f32], classes: usize, step: f32) -> Vec<Letter> {
    let mut letters: Vec<Letter> = Vec::new();
    let mut last = 0;
    for (i, likely) in piece.chunks(classes).enumerate() {
        let best = likely.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1));
        let (class, &sure) = best.expect("there are classes");
        let column = (i as f32 + 0.5) * step;
        match letters.last_mut() {
            Some(l) if class != 0 && class == last => {
                if sure > l.sure {
                    (l.sure, l.column) = (sure, column);
                }
            }
            _ if class != 0 => letters.push(Letter {
                text: ALPHABET.get(class - 1).copied().unwrap_or(" "),
                sure,
                column,
            }),
            _ => {}
        }
        last = class;
    }
    letters
}

/// Which pixels of a piece are ink: as far from the paper, which is most of it, as at least half the darkest ones are.
struct Ink {
    width: usize,
    ink: Vec<bool>,
}

impl Ink {
    fn of(drawn: &Drawn) -> Ink {
        let grey: Vec<f32> = drawn
            .pixels
            .iter()
            .map(|[b, g, r]| 0.114 * b + 0.587 * g + 0.299 * r)
            .collect();
        let at = |values: &[f32], share: f64| {
            let mut sorted = values.to_vec();
            let i = ((values.len() - 1) as f64 * share) as usize;
            *sorted.select_nth_unstable_by(i, f32::total_cmp).1
        };
        let paper = at(&grey, 0.5);
        let off: Vec<f32> = grey.iter().map(|g| (g - paper).abs()).collect();
        let half = at(&off, 0.96) / 2.0;
        Ink {
            width: drawn.width,
            ink: off.iter().map(|&o| o > half.max(4.0)).collect(),
        }
    }

    fn is(&self, x: usize, y: usize) -> bool {
        self.ink[y * self.width + x]
    }

    /// How much ink each column has, the rows at the very edge aside: a neighbouring line can reach into those.
    fn columns(&self) -> Vec<usize> {
        let count = |x| {
            (HIGH / 8..HIGH - HIGH / 8)
                .filter(|&y| self.is(x, y))
                .count()
        };
        (0..self.width).map(count).collect()
    }

    /// The first row with ink in these columns and the one after the last, from the middle outwards.
    fn rows(&self, from: usize, to: usize) -> (usize, usize) {
        let few = (to - from) / 50;
        let inked = |y: usize| (from..to).filter(|&x| self.is(x, y)).count() > few;
        let reach = |rows: &mut dyn Iterator<Item = usize>| {
            let (mut last, mut blank) = (HIGH / 2, 0);
            for y in rows {
                if inked(y) {
                    (last, blank) = (y, 0);
                } else if blank == INSIDE && last != HIGH / 2 {
                    break;
                } else {
                    blank += 1;
                }
            }
            last
        };
        let top = reach(&mut (0..HIGH / 2).rev());
        let bottom = reach(&mut (HIGH / 2..HIGH));
        (top, bottom + 1)
    }
}

/// The widest run of blank columns in `from..to`, or the column with the least ink if none is blank.
fn gap(columns: &[usize], from: usize, to: usize) -> (usize, usize) {
    let to = to.min(columns.len());
    let from = from.min(to.saturating_sub(1));
    let (mut best, mut start) = ((from, from), None);
    for (x, &ink) in columns.iter().enumerate().take(to).skip(from) {
        if ink > 0 {
            start = None;
            continue;
        }
        let start = *start.get_or_insert(x);
        if x + 1 - start > best.1 - best.0 {
            best = (start, x + 1);
        }
    }
    if best.0 == best.1 {
        let least = (from..to).min_by_key(|&x| columns[x]).unwrap_or(from);
        best = (least, least);
    }
    best
}

fn words(drawn: &Drawn, slab: &Slab, letters: &[Letter]) -> Vec<Word> {
    let groups: Vec<&[Letter]> = letters
        .split(|l| l.text.trim().is_empty())
        .filter(|g| !g.is_empty())
        .collect();
    let (Some(first), Some(last)) = (groups.first(), groups.last()) else {
        return Vec::new();
    };
    let ink = Ink::of(drawn);
    let columns = ink.columns();
    let middle = |l: &Letter| (l.column as usize).min(drawn.width - 1);
    // Where the line's own ink starts and ends.
    let start = (0..middle(&first[0])).find(|&x| columns[x] > 0);
    let end = (middle(&last[last.len() - 1])..drawn.width)
        .rev()
        .find(|&x| columns[x] > 0);
    let mut edges = vec![start.unwrap_or(middle(&first[0]))];
    for pair in groups.windows(2) {
        let (before, after) = (pair[0][pair[0].len() - 1], pair[1][0]);
        let (a, b) = gap(&columns, middle(&before), middle(&after) + 1);
        edges.extend([a, b]);
    }
    edges.push(end.unwrap_or(middle(&last[last.len() - 1])) + 1);

    let scale = (slab.width / drawn.width as f64, slab.height / HIGH as f64);
    groups
        .iter()
        .zip(edges.chunks(2))
        .map(|(group, edge)| {
            let (a, b) = (edge[0], edge[1].max(edge[0] + 1).min(drawn.width));
            let (a, b) = (a.min(b - 1), b);
            let (top, bottom) = ink.rows(a, b);
            let (x0, x1) = (a as f64 * scale.0, b as f64 * scale.0);
            let (y0, y1) = (top as f64 * scale.1, bottom as f64 * scale.1);
            Word {
                text: group.iter().map(|l| l.text).collect(),
                sure: group.iter().map(|l| l.sure).sum(),
                letters: group.len(),
                corners: [
                    slab.at(x0, y0),
                    slab.at(x1, y0),
                    slab.at(x1, y1),
                    slab.at(x0, y1),
                ],
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_alphabet_is_the_networks() {
        assert_eq!(ALPHABET.len(), 836);
        assert_eq!((ALPHABET[0], ALPHABET[10], ALPHABET[835]), ("0", "A", "☺"));
        assert!(
            "éßłřğœ€“”"
                .chars()
                .all(|c| ALPHABET.contains(&c.to_string().as_str()))
        );
    }

    #[test]
    fn repeats_are_one_letter_unless_a_blank_is_between() {
        // Classes: none, "0", "1", and a space would be the last.
        let column = |class: usize, sure: f32| {
            let mut c = [0.0; 4];
            c[class] = sure;
            c
        };
        let columns = [
            column(1, 0.6),
            column(1, 0.9),
            column(0, 0.9),
            column(1, 0.8),
            column(2, 0.7),
        ];
        let found = letters(&columns.concat(), 4, 8.0);
        let text: String = found.iter().map(|l| l.text).collect();
        assert_eq!(text, "001");
        assert_eq!((found[0].sure, found[0].column), (0.9, 12.0));
    }

    /// A piece with black bars at these columns, from row 12 to 35.
    fn bars(width: usize, at: &[(usize, usize)]) -> Drawn {
        let mut pixels = vec![[255.0; 3]; width * HIGH];
        for &(a, b) in at {
            for y in 12..36 {
                pixels[y * width + a..y * width + b].fill([0.0; 3]);
            }
        }
        Drawn { width, pixels }
    }

    #[test]
    fn words_end_where_their_ink_does() {
        let drawn = bars(200, &[(10, 30), (34, 60), (90, 130), (134, 180)]);
        let letter = |text, column| Letter {
            text,
            sure: 0.5,
            column,
        };
        let said = [
            letter("a", 20.0),
            letter("b", 45.0),
            letter(" ", 62.0),
            letter("c", 110.0),
            letter("d", 150.0),
        ];
        // Twice as large on the page, and standing at (100, 50).
        let slab = Slab {
            centre: (300.0, 98.0),
            along: (1.0, 0.0),
            width: 400.0,
            height: 96.0,
        };
        let found = words(&drawn, &slab, &said);
        let text: Vec<_> = found.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(text, ["ab", "cd"]);
        assert_eq!(found[0].corners[0], (120.0, 74.0));
        assert_eq!(found[0].corners[2], (220.0, 122.0));
        assert_eq!(found[1].corners[0].0, 280.0);
        assert_eq!(found[1].corners[2].0, 460.0);
        assert_eq!((found[0].sure, found[0].letters), (1.0, 2));
        assert!(words(&drawn, &slab, &[]).is_empty());
        assert!(words(&drawn, &slab, &said[2..3]).is_empty());
    }

    #[test]
    fn a_letter_keeps_its_dot_and_not_the_line_above() {
        let mut drawn = bars(40, &[(10, 30)]);
        for y in [0, 1, 8, 9] {
            drawn.pixels[y * 40 + 10..y * 40 + 30].fill([0.0; 3]);
        }
        assert_eq!(Ink::of(&drawn).rows(10, 30), (8, 36));
    }

    #[test]
    fn words_that_touch_part_where_there_is_least_ink() {
        assert_eq!(gap(&[3, 3, 1, 3, 3], 0, 5), (2, 2));
        assert_eq!(gap(&[3, 0, 3, 0, 0, 3], 0, 6), (3, 5));
        assert_eq!(gap(&[3, 3], 1, 9), (1, 1));
    }
}
