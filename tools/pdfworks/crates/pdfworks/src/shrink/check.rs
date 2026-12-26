//! The new file against the old, before anyone gets it.
use super::graph::Graph;
use crate::{Document, Error};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::object::{Dict, MaybeRef, Name, Object, ObjectIdentifier as Id, Stream};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use rayon::prelude::*;
use std::collections::HashMap;

/// Pages are compared at this many pixels to the inch, or fewer if a side would be over [`LONGEST`].
const DPI: f32 = 96.0;
const LONGEST: f32 = 2000.0;
/// Squares of this many pixels are compared by their mean colour.
const SQUARE: usize = 16;
/// How far the mean of a square may be off, of 255.
const TOLERANCE: f64 = 12.0;

/// Read `pdf` back and compare it with the file it was made from. Returns the largest difference seen on a page.
pub(super) fn check(old: &Document, graph: &Graph<'_>, pdf: &[u8]) -> Result<f64, Error> {
    let new = crate::open(pdf.to_vec()).map_err(|_| Error::Unproven)?;
    if new.pages() != old.pages() {
        return Err(Error::Unproven);
    }
    let read = Graph::read(&new.pdf).map_err(|_| Error::Unproven)?;
    if !same_objects(graph, &read) {
        return Err(Error::Unproven);
    }
    let pages: Vec<f64> = (0..old.pages())
        .into_par_iter()
        .map(|i| {
            // A page that can't be shown before can't be compared, but its objects have been.
            let Ok(size) = old.size(i) else {
                return Ok(0.0);
            };
            if new.size(i) != Ok(size) || new.text(i) != old.text(i) {
                return Err(Error::Unproven);
            }
            let scale = (DPI / 72.0).min(LONGEST / size.0.max(size.1));
            Ok(furthest(&draw(old, i, scale)?, &draw(&new, i, scale)?))
        })
        .collect::<Result<_, _>>()?;
    let worst = pages.into_iter().fold(0.0, f64::max);
    if worst > TOLERANCE {
        return Err(Error::Unproven);
    }
    Ok(worst)
}

struct Drawn {
    width: usize,
    rgba: Vec<u8>,
}

fn draw(doc: &Document, page: usize, scale: f32) -> Result<Drawn, Error> {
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
/// same bytes, except pictures, which are judged by eye above.
fn same_objects(old: &Graph<'_>, new: &Graph<'_>) -> bool {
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
    streams.par_iter().all(|(a, b)| same_stream(a, b))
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

fn same_stream(a: &Stream<'_>, b: &Stream<'_>) -> bool {
    if a.raw_data() == b.raw_data() && super::filters(a) == super::filters(b) {
        return true;
    }
    if super::picture::is(a.dict()) {
        // Coded again: seen on the pages. Still, it must be a picture that can be read, or one packed without loss.
        return super::picture::read(b).is_ok() || a.decoded().ok() == b.decoded().ok();
    }
    match (a.decoded_data(), b.decoded_data()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
