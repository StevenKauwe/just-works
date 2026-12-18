//! The authored form. Mirroring and posing work on a copy, so serialization keeps the original canon.
use std::{collections::BTreeMap, fmt, marker::PhantomData};

use serde::{Deserialize, Deserializer, Serialize, de};

use super::pose::V3;
use crate::schema::{Color, Named, Object, objects, read_object, supplied};

fn optional_object<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    de: D,
) -> Result<Option<T>, D::Error> {
    read_object(de).map(Some)
}

fn unique<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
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

fn named_objects<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    de: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    let values: BTreeMap<String, Object<T>> = unique(de)?;
    Ok(values
        .into_iter()
        .map(|(name, obj)| (name, obj.0))
        .collect())
}

#[derive(Deserialize)]
pub(crate) struct FigureMap(
    #[serde(deserialize_with = "named_objects")] pub BTreeMap<String, Figure>,
);

fn unit_stretch() -> V3 {
    [1.; 3]
}
fn feather() -> f64 {
    2.
}
fn weight() -> f64 {
    1.
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Figure {
    pub(super) canon: Named<Box<Canon>>,
    #[serde(
        default,
        deserialize_with = "objects",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(super) attach: Vec<Solid>,
    #[serde(default = "unit_stretch")]
    pub(crate) stretch: V3,
    #[serde(
        default,
        deserialize_with = "optional_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) place: Option<Place>,
    #[serde(
        default,
        deserialize_with = "unique",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub(super) pose: BTreeMap<String, V3>,
    #[serde(
        default,
        deserialize_with = "fit_points",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) fit: Option<BTreeMap<String, Vec<f64>>>,
    #[serde(default = "feather")]
    pub(super) feather: f64,
    #[serde(
        default,
        deserialize_with = "optional_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) light: Option<Light>,
}

fn fit_points<'de, D: Deserializer<'de>>(
    de: D,
) -> Result<Option<BTreeMap<String, Vec<f64>>>, D::Error> {
    unique(de).map(Some)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub at: [f64; 2],
    pub scale: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Light {
    pub from: V3,
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub key: Option<Vec<Color>>,
    #[serde(
        default,
        deserialize_with = "optional_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub core: Option<Core>,
    #[serde(default)]
    pub reflect: f64,
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub steps: Option<u64>,
    #[serde(
        default,
        deserialize_with = "unique",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub occlusion: BTreeMap<String, f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Core {
    pub width: f64,
    pub depth: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Canon {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(deserialize_with = "objects")]
    pub joints: Vec<Joint>,
    #[serde(deserialize_with = "objects")]
    pub solids: Vec<Solid>,
    #[serde(
        default,
        deserialize_with = "objects",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(super) guides: Vec<Guide>,
    #[serde(
        default,
        deserialize_with = "unique",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub occlusion: BTreeMap<String, f64>,
    #[serde(deserialize_with = "named_objects")]
    pub(super) landmarks: BTreeMap<String, Landmark>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Joint {
    pub name: String,
    #[serde(
        default,
        deserialize_with = "supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent: Option<String>,
    #[serde(default)]
    pub at: V3,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Landmark {
    pub joint: String,
    pub at: V3,
    #[serde(default = "weight")]
    pub weight: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "SolidFields")]
pub(crate) struct Solid {
    pub name: String,
    pub joint: String,
    #[serde(flatten)]
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Shape {
    Sphere(Sphere),
    Ellipsoid(Ellipsoid),
    Capsule(Capsule),
    Box(BoxSolid),
    Planes(Planes),
}

// Read the kind's payload in place. An untagged enum would discard nested field errors.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SolidFields {
    name: String,
    joint: String,
    #[serde(default, deserialize_with = "optional_object")]
    sphere: Option<Sphere>,
    #[serde(default, deserialize_with = "optional_object")]
    ellipsoid: Option<Ellipsoid>,
    #[serde(default, deserialize_with = "optional_object")]
    capsule: Option<Capsule>,
    #[serde(default, rename = "box", deserialize_with = "optional_object")]
    cuboid: Option<BoxSolid>,
    #[serde(default, deserialize_with = "optional_object")]
    planes: Option<Planes>,
}

impl TryFrom<SolidFields> for Solid {
    type Error = &'static str;
    fn try_from(f: SolidFields) -> Result<Self, Self::Error> {
        let kinds = [
            f.sphere.map(Shape::Sphere),
            f.ellipsoid.map(Shape::Ellipsoid),
            f.capsule.map(Shape::Capsule),
            f.cuboid.map(Shape::Box),
            f.planes.map(Shape::Planes),
        ];
        let mut kinds = kinds.into_iter().flatten();
        match (kinds.next(), kinds.next()) {
            (Some(shape), None) => Ok(Self {
                name: f.name,
                joint: f.joint,
                shape,
            }),
            _ => Err("supply exactly one of sphere, ellipsoid, capsule, box and planes"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sphere {
    pub centre: V3,
    pub radius: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ellipsoid {
    pub centre: V3,
    pub radii: V3,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Capsule {
    pub from: V3,
    pub to: V3,
    pub radius: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BoxSolid {
    pub centre: V3,
    pub size: V3,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Planes {
    pub inside: V3,
    #[serde(deserialize_with = "unique")]
    pub vertices: BTreeMap<String, V3>,
    #[serde(deserialize_with = "unique")]
    pub faces: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "GuideFields")]
pub(super) struct Guide {
    pub name: String,
    pub on: String,
    #[serde(flatten)]
    pub curve: Curve,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub(super) enum Curve {
    Section { normal: V3, offset: f64 },
    Through { through: Vec<String> },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GuideFields {
    name: String,
    on: String,
    #[serde(default, deserialize_with = "supplied")]
    normal: Option<V3>,
    #[serde(default, deserialize_with = "supplied")]
    offset: Option<f64>,
    #[serde(default, deserialize_with = "supplied")]
    through: Option<Vec<String>>,
}

impl TryFrom<GuideFields> for Guide {
    type Error = &'static str;
    fn try_from(f: GuideFields) -> Result<Self, Self::Error> {
        let curve = match (f.normal, f.offset, f.through) {
            (Some(normal), Some(offset), None) => Curve::Section { normal, offset },
            (None, None, Some(through)) => Curve::Through { through },
            _ => return Err("supply normal and offset together, or through"),
        };
        Ok(Self {
            name: f.name,
            on: f.on,
            curve,
        })
    }
}
