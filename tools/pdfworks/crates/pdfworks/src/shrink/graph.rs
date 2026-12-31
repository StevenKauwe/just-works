//! A PDF as the objects its catalog can reach, and a new file written from them.
use crate::Error;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{
    Array, Dict, FromBytes, MaybeRef, Name, Object, ObjectIdentifier as Id, Stream, dict_or_stream,
};
use hayro::hayro_syntax::xref::XRef;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Objects in one object stream: each stream is unpacked whole to read one of them.
const TOGETHER: usize = 200;
/// How often copies are looked for again among streams that refer to copies: a form, its picture, that one's mask.
const ROUNDS: usize = 4;

pub(super) struct Graph<'a> {
    pub root: Id,
    /// What the trailer says about the document: a reference, or the dictionary itself.
    pub info: Option<MaybeRef<Object<'a>>>,
    /// The two halves of the file's identifier.
    pub id: Option<[Vec<u8>; 2]>,
    /// Everything that can be reached.
    pub objects: BTreeMap<Id, Object<'a>>,
    /// How often each is referred to.
    pub refs: HashMap<Id, usize>,
    /// Referred to, and not there: these read as null.
    pub missing: usize,
}

/// The last trailer dictionary, which hayro reads but doesn't show.
fn trailer(data: &[u8]) -> Option<Dict<'_>> {
    let after = |at: usize| {
        let rest = &data[at..];
        let dict = rest.windows(2).take(4096).position(|w| w == b"<<")?;
        Dict::from_bytes(&rest[dict..]).filter(|d| d.contains_key("Root"))
    };
    let last = |what: &[u8]| data.windows(what.len()).rposition(|w| w == what);
    let start = last(b"startxref").and_then(|at| {
        let digits = data[at + 9..].trim_ascii_start();
        let end = digits.iter().position(|b| !b.is_ascii_digit());
        let digits = &digits[..end.unwrap_or(digits.len())];
        std::str::from_utf8(digits).ok()?.parse::<usize>().ok()
    });
    let table = |at: usize| {
        let rest = data.get(at..)?;
        // An xref table is followed by its trailer; an xref stream's own dictionary is one.
        let skip = if rest.trim_ascii_start().starts_with(b"xref") {
            rest.windows(7).position(|w| w == b"trailer")?
        } else {
            0
        };
        after(at + skip)
    };
    start
        .and_then(table)
        .or_else(|| last(b"trailer").and_then(after))
}

/// Calls `f` for each reference in `object`, but for those under the keys in `without`, and `dicts` for each dictionary.
fn visit<'a>(
    object: &Object<'a>,
    without: &[&str],
    f: &mut impl FnMut(Id),
    dicts: &mut impl FnMut(&Dict<'a>),
) {
    let mut one = |value: MaybeRef<Object<'a>>| match value {
        MaybeRef::Ref(r) => f(r.into()),
        MaybeRef::NotRef(o) => visit(&o, &[], f, dicts),
    };
    if let Object::Array(array) = object {
        array.raw_iter().for_each(one);
    } else if let Some((dict, stream)) = dict_or_stream(object) {
        for (key, value) in dict.entries() {
            // A stream's length is written anew.
            let written = !without.iter().any(|w| w.as_bytes() == &*key);
            if written && (stream.is_none() || &*key != b"Length") {
                one(value);
            }
        }
        dicts(dict);
    }
}

impl<'a> Graph<'a> {
    pub fn read(pdf: &'a Pdf) -> Result<Self, Error> {
        let trailer = trailer(pdf.data().as_ref()).unwrap_or_default();
        if trailer.contains_key("Encrypt") {
            return Err(Error::Protected);
        }
        let xref: &XRef = pdf.xref();
        let root = xref.root_id();
        let info = trailer.get_raw::<Object<'_>>("Info");
        let id = trailer.get::<Array<'_>>("ID").and_then(|ids| {
            let halves: Vec<Vec<u8>> = ids
                .iter::<Object<'_>>()
                .filter_map(|o| o.into_string().map(|s| s.as_bytes().to_vec()))
                .collect();
            halves.try_into().ok()
        });

        let mut objects = BTreeMap::new();
        let mut refs: HashMap<Id, usize> = HashMap::new();
        let mut missing = 0;
        let mut signed = false;
        let mut unsure = false;
        let mut next: Vec<Id> = vec![root];
        refs.insert(root, 1);
        match &info {
            Some(MaybeRef::Ref(r)) => {
                next.push((*r).into());
                refs.insert((*r).into(), 1);
            }
            Some(MaybeRef::NotRef(info)) => {
                let mut to = |id: Id| {
                    refs.insert(id, 1);
                    next.push(id);
                };
                visit(info, &[], &mut to, &mut |_| {});
            }
            None => {}
        }
        while let Some(id) = next.pop() {
            let Some(object) = xref.get::<Object<'_>>(id) else {
                missing += 1;
                continue;
            };
            let mut to = |id: Id| {
                let count = refs.entry(id).or_default();
                *count += 1;
                if *count == 1 {
                    next.push(id);
                }
            };
            visit(&object, &[], &mut to, &mut |dict| {
                signed |= dict.contains_key("ByteRange");
                // A key that is there twice, or whose value can't be read, would be lost.
                unsure |= dict.keys().count() != dict.entries().count();
            });
            // hayro hands back a copy of a stream only when it had to decrypt it.
            if let Object::Stream(stream) = &object
                && matches!(stream.raw_data(), Cow::Owned(_))
            {
                return Err(Error::Protected);
            }
            objects.insert(id, object);
        }
        if signed {
            return Err(Error::Signed);
        }
        if unsure {
            return Err(Error::Unsure);
        }
        Ok(Graph {
            root,
            info,
            id,
            objects,
            refs,
            missing,
        })
    }

    pub fn streams(&self) -> impl Iterator<Item = (Id, &Stream<'a>)> {
        self.objects.iter().filter_map(|(id, object)| match object {
            Object::Stream(stream) => Some((*id, stream)),
            _ => None,
        })
    }

    /// Which stream stands for each stream that is a copy of it: the same dictionary, once their own copies are
    /// counted as one, and the same bytes. Only streams, as two like dictionaries can be two pages, notes or fields.
    pub fn copies(&self) -> HashMap<Id, Id> {
        let mut same: HashMap<Id, Id> = HashMap::new();
        for _ in 0..ROUNDS {
            let mut first: HashMap<(Vec<u8>, Cow<'_, [u8]>), Id> = HashMap::new();
            let before = same.len();
            let mut found = Vec::new();
            for (id, stream) in self.streams().filter(|(id, _)| !same.contains_key(id)) {
                let mut key = Vec::new();
                let names = |id: Id| {
                    let id = same.get(&id).unwrap_or(&id);
                    Some((id.obj_number as usize, id.gen_number))
                };
                write_dict(&mut key, stream.dict(), &names, &["Length"], "");
                match first.entry((key, stream.raw_data())) {
                    std::collections::hash_map::Entry::Occupied(e) => found.push((id, *e.get())),
                    std::collections::hash_map::Entry::Vacant(e) => drop(e.insert(id)),
                }
            }
            same.extend(found);
            // A stream becomes a copy when what it refers to has: a picture after its mask.
            if same.len() == before {
                break;
            }
        }
        // Whatever stood for others may have turned out to be a copy itself.
        let last = |mut id: Id| {
            while let Some(&to) = same.get(&id) {
                id = to;
            }
            id
        };
        same.keys().map(|&id| (id, last(id))).collect()
    }
}

/// What the new file still needs: a picture coded again may have been the last to refer to something.
fn needed(graph: &Graph<'_>, new: &HashMap<Id, New>, copies: &HashMap<Id, Id>) -> HashSet<Id> {
    let mut needed = HashSet::new();
    let mut next = vec![graph.root];
    match &graph.info {
        Some(MaybeRef::Ref(r)) => next.push((*r).into()),
        Some(MaybeRef::NotRef(info)) => visit(info, &[], &mut |id| next.push(id), &mut |_| {}),
        None => {}
    }
    while let Some(id) = next.pop() {
        let id = copies.get(&id).copied().unwrap_or(id);
        if let Some(object) = graph.objects.get(&id)
            && needed.insert(id)
        {
            let without = new.get(&id).map_or(&[][..], |new| new.without);
            visit(object, without, &mut |id| next.push(id), &mut |_| {});
        }
    }
    needed
}

/// What a stream becomes.
pub(super) struct New {
    pub data: Vec<u8>,
    /// Keys of its dictionary that go.
    pub without: &'static [&'static str],
    /// Entries that come instead, as they are written.
    pub with: String,
}

/// Write the new file: `new` in place of the streams it names, and nothing for `copies` but the stream each is of.
pub(super) fn write(
    graph: &Graph<'_>,
    new: &HashMap<Id, New>,
    copies: &HashMap<Id, Id>,
    version: &str,
) -> Vec<u8> {
    let needed = needed(graph, new, copies);
    let kept: Vec<(&Id, &Object<'_>)> = graph
        .objects
        .iter()
        .filter(|(id, _)| needed.contains(id))
        .collect();
    let numbers: HashMap<Id, usize> = kept.iter().zip(1..).map(|((id, _), n)| (**id, n)).collect();
    let number = |id: Id| {
        let id = copies.get(&id).unwrap_or(&id);
        numbers.get(id).map(|&n| (n, 0))
    };

    let mut out = format!("%PDF-{version}\n%\u{e2}\u{e3}\u{cf}\u{d3}\n").into_bytes();
    // Where each object is: (type, offset or its object stream, place in that).
    let mut places: Vec<(u8, usize, usize)> = vec![(0, 0, 65535)];
    places.resize(kept.len() + 1, (0, 0, 0));
    let mut plain = Vec::new();
    for &(id, object) in &kept {
        let Object::Stream(stream) = object else {
            plain.push((numbers[id], object));
            continue;
        };
        let n = numbers[id];
        places[n] = (1, out.len(), 0);
        let raw;
        let (data, without, with) = match new.get(id) {
            Some(new) => (&new.data[..], new.without, &new.with[..]),
            None => {
                raw = stream.raw_data();
                (&raw[..], &[][..], "")
            }
        };
        let without: Vec<&str> = without.iter().copied().chain(["Length"]).collect();
        out.extend(format!("{n} 0 obj\n").bytes());
        let with = format!("{with}/Length {}", data.len());
        write_dict(&mut out, stream.dict(), &number, &without, &with);
        write_data(&mut out, data);
    }
    for group in plain.chunks(TOGETHER) {
        let holder = places.len();
        let (mut index, mut body) = (String::new(), Vec::new());
        for (place, (n, object)) in group.iter().enumerate() {
            places[*n] = (2, holder, place);
            index += &format!("{n} {} ", body.len());
            write_object(&mut body, object, &number);
            body.push(b'\n');
        }
        places.push((1, out.len(), 0));
        let dict = format!("/Type/ObjStm/N {}/First {}", group.len(), index.len());
        body.splice(..0, index.into_bytes());
        packed(&mut out, holder, &dict, &body);
    }

    let at = out.len();
    let holder = places.len();
    places.push((1, at, 0));
    let wide = |n: usize| (usize::BITS - n.leading_zeros()).div_ceil(8).max(1) as usize;
    let first = wide(at.max(holder));
    let width = 1 + first + 2;
    let mut table = Vec::with_capacity(places.len() * (width + 1));
    let mut above = vec![0u8; width];
    for (kind, a, b) in places {
        let mut row = vec![kind];
        // As 64 bits, whatever a usize is here.
        row.extend(&(a as u64).to_be_bytes()[8 - first..]);
        row.extend((b as u16).to_be_bytes());
        // PNG's "up" filter: neighbouring rows are much alike.
        table.push(2);
        table.extend(row.iter().zip(&above).map(|(a, b)| a.wrapping_sub(*b)));
        above = row;
    }
    let mut dict = format!(
        "/Type/XRef/Size {}/W[1 {first} 2]/DecodeParms<</Predictor 12/Columns {width}>>/Root {} 0 R",
        holder + 1,
        numbers[&graph.root]
    );
    let mut raw = Vec::new();
    if let Some(info) = &graph.info {
        raw.extend(b"/Info");
        write_value(&mut raw, info, &number);
    }
    if let Some([first, _]) = &graph.id {
        // The first half names the document and stays; the second names this version of it.
        raw.extend(b"/ID[");
        write_string(&mut raw, first);
        write_string(&mut raw, &fingerprint(&out));
        raw.push(b']');
    }
    // As packed() takes it.
    dict.extend(raw.into_iter().map(char::from));
    packed(&mut out, holder, &dict, &table);
    out.extend(format!("startxref\n{at}\n%%EOF\n").bytes());
    out
}

/// Sixteen bytes that change with the file (FNV-1a from two starts). They only have to differ.
fn fingerprint(data: &[u8]) -> [u8; 16] {
    let mut sums = [0xcbf2_9ce4_8422_2325u64, 0x9e37_79b9_7f4a_7c15];
    for chunk in data.chunks(8) {
        let mut word = [0; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        for sum in &mut sums {
            *sum = (*sum ^ u64::from_le_bytes(word)).wrapping_mul(0x100_0000_01b3);
            *sum ^= *sum >> 29;
        }
    }
    let mut out = [0; 16];
    out[..8].copy_from_slice(&sums[0].to_be_bytes());
    out[8..].copy_from_slice(&sums[1].to_be_bytes());
    out
}

/// An object that isn't in the original: a deflated stream. `dict` can hold any byte as the char of its number.
fn packed(out: &mut Vec<u8>, n: usize, dict: &str, data: &[u8]) {
    let data = super::deflate(data);
    out.extend(format!("{n} 0 obj\n<<").bytes());
    out.extend(dict.chars().map(|c| c as u8));
    out.extend(format!("/Filter/FlateDecode/Length {}>>", data.len()).bytes());
    write_data(out, &data);
}

fn write_data(out: &mut Vec<u8>, data: &[u8]) {
    out.extend(b"\nstream\n");
    out.extend(data);
    out.extend(b"\nendstream\nendobj\n");
}

/// The number and generation an object is written with, or None if it isn't there.
type Number<'n> = dyn Fn(Id) -> Option<(usize, i32)> + 'n;

fn write_dict(
    out: &mut Vec<u8>,
    dict: &Dict<'_>,
    number: &Number<'_>,
    without: &[&str],
    with: &str,
) {
    out.extend(b"<<");
    for (key, value) in dict.entries() {
        if !without.iter().any(|w| w.as_bytes() == &*key) {
            write_name(out, &key);
            write_value(out, &value, number);
        }
    }
    out.extend(with.bytes());
    out.extend(b">>");
}

fn write_value(out: &mut Vec<u8>, value: &MaybeRef<Object<'_>>, number: &Number<'_>) {
    match value {
        MaybeRef::NotRef(object) => write_object(out, object, number),
        MaybeRef::Ref(r) => match number((*r).into()) {
            Some((n, generation)) => {
                apart(out);
                out.extend(format!("{n} {generation} R").bytes());
            }
            None => word(out, "null"),
        },
    }
}

fn write_object(out: &mut Vec<u8>, object: &Object<'_>, number: &Number<'_>) {
    match object {
        Object::Null(_) => word(out, "null"),
        Object::Boolean(b) => word(out, if *b { "true" } else { "false" }),
        Object::Number(n) => {
            let (real, whole) = (n.as_f64(), n.as_i64());
            // Rust writes a float without an exponent, and with the digits that read back as the same one.
            let text = if real == whole as f64 {
                whole.to_string()
            } else {
                real.to_string()
            };
            word(out, &text);
        }
        Object::String(s) => write_string(out, s.as_bytes()),
        Object::Name(name) => write_name(out, name),
        Object::Array(array) => {
            out.push(b'[');
            for value in array.raw_iter() {
                write_value(out, &value, number);
            }
            out.push(b']');
        }
        // A stream is never inside another object.
        Object::Dict(dict) => write_dict(out, dict, number, &[], ""),
        Object::Stream(stream) => write_dict(out, stream.dict(), number, &[], ""),
    }
}

/// A space, if what comes next would run into what is there.
fn apart(out: &mut Vec<u8>) {
    if !matches!(
        out.last(),
        None | Some(b'<' | b'>' | b'[' | b']' | b'(' | b')' | b'\n')
    ) {
        out.push(b' ');
    }
}

fn word(out: &mut Vec<u8>, text: &str) {
    apart(out);
    out.extend(text.bytes());
}

fn write_name(out: &mut Vec<u8>, name: &Name<'_>) {
    out.push(b'/');
    for &b in name.iter() {
        if b.is_ascii_graphic() && !b"()<>[]{}/%#".contains(&b) {
            out.push(b);
        } else {
            out.extend(format!("#{b:02X}").bytes());
        }
    }
}

fn write_string(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'(');
    for &b in text {
        match b {
            b'(' | b')' | b'\\' => out.extend([b'\\', b]),
            b'\r' => out.extend(b"\\r"),
            _ => out.push(b),
        }
    }
    out.push(b')');
}
