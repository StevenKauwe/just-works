//! Shrinking: the same PDF in fewer bytes. Its objects are kept and written anew, tightly; only its pictures change, and
//! each to the smallest that still looks the same at the size it is shown, or that is the same if it has one bit to the
//! pixel.
//!
//! [`graph`](crate::graph) reads and writes the objects, [`placed`] finds how large each picture is shown, [`picture`] codes one
//! again, [`bits`] one of one bit to the pixel (with [`jbig2`]), and [`check`] compares the new file with the old before
//! anyone gets it.
mod bits;
pub(crate) mod check;
mod jbig2;
mod picture;
mod placed;
#[cfg(test)]
mod tests;

use crate::graph::{self, Graph, New};
use crate::{Document, Error};
use flate2::{
    Compression,
    read::{DeflateDecoder, ZlibDecoder},
    write::ZlibEncoder,
};
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{Dict, Name, Object, ObjectIdentifier as Id, Stream};
use placed::Placed;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};

/// A new picture has to be at most this share of the old one's bytes: less isn't worth coding it again.
const WORTHWHILE: f64 = 0.9;
/// A new file has to be at most this share of the old one: less isn't worth a change.
const SMALLER: f64 = 0.99;
/// The most bytes one stream may unpack to, and all of them.
const MOST_UNPACKED: u64 = 256 << 20;
const MOST_IN_ALL: u64 = 4 << 30;
/// Pictures are worked on together up to this many pixels, so that memory stays bounded on any number of cores.
const TOGETHER: u64 = 50_000_000;

/// How to shrink.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// The most pixels to the inch a picture keeps, where it is shown largest: 72 to 1200.
    pub dpi: u32,
    /// How close each picture must look to the original at that size: a SSIMULACRA2 score from 0 to 100. 70 is hard to
    /// notice without comparing, 80 hard even then, 90 the same side by side.
    pub target: f64,
    /// Keep every pixel as it is, and only pack the file and its 1-bit pictures better.
    pub lossless: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            dpi: 200,
            target: 80.0,
            lossless: false,
        }
    }
}

/// The smaller PDF and what was done.
#[derive(Debug)]
pub struct Shrunk {
    pub pdf: Vec<u8>,
    pub report: Report,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub bytes_in: usize,
    pub bytes_out: usize,
    /// Nothing at least 1% smaller could be made, so the PDF is the original, byte for byte, and nothing
    /// below was done to it.
    pub unchanged: bool,
    pub pages: usize,
    /// The pictures in the file, soft masks aside, and what became of them.
    pub pictures: usize,
    pub recoded: usize,
    /// Of those, the 1-bit ones, which have every pixel they had.
    pub exact: usize,
    /// And the ones that have fewer pixels now.
    pub resized: usize,
    /// Pictures left alone because a new one wouldn't be enough smaller.
    pub small_already: usize,
    /// Pictures left alone because they are of a kind that isn't coded again, by kind.
    pub left_alone: BTreeMap<&'static str, usize>,
    /// Pictures that were coded again and then put back as they were, because a page came out looking different.
    pub put_back: usize,
    /// Streams that were copies of another.
    pub copies: usize,
    /// References to objects the file doesn't have.
    pub missing: usize,
    /// The part of PDF/A the file says it follows. Whether the new one still does is not checked.
    pub pdf_a: Option<String>,
    /// The largest difference between a page before and after: of any 16 × 16 pixels at 96 to the inch, by their mean,
    /// from 0 to 255.
    pub furthest: f64,
}

impl Document {
    /// The same PDF in fewer bytes: the same pages, text, fonts, links, form fields, bookmarks and tags. The new file is
    /// read back and compared before it is returned. When it isn't at least 1% smaller, the original is what you get. Works on
    /// every core.
    pub fn shrink(&self, options: &Options) -> Result<Shrunk, Error> {
        if !(72..=1200).contains(&options.dpi) {
            return Err(Error::Shrinking(
                "the resolution must be from 72 to 1200 pixels to the inch",
            ));
        }
        if !(0.0..=100.0).contains(&options.target) {
            return Err(Error::Shrinking("the target must be a score from 0 to 100"));
        }
        let bytes = self.pdf.data().as_ref();
        let graph = Graph::read(&self.pdf)?;
        if graph.unsure {
            return Err(Error::Unsure);
        }
        let pdf_a = pdf_a(&graph);
        if pdf_a.as_deref() == Some("1") {
            return Err(Error::PdfA1);
        }

        let mut report = Report {
            bytes_in: bytes.len(),
            pages: self.pages(),
            missing: graph.missing,
            pdf_a,
            ..Report::default()
        };
        // First of all, so that nothing below unpacks more than it can hold.
        let new = repack(&graph)?;
        let placed = Placed::read(&self.pdf);
        if placed.drawn > placed::MOST_DRAWN {
            return Err(Error::Unpacks);
        }
        let copies = graph.copies();
        report.copies = copies.len();
        let masks = soft_masks(&graph);
        report.pictures = graph
            .streams()
            .filter(|(id, s)| {
                picture::is(s.dict()) && !masks.contains_key(id) && !copies.contains_key(id)
            })
            .count();
        let (mut coded, hungry) = recode_bits(&graph, &masks, &copies, &new, &mut report);
        // What one takes that asks for too much can't be known, so no page is drawn then.
        let largest = if hungry { u64::MAX } else { largest(&graph) };
        if !options.lossless {
            coded.extend(recode(
                &graph,
                &placed,
                &Whole {
                    masks: &masks,
                    copies: &copies,
                    largest,
                },
                options,
                &new,
                &mut report,
            ));
        }
        self.settle(&graph, largest, new, coded, &copies, report)
    }

    /// Write the file with the `coded` pictures over what is `new` anyway, and check it: once more with the pictures it
    /// had, if a page looks wrong.
    fn settle(
        &self,
        graph: &Graph<'_>,
        largest: u64,
        mut new: HashMap<Id, New>,
        coded: HashMap<Id, New>,
        copies: &HashMap<Id, Id>,
        mut report: Report,
    ) -> Result<Shrunk, Error> {
        let bytes = self.pdf.data().as_ref();
        let mut before: Vec<(Id, Option<New>)> = coded
            .into_iter()
            .map(|(id, picture)| (id, new.insert(id, picture)))
            .collect();
        let version = self.pdf.version();
        let version = match version {
            hayro::hayro_syntax::PdfVersion::Pdf20 => "2.0",
            _ => "1.7",
        };
        loop {
            let pdf = graph::write(graph, &new, copies, version);
            if pdf.len() as f64 > SMALLER * bytes.len() as f64 {
                return Ok(Shrunk {
                    pdf: bytes.to_vec(),
                    report: Report {
                        bytes_out: bytes.len(),
                        unchanged: true,
                        recoded: 0,
                        exact: 0,
                        resized: 0,
                        copies: 0,
                        ..report
                    },
                });
            }
            match check::check(self, graph, &pdf, largest) {
                Ok(furthest) => {
                    report.furthest = furthest;
                    report.bytes_out = pdf.len();
                    return Ok(Shrunk { pdf, report });
                }
                Err(Error::Unproven) if !before.is_empty() => {
                    for (id, old) in before.drain(..) {
                        match old {
                            Some(old) => new.insert(id, old),
                            None => new.remove(&id),
                        };
                    }
                    report.put_back = std::mem::take(&mut report.recoded);
                    (report.exact, report.resized) = (0, 0);
                }
                Err(e) => return Err(e),
            }
        }
    }
}

/// The soft masks, each with the pictures it is on.
fn soft_masks(graph: &Graph<'_>) -> HashMap<Id, Vec<Id>> {
    let mut masks: HashMap<Id, Vec<Id>> = HashMap::new();
    for (id, stream) in graph.streams().filter(|(_, s)| picture::is(s.dict())) {
        if let Some(mask) = stream.dict().get_ref("SMask") {
            masks.entry(mask.into()).or_default().push(id);
        }
    }
    masks
}

/// Each picture of one bit to the pixel, soft masks too, in fewer bytes than what `new` has for it and with every
/// pixel it had. And whether any was left alone for all it asks for.
fn recode_bits(
    graph: &Graph<'_>,
    masks: &HashMap<Id, Vec<Id>>,
    copies: &HashMap<Id, Id>,
    new: &HashMap<Id, New>,
    report: &mut Report,
) -> (HashMap<Id, New>, bool) {
    let pictures: Vec<(Id, &Stream<'_>, u64)> = graph
        .streams()
        .filter(|(id, s)| bits::is(s) && !copies.contains_key(id))
        // An eighth of a byte to a pixel, and up to two bytes for each of three rows.
        .map(|(id, s)| (id, s, pixels(s) / 8))
        .collect();
    let made = in_turn(&pictures, |&(id, stream, _)| {
        bits::read(stream).map(|bits| (id, bits::make(&bits)))
    });
    let hungry = made.iter().any(|m| m.as_ref().err() == Some(&bits::HUNGRY));

    let now = |id: Id| match (new.get(&id), &graph.objects[&id]) {
        (Some(new), _) => new.data.len(),
        (None, Object::Stream(s)) => s.raw_data().len(),
        _ => 0,
    };
    // Pictures that share shapes: once none of them needs those any more, they go too.
    let mut sharing: HashMap<Id, (usize, Vec<Id>)> = HashMap::new();
    let mut coded = HashMap::new();
    for ((id, stream, _), made) in pictures.iter().zip(made) {
        let counted = !masks.contains_key(id);
        match made {
            Err(why) if counted => *report.left_alone.entry(why).or_default() += 1,
            Ok((id, made)) => {
                if let Some(shapes) = bits::shared(stream) {
                    let shapes = copies.get(&shapes).copied().unwrap_or(shapes);
                    let (_, by) = sharing.entry(shapes).or_insert((now(shapes), Vec::new()));
                    by.push(id);
                }
                coded.insert(id, made);
            }
            _ => {}
        }
    }
    let mut together = HashSet::new();
    for (shapes, (size, by)) in sharing {
        let users = by
            .iter()
            .map(|id| 1 + copies.values().filter(|c| *c == id).count());
        let all = graph.refs.get(&shapes) == Some(&users.sum::<usize>());
        let before = size + by.iter().map(|id| now(*id)).sum::<usize>();
        let after: usize = by.iter().map(|id| coded[id].data.len()).sum();
        if all && after < before {
            together.extend(by);
        }
    }
    coded.retain(|id, made| together.contains(id) || made.data.len() < now(*id));
    let counted = pictures.iter().filter(|p| !masks.contains_key(&p.0));
    let (read, kept) = (
        counted.clone().count(),
        counted.filter(|p| coded.contains_key(&p.0)).count(),
    );
    let left: usize = report.left_alone.values().sum();
    report.small_already = read - left - kept;
    (report.recoded, report.exact) = (kept, kept);
    (coded, hungry)
}

/// Does `one` to every picture on every core, in batches of about [`TOGETHER`] by the last number of each.
fn in_turn<'a, 'b, T: Send>(
    mut pictures: &'a [(Id, &'b Stream<'b>, u64)],
    one: impl Fn(&'a (Id, &'b Stream<'b>, u64)) -> T + Sync,
) -> Vec<T> {
    let mut done = Vec::new();
    while !pictures.is_empty() {
        let mut area = 0;
        let count = pictures
            .iter()
            .take_while(|p| {
                area += p.2;
                area <= TOGETHER
            })
            .count()
            .max(1);
        let (some, after) = pictures.split_at(count);
        done.par_extend(some.par_iter().map(&one));
        pictures = after;
    }
    done
}

/// What there is to know of all the pictures before one is coded again.
struct Whole<'a> {
    /// The soft masks, each with the pictures it is on.
    masks: &'a HashMap<Id, Vec<Id>>,
    copies: &'a HashMap<Id, Id>,
    /// The most pixels reading any of them makes room for.
    largest: u64,
}

/// A new picture (and mask) for each other one that is worth it, in place of what `new` has for it.
fn recode(
    graph: &Graph<'_>,
    placed: &Placed,
    whole: &Whole<'_>,
    options: &Options,
    new: &HashMap<Id, New>,
    report: &mut Report,
) -> HashMap<Id, New> {
    let Whole { copies, .. } = whole;
    let masks: HashMap<Id, Id> = whole
        .masks
        .iter()
        .flat_map(|(mask, on)| on.iter().map(|id| (*id, *mask)))
        .collect();
    // Copies become one picture, which has to do for every place any of them is shown.
    let mut same: HashMap<Id, Vec<Id>> = HashMap::new();
    for (copy, of) in *copies {
        same.entry(*of).or_default().push(*copy);
    }
    let mut pictures: Vec<(Id, &Stream<'_>, u64)> = graph
        .streams()
        .filter(|(id, s)| {
            picture::is(s.dict())
                && !bits::is(s)
                && !whole.masks.contains_key(id)
                && !copies.contains_key(id)
        })
        .map(|(id, s)| (id, s, pixels(s)))
        .collect();
    pictures.sort_by_key(|p| p.2);

    let drawable = whole.largest <= check::MOST_PIXELS;
    let one = |&(id, stream, _): &(Id, &Stream<'_>, u64)| {
        if !drawable {
            return Err("in a file with a picture too large to draw");
        }
        let old = picture::read(stream)?;
        // A stream and its copies, which become one.
        let all = |id: Id| same.get(&id).into_iter().flatten().copied().chain([id]);
        let size = all(id)
            .map(|id| placed.size(id, graph.refs[&id]))
            .reduce(|a, b| a.zip(b).map(|(a, b)| (a.0.max(b.0), a.1.max(b.1))))
            .flatten();
        let pictures = all(id).count();
        let own = masks.get(&id).map(|id| {
            let id = copies.get(id).unwrap_or(id);
            // Its own if nothing else refers to it: not another picture, nor a page that shows it by itself.
            let uses: usize = all(*id).filter_map(|id| graph.refs.get(&id)).sum();
            let mask = match graph.objects.get(id) {
                Some(Object::Stream(s)) if uses == pictures => picture::mask(s, &old),
                _ => None,
            };
            (*id, mask)
        });
        let length = |id: Id| match (new.get(&id), &graph.objects[&id]) {
            (Some(new), _) => new.data.len(),
            (None, Object::Stream(s)) => s.raw_data().len(),
            _ => 0,
        };
        let now = (length(id), own.as_ref().map_or(0, |(id, _)| length(*id)));
        let (mask_id, mask, size) = match own {
            // Its mask isn't its own, or isn't the same size: the two could come apart, so its size stays.
            Some((id, None)) => (Some(id), None, None),
            Some((id, mask)) => (Some(id), mask, size),
            None => (None, None, size),
        };
        Ok((id, mask_id, picture::make(old, mask, size, now, options)))
    };
    let done = in_turn(&pictures, one);
    let mut coded = HashMap::new();
    for result in done {
        match result {
            Err(why) => *report.left_alone.entry(why).or_default() += 1,
            Ok((_, _, None)) => report.small_already += 1,
            Ok((id, mask_id, Some(made))) => {
                report.recoded += 1;
                report.resized += usize::from(made.resized);
                coded.insert(id, made.picture);
                if let Some((id, mask)) = mask_id.zip(made.mask) {
                    coded.insert(id, mask);
                }
            }
        }
    }
    coded
}

/// How many pixels a picture says it has. A fax and JBIG2 say so twice, and reading them makes room for the second.
fn pixels(stream: &Stream<'_>) -> u64 {
    let side = |key: &str| u64::from(stream.dict().get::<u32>(key).unwrap_or_default());
    let told = side("Width").saturating_mul(side("Height"));
    told.max(bits::claimed(stream).unwrap_or_default())
}

/// The most pixels any picture says it has.
fn largest(graph: &Graph<'_>) -> u64 {
    let pictures = graph.streams().filter(|(_, s)| picture::is(s.dict()));
    pictures.map(|(_, s)| pixels(s)).max().unwrap_or(0)
}

/// How many pages to draw at once, so that what the pictures in the file ask for stays within bounds: none if one asks for
/// too much to draw any page. [`Error::Unpacks`] if the instructions would take for ever.
pub(crate) fn drawn_together(pdf: &Pdf) -> Result<Option<usize>, Error> {
    if Placed::read(pdf).drawn > placed::MOST_DRAWN {
        return Err(Error::Unpacks);
    }
    let mut largest = 1;
    for object in pdf.objects() {
        if let Object::Stream(s) = object
            && picture::is(s.dict())
        {
            largest = largest.max(pixels(&s));
            let shapes = filters(&s).is_some_and(|f| f.contains(&Filter::Jbig2));
            if shapes && bits::read(&s).err() == Some(bits::HUNGRY) {
                return Ok(None);
            }
        }
    }
    let together = (check::MOST_PIXELS / largest).min(rayon::current_num_threads() as u64);
    Ok((together > 0).then_some(together as usize))
}

/// The part of PDF/A the file's metadata says it follows.
fn pdf_a(graph: &Graph<'_>) -> Option<String> {
    let Some(Object::Dict(root)) = graph.objects.get(&graph.root) else {
        return None;
    };
    let about = root.get::<Stream<'_>>("Metadata")?;
    let about = about.decoded_data().ok()?;
    let text = String::from_utf8_lossy(&about);
    let after = text.split_once("pdfaid:part")?.1;
    after.chars().find(char::is_ascii_digit).map(String::from)
}

/// Each stream without loss in fewer bytes, where that can be done.
fn repack(graph: &Graph<'_>) -> Result<HashMap<Id, New>, Error> {
    let streams: Vec<_> = graph.streams().collect();
    let in_all = AtomicU64::new(0);
    let packed = streams
        .par_iter()
        .map(|&(id, stream)| {
            let raw = stream.raw_data();
            let (size, new) = repack_one(stream, &raw).ok_or(Error::Unpacks)?;
            if in_all.fetch_add(size, Ordering::Relaxed) + size > MOST_IN_ALL {
                return Err(Error::Unpacks);
            }
            Ok(new
                .filter(|new| new.data.len() < raw.len())
                .map(|new| (id, new)))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(packed.into_iter().flatten().collect())
}

/// How many bytes a stream unpacks to, and the stream deflated again if it isn't coded as a picture. None if it unpacks
/// to too much.
fn repack_one(stream: &Stream<'_>, raw: &[u8]) -> Option<(u64, Option<New>)> {
    let dict = stream.dict();
    let known = filters(stream);
    let filters = known.as_deref().unwrap_or_default();
    let deflated = |data: &[u8], without, with: &str| New {
        data: deflate(data),
        without,
        with: with.into(),
    };

    let mut whole = None;
    let mut size = match filters.first() {
        Some(Filter::Flate) => {
            let mut data = Vec::new();
            let mut from = ZlibDecoder::new(raw).take(MOST_UNPACKED + 1);
            match from.read_to_end(&mut data) {
                Ok(size) => {
                    whole = Some(data);
                    size as u64
                }
                Err(_) => inflated(raw),
            }
        }
        Some(Filter::Lzw) => {
            let early = dict
                .get::<Dict<'_>>("DecodeParms")
                .and_then(|p| p.get::<u8>("EarlyChange"));
            lzw_length(raw, early != Some(0))
        }
        other => (raw.len() as u64).saturating_mul(other.map_or(1, most)),
    };
    // What comes after the first is only ever small, so the most it could be will do.
    for filter in filters.iter().skip(1) {
        size = size.saturating_mul(most(filter));
    }
    if size > MOST_UNPACKED {
        return None;
    }

    // Metadata that other programs look for as it is.
    let plain_metadata =
        filters.is_empty() && dict.get::<Name<'_>>("Type").as_deref() == Some(b"Metadata");
    if known.is_none() || plain_metadata {
        return Some((size, None));
    }
    let new = match *filters {
        // A list of none, or a null, would be a second /Filter.
        [] => Some(deflated(
            raw,
            &["Filter", "DecodeParms"],
            "/Filter/FlateDecode",
        )),
        // A predictor stays as it is, packed or not.
        [Filter::Flate] => whole.map(|data| deflated(&data, &[], "")),
        _ if filters.iter().all(|f| most(f) > 1) => stream
            .decoded_data()
            .ok()
            .map(|data| deflated(&data, &["Filter", "DecodeParms"], "/Filter/FlateDecode")),
        _ => None,
    };
    Some((size, new))
}

/// How a stream's bytes are coded.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Filter {
    Flate,
    Lzw,
    RunLength,
    Ascii85,
    AsciiHex,
    Jpeg,
    Jpeg2000,
    Fax,
    Jbig2,
}

/// A stream's filters, the outermost first. None if its data is in another file, or a filter isn't known.
fn filters(stream: &Stream<'_>) -> Option<Vec<Filter>> {
    let dict = stream.dict();
    let known = |object: Object<'_>| {
        Some(match &*object.into_name()? {
            b"FlateDecode" | b"Fl" => Filter::Flate,
            b"LZWDecode" | b"LZW" => Filter::Lzw,
            b"RunLengthDecode" | b"RL" => Filter::RunLength,
            b"ASCII85Decode" | b"A85" => Filter::Ascii85,
            b"ASCIIHexDecode" | b"AHx" => Filter::AsciiHex,
            b"DCTDecode" | b"DCT" => Filter::Jpeg,
            b"JPXDecode" => Filter::Jpeg2000,
            b"CCITTFaxDecode" | b"CCF" => Filter::Fax,
            b"JBIG2Decode" => Filter::Jbig2,
            _ => return None,
        })
    };
    if dict.contains_key("F") {
        return None;
    }
    match dict.get::<Object<'_>>("Filter") {
        None | Some(Object::Null(_)) => Some(Vec::new()),
        Some(Object::Array(all)) => all.iter::<Object<'_>>().map(known).collect(),
        Some(one) => Some(vec![known(one)?]),
    }
}

/// The most bytes a filter makes of one. The coded pictures say how large they are elsewhere, and count as 1.
fn most(filter: &Filter) -> u64 {
    match filter {
        Filter::Flate => 1032,
        // A run of codes each a byte longer than the last, up to the table's 4096.
        Filter::Lzw => 2730,
        Filter::RunLength => 64,
        Filter::Ascii85 => 4,
        Filter::AsciiHex => 2,
        _ => 1,
    }
}

/// How much of a damaged stream still unpacks, with or without the header it should have.
fn inflated(raw: &[u8]) -> u64 {
    let size = |raw| {
        let mut from = DeflateDecoder::new(raw).take(MOST_UNPACKED + 1);
        let mut buffer = vec![0; 1 << 16];
        std::iter::from_fn(|| from.read(&mut buffer).ok().filter(|&n| n > 0))
            .map(|n| n as u64)
            .sum::<u64>()
    };
    size(raw).max(size(raw.get(2..).unwrap_or_default()))
}

/// How many bytes LZW data unpacks to, without unpacking it.
fn lzw_length(data: &[u8], early: bool) -> u64 {
    let mut lengths: Vec<u64> = Vec::new();
    let (mut size, mut last) = (0u64, None);
    let (mut held, mut bits) = (0u32, 0);
    for &byte in data {
        held = held << 8 | u32::from(byte);
        bits += 8;
        let next = 258 + lengths.len() + usize::from(early) + usize::from(last.is_some());
        let width = (usize::BITS - next.min(4095).leading_zeros()).max(9);
        if bits < width {
            continue;
        }
        bits -= width;
        let code = (held >> bits) as usize & ((1 << width) - 1);
        held &= (1 << bits) - 1;
        let length = match (code, last) {
            (0..256, _) => 1,
            (256, _) => {
                lengths.clear();
                last = None;
                continue;
            }
            (257, _) => break,
            (_, last) => lengths
                .get(code - 258)
                .copied()
                .or(last.map(|l| l + 1))
                .unwrap_or(1),
        };
        if let Some(last) = last
            && lengths.len() < 4096 - 258
        {
            lengths.push(last + 1);
        }
        size += length;
        last = Some(length);
    }
    size
}

pub(crate) fn deflate(data: &[u8]) -> Vec<u8> {
    let mut zlib = ZlibEncoder::new(Vec::new(), Compression::best());
    zlib.write_all(data)
        .and_then(|()| zlib.finish())
        .expect("writing to memory")
}
