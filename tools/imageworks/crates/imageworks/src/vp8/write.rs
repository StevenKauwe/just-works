//! The boolean coder's writing side, coefficient tokens, and what they cost.
use super::entropy::{BAND, Coeffs, Context};
use super::tables::{COEFF_PROBS, COEFF_UPDATE_PROBS, MODES, Tables, ZIGZAG};
use super::{Intra, Mode, Modes};

/// One partition being written.
pub(super) struct Writer {
    pub out: Vec<u8>,
    /// The low end of the interval; bits above the next byte's place are a carry into the bytes already written.
    low: u64,
    range: u32,
    /// Bits of `low` below the next byte: it is complete, but for a carry, at eight.
    below: u32,
}

impl Writer {
    pub fn new() -> Self {
        Self {
            out: Vec::new(),
            low: 0,
            range: 255,
            below: 0,
        }
    }

    /// Write `bit`, which is zero with probability `p / 256`.
    #[inline(always)]
    pub fn bit(&mut self, p: u8, bit: bool) {
        let split = 1 + (((self.range - 1) * u32::from(p)) >> 8);
        if bit {
            self.low += u64::from(split);
            self.range -= split;
        } else {
            self.range = split;
        }
        let shift = self.range.leading_zeros() - 24;
        self.range <<= shift;
        self.low <<= shift;
        self.below += shift;
        // `low` holds 8 bits of range, up to 40 finished ones and a carry.
        if self.below >= 40 {
            self.settle();
        }
    }

    /// Move the finished bytes out of `low`.
    fn settle(&mut self) {
        while self.below >= 8 {
            self.below -= 8;
            let at = self.below + 8;
            let byte = self.low >> at;
            self.low &= (1 << at) - 1;
            // The top byte alone can carry: once it is out, what is left is below its place.
            if byte > 255 {
                for b in self.out.iter_mut().rev() {
                    *b = b.wrapping_add(1);
                    if *b != 0 {
                        break;
                    }
                }
            }
            self.out.push(byte as u8);
        }
    }

    pub fn flag(&mut self, bit: bool) {
        self.bit(128, bit);
    }
    pub fn literal(&mut self, v: u8, n: u32) {
        for i in (0..n).rev() {
            self.flag(v >> i & 1 == 1);
        }
    }

    /// End the partition with enough bytes that a decoder reading ahead stays inside it.
    pub fn finish(mut self) -> Vec<u8> {
        self.settle();
        let rest = 8 - self.below;
        self.low <<= rest;
        self.below += rest;
        self.settle();
        for _ in 0..2 {
            self.low <<= 8;
            self.below += 8;
            self.settle();
        }
        self.out
    }

    pub fn modes(&mut self, m: &Modes, up: [Intra; 4], left: [Intra; 4]) {
        let split = m.y == Mode::Split;
        self.bit(145, !split);
        if split {
            subblocks(&m.sub, up, left, |p, mode| {
                intra(mode, p, |p, bit| self.bit(p, bit))
            });
        } else {
            luma(m.y, |p, bit| self.bit(p, bit));
        }
        chroma(m.uv, |p, bit| self.bit(p, bit));
    }
}

/// Visit the sixteen subblock modes with the probabilities their neighbours above and to the left give them.
fn subblocks(
    sub: &[Intra; 16],
    up: [Intra; 4],
    left: [Intra; 4],
    mut f: impl FnMut(&[u8; 9], Intra),
) {
    for (i, &mode) in sub.iter().enumerate() {
        let a = if i < 4 { up[i] } else { sub[i - 4] };
        let l = if i % 4 == 0 { left[i / 4] } else { sub[i - 1] };
        f(&MODES[a as usize][l as usize], mode);
    }
}

fn luma(mode: Mode, mut bit: impl FnMut(u8, bool)) {
    match mode {
        Mode::Dc | Mode::Vertical => {
            bit(156, false);
            bit(163, mode == Mode::Vertical);
        }
        _ => {
            bit(156, true);
            bit(128, mode == Mode::TrueMotion);
        }
    }
}

fn chroma(mode: Mode, mut bit: impl FnMut(u8, bool)) {
    let n = match mode {
        Mode::Dc => 0,
        Mode::Vertical => 1,
        Mode::Horizontal => 2,
        _ => 3,
    };
    for (i, p) in [142, 114, 183].into_iter().enumerate().take(n + 1) {
        bit(p, n > i);
    }
}

fn intra(mode: Intra, p: &[u8; 9], mut bit: impl FnMut(u8, bool)) {
    // The branches from the root of the mode tree: a probability and the way taken.
    let path: &[(usize, bool)] = match mode {
        Intra::Dc => &[(0, false)],
        Intra::Tm => &[(0, true), (1, false)],
        Intra::Ve => &[(0, true), (1, true), (2, false)],
        Intra::He => &[(0, true), (1, true), (2, true), (3, false), (4, false)],
        Intra::Rd => &[
            (0, true),
            (1, true),
            (2, true),
            (3, false),
            (4, true),
            (5, false),
        ],
        Intra::Vr => &[
            (0, true),
            (1, true),
            (2, true),
            (3, false),
            (4, true),
            (5, true),
        ],
        Intra::Ld => &[(0, true), (1, true), (2, true), (3, true), (6, false)],
        Intra::Vl => &[
            (0, true),
            (1, true),
            (2, true),
            (3, true),
            (6, true),
            (7, false),
        ],
        Intra::Hd => &[
            (0, true),
            (1, true),
            (2, true),
            (3, true),
            (6, true),
            (7, true),
            (8, false),
        ],
        Intra::Hu => &[
            (0, true),
            (1, true),
            (2, true),
            (3, true),
            (6, true),
            (7, true),
            (8, true),
        ],
    };
    for &(n, way) in path {
        bit(p[n], way);
    }
}

/// Where the bits of a token go: one coded with node `n` of the token's probabilities, or with a fixed one.
trait Sink {
    fn node(&mut self, n: usize, bit: bool);
    fn fixed(&mut self, p: u8, bit: bool);
}

/// The token of the magnitude `v`, without the end-of-block branch before it or the sign after it.
#[inline(always)]
fn token(v: u16, sink: &mut impl Sink) {
    sink.node(1, v > 0);
    if v == 0 {
        return;
    }
    sink.node(2, v > 1);
    if v == 1 {
        return;
    }
    sink.node(3, v > 4);
    if v <= 4 {
        sink.node(4, v > 2);
        if v > 2 {
            sink.node(5, v == 4);
        }
        return;
    }
    sink.node(6, v > 10);
    let (base, extra): (u16, &[u8]) = if v <= 10 {
        sink.node(7, v > 6);
        if v <= 6 {
            (5, &[159])
        } else {
            (7, &[165, 145])
        }
    } else {
        sink.node(8, v > 34);
        if v <= 34 {
            sink.node(9, v > 18);
            if v <= 18 {
                (11, &[173, 148, 140])
            } else {
                (19, &[176, 155, 140, 135])
            }
        } else {
            sink.node(10, v > 66);
            if v <= 66 {
                (35, &[180, 157, 141, 134, 130])
            } else {
                (67, &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129])
            }
        }
    };
    for (i, &p) in extra.iter().enumerate() {
        sink.fixed(p, (v - base) >> (extra.len() - 1 - i) & 1 == 1);
    }
}

/// The largest magnitude a token can carry.
pub(super) const MAX_LEVEL: i32 = 67 + 2047;

/// How often each probability's branch went each way.
pub(super) type Counts = [[[[[u32; 2]; 11]; 3]; 8]; 4];

struct Count<'a>(&'a mut [[u32; 2]; 11]);
impl Sink for Count<'_> {
    #[inline(always)]
    fn node(&mut self, n: usize, bit: bool) {
        self.0[n][usize::from(bit)] += 1;
    }
    fn fixed(&mut self, _: u8, _: bool) {}
}
struct Put<'a>(&'a mut Writer, &'a [u8; 11]);
impl Sink for Put<'_> {
    #[inline(always)]
    fn node(&mut self, n: usize, bit: bool) {
        self.0.bit(self.1[n], bit);
    }
    #[inline(always)]
    fn fixed(&mut self, p: u8, bit: bool) {
        self.0.bit(p, bit);
    }
}
struct Price<'a>(u32, &'a [u8; 11]);
impl Sink for Price<'_> {
    fn node(&mut self, n: usize, bit: bool) {
        self.0 += price(self.1[n], bit);
    }
    fn fixed(&mut self, p: u8, bit: bool) {
        self.0 += price(p, bit);
    }
}

/// Visit one macroblock's blocks in file order as (plane, context, first position, block).
fn blocks(
    m: &Modes,
    c: &Coeffs,
    up: &Context,
    left: &Context,
    mut f: impl FnMut(usize, usize, usize, usize),
) {
    if m.skip {
        return;
    }
    let (mut t, mut l) = (*up, *left);
    let split = m.y == Mode::Split;
    let mut visit = |plane: usize, a: usize, b: usize, first: usize, i: usize| {
        f(plane, usize::from(t[a] + l[b]), first, i);
        t[a] = u8::from(c.ends[i] != 0);
        l[b] = t[a];
    };
    if !split {
        visit(1, 0, 0, 0, 24);
    }
    for i in 0..24 {
        if i < 16 {
            visit(
                if split { 3 } else { 0 },
                1 + i % 4,
                1 + i / 4,
                usize::from(!split),
                i,
            );
        } else {
            let base = if i < 20 { 5 } else { 7 };
            visit(2, base + i % 2, base + i / 2 % 2, 0, i);
        }
    }
}

pub(super) fn count(m: &Modes, c: &Coeffs, up: &Context, left: &Context, counts: &mut Counts) {
    blocks(m, c, up, left, |plane, context, first, i| {
        let counts = &mut counts[plane];
        let (mut context, mut check) = (context, true);
        let end = usize::from(c.ends[i]);
        for n in first..end {
            let v = c.blocks[i][usize::from(ZIGZAG[n])].unsigned_abs();
            let mut sink = Count(&mut counts[BAND[n]][context]);
            if check {
                sink.node(0, true);
            }
            token(v, &mut sink);
            (context, check) = (usize::from(v.min(2)), v != 0);
        }
        if end < 16 {
            counts[BAND[end.max(first)]][context][0][0] += 1;
        }
    });
}

impl Writer {
    pub fn tokens(&mut self, probs: &Tables, m: &Modes, c: &Coeffs, up: &Context, left: &Context) {
        blocks(m, c, up, left, |plane, context, first, i| {
            let probs = &probs[plane];
            let (mut context, mut check) = (context, true);
            let end = usize::from(c.ends[i]);
            for n in first..end {
                let level = c.blocks[i][usize::from(ZIGZAG[n])];
                let v = level.unsigned_abs();
                let p = &probs[BAND[n]][context];
                if check {
                    self.bit(p[0], true);
                }
                token(v, &mut Put(self, p));
                if v != 0 {
                    self.flag(level < 0);
                }
                (context, check) = (usize::from(v.min(2)), v != 0);
            }
            if end < 16 {
                self.bit(probs[BAND[end.max(first)]][context][0], false);
            }
        });
    }
}

/// Bits, in 1/256ths, of coding `bit` when zero has probability `p / 256`.
fn price(p: u8, bit: bool) -> u32 {
    let p = if bit {
        256 - u32::from(p)
    } else {
        u32::from(p)
    }
    .max(1);
    (-256. * (f64::from(p) / 256.).log2()).round() as u32
}

/// The price of all the bits `f` visits.
fn sum(f: impl FnOnce(&mut dyn FnMut(u8, bool))) -> u32 {
    let mut total = 0;
    f(&mut |p, bit| total += price(p, bit));
    total
}

/// The probabilities worth sending for these counts: a new one costs its 8 bits and the flag.
pub(super) fn fit(counts: &Counts) -> Tables {
    let mut probs = COEFF_PROBS;
    let flat = probs.iter_mut().flatten().flatten().flatten();
    let updates = COEFF_UPDATE_PROBS.iter().flatten().flatten().flatten();
    for ((p, &update), &[zeros, ones]) in flat
        .zip(updates)
        .zip(counts.iter().flatten().flatten().flatten())
    {
        let total = u64::from(zeros) + u64::from(ones);
        if total == 0 {
            continue;
        }
        let best = ((u64::from(zeros) * 256 + total / 2) / total).clamp(1, 255) as u8;
        let bits = |p: u8| {
            u64::from(zeros) * u64::from(price(p, false))
                + u64::from(ones) * u64::from(price(p, true))
        };
        let extra =
            u64::from(8 * 256 + price(update, true)).saturating_sub(price(update, false).into());
        if bits(best) + extra < bits(*p) {
            *p = best;
        }
    }
    probs
}

/// Levels with a price of their own; the few larger ones are priced by walking their token.
const PRICED: usize = 67;

/// What tokens cost with the probabilities a frame starts from, in 1/256 bits.
pub(super) struct Prices {
    /// By plane, band, and context (3: after a zero, when no end of block can come), a level with its sign.
    levels: Box<[[[[u16; PRICED]; 4]; 8]; 4]>,
    end: [[[u16; 3]; 8]; 4],
    /// By the modes above and to the left.
    pub intra: Box<[[[u32; 10]; 10]; 10]>,
    /// By [`Mode`], [`Mode::Split`] without its subblocks.
    pub luma: [u32; 5],
    pub chroma: [u32; 4],
}

pub(super) const WHOLE: [Mode; 4] = [Mode::Dc, Mode::Vertical, Mode::Horizontal, Mode::TrueMotion];
pub(super) const INTRA: [Intra; 10] = [
    Intra::Dc,
    Intra::Tm,
    Intra::Ve,
    Intra::He,
    Intra::Ld,
    Intra::Rd,
    Intra::Vr,
    Intra::Vl,
    Intra::Hd,
    Intra::Hu,
];

impl Prices {
    pub fn new() -> Self {
        let mut levels = Box::new([[[[0; PRICED]; 4]; 8]; 4]);
        let mut end = [[[0; 3]; 8]; 4];
        for (plane, bands) in COEFF_PROBS.iter().enumerate() {
            for (band, contexts) in bands.iter().enumerate() {
                for context in 0..4 {
                    let p = &contexts[context % 3];
                    for (v, out) in levels[plane][band][context].iter_mut().enumerate() {
                        let mut sink = Price(if v > 0 { 256 } else { 0 }, p);
                        if context < 3 {
                            sink.node(0, true);
                        }
                        token(v as u16, &mut sink);
                        *out = sink.0 as u16;
                    }
                    if context < 3 {
                        end[plane][band][context] = price(p[0], false) as u16;
                    }
                }
            }
        }
        let mut intra_prices = Box::new([[[0; 10]; 10]; 10]);
        for (a, rows) in intra_prices.iter_mut().enumerate() {
            for (l, row) in rows.iter_mut().enumerate() {
                *row = INTRA.map(|mode| sum(|bit| intra(mode, &MODES[a][l], bit)));
            }
        }
        let mut whole = [0; 5];
        for mode in WHOLE {
            whole[mode as usize] = price(145, true) + sum(|bit| luma(mode, bit));
        }
        whole[Mode::Split as usize] = price(145, false);
        Self {
            levels,
            end,
            intra: intra_prices,
            luma: whole,
            chroma: WHOLE.map(|mode| sum(|bit| chroma(mode, bit))),
        }
    }

    /// The bits of a block whose levels are in scan order and stop before `end` (0: empty).
    #[inline]
    pub fn block(
        &self,
        plane: usize,
        context: u8,
        first: usize,
        levels: &[i16; 16],
        end: u8,
    ) -> u32 {
        let (table, ends) = (&self.levels[plane], &self.end[plane]);
        let mut state = usize::from(context);
        let end = usize::from(end);
        let mut total = 0;
        for n in first..end {
            let v = levels[n].unsigned_abs();
            let row = &table[BAND[n]][state];
            total += u32::from(row[usize::from(v).min(PRICED - 1)]);
            if usize::from(v) >= PRICED {
                // Category six: 11 extra bits, close enough to one price.
                total += 8 * 256;
            }
            state = match v {
                0 => 3,
                1 => 1,
                _ => 2,
            };
        }
        if end < 16 {
            total += u32::from(ends[BAND[end.max(first)]][state % 3]);
        }
        total
    }
}
