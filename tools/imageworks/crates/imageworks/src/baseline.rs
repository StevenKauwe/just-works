//! Decode one continuous baseline scan. An MCU always starts in the same Huffman state.
//! DC predictions change the values, but never the number of bits consumed.
use super::jpeg::ZIGZAG;
use rayon::prelude::*;
use zune_core::{bytestream::ZCursor, colorspace::ColorSpace};
use zune_jpeg::JpegDecoder;

mod pixels;
pub(crate) use pixels::rebuild;

pub struct Scan<'a> {
    pub tables: Vec<&'a [u8]>,
    pub selectors: &'a [u8],
    pub entropy: &'a [u8],
}

impl Scan<'_> {
    pub fn decode(
        self,
        decoder: &mut JpegDecoder<ZCursor<&[u8]>>,
        chunks: usize,
    ) -> Option<Vec<u8>> {
        let (width, height) = decoder.dimensions()?;
        let color = decoder.input_colorspace()?;
        let raw = decoder.raw_output();
        let layout = raw.layout()?;
        let quant = raw.quantization_tables()?;
        if quant.len() * 2 != self.selectors.len() {
            return None;
        }
        let (h, v) = if color == ColorSpace::Luma {
            (1, 1)
        } else {
            let h = layout[0].horizontal_sampling_factor;
            let v = layout[0].vertical_sampling_factor;
            if !matches!((h, v), (1, 1) | (2, 1) | (2, 2))
                || layout[1..3]
                    .iter()
                    .any(|c| c.horizontal_sampling_factor != 1 || c.vertical_sampling_factor != 1)
                || !matches!(color, ColorSpace::YCbCr | ColorSpace::RGB)
            {
                return None;
            }
            (h, v)
        };
        let across = width.div_ceil(h * 8);
        let down = height.div_ceil(v * 8);
        // Top-level calls always migrate into Rayon. In a batch, if nobody takes the
        // scan while we build the tables, let busy workers decode one picture each.
        let (tables, bytes) = rayon::join_context(
            |_| huffman(self.tables),
            |ctx| {
                if ctx.migrated() {
                    unstuff(self.entropy)
                } else {
                    None
                }
            },
        );
        let (tables, bytes) = (tables?, bytes?);
        let mut blocks = Vec::new();
        for (c, &[id, pair]) in self.selectors.as_chunks::<2>().0.iter().enumerate() {
            if quant.get(c)?.id != id {
                return None;
            }
            let dc = tables[0].get(usize::from(pair >> 4))?.as_ref()?;
            let ac = tables[1].get(usize::from(pair & 15))?.as_ref()?;
            let count = if c == 0 { h * v } else { 1 };
            blocks.extend((0..count).map(|_| Block { c, dc, ac }));
        }
        let parts = synchronize(&bytes, &blocks, across * down, chunks)?;
        drop(bytes);
        // Split the proven runs at row boundaries without moving any coefficients.
        let mut rows = vec![Vec::new(); down];
        let mut mcu = 0;
        for part in &parts {
            let mut i = part.skip;
            while i < part.len() {
                let count = (across - mcu % across).min(part.len() - i);
                rows[mcu / across].push(Piece {
                    count,
                    prefix: part.prefix,
                    words: &part.words[part.marks[i].offset as usize..],
                });
                mcu += count;
                i += count;
            }
        }
        let frame = pixels::Frame {
            width,
            height,
            h,
            v,
            across,
            color,
            quant,
        };
        let stripes = rows
            .par_iter()
            .map(|row| frame.stripe(row))
            .collect::<Vec<_>>();
        drop(parts);
        Some(frame.render(&stripes))
    }
}

fn huffman(segments: Vec<&[u8]>) -> Option<[[Option<Table>; 4]; 2]> {
    let mut tables: [[Option<Table>; 4]; 2] = Default::default();
    for mut data in segments {
        while !data.is_empty() {
            let id = *data.split_off_first()?;
            let slot = tables
                .get_mut(usize::from(id >> 4))?
                .get_mut(usize::from(id & 15))?;
            *slot = Some(Table::read(&mut data, id < 16)?);
        }
    }
    Some(tables)
}

/// Skip stuffed zeroes in bulk. Leave room for the last lookahead, but check the true end in bits.
fn unstuff(mut data: &[u8]) -> Option<Vec<u8>> {
    const MAX_SCAN: usize = 64 << 20;
    let mut out = Vec::with_capacity(data.len().min(MAX_SCAN) + 8);
    loop {
        let at = memchr::memchr(0xff, data)?;
        if at >= MAX_SCAN - out.len() {
            return None;
        }
        out.extend_from_slice(&data[..at]);
        data = &data[at + 1..];
        match data.split_first()? {
            (0, rest) => {
                out.push(0xff);
                data = rest;
            }
            (0xd9, _) => break,
            _ => return None,
        }
    }
    out.extend([0xff; 8]);
    Some(out)
}

// A lookup consumes the code and its magnitude bits together for common symbols.
const LOOK: u32 = 12;
#[derive(Clone, Copy, Default)]
struct Code {
    bits: u8,
    step: u8,   // Zigzag advance, or zero for end-of-block.
    value: i16, // For codes wider than LOOK, the number of magnitude bits still to read.
}

struct Table {
    fast: Box<[[Code; 2]; 1 << LOOK]>,
    long: Vec<Code>,
}

impl Table {
    fn read(data: &mut &[u8], dc: bool) -> Option<Self> {
        let (counts, rest) = data.split_first_chunk::<16>()?;
        *data = rest;
        let mut fast = vec![[Code::default(); 2]; 1 << LOOK];
        let mut long = Vec::new();
        let mut code = 0usize;
        for (i, &count) in counts.iter().enumerate() {
            let len = i + 1;
            code <<= 1;
            if code + usize::from(count) >= 1 << len {
                return None;
            }
            for _ in 0..count {
                let symbol = *data.split_off_first()?;
                let size = symbol & 15;
                if (dc && symbol > 11)
                    || (!dc && (size > 10 || (size == 0 && !matches!(symbol, 0 | 0xf0))))
                {
                    return None;
                }
                let step = if symbol == 0 { 0 } else { 1 + (symbol >> 4) };
                let bits = len as u8 + size;
                let entry = Code {
                    bits,
                    step,
                    value: i16::from(size),
                };
                if len <= LOOK as usize {
                    let span = 1 << (LOOK as usize - len);
                    let start = code * span;
                    let entries = &mut fast[start..start + span];
                    if bits <= LOOK as u8 {
                        for (j, item) in entries.iter_mut().enumerate() {
                            let value = extend((j >> (LOOK - u32::from(bits))) as i16, size);
                            item[0] = Code { value, ..entry };
                        }
                    } else {
                        entries.fill([entry, Code::default()]);
                    }
                } else {
                    // Long codes cluster at the top of the 16-bit range.
                    let span = 1 << (16 - len);
                    let end = (1 << 16) - code * span;
                    if long.is_empty() {
                        long.resize(end, Code::default());
                    }
                    long[end - span..end].fill(entry);
                }
                code += 1;
            }
        }
        // Take a second AC symbol when it fits in the same lookahead.
        if !dc {
            for i in 0..fast.len() {
                let a = fast[i][0];
                if a.bits == 0 || a.bits >= LOOK as u8 || a.step == 0 {
                    continue;
                }
                let b = fast[(i << a.bits) & (fast.len() - 1)][0];
                if b.bits > 0 && a.bits + b.bits <= LOOK as u8 {
                    fast[i][1] = b;
                }
            }
        }
        Some(Self {
            fast: fast.try_into().ok()?,
            long,
        })
    }
}

fn extend(bits: i16, size: u8) -> i16 {
    if bits < (1 << size) / 2 {
        bits + 1 - (1 << size)
    } else {
        bits
    }
}

struct Reader<'a> {
    data: &'a [u8],
    next: usize,
    buffer: u64,
    left: u32,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8], bit: usize) -> Option<Self> {
        let next = bit / 8;
        let skip = bit % 8;
        let buffer = u64::from_be_bytes(*data.get(next..)?.first_chunk()?) << skip;
        Some(Self {
            data,
            next: next + 8,
            buffer,
            left: 64 - skip as u32,
        })
    }

    fn bits(&self) -> usize {
        (self.data.len() - 8) * 8
    }

    fn position(&self) -> usize {
        self.next * 8 - self.left as usize
    }

    #[inline(always)]
    fn read(&mut self, table: &Table) -> Option<[Code; 2]> {
        // A 16-bit code plus at most 11 magnitude bits.
        if self.left < 27 {
            let word = u32::from_be_bytes(*self.data.get(self.next..)?.first_chunk()?);
            self.buffer |= u64::from(word) << (32 - self.left);
            self.next += 4;
            self.left += 32;
        }
        let [mut entry, second] = table.fast[(self.buffer >> (64 - LOOK)) as usize];
        if entry.bits == 0 {
            entry = *table.long.get((!self.buffer >> 48) as usize)?;
            if entry.bits == 0 {
                return None;
            }
        }
        if entry.bits > LOOK as u8 {
            std::hint::cold_path();
            let size = entry.value as u8;
            let magnitude = (self.buffer >> (64 - entry.bits)) & ((1 << size) - 1);
            entry.value = extend(magnitude as i16, size);
        }
        self.consume(entry.bits);
        Some([entry, second])
    }

    fn consume(&mut self, bits: u8) {
        self.buffer <<= bits;
        self.left -= u32::from(bits);
    }
}

struct Block<'a> {
    c: usize,
    dc: &'a Table,
    ac: &'a Table,
}

// Store DC and the AC symbols, skipping implicit zeros. A DC word gives the number of AC words that follow.
// Subtracting the guessed DC prefix cancels any wrap in the speculative sums.
#[derive(Clone, Copy)]
struct Word {
    index: u8,
    value: i16,
}

#[derive(Clone, Copy, Default)]
struct Mark {
    bit: usize,
    offset: u32,
    dc: [i16; 3],
}

struct Chunk {
    marks: Vec<Mark>,
    words: Vec<Word>,
    skip: usize,
    prefix: [i16; 3],
}

#[derive(Clone, Copy)]
struct Piece<'a> {
    count: usize,
    prefix: [i16; 3],
    words: &'a [Word],
}

impl Chunk {
    fn new(bit: usize) -> Self {
        Self {
            marks: vec![Mark {
                bit,
                ..Mark::default()
            }],
            words: Vec::new(),
            skip: 0,
            prefix: [0; 3],
        }
    }

    fn len(&self) -> usize {
        self.marks.len() - 1
    }

    fn end(&self) -> Mark {
        self.marks[self.len()]
    }

    fn allocated(&self) -> usize {
        self.marks.capacity() * size_of::<Mark>() + self.words.capacity() * size_of::<Word>()
    }

    /// Keep only the last uninterrupted run. Once in sync a valid stream cannot hit an invalid code.
    fn speculate(
        data: &[u8],
        blocks: &[Block<'_>],
        start: usize,
        stop: usize,
        expected: usize,
        budget: usize,
    ) -> Option<Self> {
        let mut input = Reader::new(data, start)?;
        let mut part = Chunk::new(start);
        part.words.reserve(((stop - start) / 4).min(budget / 8));
        part.marks.reserve(expected + expected / 2);
        while input.position() < stop {
            if part.mcu(&mut input, blocks).is_none() {
                let prev = part.end();
                if prev.bit + 7 >= input.bits() || input.position() >= stop {
                    part.words.truncate(prev.offset as usize);
                    break;
                }
                // A false start can hit an impossible code. Discard the guess and always advance.
                let bit = input.position().max(prev.bit + 1);
                input = Reader::new(data, bit)?;
                part.words.clear();
                part.marks.clear();
                part.marks.push(Mark {
                    bit,
                    ..Mark::default()
                });
            }
            if part.allocated() > budget {
                return None;
            }
        }
        Some(part)
    }

    fn mcu(&mut self, input: &mut Reader<'_>, blocks: &[Block<'_>]) -> Option<()> {
        let mut dc = self.end().dc;
        for b in blocks {
            dc[b.c] = dc[b.c].wrapping_add(input.read(b.dc)?[0].value);
            let start = self.words.len();
            self.words.push(Word {
                index: 0,
                value: dc[b.c],
            });
            let mut pos = 0;
            while pos < 63 {
                let [ac, second] = input.read(b.ac)?;
                if ac.step == 0 {
                    break;
                }
                pos += usize::from(ac.step);
                self.words.push(Word {
                    index: *ZIGZAG.get(pos)? as u8,
                    value: ac.value,
                });
                if second.bits > 0 && pos < 63 {
                    input.consume(second.bits);
                    if second.step == 0 {
                        break;
                    }
                    pos += usize::from(second.step);
                    self.words.push(Word {
                        index: *ZIGZAG.get(pos)? as u8,
                        value: second.value,
                    });
                }
            }
            self.words[start].index = (self.words.len() - start - 1) as u8;
        }
        if input.position() > input.bits() {
            return None;
        }
        self.marks.push(Mark {
            bit: input.position(),
            offset: self.words.len() as u32,
            dc,
        });
        Some(())
    }
}

fn synchronize(
    data: &[u8],
    blocks: &[Block<'_>],
    mcus: usize,
    chunks: usize,
) -> Option<Vec<Chunk>> {
    let bits = (data.len() - 8) * 8;
    if bits == 0 || mcus == 0 || blocks.is_empty() {
        return None;
    }
    let step = bits.div_ceil(chunks);
    let chunks = bits.div_ceil(step);
    // Bound the sparse coefficients and MCU locations even for streams of one-bit codes.
    // The unstuffed scan is freed before IDCT, and the coefficients before RGB allocation.
    const SCRATCH: usize = 256 << 20;
    let guesses: Option<Vec<_>> = (0..chunks)
        .into_par_iter()
        .map(|i| {
            let start = i * step;
            Chunk::speculate(
                data,
                blocks,
                start,
                (start + step).min(bits),
                mcus / chunks,
                SCRATCH / chunks,
            )
        })
        .collect();
    let guesses = guesses?;
    let mut spare = SCRATCH.checked_sub(guesses.iter().map(Chunk::allocated).sum())?;

    // Start at bit zero. A match proves the rest of a guess because the next MCU uses
    // the same tables and block order. The sentinel completes any unsynced tail.
    let mut runs = Vec::new();
    let mut current = Chunk::new(0);
    let mut left = mcus;
    'parts: for mut guess in guesses.into_iter().chain([Chunk::new(bits)]) {
        let mut input = Reader::new(data, current.end().bit)?;
        let limit = current.allocated() + spare;
        for (skip, mark) in guess.marks.iter().enumerate() {
            while input.position() < mark.bit && left > 0 {
                current.mcu(&mut input, blocks)?;
                spare = limit.checked_sub(current.allocated())?;
                left -= 1;
            }
            if left == 0 {
                break 'parts;
            }
            if input.position() == mark.bit {
                let dc = current.end().dc;
                guess.skip = skip;
                guess.prefix = std::array::from_fn(|c| {
                    current.prefix[c]
                        .wrapping_add(dc[c])
                        .wrapping_sub(mark.dc[c])
                });
                left = left.checked_sub(guess.len() - skip)?;
                runs.push(current);
                current = guess;
                break;
            }
        }
    }
    // Only padding may follow the declared MCU count.
    if left != 0 || bits.checked_sub(current.end().bit)? >= 8 {
        return None;
    }
    runs.push(current);
    Some(runs)
}
