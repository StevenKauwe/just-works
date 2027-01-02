//! The new file against the old, before anyone gets it.
use super::bits;
use crate::graph::Graph;
use crate::{Document, Error};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::object::{Dict, MaybeRef, Name, Object, ObjectIdentifier as Id, Stream};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use rayon::prelude::*;
use std::collections::HashMap;

/// Pages are compared at this many pixels to the inch, or fewer if a side would be over [`LONGEST`].
pub(crate) const DPI: f32 = 96.0;
pub(crate) const LONGEST: f32 = 2000.0;
/// Squares of this many pixels are compared by their mean colour.
const SQUARE: usize = 16;
/// How far the mean of a square may be off, of 255.
const TOLERANCE: f64 = 12.0;
/// hayro takes a byte or more for each pixel of a picture, however few it is drawn with: pictures larger than this
/// aren't drawn, and pages are drawn together up to about this much.
pub(super) const MOST_PIXELS: u64 = 600_000_000;

/// Read `pdf` back and compare it with the file it was made from. Returns the largest difference seen on a page.
/// `largest` is the most pixels a picture has. Pages aren't drawn if that is over [`MOST_PIXELS`], and then every
/// picture has to be the same to the last pixel.
pub(super) fn check(
    old: &Document,
    graph: &Graph<'_>,
    pdf: &[u8],
    largest: u64,
) -> Result<f64, Error> {
    let drawable = largest <= MOST_PIXELS;
    let new = crate::open(pdf.to_vec()).map_err(|_| Error::Unproven)?;
    if new.pages() != old.pages() {
        return Err(Error::Unproven);
    }
    let read = Graph::read(&new.pdf).map_err(|_| Error::Unproven)?;
    if read.unsure || !same_objects(graph, &read, !drawable) {
        return Err(Error::Unproven);
    }
    let compare = |&i: &usize| {
        // A page that can't be shown before can't be compared, but its objects have been.
        let Ok(size) = old.size(i) else {
            return Ok(0.0);
        };
        if new.size(i) != Ok(size) || new.text(i) != old.text(i) {
            return Err(Error::Unproven);
        }
        if !drawable {
            return Ok(0.0);
        }
        let scale = (DPI / 72.0).min(LONGEST / size.0.max(size.1));
        Ok(furthest(&draw(old, i, scale)?, &draw(&new, i, scale)?))
    };
    // Fewer pages at once the larger the pictures, so that memory stays bounded on any number of cores.
    let together = (MOST_PIXELS / largest.max(1)).clamp(1, old.pages().max(1) as u64) as usize;
    let mut worst = 0.0f64;
    for pages in (0..old.pages()).collect::<Vec<_>>().chunks(together) {
        let furthest: Vec<f64> = pages.par_iter().map(compare).collect::<Result<_, _>>()?;
        worst = furthest.into_iter().fold(worst, f64::max);
    }
    if worst > TOLERANCE {
        return Err(Error::Unproven);
    }
    Ok(worst)
}

pub(crate) struct Drawn {
    width: usize,
    pub rgba: Vec<u8>,
}

pub(crate) fn draw(doc: &Document, page: usize, scale: f32) -> Result<Drawn, Error> {
    let pixmap = hayro::render(
        doc.page(page)?,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    Ok(Drawn {
        width: pixmap.width().into(),
        rgba: pixmap.data_as_u8_slice().to_vec(),
    })
}

/// The largest difference of a colour's mean over any square.
fn furthest(a: &Drawn, b: &Drawn) -> f64 {
    if a.width != b.width || a.rgba.len() != b.rgba.len() {
        return f64::INFINITY;
    }
    if a.rgba == b.rgba {
        return 0.0;
    }
    let row = a.width.max(1) * 4;
    let mut worst = 0.0f64;
    for (a, b) in a.rgba.chunks(row * SQUARE).zip(b.rgba.chunks(row * SQUARE)) {
        for left in (0..row).step_by(4 * SQUARE) {
            let right = (left + 4 * SQUARE).min(row);
            let (mut sums, mut count) = ([0i64; 3], 0);
            for (a, b) in a.chunks(row).zip(b.chunks(row)) {
                for (a, b) in a[left..right]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(b[left..right].as_chunks::<4>().0)
                {
                    (0..3).for_each(|c| sums[c] += i64::from(a[c]) - i64::from(b[c]));
                    count += 1;
                }
            }
            // A sliver at the edge counts for the part of a square it is.
            let whole = f64::from(count.max((SQUARE * SQUARE / 4) as i32));
            worst = sums
                .iter()
                .fold(worst, |w, s| w.max(s.abs() as f64 / whole));
        }
    }
    worst
}

/// Whether both files hold the same objects, joined the same way, whatever their numbers. Streams must unpack to the
/// same bytes, and pictures of one bit to the same bits. Other pictures are judged by eye above, unless they have to be
/// `exact` too.
fn same_objects(old: &Graph<'_>, new: &Graph<'_>, exact: bool) -> bool {
    let mut pairs: HashMap<Id, Id> = HashMap::new();
    let mut next = vec![(old.root, new.root)];
    let same_info = match (&old.info, &new.info) {
        (Some(a), Some(b)) => same_value(old, a, b, &mut next),
        (a, b) => a.is_none() && b.is_none(),
    };
    if !same_info {
        return false;
    }
    let mut streams = Vec::new();
    while let Some((a, b)) = next.pop() {
        match pairs.insert(a, b) {
            Some(known) if known == b => continue,
            Some(_) => return false,
            None => {}
        }
        let same = match (old.objects.get(&a), new.objects.get(&b)) {
            (Some(Object::Stream(a)), Some(Object::Stream(b))) => {
                streams.push((a, b));
                same_dict(old, a.dict(), b.dict(), stored(a), &mut next)
            }
            (Some(a), Some(b)) => same_object(old, a, b, &mut next),
            (None, None) => true,
            _ => false,
        };
        if !same {
            return false;
        }
    }
    streams.par_iter().all(|(a, b)| same_stream(a, b, exact))
}

/// The keys that say how a stream is stored rather than what it is.
fn stored(stream: &Stream<'_>) -> &'static [&'static str] {
    if super::picture::is(stream.dict()) {
        &[
            "Length",
            "Filter",
            "DecodeParms",
            "Width",
            "Height",
            "BitsPerComponent",
        ]
    } else {
        &["Length", "Filter", "DecodeParms"]
    }
}

type Next = Vec<(Id, Id)>;

fn same_dict(old: &Graph<'_>, a: &Dict<'_>, b: &Dict<'_>, but: &[&str], next: &mut Next) -> bool {
    let counts = |key: &Name<'_>| !but.iter().any(|n| n.as_bytes() == &**key);
    let entries = |d: &Dict<'_>| d.keys().filter(counts).count();
    entries(a) == entries(b)
        && a.entries().filter(|(key, _)| counts(key)).all(|(key, a)| {
            b.get_raw(&*key)
                .is_some_and(|b| same_value(old, &a, &b, next))
        })
}

fn same_value(
    old: &Graph<'_>,
    a: &MaybeRef<Object<'_>>,
    b: &MaybeRef<Object<'_>>,
    next: &mut Next,
) -> bool {
    match (a, b) {
        (MaybeRef::Ref(a), MaybeRef::Ref(b)) => {
            next.push(((*a).into(), (*b).into()));
            true
        }
        // What isn't there is written as the null it reads as.
        (MaybeRef::Ref(a), MaybeRef::NotRef(b)) => {
            !old.objects.contains_key(&(*a).into()) && matches!(b, Object::Null(_))
        }
        (MaybeRef::NotRef(a), MaybeRef::NotRef(b)) => same_object(old, a, b, next),
        _ => false,
    }
}

fn same_object(old: &Graph<'_>, a: &Object<'_>, b: &Object<'_>, next: &mut Next) -> bool {
    match (a, b) {
        (Object::Array(a), Object::Array(b)) => {
            let (a, b): (Vec<_>, Vec<_>) = (a.raw_iter().collect(), b.raw_iter().collect());
            a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| same_value(old, a, b, next))
        }
        (Object::Dict(a), Object::Dict(b)) => same_dict(old, a, b, &[], next),
        (Object::Number(a), Object::Number(b)) => a.as_f64() == b.as_f64(),
        (Object::Array(_) | Object::Dict(_) | Object::Stream(_), _) => false,
        (a, b) => a == b,
    }
}

fn same_stream(a: &Stream<'_>, b: &Stream<'_>, exact: bool) -> bool {
    if a.raw_data() == b.raw_data() && super::filters(a) == super::filters(b) {
        return true;
    }
    if bits::is(a) {
        // Coded again without loss, or packed as it was.
        return match (bits::read(a), bits::read(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => a.decoded().ok() == b.decoded().ok(),
        };
    }
    if super::picture::is(a.dict()) {
        // Coded again: seen on the pages. Still, it must be a picture that can be read, or one packed without loss.
        return !exact && super::picture::read(b).is_ok() || a.decoded().ok() == b.decoded().ok();
    }
    match (a.decoded_data(), b.decoded_data()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
