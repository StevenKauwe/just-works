//! The first partition describes predictions. Each token partition has its own
//! boolean coder, but neighbouring rows still share nonzero coefficient contexts.
use super::tables::{MODES, Tables, ZIGZAG};
use super::{Header, Intra, Mode, Modes};

/// The probability band of each scan position.
pub(super) const BAND: [usize; 16] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7];

pub(super) struct Reader<'a> {
    data: &'a [u8],
    value: u64,
    range: u32,
    left: i32,
    padding: bool,
    failed: bool,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            value: 0,
            range: 255,
            left: -8,
            padding: false,
            failed: false,
        }
    }

    /// Allow one byte of zero lookahead as in image-webp. Check once per row.
    pub fn check(&self) -> Option<()> {
        (!self.failed).then_some(())
    }

    #[inline]
    fn refill(&mut self) {
        if let Some(word) = self.data.first_chunk::<8>() {
            self.value |= (u64::from_be_bytes(*word) >> 8) << -self.left;
            self.left += 56;
            self.data = &self.data[7..];
        } else {
            self.tail();
        }
    }

    #[cold]
    fn tail(&mut self) {
        if let Some(byte) = self.data.split_off_first() {
            self.value |= u64::from(*byte) << (48 - self.left);
        } else {
            self.failed = self.padding;
            self.padding = true;
        }
        self.left += 8;
    }

    /// Keep the code at the high end so comparing and subtracting use a fixed shift.
    #[inline(always)]
    pub fn bit(&mut self, p: u8) -> bool {
        if self.left < 0 {
            self.refill();
        }
        let p = u32::from(p);
        let split = (self.range * p + (256 - p)) >> 8;
        let threshold = u64::from(split) << 56;
        let high = self.value >> 56 >= u64::from(split);
        let range = if high { self.range - split } else { split };
        let value = if high {
            self.value - threshold
        } else {
            self.value
        };
        let shift = range.leading_zeros() - 24;
        self.range = range << shift;
        self.value = value << shift;
        self.left -= shift as i32;
        high
    }

    /// A sign never starts a partition. Both halves of 128..=254 need exactly one shift.
    #[inline(always)]
    fn signed(&mut self, v: i16) -> i16 {
        if self.left < 0 {
            self.refill();
        }
        let half = self.range >> 1;
        let split = self.range - half;
        let threshold = u64::from(split) << 56;
        let high = self.value >> 56 >= u64::from(split);
        self.range = if high { half } else { split } << 1;
        self.value = if high {
            self.value - threshold
        } else {
            self.value
        } << 1;
        self.left -= 1;
        if high { -v } else { v }
    }

    pub fn flag(&mut self) -> bool {
        self.bit(128)
    }
    #[inline(never)]
    pub fn literal(&mut self, n: u8) -> u8 {
        (0..n).fold(0, |v, _| v * 2 + u8::from(self.flag()))
    }
    #[inline(never)]
    pub fn delta(&mut self, n: u8) -> i32 {
        if self.flag() {
            let v = self.literal(n);
            i32::from(self.signed(i16::from(v)))
        } else {
            0
        }
    }

    pub fn modes(
        &mut self,
        header: &Header,
        above: &mut [[Intra; 4]],
        out: &mut [Modes],
    ) -> Option<()> {
        for row in out.chunks_exact_mut(above.len()) {
            let mut left = [Intra::Dc; 4];
            for (top, m) in above.iter_mut().zip(row) {
                if let Some(p) = header.map {
                    let hi = usize::from(self.bit(p[0]));
                    m.segment = 2 * hi as u8 + u8::from(self.bit(p[1 + hi]));
                }
                m.skip = header.skip.is_some_and(|p| self.bit(p));
                if !self.bit(145) {
                    m.y = Mode::Split;
                    for (l, sub) in left.iter_mut().zip(m.sub.as_chunks_mut::<4>().0) {
                        for (t, mode) in top.iter_mut().zip(sub) {
                            *mode = self.intra(&MODES[*t as usize][*l as usize]);
                            *t = *mode;
                            *l = *mode;
                        }
                    }
                } else {
                    let (mode, context) = if !self.bit(156) {
                        if self.bit(163) {
                            (Mode::Vertical, Intra::Ve)
                        } else {
                            (Mode::Dc, Intra::Dc)
                        }
                    } else if self.flag() {
                        (Mode::TrueMotion, Intra::Tm)
                    } else {
                        (Mode::Horizontal, Intra::He)
                    };
                    m.y = mode;
                    left = [context; 4];
                    *top = left;
                }
                m.uv = if !self.bit(142) {
                    Mode::Dc
                } else if !self.bit(114) {
                    Mode::Vertical
                } else if !self.bit(183) {
                    Mode::Horizontal
                } else {
                    Mode::TrueMotion
                };
            }
            self.check()?;
        }
        Some(())
    }

    fn intra(&mut self, p: &[u8; 9]) -> Intra {
        if !self.bit(p[0]) {
            Intra::Dc
        } else if !self.bit(p[1]) {
            Intra::Tm
        } else if !self.bit(p[2]) {
            Intra::Ve
        } else if !self.bit(p[3]) {
            if !self.bit(p[4]) {
                Intra::He
            } else if !self.bit(p[5]) {
                Intra::Rd
            } else {
                Intra::Vr
            }
        } else if !self.bit(p[6]) {
            Intra::Ld
        } else if !self.bit(p[7]) {
            Intra::Vl
        } else if !self.bit(p[8]) {
            Intra::Hd
        } else {
            Intra::Hu
        }
    }

    pub fn tokens(
        &mut self,
        probs: &Tables,
        top: &mut [Context],
        left: &mut Context,
        modes: &[Modes],
        out: &mut [Coeffs],
    ) -> Option<()> {
        for ((t, m), c) in top.iter_mut().zip(modes).zip(out) {
            let split = m.y == Mode::Split;
            if m.skip {
                let start = usize::from(split);
                t[start..].fill(0);
                left[start..].fill(0);
                continue;
            }
            if !split {
                let end = self.block(&probs[1], t[0] + left[0], 0, &mut c.blocks[24]);
                t[0] = u8::from(end != 0);
                left[0] = t[0];
                c.ends[24] = end;
            }
            let mut i = 0;
            for (base, size, plane) in [(1, 4, if split { 3 } else { 0 }), (5, 2, 2), (7, 2, 2)] {
                let first = usize::from(plane == 0);
                for l in &mut left[base..base + size] {
                    for a in &mut t[base..base + size] {
                        let end = self.block(&probs[plane], *a + *l, first, &mut c.blocks[i]);
                        *a = u8::from(end != 0);
                        *l = *a;
                        c.ends[i] = end;
                        i += 1;
                    }
                }
            }
        }
        self.check()
    }

    /// Zero skips the next end marker. One and zero account for most tokens.
    fn block(
        &mut self,
        probs: &[[[u8; 11]; 3]; 8],
        context: u8,
        mut i: usize,
        out: &mut [i16; 16],
    ) -> u8 {
        let mut p = &probs[i][context as usize];
        if !self.bit(p[0]) {
            return 0;
        }
        loop {
            while !self.bit(p[1]) {
                i += 1;
                if i == 16 {
                    return 16;
                }
                p = &probs[BAND[i]][0];
            }
            let large = self.bit(p[2]);
            let v = if large { self.magnitude(p) } else { 1 };
            out[ZIGZAG[i] as usize] = self.signed(v);
            i += 1;
            if i == 16 {
                return 16;
            }
            p = &probs[BAND[i]][1 + usize::from(large)];
            if !self.bit(p[0]) {
                return i as u8;
            }
        }
    }

    #[inline]
    fn magnitude(&mut self, p: &[u8; 11]) -> i16 {
        if !self.bit(p[3]) {
            if !self.bit(p[4]) {
                return 2;
            }
            return 3 + i16::from(self.bit(p[5]));
        }
        if !self.bit(p[6]) {
            if !self.bit(p[7]) {
                return 5 + i16::from(self.bit(159));
            }
            return 7 + 2 * i16::from(self.bit(165)) + i16::from(self.bit(145));
        }
        let hi = usize::from(self.bit(p[8]));
        let cat = 2 * hi + usize::from(self.bit(p[9 + hi]));
        let extra: &[u8] = match cat {
            0 => &[173, 148, 140],
            1 => &[176, 155, 140, 135],
            2 => &[180, 157, 141, 134, 130],
            _ => &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129],
        };
        (8 << cat)
            + 3
            + extra
                .iter()
                .fold(0, |v, &prob| 2 * v + i16::from(self.bit(prob)))
    }
}

// Y2, four luma and two each for U and V.
pub(super) type Context = [u8; 9];

#[derive(Default, Clone)]
pub(super) struct Coeffs {
    pub blocks: [[i16; 16]; 25],
    pub ends: [u8; 25],
}
