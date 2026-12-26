//! A progressive JPEG encoder that uses every core. It follows libjpeg's arithmetic: its colour conversion, 2×2
//! chroma averaging, accurate integer DCT, quantisation, `jpeg_simple_progression` scan script and per-scan optimal
//! Huffman tables. Each scan is cut into bands that are counted and coded in parallel; a band ends any pending run
//! of empty blocks, so the bands join without shared state.
use crate::baseline;
use rayon::prelude::*;

/// A picture ready to be coded at any quality: its DCT, eight times too large and not yet quantised.
pub(crate) struct Picture<'a> {
    planes: [Plane; 3],
    /// Written with its luma alone.
    grey: bool,
    icc: Option<&'a [u8]>,
    width: usize,
    height: usize,
}

/// A picture quantised for one quality.
pub(crate) struct Coded {
    /// The luma and chroma steps in natural order.
    tables: [[u16; 64]; 2],
    planes: [Plane; 3],
}

impl<'a> Picture<'a> {
    /// `rgb` is width × height × 3 bytes, to be coded as progressive 4:2:0.
    pub fn new(rgb: &[u8], width: usize, height: usize, icc: Option<&'a [u8]>) -> Self {
        Self {
            planes: transform(rgb, width, height),
            grey: false,
            icc,
            width,
            height,
        }
    }

    /// `rgb` as for [`Self::new`], all of it grey, to be coded as progressive with one component.
    pub fn grey(rgb: &[u8], width: usize, height: usize) -> Self {
        Self {
            grey: true,
            ..Self::new(rgb, width, height, None)
        }
    }

    /// Quantise for `quality` (1 to 100).
    pub fn code(&self, quality: u8) -> Coded {
        let tables = [scaled(&LUMA, quality), scaled(&CHROMA, quality)];
        let quant = tables.map(|t| Quant::new(&t));
        let planes = std::array::from_fn(|c| {
            let plane = &self.planes[c];
            Plane {
                blocks: plane
                    .blocks
                    .par_iter()
                    .with_min_len(plane.across)
                    .map(|block| quant[c.min(1)].divide(block))
                    .collect(),
                ..*plane
            }
        });
        Coded { tables, planes }
    }

    /// The RGB pixels a decoder makes of `coded`.
    pub fn decoded(&self, coded: &Coded) -> Vec<u8> {
        let blocks = coded.planes.each_ref().map(|p| &p.blocks[..]);
        baseline::rebuild(blocks, &coded.tables, self.width, self.height)
    }

    pub fn write(&self, coded: &Coded) -> Vec<u8> {
        // A band per four MCU rows: enough work for every core, and the same file on any machine.
        self.write_in(coded, self.height.div_ceil(64).clamp(1, 64))
    }

    /// [`Self::write`] with each scan cut into `bands`.
    pub fn write_in(&self, coded: &Coded, bands: usize) -> Vec<u8> {
        write(coded, self, bands)
    }
}

fn write(Coded { tables, planes }: &Coded, picture: &Picture<'_>, bands: usize) -> Vec<u8> {
    let Picture {
        grey,
        icc,
        width,
        height,
        ..
    } = *picture;
    let at_least: [Vec<[u64; 3]>; 3] =
        std::array::from_fn(|c| planes[c].blocks.par_iter().map(at_least).collect());
    let scans: Vec<Scan> = SCRIPT
        .iter()
        .filter(|scan| !grey || scan.0.contains(&0))
        .map(|&(comps, ss, se, ah, al)| Scan {
            comps: if grey { &comps[..1] } else { comps },
            ss,
            se,
            ah,
            al,
        })
        .collect();
    // Model each band once into tokens and symbol counts, build each scan's tables, then write the tokens.
    let jobs: Vec<(usize, usize)> = (0..scans.len())
        .flat_map(|s| (0..bands).map(move |b| (s, b)))
        .collect();
    let modelled: Vec<Tokens> = map(&jobs, |&(s, b)| {
        let mut tokens = Tokens::default();
        tokens
            .tokens
            .reserve(planes[scans[s].comps[0]].blocks.len() * 4 / bands);
        code_band(&scans[s], planes, &at_least, b, bands, &mut tokens);
        tokens
    });
    let huffman: Vec<[Option<Table>; 2]> = (0..scans.len())
        .map(|s| {
            let mut sum = [[0u32; 257]; 2];
            for band in &modelled[s * bands..(s + 1) * bands] {
                for (t, row) in band.counts.iter().enumerate() {
                    for (n, c) in row.iter().enumerate() {
                        sum[t][n] += c;
                    }
                }
            }
            sum.map(|freq| freq.iter().any(|&f| f > 0).then(|| Table::optimal(&freq)))
        })
        .collect();
    let coded: Vec<Bits> = map(&jobs, |&(s, b)| modelled[s * bands + b].write(&huffman[s]));

    let mut out = Vec::with_capacity(coded.iter().map(|b| b.bytes.len()).sum::<usize>() + 4096);
    out.extend_from_slice(&[0xff, 0xd8]);
    segment(
        &mut out,
        0xe0,
        &[b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0],
    );
    if let Some(icc) = icc {
        let chunks = icc.chunks(65_519);
        let count = chunks.len() as u8;
        for (n, chunk) in chunks.enumerate() {
            let mut body = b"ICC_PROFILE\0".to_vec();
            body.extend_from_slice(&[n as u8 + 1, count]);
            body.extend_from_slice(chunk);
            segment(&mut out, 0xe2, &body);
        }
    }
    for (id, table) in tables[..if grey { 1 } else { 2 }].iter().enumerate() {
        let mut body = vec![id as u8];
        body.extend(ZIGZAG.iter().map(|&n| table[n] as u8));
        segment(&mut out, 0xdb, &body);
    }
    let (w, h) = ((width as u16).to_be_bytes(), (height as u16).to_be_bytes());
    let components: &[u8] = if grey {
        &[1, 1, 0x11, 0]
    } else {
        &[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]
    };
    segment(
        &mut out,
        0xc2,
        &[&[8, h[0], h[1], w[0], w[1]], components].concat(),
    );
    for (s, scan) in scans.iter().enumerate() {
        for (class_id, table) in huffman[s].iter().enumerate() {
            if let Some(table) = table {
                let class = if scan.ss == 0 { 0x00 } else { 0x10 };
                let mut body = vec![class | class_id as u8];
                body.extend_from_slice(&table.counts);
                body.extend_from_slice(&table.symbols);
                segment(&mut out, 0xc4, &body);
            }
        }
        let mut body = vec![scan.comps.len() as u8];
        for &c in scan.comps {
            let t = u8::from(c > 0);
            body.extend_from_slice(&[c as u8 + 1, if scan.ss == 0 { t << 4 } else { t }]);
        }
        body.extend_from_slice(&[scan.ss, scan.se, scan.ah << 4 | scan.al]);
        segment(&mut out, 0xda, &body);
        let mut joined = Stuffed {
            out: &mut out,
            acc: 0,
            n: 0,
        };
        for band in &coded[s * bands..(s + 1) * bands] {
            let (words, rest) = band.bytes.as_chunks::<4>();
            for word in words {
                joined.put(u32::from_be_bytes(*word), 32);
            }
            for &byte in rest {
                joined.put(u32::from(byte), 8);
            }
            joined.put(band.acc as u32, band.n);
        }
        joined.finish();
    }
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}

fn map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    items.par_iter().map(f).collect()
}

fn segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) {
    out.extend_from_slice(&[0xff, marker]);
    out.extend_from_slice(&(body.len() as u16 + 2).to_be_bytes());
    out.extend_from_slice(body);
}

/// libjpeg's `jpeg_simple_progression` for YCbCr: components, Ss, Se, Ah, Al.
const SCRIPT: [(&[usize], u8, u8, u8, u8); 10] = [
    (&[0, 1, 2], 0, 0, 0, 1),
    (&[0], 1, 5, 0, 2),
    (&[2], 1, 63, 0, 1),
    (&[1], 1, 63, 0, 1),
    (&[0], 6, 63, 0, 2),
    (&[0], 1, 63, 2, 1),
    (&[0, 1, 2], 0, 0, 1, 0),
    (&[2], 1, 63, 1, 0),
    (&[1], 1, 63, 1, 0),
    (&[0], 1, 63, 1, 0),
];

struct Scan {
    comps: &'static [usize],
    ss: u8,
    se: u8,
    ah: u8,
    al: u8,
}

/// Coefficients in zigzag order, one block after another in raster order.
struct Plane {
    blocks: Vec<[i16; 64]>,
    /// Blocks per row and rows, padded to whole MCUs.
    across: usize,
    down: usize,
    /// Blocks that hold picture, which a scan of this component alone covers.
    real_across: usize,
    real_down: usize,
}

const LUMA: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];
const CHROMA: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];
/// The natural-order index of each zigzag position.
pub(super) const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// libjpeg's `jpeg_quality_scaling` and `jpeg_add_quant_table` with baseline limits.
fn scaled(base: &[u16; 64], quality: u8) -> [u16; 64] {
    let q = u32::from(quality.clamp(1, 100));
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    base.map(|b| ((u32::from(b) * scale + 50) / 100).clamp(1, 255) as u16)
}

/// Colour conversion, chroma averaging and DCT, a row of MCUs per task.
fn transform(rgb: &[u8], width: usize, height: usize) -> [Plane; 3] {
    let (mcus_across, mcus_down) = (width.div_ceil(16), height.div_ceil(16));
    let plane = |across, down, real_across, real_down| Plane {
        blocks: vec![[0; 64]; across * down],
        across,
        down,
        real_across,
        real_down,
    };
    let chroma = || {
        plane(
            mcus_across,
            mcus_down,
            width.div_ceil(2).div_ceil(8),
            height.div_ceil(2).div_ceil(8),
        )
    };
    let mut planes = [
        plane(
            2 * mcus_across,
            2 * mcus_down,
            width.div_ceil(8),
            height.div_ceil(8),
        ),
        chroma(),
        chroma(),
    ];
    let [y, cb, cr] = &mut planes;
    y.blocks
        .par_chunks_mut(4 * mcus_across)
        .zip(cb.blocks.par_chunks_mut(mcus_across))
        .zip(cr.blocks.par_chunks_mut(mcus_across))
        .enumerate()
        .for_each(|(row, ((y, cb), cr))| mcu_row(rgb, width, height, row, y, cb, cr));
    planes
}

/// libjpeg's FIX for 16 fraction bits.
const fn fix(x: f64) -> i32 {
    (x * 65536.0 + 0.5) as i32
}

fn mcu_row(
    rgb: &[u8],
    width: usize,
    height: usize,
    row: usize,
    y_blocks: &mut [[i16; 64]],
    cb_blocks: &mut [[i16; 64]],
    cr_blocks: &mut [[i16; 64]],
) {
    let across = width.div_ceil(16) * 16;
    let half_across = across / 2;
    // 16 rows of Y, and 8 of each chroma averaged 2×2, with the right and bottom edges repeated.
    let mut ys = vec![0u8; across * 16];
    let mut cbs = vec![0u16; half_across * 8];
    let mut crs = vec![0u16; half_across * 8];
    let (r_y, g_y, b_y) = (fix(0.29900), fix(0.58700), fix(0.11400));
    let (r_cb, g_cb) = (fix(0.16874), fix(0.33126));
    let (g_cr, b_cr) = (fix(0.41869), fix(0.08131));
    let half = fix(0.5);
    let offset = (128 << 16) + (1 << 15) - 1;
    let mut cb_line = vec![0u8; across];
    let mut cr_line = vec![0u8; across];
    for line in 0..16 {
        let src_row = (row * 16 + line).min(height - 1);
        let src = &rgb[src_row * width * 3..(src_row + 1) * width * 3];
        let y_line = &mut ys[line * across..(line + 1) * across];
        for (x, px) in src.as_chunks::<3>().0.iter().enumerate() {
            let (r, g, b) = (i32::from(px[0]), i32::from(px[1]), i32::from(px[2]));
            y_line[x] = ((r_y * r + g_y * g + b_y * b + (1 << 15)) >> 16) as u8;
            cb_line[x] = ((-r_cb * r - g_cb * g + half * b + offset) >> 16) as u8;
            cr_line[x] = ((half * r - g_cr * g - b_cr * b + offset) >> 16) as u8;
        }
        for x in width..across {
            y_line[x] = y_line[width - 1];
            cb_line[x] = cb_line[width - 1];
            cr_line[x] = cr_line[width - 1];
        }
        // Sum each pair of columns into the chroma row this line belongs to.
        let at = (line / 2) * half_across;
        for (plane, line) in [(&mut cbs, &cb_line), (&mut crs, &cr_line)] {
            for (sum, pair) in plane[at..at + half_across]
                .iter_mut()
                .zip(line.as_chunks::<2>().0)
            {
                *sum += u16::from(pair[0]) + u16::from(pair[1]);
            }
        }
    }
    let mut block = [0i32; 64];
    let blocks_across = across / 8;
    for (n, out) in y_blocks.iter_mut().enumerate() {
        let (by, bx) = (n / blocks_across, n % blocks_across);
        for (r, dst) in block.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let src = &ys[(by * 8 + r) * across + bx * 8..][..8];
            for (d, &v) in dst.iter_mut().zip(src) {
                *d = i32::from(v) - 128;
            }
        }
        *out = dct(&block);
    }
    for (plane, out) in [(&cbs, cb_blocks), (&crs, cr_blocks)] {
        for (bx, out) in out.iter_mut().enumerate() {
            for (r, dst) in block.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                let src = &plane[r * half_across + bx * 8..][..8];
                // libjpeg's h2v2 downsampling rounds alternately down and up along a row.
                for (c, (d, &sum)) in dst.iter_mut().zip(src).enumerate() {
                    *d = ((i32::from(sum) + 1 + (c & 1) as i32) >> 2) - 128;
                }
            }
            *out = dct(&block);
        }
    }
}

fn at_least(block: &[i16; 64]) -> [u64; 3] {
    let mut masks = [0u64; 3];
    for (k, &c) in block.iter().enumerate() {
        let a = c.unsigned_abs();
        masks[0] |= u64::from(a >= 1) << k;
        masks[1] |= u64::from(a >= 2) << k;
        masks[2] |= u64::from(a >= 4) << k;
    }
    masks
}

/// A quantisation table as libjpeg divides by it: rounding to nearest, by multiplying with a reciprocal.
struct Quant {
    half: [u32; 64],
    reciprocal: [u64; 64],
}
impl Quant {
    /// For a table in natural order; the DCT's output is 8 times too large, so each step is 8 times larger.
    fn new(table: &[u16; 64]) -> Self {
        // floor(n / q) is exactly (n * ceil(2^40 / q)) >> 40 for every n below 2^20 and q below 2^12.
        let step = |k: usize| u64::from(table[ZIGZAG[k]]) * 8;
        Self {
            half: std::array::from_fn(|k| (step(k) / 2) as u32),
            reciprocal: std::array::from_fn(|k| (1u64 << 40).div_ceil(step(k))),
        }
    }
    fn divide(&self, block: &[i16; 64]) -> [i16; 64] {
        std::array::from_fn(|k| {
            let v = block[k];
            let n = u32::from(v.unsigned_abs()) + self.half[k];
            let m = ((u64::from(n) * self.reciprocal[k]) >> 40) as i16;
            if v < 0 { -m } else { m }
        })
    }
}

/// libjpeg's accurate integer forward DCT (jfdctint.c), in zigzag order. Each pass works on all eight rows (or
/// columns) at once, so the compiler can use vector instructions.
fn dct(data: &[i32; 64]) -> [i16; 64] {
    // Lanes: lanes[k][j] is element k of row j.
    let mut lanes = [[0i32; 8]; 8];
    for (j, row) in data.as_chunks::<8>().0.iter().enumerate() {
        for k in 0..8 {
            lanes[k][j] = row[k];
        }
    }
    dct_pass(&mut lanes, true);
    // lanes[k][j] is now coefficient k of row j; transpose so each lane holds a column.
    let mut columns = [[0i32; 8]; 8];
    for k in 0..8 {
        for j in 0..8 {
            columns[j][k] = lanes[k][j];
        }
    }
    dct_pass(&mut columns, false);
    // columns[v][u] is coefficient (row v, column u).
    std::array::from_fn(|k| {
        let n = ZIGZAG[k];
        // Eight times the coefficient of 8-bit samples: at most 2^13.
        columns[n / 8][n % 8] as i16
    })
}

// Lane j of every row of `d` is one 1-D DCT; indexing by lane is what lets the compiler vectorise across them.
#[allow(clippy::needless_range_loop)]
fn dct_pass(d: &mut [[i32; 8]; 8], first: bool) {
    const CONST_BITS: i32 = 13;
    const PASS1_BITS: i32 = 2;
    let odd = if first {
        CONST_BITS - PASS1_BITS
    } else {
        CONST_BITS + PASS1_BITS
    };
    let round_odd = 1 << (odd - 1);
    let round_even = if first { 0 } else { 1 << (PASS1_BITS - 1) };
    for j in 0..8 {
        let (tmp0, tmp7) = (d[0][j] + d[7][j], d[0][j] - d[7][j]);
        let (tmp1, tmp6) = (d[1][j] + d[6][j], d[1][j] - d[6][j]);
        let (tmp2, tmp5) = (d[2][j] + d[5][j], d[2][j] - d[5][j]);
        let (tmp3, tmp4) = (d[3][j] + d[4][j], d[3][j] - d[4][j]);
        let (tmp10, tmp13) = (tmp0 + tmp3, tmp0 - tmp3);
        let (tmp11, tmp12) = (tmp1 + tmp2, tmp1 - tmp2);
        if first {
            d[0][j] = (tmp10 + tmp11) << PASS1_BITS;
            d[4][j] = (tmp10 - tmp11) << PASS1_BITS;
        } else {
            d[0][j] = (tmp10 + tmp11 + round_even) >> PASS1_BITS;
            d[4][j] = (tmp10 - tmp11 + round_even) >> PASS1_BITS;
        }
        let z1 = (tmp12 + tmp13) * 4433;
        d[2][j] = (z1 + tmp13 * 6270 + round_odd) >> odd;
        d[6][j] = (z1 - tmp12 * 15137 + round_odd) >> odd;
        let (z1, z2, z3, z4) = (tmp4 + tmp7, tmp5 + tmp6, tmp4 + tmp6, tmp5 + tmp7);
        let z5 = (z3 + z4) * 9633;
        let (tmp4, tmp5, tmp6, tmp7) = (tmp4 * 2446, tmp5 * 16819, tmp6 * 25172, tmp7 * 12299);
        let (z1, z2) = (z1 * -7373, z2 * -20995);
        let (z3, z4) = (z3 * -16069 + z5, z4 * -3196 + z5);
        d[7][j] = (tmp4 + z1 + z3 + round_odd) >> odd;
        d[5][j] = (tmp5 + z2 + z4 + round_odd) >> odd;
        d[3][j] = (tmp6 + z2 + z3 + round_odd) >> odd;
        d[1][j] = (tmp7 + z1 + z4 + round_odd) >> odd;
    }
}

/// A band's coding as tokens, and how often each Huffman symbol occurs. A token is a symbol and the bits after
/// it (bit 31 set, table in bit 30, symbol in bits 22–29, bit count in 16–21, bits in 0–15), or up to 16 bits alone
/// (bit count in 16–21, bits in 0–15).
struct Tokens {
    tokens: Vec<u32>,
    counts: [[u32; 257]; 2],
}
impl Default for Tokens {
    fn default() -> Self {
        Self {
            tokens: Vec::new(),
            counts: [[0; 257]; 2],
        }
    }
}
impl Tokens {
    /// A Huffman symbol from `table`, then the low `count` (at most 16) bits of `value`.
    fn symbol(&mut self, table: usize, symbol: u8, value: u32, count: u32) {
        self.counts[table][usize::from(symbol)] += 1;
        let bits = value & ((1 << count) - 1);
        self.tokens
            .push(1 << 31 | (table as u32) << 30 | u32::from(symbol) << 22 | count << 16 | bits);
    }
    /// Correction bits, one per byte, as they go in the file.
    fn bits(&mut self, bits: &[u8]) {
        for group in bits.chunks(16) {
            let value = group.iter().fold(0, |v, &b| v << 1 | u32::from(b));
            self.tokens.push((group.len() as u32) << 16 | value);
        }
    }
    fn write(&self, tables: &[Option<Table>; 2]) -> Bits {
        let mut bits = Bits::default();
        bits.bytes.reserve(self.tokens.len() * 2);
        let codes = tables.each_ref().map(|t| t.as_ref().map(|t| &t.codes));
        for &token in &self.tokens {
            let (count, value) = ((token >> 16) & 63, token & 0xffff);
            if token >> 31 == 0 {
                bits.put(u64::from(value), count);
                continue;
            }
            let table = codes[(token >> 30 & 1) as usize].expect("counted");
            let (code, len) = table[((token >> 22) & 0xff) as usize];
            bits.put(
                u64::from(code) << count | u64::from(value),
                u32::from(len) + count,
            );
        }
        bits.settle()
    }
}

/// Bits without byte stuffing, ending part-way through a byte.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    acc: u64,
    n: u32,
}
impl Bits {
    fn put(&mut self, value: u64, count: u32) {
        self.acc = self.acc << count | value;
        self.n += count;
        if self.n >= 32 {
            self.n -= 32;
            self.bytes
                .extend_from_slice(&((self.acc >> self.n) as u32).to_be_bytes());
            self.acc &= (1 << self.n) - 1;
        }
    }
    /// Whole bytes into `bytes`, leaving fewer than 8 bits in `acc`.
    fn settle(mut self) -> Self {
        while self.n >= 8 {
            self.n -= 8;
            self.bytes.push((self.acc >> self.n) as u8);
        }
        self.acc &= (1 << self.n) - 1;
        self
    }
}
/// Bits as they go in the file: a 0 after every 0xff, padded with ones at the end.
struct Stuffed<'a> {
    out: &'a mut Vec<u8>,
    acc: u64,
    n: u32,
}
impl Stuffed<'_> {
    fn put(&mut self, value: u32, count: u32) {
        self.acc = self.acc << count | u64::from(value);
        self.n += count;
        while self.n >= 8 {
            self.n -= 8;
            let byte = (self.acc >> self.n) as u8;
            self.out.push(byte);
            if byte == 0xff {
                self.out.push(0);
            }
        }
        self.acc &= (1 << self.n) - 1;
    }
    fn finish(mut self) {
        if self.n > 0 {
            let pad = 8 - self.n;
            self.put((1 << pad) - 1, pad);
        }
    }
}

fn bit_length(v: u32) -> u32 {
    32 - v.leading_zeros()
}

/// Code one band of a scan: a share of its MCU rows (DC scans) or block rows (AC scans).
fn code_band(
    scan: &Scan,
    planes: &[Plane; 3],
    at_least: &[Vec<[u64; 3]>; 3],
    band: usize,
    bands: usize,
    sink: &mut Tokens,
) {
    let al = u32::from(scan.al);
    if scan.ss == 0 {
        if let [c] = *scan.comps {
            // Alone, a component is coded block by block, and only the blocks that hold picture.
            let p = &planes[c];
            let rows = band * p.real_down / bands..(band + 1) * p.real_down / bands;
            let dc = |by: usize, bx: usize| i32::from(p.blocks[by * p.across + bx][0]) >> al;
            let mut last = match rows.start {
                0 => 0,
                row => dc(row - 1, p.real_across - 1),
            };
            for (by, bx) in rows.flat_map(|by| (0..p.real_across).map(move |bx| (by, bx))) {
                code_dc(scan, c, dc(by, bx), &mut last, sink);
            }
            return;
        }
        let (down, across) = (planes[1].down, planes[1].across);
        let rows = band * down / bands..(band + 1) * down / bands;
        let mut last = [0i32; 3];
        if rows.start > 0 {
            // The DC each component ends the previous band with: its last block in MCU order.
            for (c, last) in last.iter_mut().enumerate() {
                let p = &planes[c];
                let row = rows.start * (p.down / down) - 1;
                *last = i32::from(p.blocks[row * p.across + p.across - 1][0]) >> al;
            }
        }
        for my in rows {
            for mx in 0..across {
                for &c in scan.comps {
                    let p = &planes[c];
                    let (v, h) = (p.down / down, p.across / across);
                    for dy in 0..v {
                        for dx in 0..h {
                            let block = &p.blocks[(my * v + dy) * p.across + mx * h + dx];
                            code_dc(scan, c, i32::from(block[0]) >> al, &mut last[c], sink);
                        }
                    }
                }
            }
        }
        return;
    }
    let c = scan.comps[0];
    let p = &planes[c];
    let table = usize::from(c > 0);
    let rows = band * p.real_down / bands..(band + 1) * p.real_down / bands;
    let mut ac = Ac {
        eobrun: 0,
        pending: Vec::new(),
        table,
    };
    for by in rows {
        for bx in 0..p.real_across {
            let (block, masks) = (
                &p.blocks[by * p.across + bx],
                &at_least[c][by * p.across + bx],
            );
            if scan.ah == 0 {
                ac.first(block, masks, scan, sink);
            } else {
                ac.refine(block, masks, scan, sink);
            }
        }
    }
    ac.flush(sink);
}

/// A block's mean: its difference from the block before, or its next bit.
fn code_dc(scan: &Scan, component: usize, value: i32, last: &mut i32, sink: &mut Tokens) {
    if scan.ah == 0 {
        let diff = value - *last;
        *last = value;
        let size = bit_length(diff.unsigned_abs());
        let bits = if diff < 0 { diff - 1 } else { diff };
        sink.symbol(usize::from(component > 0), size as u8, bits as u32, size);
    } else {
        sink.bits(&[(value & 1) as u8]);
    }
}

/// libjpeg's progressive AC coding (jcphuff.c): an end-of-band run and its pending correction bits.
struct Ac {
    eobrun: u32,
    pending: Vec<u8>,
    table: usize,
}
impl Ac {
    #[inline(always)]
    fn flush(&mut self, sink: &mut Tokens) {
        if self.eobrun > 0 {
            self.flush_run(sink);
        }
    }
    #[inline(never)]
    fn flush_run(&mut self, sink: &mut Tokens) {
        {
            let size = bit_length(self.eobrun) - 1;
            sink.symbol(self.table, (size << 4) as u8, self.eobrun, size);
            self.eobrun = 0;
            sink.bits(&self.pending);
            self.pending.clear();
        }
    }
    fn first(&mut self, block: &[i16; 64], masks: &[u64; 3], scan: &Scan, sink: &mut Tokens) {
        let al = u32::from(scan.al);
        let (ss, se) = (usize::from(scan.ss), usize::from(scan.se));
        let mut nonzero = masks[al as usize] & (u64::MAX >> (63 - se)) & (u64::MAX << ss);
        let mut next = ss;
        while nonzero != 0 {
            let k = nonzero.trailing_zeros() as usize;
            nonzero &= nonzero - 1;
            let v = i32::from(block[k]);
            let magnitude = v.unsigned_abs() >> al;
            let bits = if v < 0 { !magnitude } else { magnitude };
            let mut run = (k - next) as u32;
            self.flush(sink);
            while run > 15 {
                sink.symbol(self.table, 0xf0, 0, 0);
                run -= 16;
            }
            let size = bit_length(magnitude);
            sink.symbol(self.table, (run << 4 | size) as u8, bits, size);
            next = k + 1;
        }
        if next <= se {
            self.eobrun += 1;
            if self.eobrun == 0x7fff {
                self.flush(sink);
            }
        }
    }
    fn refine(&mut self, block: &[i16; 64], masks: &[u64; 3], scan: &Scan, sink: &mut Tokens) {
        let al = u32::from(scan.al);
        let (ss, se) = (usize::from(scan.ss), usize::from(scan.se));
        let range = (u64::MAX >> (63 - se)) & (u64::MAX << ss);
        let mut nonzero = masks[al as usize] & range;
        // Coefficients whose size is exactly 1 at this bit: newly nonzero in this pass.
        let ones = nonzero & !masks[al as usize + 1];
        // The last coefficient that becomes nonzero in this pass.
        let eob = if ones == 0 {
            0
        } else {
            63 - ones.leading_zeros() as usize
        };
        let mut corrections = [0u8; 64];
        let mut held = 0;
        // Zeros since the last coded coefficient; coefficients already nonzero don't count.
        let (mut run, mut after) = (0u32, ss);
        while nonzero != 0 {
            let k = nonzero.trailing_zeros() as usize;
            nonzero &= nonzero - 1;
            run += (k - after) as u32;
            after = k + 1;
            while run > 15 && k <= eob {
                self.flush(sink);
                sink.symbol(self.table, 0xf0, 0, 0);
                run -= 16;
                sink.bits(&corrections[..held]);
                held = 0;
            }
            if ones & (1 << k) == 0 {
                corrections[held] = (u32::from(block[k].unsigned_abs()) >> al & 1) as u8;
                held += 1;
                continue;
            }
            self.flush(sink);
            sink.symbol(
                self.table,
                (run << 4 | 1) as u8,
                u32::from(block[k] >= 0),
                1,
            );
            sink.bits(&corrections[..held]);
            held = 0;
            run = 0;
        }
        run += (se + 1 - after) as u32;
        if run > 0 || held > 0 {
            self.eobrun += 1;
            self.pending.extend_from_slice(&corrections[..held]);
            if self.eobrun == 0x7fff || self.pending.len() > 1000 - 64 + 1 {
                self.flush(sink);
            }
        }
    }
}

/// An optimal Huffman table for `freq` (libjpeg's `jpeg_gen_optimal_table`), codes limited to 16 bits.
struct Table {
    counts: [u8; 16],
    symbols: Vec<u8>,
    codes: [(u16, u8); 256],
}
impl Table {
    fn optimal(freq: &[u32; 257]) -> Self {
        let mut freq: [u64; 257] = freq.map(u64::from);
        freq[256] = 1;
        let mut size = [0u32; 257];
        let mut others = [usize::MAX; 257];
        loop {
            let smallest = |skip: usize| {
                let mut best: Option<usize> = None;
                for i in 0..257 {
                    if freq[i] > 0 && i != skip && best.is_none_or(|b| freq[i] <= freq[b]) {
                        best = Some(i);
                    }
                }
                best
            };
            let Some(c1) = smallest(usize::MAX) else {
                break;
            };
            let Some(c2) = smallest(c1) else { break };
            freq[c1] += freq[c2];
            freq[c2] = 0;
            let mut c = c1;
            size[c] += 1;
            while others[c] != usize::MAX {
                c = others[c];
                size[c] += 1;
            }
            others[c] = c2;
            let mut c = c2;
            size[c] += 1;
            while others[c] != usize::MAX {
                c = others[c];
                size[c] += 1;
            }
        }
        let mut bits = [0u32; 33];
        for &s in &size {
            if s > 0 {
                bits[s as usize] += 1;
            }
        }
        for i in (17..=32).rev() {
            while bits[i] > 0 {
                let mut j = i - 2;
                while bits[j] == 0 {
                    j -= 1;
                }
                bits[i] -= 2;
                bits[i - 1] += 1;
                bits[j + 1] += 2;
                bits[j] -= 1;
            }
        }
        let mut longest = 16;
        while bits[longest] == 0 {
            longest -= 1;
        }
        bits[longest] -= 1;
        let mut symbols = Vec::new();
        for len in 1..=32 {
            symbols.extend((0..256).filter(|&s| size[s] == len).map(|s| s as u8));
        }
        let counts: [u8; 16] = std::array::from_fn(|i| bits[i + 1] as u8);
        let mut codes = [(0u16, 0u8); 256];
        let (mut code, mut at) = (0u16, 0);
        for (len, &count) in counts.iter().enumerate() {
            for _ in 0..count {
                codes[usize::from(symbols[at])] = (code, len as u8 + 1);
                code += 1;
                at += 1;
            }
            code <<= 1;
        }
        symbols.truncate(at);
        Self {
            counts,
            symbols,
            codes,
        }
    }
}
