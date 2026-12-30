use std::{collections::BTreeMap, fmt, marker::PhantomData, sync::Arc};

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{self, DeserializeOwned},
};
use serde_json::value::RawValue;

use crate::{
    Error, Nib, Region,
    animate::Animation,
    figure::{Figure, FigureMap},
};

pub(crate) const FORMAT: &str = "brushworks-program/1";

type Members = BTreeMap<String, Box<RawValue>>;

// Keep raw fields for path-aware errors, but reject duplicates before a map
// can silently discard a whole passes array. Both Program decoders use this.
#[derive(Deserialize)]
struct ProgramFields(#[serde(deserialize_with = "unique")] Members);

// Names in the palette and named object maps must be unique too. Borrow the
// values so each can be decoded against its own path without copying JSON.
#[derive(Deserialize)]
struct NamedMembers<'a>(
    #[serde(borrow, deserialize_with = "unique")] BTreeMap<String, &'a RawValue>,
);

pub(crate) fn unique<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    de: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    struct Entries<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Entries<T> {
        type Value = BTreeMap<String, T>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an object with unique names")
        }
        fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut entries = BTreeMap::new();
            while let Some(name) = map.next_key::<String>()? {
                if entries.contains_key(&name) {
                    return Err(de::Error::custom(format!("duplicate field `{name}`")));
                }
                entries.insert(name, map.next_value()?);
            }
            Ok(entries)
        }
    }
    de.deserialize_map(Entries(PhantomData))
}

/// A validated document. Both JSON entry points check references and expansion limits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, try_from = "ProgramFields")]
pub struct Program {
    pub(crate) format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) title: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) notes: Vec<String>,
    pub(crate) canvas: Canvas,
    #[serde(default)]
    pub(crate) palette: BTreeMap<String, Color>,
    #[serde(default)]
    pub(crate) brushes: BTreeMap<String, Brush>,
    #[serde(default)]
    pub(crate) regions: BTreeMap<String, Arc<Region>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) figures: BTreeMap<String, Figure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) timeline: Option<Timeline>,
    #[serde(skip)]
    pub(crate) animation: Option<Arc<Animation>>,
    pub(crate) passes: Vec<Pass>,
}

// Decode each top-level member with its own JSON path before checking cross-references.
// Private fields and checked serde construction keep expanded_program infallible.
fn read<'de, T: Deserialize<'de>>(raw: &'de RawValue, path: &str) -> Result<T, Error> {
    serde_json::from_str(raw.get()).map_err(|e| json_error(raw.get(), e, path))
}

fn object<T: DeserializeOwned>(raw: &RawValue, path: &str) -> Result<T, Error> {
    if !raw.get().starts_with('{') {
        return Err(Error::at(path, "expected an object"));
    }
    read(raw, path)
}

fn member<T: DeserializeOwned>(fields: &mut Members, key: &str) -> Result<Option<T>, Error> {
    fields.remove(key).map(|raw| read(&raw, key)).transpose()
}

fn required(fields: &mut Members, key: &str) -> Result<Box<RawValue>, Error> {
    fields
        .remove(key)
        .ok_or_else(|| Error::at(key, "missing field"))
}

fn named_members<T: DeserializeOwned>(
    fields: &mut Members,
    key: &str,
    decode: impl Fn(&RawValue, &str) -> Result<T, Error>,
) -> Result<BTreeMap<String, T>, Error> {
    let Some(raw) = fields.remove(key) else {
        return Ok(BTreeMap::new());
    };
    let NamedMembers(entries) = read(&raw, key)?;
    entries
        .into_iter()
        .map(|(name, raw)| {
            let value = decode(raw, &format!("{key}.{name}"))?;
            Ok((name, value))
        })
        .collect()
}

impl TryFrom<ProgramFields> for Program {
    type Error = Error;
    fn try_from(ProgramFields(mut fields): ProgramFields) -> Result<Self, Error> {
        let raw_passes = required(&mut fields, "passes")?;
        let passes: Vec<&RawValue> = read(&raw_passes, "passes")?;
        let mut program = Program {
            format: read(&required(&mut fields, "format")?, "format")?,
            title: member(&mut fields, "title")?,
            notes: member(&mut fields, "notes")?.unwrap_or_default(),
            canvas: object(&required(&mut fields, "canvas")?, "canvas")?,
            palette: named_members(&mut fields, "palette", |raw, path| read(raw, path))?,
            brushes: named_members(&mut fields, "brushes", object)?,
            regions: named_members(&mut fields, "regions", object)?,
            figures: member::<FigureMap>(&mut fields, "figures")?
                .map(|m| m.0)
                .unwrap_or_default(),
            timeline: fields
                .remove("timeline")
                .map(|raw| object(&raw, "timeline"))
                .transpose()?,
            animation: None,
            passes: passes
                .into_iter()
                .enumerate()
                .map(|(i, raw)| object(raw, &format!("passes[{i}]")))
                .collect::<Result<_, _>>()?,
        };
        if let Some(key) = fields.keys().next() {
            return Err(Error::at(key, "unknown field"));
        }
        let rest = program.resolve_items()?;
        if let Some(timeline) = &program.timeline {
            program.animation = Some(Arc::new(Animation::bind(&program, timeline, rest)?));
        }
        Ok(program)
    }
}

impl Program {
    pub fn from_json(input: &str) -> Result<Self, Error> {
        let fields: ProgramFields = serde_json::from_str(input).map_err(|e| Error::at("$", e))?;
        Self::try_from(fields)
    }
}

// Serde reports the byte position for structural errors. Follow borrowed JSON fragments
// containing that byte so even a one-line document gets a field or array-index path.
fn json_error(input: &str, error: serde_json::Error, root: &str) -> Error {
    let message = error.to_string();
    let at = input.as_ptr() as usize + error_offset(input, &error);
    let mut path = root.to_owned();
    let mut fragment = input;
    let contains = |raw: &&RawValue| {
        let start = raw.get().as_ptr() as usize;
        (start..start + raw.get().len()).contains(&at)
    };
    loop {
        if fragment.trim_start().starts_with('{') {
            let Ok(fields) = serde_json::from_str::<BTreeMap<String, &RawValue>>(fragment) else {
                break;
            };
            // A type check can reject a value on peek, with its column still on the preceding colon or whitespace.
            let Some((field, child)) = fields.into_iter().find(|(_, raw)| {
                contains(raw)
                    || (message.starts_with("invalid type: ")
                        && at + 1 == raw.get().as_ptr() as usize)
            }) else {
                break;
            };
            path.push('.');
            path.push_str(&field);
            fragment = child.get();
        } else if fragment.trim_start().starts_with('[') {
            let Ok(items) = serde_json::from_str::<Vec<&RawValue>>(fragment) else {
                break;
            };
            let Some((i, child)) = items.into_iter().enumerate().find(|(_, raw)| contains(raw))
            else {
                break;
            };
            path.push_str(&format!("[{i}]"));
            fragment = child.get();
        } else {
            break;
        }
    }
    // Serde buffers flattened fields until the end of the item. Read that field
    // directly for its original location, including errors inside a flow or a colour.
    let kind = path.rsplit('.').next().unwrap_or("");
    if matches!(kind, "stroke" | "fill" | "scatter" | "stream")
        && let Ok(fields) = serde_json::from_str::<BTreeMap<String, &RawValue>>(fragment)
    {
        for (key, value) in fields {
            let key = serde_json::to_string(&key).expect("string key");
            let field = format!("{{{key}:{}}}", value.get());
            let value_start = 2 + key.len();
            let value_bytes = value_start..value_start + value.get().len();
            let brush_error = if kind == "scatter" {
                serde_json::from_str::<Brush<[f32; 2]>>(&field).err()
            } else {
                serde_json::from_str::<Brush>(&field).err()
            };
            let generator_error = matches!(kind, "fill" | "scatter")
                .then(|| serde_json::from_str::<Generator>(&field).err())
                .flatten();
            for inner in [brush_error, generator_error].into_iter().flatten() {
                // Ignore a key belonging to the other group, or a missing sibling at the final brace.
                if value_bytes.contains(&error_offset(&field, &inner)) {
                    return json_error(&field, inner, &path);
                }
            }
        }
    }
    for prefix in [
        "unknown field `",
        "missing field `",
        "duplicate field `",
        "unknown variant `",
    ] {
        // A string enum's value is already located at its field. An item variant is an object key.
        if prefix == "unknown variant `" && !fragment.starts_with('{') {
            continue;
        }
        if let Some(field) = message
            .strip_prefix(prefix)
            .and_then(|s| s.split('`').next())
        {
            path.push('.');
            path.push_str(field);
            break;
        }
    }
    Error::at(&path, error)
}

fn error_offset(input: &str, error: &serde_json::Error) -> usize {
    let at = input
        .split_inclusive('\n')
        .take(error.line().saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        + error.column().saturating_sub(1);
    // A type mismatch can reject a sequence or map by peeking at its opening delimiter.
    // Serde's position is then the last consumed byte, just before the offending value.
    let rest = input.as_bytes().get(at + 1..).unwrap_or_default();
    if let Some((i, byte)) = rest
        .iter()
        .enumerate()
        .find(|(_, b)| !b.is_ascii_whitespace())
    {
        let prefix = match byte {
            b'[' => "invalid type: sequence,",
            b'{' => "invalid type: map,",
            _ => return at,
        };
        if error.to_string().starts_with(prefix) {
            return at + 1 + i;
        }
    }
    at
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Canvas {
    pub width: usize,
    pub height: usize,
    pub ground: Color,
    #[serde(default = "weave")]
    pub weave: f32,
    #[serde(default = "varnish")]
    pub varnish: f32,
    #[serde(default = "body")]
    pub body: f32,
}
fn weave() -> f32 {
    0.02
}
fn varnish() -> f32 {
    1.2
}
fn body() -> f32 {
    0.4
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pass {
    pub name: String,
    #[serde(default)]
    pub dry: bool,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "lowercase")]
pub(crate) enum Item {
    Stroke(Stroke),
    Fill(Fill),
    Scatter(Scatter),
    Stream(Stream),
}

impl Item {
    pub fn binding(&self) -> (&str, Option<&str>, Option<&str>) {
        let (kind, id, on) = match self {
            Self::Stroke(s) => ("stroke", &s.id, &s.on),
            Self::Fill(f) => ("fill", &f.generator.id, &f.generator.on),
            Self::Scatter(s) => ("scatter", &s.generator.id, &s.generator.on),
            Self::Stream(s) => ("stream", &s.id, &s.on),
        };
        (kind, id.as_deref(), on.as_deref())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Timeline {
    pub duration: f64,
    pub fps: u32,
    #[serde(default, rename = "loop")]
    pub looping: bool,
    #[serde(deserialize_with = "objects")]
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Track {
    pub target: String,
    #[serde(default, deserialize_with = "string_mode")]
    pub ease: Ease,
    pub keys: Vec<(f64, KeyValue)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Ease {
    #[default]
    Linear,
    Smooth,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum KeyValue {
    Number(f64),
    Vector(Vec<f64>),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Named<T> {
    Name(String),
    Inline(T),
}

// Dispatch on the JSON type so an error inside an inline object keeps its field and location.
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Named<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NameOrObject<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> de::Visitor<'de> for NameOrObject<T> {
            type Value = Named<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string or an inline object")
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(Named::Name(value.to_owned()))
            }
            fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(Named::Inline)
            }
        }
        deserializer.deserialize_any(NameOrObject(std::marker::PhantomData))
    }
}

pub type Color = Named<Mixture>;
pub(crate) type RegionRef = Named<Arc<Region>>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mixture {
    pub mix: Vec<(Color, f64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Brush<B = f32> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pickup: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wet: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tooth: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt_share: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub softness: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ridges: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bend: Option<B>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stroke {
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub id: Option<String>,
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub on: Option<String>,
    pub seed: u32,
    pub path: Vec<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widths: Option<Vec<f32>>,
    #[serde(
        default,
        deserialize_with = "nib",
        skip_serializing_if = "Option::is_none"
    )]
    pub nib: Option<Nib>,
    pub color: Color,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub carry: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<RegionRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brush: Option<String>,
    #[serde(flatten)]
    pub fields: Brush,
}

fn nib<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Nib>, D::Error> {
    match Named::<Nib>::deserialize(deserializer)? {
        Named::Inline(n) => Ok(Some(n)),
        Named::Name(_) => Err(de::Error::custom("expected a nib object")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Outline {
    Along,
    Across,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum FieldSource {
    Around([f32; 2]),
    Radial([f32; 2]),
    Outline(Outline),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Field {
    #[serde(flatten)]
    pub source: FieldSource,
    #[serde(skip_serializing_if = "is_one")]
    pub squash: f32,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

// An omitted member is optional, but a supplied member must have its JSON type.
pub(crate) fn supplied<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

// JSON modes are strings. Serde's externally tagged enums would also accept {"lost":null}.
fn string_mode<'de, T: DeserializeOwned, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    struct Mode<T>(std::marker::PhantomData<T>);
    impl<'de, T: DeserializeOwned> de::Visitor<'de> for Mode<T> {
        type Value = T;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a mode string")
        }
        fn visit_str<E: de::Error>(self, value: &str) -> Result<T, E> {
            T::deserialize(de::value::StrDeserializer::new(value))
        }
    }
    deserializer.deserialize_str(Mode(std::marker::PhantomData))
}

fn outline<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Outline>, D::Error> {
    string_mode(deserializer).map(Some)
}

fn field<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Field>, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Sources {
        #[serde(default, deserialize_with = "supplied")]
        around: Option<[f32; 2]>,
        #[serde(default, deserialize_with = "supplied")]
        radial: Option<[f32; 2]>,
        #[serde(default, deserialize_with = "outline")]
        outline: Option<Outline>,
        #[serde(default, deserialize_with = "supplied")]
        squash: Option<f32>,
    }
    struct FieldObject;
    impl<'de> de::Visitor<'de> for FieldObject {
        type Value = Field;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a field object")
        }
        fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Field, A::Error> {
            let f = Sources::deserialize(de::value::MapAccessDeserializer::new(map))?;
            let source = match (f.around, f.radial, f.outline) {
                (Some(p), None, None) => FieldSource::Around(p),
                (None, Some(p), None) => FieldSource::Radial(p),
                (None, None, Some(mode)) if f.squash.is_none() => FieldSource::Outline(mode),
                (None, None, Some(_)) => {
                    return Err(de::Error::custom("squash requires around or radial"));
                }
                _ => {
                    return Err(de::Error::custom(
                        "supply exactly one of around, radial and outline",
                    ));
                }
            };
            Ok(Field {
                source,
                squash: f.squash.unwrap_or(1.),
            })
        }
    }
    deserializer.deserialize_map(FieldObject).map(Some)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ColorPlace {
    pub at: [f32; 2],
    pub colors: Vec<(Color, f64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ColorsBy {
    pub reach: f32,
    #[serde(deserialize_with = "color_places")]
    pub places: Vec<ColorPlace>,
}

// Require named fields even inside a flattened generator. Serde structs otherwise
// also accept positional arrays, such as [30, []] in place of a colour plan.
pub(crate) fn object_fields<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
    expected: &'static str,
) -> Result<T, D::Error> {
    struct Object<T>(&'static str, std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Object<T> {
        type Value = T;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
        fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
            T::deserialize(de::value::MapAccessDeserializer::new(map))
        }
    }
    deserializer.deserialize_map(Object(expected, std::marker::PhantomData))
}

// Require object syntax, including inside arrays and named maps, and retain the
// deserializer's position so errors point into the original document.
#[derive(Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
pub(crate) struct Object<T>(#[serde(deserialize_with = "read_object")] pub T);

pub(crate) fn read_object<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    de: D,
) -> Result<T, D::Error> {
    object_fields(de, "an object")
}

pub(crate) fn objects<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    de: D,
) -> Result<Vec<T>, D::Error> {
    Vec::<Object<T>>::deserialize(de).map(|v| v.into_iter().map(|o| o.0).collect())
}

fn color_places<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<ColorPlace>, D::Error> {
    fn place<'de, D: Deserializer<'de>>(de: D) -> Result<ColorPlace, D::Error> {
        object_fields(de, "a place object")
    }
    #[derive(Deserialize)]
    struct Place(#[serde(deserialize_with = "place")] ColorPlace);
    Ok(Vec::<Place>::deserialize(deserializer)?
        .into_iter()
        .map(|p| p.0)
        .collect())
}

fn colors_by<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<ColorsBy>, D::Error> {
    object_fields(deserializer, "a colors_by object").map(Some)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Generator {
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub id: Option<String>,
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub on: Option<String>,
    pub seed: u32,
    pub region: RegionRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brush: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colors: Option<Vec<(Color, f64)>>,
    #[serde(
        default,
        deserialize_with = "colors_by",
        skip_serializing_if = "Option::is_none"
    )]
    pub colors_by: Option<ColorsBy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow: Option<Vec<[f32; 3]>>,
    #[serde(
        default,
        deserialize_with = "field",
        skip_serializing_if = "Option::is_none"
    )]
    pub field: Option<Field>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub follow: bool,
    #[serde(default)]
    pub angle_jitter: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stream {
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub id: Option<String>,
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub on: Option<String>,
    pub seed: u32,
    pub path: Vec<[f32; 2]>,
    pub count: usize,
    pub length: f64,
    pub width: f32,
    pub color: Color,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<RegionRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brush: Option<String>,
    #[serde(flatten)]
    pub fields: Brush,
    #[serde(default)]
    pub phase: f64,
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub fade: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Edge {
    #[default]
    Kept,
    Lost,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fill {
    #[serde(flatten)]
    pub generator: Generator,
    #[serde(flatten)]
    pub fields: Brush,
    pub width: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub width_jitter: f32,
    #[serde(
        default,
        deserialize_with = "string_mode",
        skip_serializing_if = "is_default"
    )]
    pub edge: Edge,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<f32>,
    #[serde(default = "quarter")]
    pub length_jitter: f32,
    #[serde(default)]
    pub wobble: f32,
}
fn quarter() -> f32 {
    0.25
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scatter {
    #[serde(flatten)]
    pub generator: Generator,
    #[serde(flatten)]
    pub fields: Brush<[f32; 2]>,
    pub spacing: f32,
    pub size: [f32; 2],
    #[serde(default = "aspect")]
    pub aspect: [f32; 2],
    #[serde(default = "one")]
    pub density: f32,
    #[serde(
        default,
        deserialize_with = "clump",
        skip_serializing_if = "Option::is_none"
    )]
    pub clump: Option<Clump>,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub size_bias: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Clump {
    pub size: f32,
    pub amount: f32,
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub coverage: Option<f32>,
}

fn clump<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Clump>, D::Error> {
    object_fields(deserializer, "a clump object").map(Some)
}

fn aspect() -> [f32; 2] {
    [1., 2.]
}
fn one() -> f32 {
    1.
}
fn is_one(value: &f32) -> bool {
    *value == 1.
}
