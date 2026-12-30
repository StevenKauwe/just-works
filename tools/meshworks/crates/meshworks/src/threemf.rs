//! 3MF: a ZIP of XML, with objects that may be made of copies of other objects.
use crate::mesh::MAX_TRIANGLES;
use crate::xml::{Tag, Tags, local, plain};
use crate::{Error, Mesh};
use std::collections::HashMap;
use std::io::{BufReader, Cursor, Read};
use zip::ZipArchive;

/// The most that the files inside the ZIP may unpack to together: 10 million triangles take less.
const MAX_UNPACKED: u64 = 2 << 30;
/// How deep objects may be made of objects.
const MAX_DEPTH: usize = 64;
/// Files with models in them, and objects, components and items altogether.
const MAX_FILES: usize = 10_000;
const MAX_THINGS: usize = 1_000_000;
/// How long the name of a file may be, in bytes.
const MAX_NAME: usize = 1_000;
const CORE: &str = "http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
/// Extensions a file may insist on: colours, which change no shape, and objects in other files, which are read here.
const KNOWN: [&str; 3] = [
    CORE,
    "http://schemas.microsoft.com/3dmanufacturing/material/2015/02",
    "http://schemas.microsoft.com/3dmanufacturing/production/2015/06",
];

/// Where slicers say which parts of an object are not plastic: Bambu Studio and OrcaSlicer, then PrusaSlicer.
const SETTINGS: [&str; 2] = [
    "Metadata/model_settings.config",
    "Metadata/Slic3r_PE_model.config",
];

/// A turn and a shift as 3MF writes them, row by row: x' = x m0 + y m3 + z m6 + m9. The shift is in millimetres.
type Turn = [f64; 12];
const STILL: Turn = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// Which object: which of the package's files it is in, and its number there.
type Name = (u32, u32);

/// An object, in millimetres.
#[derive(Default)]
struct Object {
    vertices: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
    components: Vec<(Name, Turn)>,
}

#[derive(Default)]
struct Package {
    objects: HashMap<Name, Object>,
    /// The files with models in them, in the order they were first named in, which is the order they are read in.
    files: Vec<String>,
    numbers: HashMap<String, u32>,
    unpacked: u64,
    vertices: usize,
    triangles: usize,
    things: usize,
}

/// How many triangles an object comes to with all it is made of, and how many objects deep that goes.
type Counts = HashMap<Name, Option<(u64, usize)>>;

type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn damaged(why: impl Into<String>) -> Error {
    Error::Damaged(why.into())
}

pub(crate) fn read(bytes: &[u8]) -> Result<Mesh, Error> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| damaged(e.to_string()))?;
    let mut package = Package::default();
    let root = root(&mut zip)?;
    package.file(&root)?;
    let mut items = package.model(&mut zip, 0)?;
    let mut next = 1;
    while next < package.files.len() {
        package.model(&mut zip, next)?;
        next += 1;
    }
    package.leave_out_settings(&mut zip)?;
    // How many triangles that comes to, before any is copied: a few lines can ask for billions.
    let mut counts = HashMap::new();
    let mut total = 0u64;
    for (name, _) in &items {
        total = total.saturating_add(package.count(name, &mut counts, 0)?.0);
    }
    if total > MAX_TRIANGLES as u64 {
        return Err(Error::TooManyTriangles(total));
    }
    // Copies of nothing take time all the same, and there can be billions.
    let solid = |copy: &(Name, Turn)| {
        counts
            .get(&copy.0)
            .is_some_and(|c| c.is_some_and(|c| c.0 > 0))
    };
    items.retain(solid);
    for object in package.objects.values_mut() {
        object.components.retain(solid);
    }
    let mut corners = Vec::with_capacity(total as usize * 3);
    for (name, turn) in &items {
        package.place(name, turn, &mut corners);
    }
    drop(package);
    Mesh::from_corners(corners)
}

/// The file the package says is its model.
fn root(zip: &mut Zip) -> Result<String, Error> {
    let mut found = None;
    if zip.index_for_name("_rels/.rels").is_some() {
        let mut unpacked = 0;
        let mut tags = open(zip, "_rels/.rels", &mut unpacked)?;
        while let Some(tag) = tags.next()? {
            let value = |name| tag.attributes().find(|a| a.0 == name).map(|a| plain(a.1));
            if local(tag.name) == "Relationship"
                && value("Type").is_some_and(|t| t.ends_with("/3dmodel"))
            {
                found = value("Target");
            }
        }
    }
    let file = found.map_or("3D/3dmodel.model".into(), |f| {
        f.trim_start_matches('/').to_string()
    });
    match zip.index_for_name(&file) {
        Some(_) => Ok(file),
        None => Err(Error::NotAModel),
    }
}

fn open<'a>(
    zip: &'a mut Zip,
    file: &str,
    unpacked: &'a mut u64,
) -> Result<Tags<impl std::io::BufRead + 'a>, Error> {
    let part = zip
        .by_name(file)
        .map_err(|e| damaged(format!("{file}: {e}")))?;
    let part = Limited {
        from: part,
        unpacked,
    };
    Ok(Tags::new(BufReader::with_capacity(1 << 16, part)))
}

/// Fails, rather than ends, when more comes out than allowed.
struct Limited<'a, R> {
    from: R,
    unpacked: &'a mut u64,
}

impl<R: Read> Read for Limited<'_, R> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let n = self.from.read(into)?;
        *self.unpacked += n as u64;
        if *self.unpacked > MAX_UNPACKED {
            return Err(std::io::Error::other("it unpacks to more than 2 GB"));
        }
        Ok(n)
    }
}

impl Package {
    /// The number of a file, a new one if it has not been named before.
    fn file(&mut self, name: &str) -> Result<u32, Error> {
        if let Some(&n) = self.numbers.get(name) {
            return Ok(n);
        }
        if name.len() > MAX_NAME || self.files.len() == MAX_FILES {
            return Err(damaged("too many files in it, or too long a name"));
        }
        let n = self.files.len() as u32;
        self.files.push(name.into());
        self.numbers.insert(name.into(), n);
        Ok(n)
    }

    /// Read one model file: its objects, and the items it says to print.
    fn model(&mut self, zip: &mut Zip, file: usize) -> Result<Vec<(Name, Turn)>, Error> {
        let mut unpacked = self.unpacked;
        let items = self.tags(open(zip, &self.files[file], &mut unpacked)?, file as u32);
        self.unpacked = unpacked;
        items
    }

    fn tags(
        &mut self,
        mut tags: Tags<impl std::io::BufRead>,
        file: u32,
    ) -> Result<Vec<(Name, Turn)>, Error> {
        let mut items = Vec::new();
        let mut unit = 1.0;
        // What the core names begin with: nothing, or a prefix and a colon.
        let mut core = String::new();
        let mut now: Option<(u32, Object)> = None;
        while let Some(tag) = tags.next()? {
            let Some(name) = tag.name.strip_prefix(core.as_str()) else {
                if local(tag.name) != "model" {
                    continue;
                }
                return Err(damaged("a model inside a model"));
            };
            match name {
                "vertex" if tag.opens => {
                    if let Some((_, object)) = &mut now {
                        let p: [f64; 3] = numbers(&tag, ["x", "y", "z"])
                            .ok_or_else(|| damaged("a vertex needs three numbers"))?;
                        object.vertices.push(p.map(|c| c * unit));
                        self.vertices += 1;
                        if self.vertices > 3 * MAX_TRIANGLES {
                            return Err(Error::TooManyTriangles(self.vertices as u64 / 3));
                        }
                    }
                }
                "triangle" if tag.opens => {
                    if let Some((_, object)) = &mut now {
                        let t = numbers(&tag, ["v1", "v2", "v3"])
                            .ok_or_else(|| damaged("a triangle needs three corners"))?;
                        object.triangles.push(t);
                        self.triangles += 1;
                        if self.triangles > MAX_TRIANGLES {
                            return Err(Error::TooManyTriangles(self.triangles as u64));
                        }
                    }
                }
                "object" => {
                    if tag.opens {
                        let [id] = numbers(&tag, ["id"])
                            .ok_or_else(|| damaged("an object without a number"))?;
                        now = Some((id, Object::default()));
                        self.thing()?;
                    }
                    if tag.closes
                        && let Some((id, object)) = now.take()
                    {
                        let most = object.vertices.len() as u32;
                        if object.triangles.iter().flatten().any(|&v| v >= most) {
                            return Err(damaged(format!(
                                "object {id} has a triangle with a corner it does not have"
                            )));
                        }
                        self.objects.insert((file, id), object);
                    }
                }
                "component" if tag.opens => {
                    if let Some((_, object)) = &mut now {
                        object.components.push(self.copy(&tag, file, unit)?);
                    }
                }
                "item" if tag.opens => {
                    // Slicers write printable="0" on what they are told to leave out.
                    if !tag.attributes().any(|a| a == ("printable", "0")) {
                        items.push(self.copy(&tag, file, unit)?);
                    }
                }
                _ if local(name) == "model" && tag.opens => {
                    let value = |name: &str| tag.attributes().find(|a| a.0 == name).map(|a| a.1);
                    if let Some((name, _)) = tag.attributes().find(|a| a.1 == CORE)
                        && let Some(prefix) = name.strip_prefix("xmlns:")
                    {
                        core = format!("{prefix}:");
                    }
                    unit = match value("unit").unwrap_or("millimeter") {
                        "micron" => 0.001,
                        "millimeter" => 1.0,
                        "centimeter" => 10.0,
                        "inch" => 25.4,
                        "foot" => 304.8,
                        "meter" => 1000.0,
                        other => return Err(damaged(format!("no such unit: {other:.40}"))),
                    };
                    let spaces: HashMap<&str, &str> = tag
                        .attributes()
                        .filter_map(|a| Some((a.0.strip_prefix("xmlns:")?, a.1)))
                        .collect();
                    let needed = value("requiredextensions").unwrap_or("");
                    for prefix in needed.split_ascii_whitespace() {
                        let space = spaces.get(prefix).unwrap_or(&prefix);
                        if !KNOWN.contains(space) {
                            return Err(Error::Needs(space.chars().take(200).collect()));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(items)
    }

    /// Leave out the parts that only carry settings, such as where to fill solid or where to put supports: they are
    /// closed shells like any other, and taken as plastic they would fill in what is cut out of the part there.
    fn leave_out_settings(&mut self, zip: &mut Zip) -> Result<(), Error> {
        for file in SETTINGS {
            if zip.index_for_name(file).is_none() {
                continue;
            }
            let mut unpacked = self.unpacked;
            let found = settings(open(zip, file, &mut unpacked)?);
            self.unpacked = unpacked;
            for (id, mut parts) in found? {
                let Some(object) = self.objects.get_mut(&(0, id)) else {
                    continue;
                };
                parts.components.sort_unstable();
                let listed = |part: &u32| parts.components.binary_search(part).is_ok();
                object.components.retain(|((_, part), _)| !listed(part));
                parts.triangles.sort_unstable();
                let mut ranges = parts.triangles.iter().peekable();
                let mut at = 0;
                object.triangles.retain(|_| {
                    while ranges.next_if(|r| r.1 < at).is_some() {}
                    let out = ranges.peek().is_some_and(|r| r.0 <= at);
                    at += 1;
                    !out
                });
            }
        }
        Ok(())
    }

    fn thing(&mut self) -> Result<(), Error> {
        self.things += 1;
        match self.things > MAX_THINGS {
            true => Err(damaged("it has more than a million objects")),
            false => Ok(()),
        }
    }

    /// The object an item or a component stands for, and where it goes.
    fn copy(&mut self, tag: &Tag, file: u32, unit: f64) -> Result<(Name, Turn), Error> {
        self.thing()?;
        let [id] = numbers(tag, ["objectid"]).ok_or_else(|| damaged("a copy of no object"))?;
        let mut turn = STILL;
        if let Some((_, value)) = tag.attributes().find(|a| a.0 == "transform") {
            let numbers: Vec<f64> = value
                .split_ascii_whitespace()
                .map_while(|n| n.parse().ok())
                .collect();
            turn = numbers
                .try_into()
                .map_err(|_| damaged("a transform needs twelve numbers"))?;
            turn[9..].iter_mut().for_each(|c| *c *= unit);
        }
        // The production extension's path to another file.
        let path = tag.attributes().find(|a| local(a.0) == "path");
        let file = match path {
            Some((_, path)) => self.file(plain(path).trim_start_matches('/'))?,
            None => file,
        };
        Ok(((file, id), turn))
    }

    /// None in `counts` means it is being counted.
    fn count(&self, name: &Name, counts: &mut Counts, depth: usize) -> Result<(u64, usize), Error> {
        let too_deep = || damaged("objects inside objects too deep");
        match counts.get(name) {
            Some(Some((_, deep))) if depth + deep > MAX_DEPTH => return Err(too_deep()),
            Some(Some(known)) => return Ok(*known),
            Some(None) => return Err(damaged(format!("object {} is made of itself", name.1))),
            None if depth > MAX_DEPTH => return Err(too_deep()),
            None => {}
        }
        let object = self.objects.get(name).ok_or_else(|| {
            damaged({
                format!(
                    "there is no object {} in {}",
                    name.1, self.files[name.0 as usize]
                )
            })
        })?;
        counts.insert(*name, None);
        let (mut n, mut deep) = (object.triangles.len() as u64, 0);
        for (part, _) in &object.components {
            let (more, below) = self.count(part, counts, depth + 1)?;
            (n, deep) = (n.saturating_add(more), deep.max(below + 1));
        }
        counts.insert(*name, Some((n, deep)));
        Ok((n, deep))
    }

    fn place(&self, name: &Name, turn: &Turn, corners: &mut Vec<[f64; 3]>) {
        let object = &self.objects[name];
        let mirrored = {
            let m = turn;
            m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
                + m[2] * (m[3] * m[7] - m[4] * m[6])
                < 0.0
        };
        for &[a, b, c] in &object.triangles {
            // A mirror image faces the other way.
            let t = if mirrored { [a, c, b] } else { [a, b, c] };
            corners.extend(t.map(|v| moved(object.vertices[v as usize], turn, 1.0)));
        }
        for (part, inner) in &object.components {
            let mut whole = [0.0; 12];
            for row in 0..4 {
                let p = [inner[row * 3], inner[row * 3 + 1], inner[row * 3 + 2]];
                let shift = if row == 3 { 1.0 } else { 0.0 };
                whole[row * 3..row * 3 + 3].copy_from_slice(&moved(p, turn, shift));
            }
            self.place(part, &whole, corners);
        }
    }
}

/// The parts of an object that are not plastic.
#[derive(Default)]
struct Parts {
    /// The numbers of the objects it is made of.
    components: Vec<u32>,
    /// From which of its own triangles to which, both included.
    triangles: Vec<(u32, u32)>,
}

/// What a slicer's settings say is not plastic, by the number of the object.
fn settings(mut tags: Tags<impl std::io::BufRead>) -> Result<HashMap<u32, Parts>, Error> {
    let mut found: HashMap<u32, Parts> = HashMap::new();
    let mut object = None;
    let mut volume = None;
    let mut things = 0;
    while let Some(tag) = tags.next()? {
        if !tag.opens {
            continue;
        }
        let value = |name: &str| tag.attributes().find(|a| a.0 == name).map(|a| a.1);
        let kind = match tag.name {
            "object" => {
                object = numbers(&tag, ["id"]).map(|[id]: [u32; 1]| id);
                volume = None;
                continue;
            }
            "volume" => {
                volume = numbers(&tag, ["firstid", "lastid"]).map(|[a, b]: [u32; 2]| (a, b));
                continue;
            }
            "part" => value("subtype"),
            "metadata" if volume.is_some() && value("key") == Some("volume_type") => value("value"),
            _ => continue,
        };
        match kind {
            Some("negative_part" | "NegativeVolume") => {
                return Err(Error::Needs(
                    "a slicer's negative parts, which cut others away".into(),
                ));
            }
            Some(
                "modifier_part" | "support_enforcer" | "support_blocker" | "ParameterModifier"
                | "SupportEnforcer" | "SupportBlocker",
            ) => {}
            _ => continue,
        }
        things += 1;
        if things > MAX_THINGS {
            return Err(damaged("it has more than a million parts"));
        }
        let Some(object) = object else { continue };
        let parts = found.entry(object).or_default();
        match tag.name {
            "part" => parts
                .components
                .extend(numbers(&tag, ["id"]).map(|[id]: [u32; 1]| id)),
            _ => parts.triangles.extend(volume),
        }
    }
    Ok(found)
}

fn moved(p: [f64; 3], m: &Turn, shift: f64) -> [f64; 3] {
    std::array::from_fn(|k| p[0] * m[k] + p[1] * m[3 + k] + p[2] * m[6 + k] + shift * m[9 + k])
}

/// The attributes with these names, as numbers.
fn numbers<T: std::str::FromStr + Copy + Default, const N: usize>(
    tag: &Tag,
    names: [&str; N],
) -> Option<[T; N]> {
    let mut found = [None; N];
    for (name, value) in tag.attributes() {
        if let Some(k) = names.iter().position(|n| *n == name) {
            found[k] = value.trim_ascii().parse().ok();
        }
    }
    let mut all = [T::default(); N];
    for (to, from) in all.iter_mut().zip(found) {
        *to = from?;
    }
    Some(all)
}
