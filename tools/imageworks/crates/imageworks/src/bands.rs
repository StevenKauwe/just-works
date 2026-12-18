//! Plan a baseline JPEG decode. Without restart markers, hand the scan to the Huffman decoder.
//! Restart markers reset the decoder, so the MCU rows between them form a JPEG of their own.
//! With vertical subsampling, decode one MCU row of context on each side for smooth upsampling.
use super::baseline;
use std::ops::Range;
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;
use zune_jpeg::errors::DecodeErrors;

pub enum Plan<'a> {
    Continuous(baseline::Scan<'a>),
    Restarted(Bands),
}

pub struct Bands {
    /// The header without its APP and comment segments, and where the frame's height sits in it.
    header: Vec<u8>,
    height_at: usize,
    height: usize,
    width: usize,
    mcu_height: usize,
    /// The MCU rows each band yields.
    bands: Vec<Range<usize>>,
    /// The MCU rows that start a restart interval, and where their bytes start; the last is the end of the scan.
    starts: Vec<(usize, usize)>,
    /// Whether a band needs a row of context on each side.
    context: bool,
}

/// Only single-scan sequential JPEGs can be split here.
pub fn plan(bytes: &[u8], cores: usize) -> Option<Plan<'_>> {
    if cores < 2 {
        return None;
    }
    let mut header = bytes.get(..2)?.to_vec();
    let mut tables = Vec::new();
    let (mut at, mut interval, mut frame) = (2, 0, None);
    let (data, scan) = loop {
        while bytes.get(at..at + 2) == Some(&[0xff, 0xff]) {
            at += 1;
        }
        let [0xff, marker] = *bytes.get(at..at + 2)? else {
            return None;
        };
        let len = usize::from(u16::from_be_bytes([
            *bytes.get(at + 2)?,
            *bytes.get(at + 3)?,
        ]));
        if len < 2 {
            return None;
        }
        let segment = bytes.get(at..at + 2 + len)?;
        match marker {
            0xc0 | 0xc1 => frame = Some((header.len(), segment)),
            0xc4 => tables.push(segment.get(4..)?),
            0xc2..=0xcf if !matches!(marker, 0xc8 | 0xcc) => return None,
            0xdd => {
                interval = usize::from(u16::from_be_bytes([*segment.get(4)?, *segment.get(5)?]))
            }
            _ => {}
        }
        // Metadata stays behind; Adobe's APP14 says how the colours are coded, so it travels.
        if !matches!(marker, 0xe1..=0xed | 0xef | 0xfe) {
            header.extend_from_slice(segment);
        }
        at += 2 + len;
        if marker == 0xda {
            break (at, segment.get(4..)?);
        }
    };
    let (frame_at, frame) = frame?;
    let height = usize::from(u16::from_be_bytes([*frame.get(5)?, *frame.get(6)?]));
    let width = usize::from(u16::from_be_bytes([*frame.get(7)?, *frame.get(8)?]));
    let components = usize::from(*frame.get(9)?);
    // One interleaved scan holding every component.
    if usize::from(*scan.first()?) != components || height == 0 || width == 0 {
        return None;
    }
    if interval == 0 {
        if frame[4] != 8
            || !matches!(components, 1 | 3)
            || scan.get(1 + 2 * components..)? != [0, 63, 0]
        {
            return None;
        }
        return Some(Plan::Continuous(baseline::Scan {
            tables,
            selectors: &scan[1..1 + 2 * components],
            entropy: &bytes[data..],
        }));
    }
    let factors: Vec<(usize, usize)> = (0..components)
        .map(|c| {
            frame
                .get(11 + 3 * c)
                .map(|f| (usize::from(f >> 4), usize::from(f & 15)))
        })
        .collect::<Option<_>>()?;
    let h_max = factors.iter().map(|f| f.0).max()?;
    let v_max = factors.iter().map(|f| f.1).max()?;
    let (mcu_width, mcu_height) = if components == 1 {
        (8, 8)
    } else {
        (8 * h_max, 8 * v_max)
    };
    if mcu_width == 0 || mcu_height == 0 {
        return None;
    }
    let per_row = width.div_ceil(mcu_width);
    let rows = height.div_ceil(mcu_height);
    // Where each restart interval's bytes start, then the end of the scan.
    let mut intervals = vec![data];
    let mut i = data;
    let end = loop {
        i += bytes.get(i..)?.iter().position(|&b| b == 0xff)? + 1;
        match *bytes.get(i)? {
            0xd0..=0xd7 => intervals.push(i + 1),
            0x00 | 0xff => continue,
            _ => break i - 1,
        }
        i += 1;
    };
    if intervals.len() != (per_row * rows).div_ceil(interval) {
        return None;
    }
    let mut starts: Vec<(usize, usize)> = intervals
        .iter()
        .enumerate()
        .filter(|(n, _)| n * interval % per_row == 0)
        .map(|(n, &at)| (n * interval / per_row, at))
        .collect();
    starts.push((rows, end + 2));
    // A few bands per core, each a run of whole intervals.
    let want = rows.div_ceil(4 * cores).max(1);
    let mut bands = Vec::new();
    let mut first = 0;
    for &(row, _) in &starts[1..] {
        if row - first >= want || row == rows {
            bands.push(first..row);
            first = row;
        }
    }
    if bands.len() < 2 {
        return None;
    }
    let context = factors.iter().any(|f| f.1 < v_max);
    Some(Plan::Restarted(Bands {
        header,
        height_at: frame_at + 5,
        height,
        width,
        mcu_height,
        bands,
        starts,
        context,
    }))
}

impl Bands {
    /// Decode every band into one RGB picture of `size` bytes.
    pub fn decode(&self, bytes: &[u8], size: usize) -> Result<Vec<u8>, DecodeErrors> {
        use rayon::prelude::*;
        if (self.width * self.height).checked_mul(3) != Some(size) {
            return Err(DecodeErrors::FormatStatic("inconsistent frame dimensions"));
        }
        let mut out = vec![0u8; size];
        let row_bytes = self.width * 3;
        let lines = |rows: &Range<usize>| {
            (rows.end * self.mcu_height).min(self.height) - rows.start * self.mcu_height
        };
        let mut slices = Vec::with_capacity(self.bands.len());
        let mut rest = out.as_mut_slice();
        for band in &self.bands {
            let (slice, tail) = rest.split_at_mut(lines(band) * row_bytes);
            slices.push(slice);
            rest = tail;
        }
        slices
            .into_par_iter()
            .zip(&self.bands)
            .try_for_each(|(slice, band)| {
                // The decoded rows: the band, widened to the restart intervals around it for context.
                let at = |row: usize| {
                    self.starts
                        .iter()
                        .position(|&(r, _)| r == row)
                        .expect("a band edge")
                };
                let (mut from, mut to) = (at(band.start), at(band.end));
                if self.context {
                    from = from.saturating_sub(1);
                    to = (to + 1).min(self.starts.len() - 1);
                }
                let rows = self.starts[from].0..self.starts[to].0;
                let mut file = Vec::with_capacity(
                    self.header.len() + self.starts[to].1 - self.starts[from].1 + 2,
                );
                file.extend_from_slice(&self.header);
                file[self.height_at..self.height_at + 2]
                    .copy_from_slice(&(lines(&rows) as u16).to_be_bytes());
                // Up to the marker that starts the next decoded interval (or the end of the scan).
                file.extend_from_slice(&bytes[self.starts[from].1..self.starts[to].1 - 2]);
                file.extend_from_slice(&[0xff, 0xd9]);
                let options = DecoderOptions::default()
                    .set_strict_mode(false)
                    .set_max_width(65_535)
                    .set_max_height(65_535)
                    .jpeg_set_out_colorspace(ColorSpace::RGB);
                let mut decoder =
                    JpegDecoder::new_with_options(ZCursor::new(file.as_slice()), options);
                if rows == *band {
                    return decoder.decode_into(slice);
                }
                let decoded = decoder.decode()?;
                let skip = (band.start - rows.start) * self.mcu_height * row_bytes;
                slice.copy_from_slice(&decoded[skip..skip + slice.len()]);
                Ok(())
            })?;
        Ok(out)
    }
}
