//! strainworks for JavaScript: `new Model(bytes)` then `await model.bend({...})`, `snap(clip)`, and `shrinkage(sizes)`.
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use std::str::FromStr;
use strainworks::{
    Bent, Case, Choice, Clip, Fill, Hung, Material, Options, Pair, Part, Push, Region, Size, Warped,
};
use wasm_bindgen::prelude::*;

/// A model read from a file. Call `free()` when done with it.
#[wasm_bindgen]
pub struct Model(Rc<Part>);

/// What `bend` takes. One of `newtons` and `mm`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    material: Option<Plastic>,
    hold: Vec<String>,
    push: String,
    toward: [f64; 3],
    fill: Option<Fill>,
    newtons: Option<f64>,
    mm: Option<f64>,
    cell: Option<f64>,
    cells: Option<usize>,
    compare: Option<bool>,
    breaks: Option<bool>,
}

/// What `warp` takes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lies {
    material: Option<Plastic>,
    fill: Option<Fill>,
    cell: Option<f64>,
    cells: Option<usize>,
}

/// A material by name, or all of its figures.
#[derive(Deserialize)]
#[serde(untagged)]
enum Plastic {
    Name(String),
    Own(Box<Material>),
}

#[wasm_bindgen]
impl Model {
    /// Read the bytes of an STL or 3MF file. Throws an Error that says what is wrong with it.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8]) -> Result<Model, JsError> {
        Ok(Model(Rc::new(Part::read(bytes).map_err(told)?)))
    }

    /// The lowest and highest x, y and z: six numbers, in mm.
    pub fn bounds(&self) -> Vec<f64> {
        let (low, high) = self.0.bounds();
        [low, high].concat()
    }

    /// The corners of the triangles, nine numbers to each, to draw it with.
    pub fn positions(&self) -> Vec<f32> {
        let corners = self.0.triangles().iter().flatten().flatten();
        corners.map(|&c| c as f32).collect()
    }

    /// Hold it, push it, and see: `{hold: ["z=min"], push: "near=0,0,20,3", toward: [1, 0, 0], newtons: 10}`, or `mm`
    /// in place of `newtons`, with `material`, `fill: {infill: 0.15, pattern: "grid", walls: 0.85, skins: 1, line: 0.45, layer: 0.2}` (any of them), `cell`,
    /// `cells`, `compare` and `breaks` (false skips what they add to the report) if wanted. `device` is "auto" (the default), "cpu" or "gpu".
    pub async fn bend(&self, options: JsValue, device: Option<String>) -> Result<Bend, JsError> {
        let part = Rc::clone(&self.0);
        let (material, case, options) = asked(options)?;
        let bent = part.bend(&material, &case, &options, choice(device)?).await;
        let bent = bent.map_err(told)?;
        Ok(Bend { part, bent })
    }

    /// The same as printed each way up: `[{up: "x", report}]`, the strongest first.
    pub async fn ways(&self, options: JsValue, device: Option<String>) -> Result<JsValue, JsError> {
        let part = Rc::clone(&self.0);
        let (material, case, options) = asked(options)?;
        let ways = part.ways(&material, &case, &options, choice(device)?).await;
        to_js(&ways.map_err(told)?)
    }

    /// See how it curls once it is off the bed: `{material, fill, cell, cells}`, any of them, as for `bend`.
    pub async fn warp(&self, options: JsValue, device: Option<String>) -> Result<Warp, JsError> {
        let part = Rc::clone(&self.0);
        let asked: Lies = serde_wasm_bindgen::from_value(options)?;
        let usual = Options::default();
        let options = Options {
            cell: asked.cell,
            cells: asked.cells.unwrap_or(usual.cells),
            ..usual
        };
        let (material, fill) = (plastic(asked.material)?, asked.fill.unwrap_or_default());
        let warped = part.warp(&material, &fill, &options, choice(device)?).await;
        let warped = warped.map_err(told)?;
        Ok(Warp { part, warped })
    }

    /// An STL of it made larger, for a plastic that shrinks by the shares `along` the bed and `across` the layers.
    pub fn scaled(&self, along: f64, across: f64) -> Result<Vec<u8>, JsError> {
        let by = strainworks::factors(Pair { along, across });
        Ok(self.0.scaled(by).map_err(told)?.stl())
    }
}

fn choice(device: Option<String>) -> Result<Choice, JsError> {
    Choice::from_str(device.as_deref().unwrap_or("auto")).map_err(told)
}

fn asked(options: JsValue) -> Result<(Material, Case, Options), JsError> {
    let asked: Asked = serde_wasm_bindgen::from_value(options)?;
    let by = match (asked.newtons, asked.mm) {
        (Some(force), None) => Push::Newtons(force),
        (None, Some(far)) => Push::Millimetres(far),
        _ => return Err(JsError::new("give one of newtons and mm")),
    };
    let region = |text: &String| Region::from_str(text).map_err(told);
    let case = Case {
        hold: asked.hold.iter().map(region).collect::<Result<_, _>>()?,
        push: region(&asked.push)?,
        toward: asked.toward,
        by,
        fill: asked.fill.unwrap_or_default(),
    };
    let usual = Options::default();
    let options = Options {
        cell: asked.cell,
        cells: asked.cells.unwrap_or(usual.cells),
        compare: asked.compare.unwrap_or(usual.compare),
        breaks: asked.breaks.unwrap_or(usual.breaks),
    };
    Ok((plastic(asked.material)?, case, options))
}

/// A part that was bent. Call `free()` when done with it.
#[wasm_bindgen]
pub struct Bend {
    part: Rc<Part>,
    bent: Bent,
}

/// A part that curled. Call `free()` when done with it.
#[wasm_bindgen]
pub struct Warp {
    part: Rc<Part>,
    warped: Warped,
}

/// Triangles to draw: nine numbers to each in `positions`, and for every corner in `share` the strain there as a share
/// of what the plastic takes once; or for a part that curled, how far it rises as a share of where it rises most.
#[wasm_bindgen(getter_with_clone)]
pub struct Shape {
    pub positions: Vec<f32>,
    pub share: Vec<f32>,
}

#[wasm_bindgen]
impl Bend {
    /// The report of the README, as plain objects, with the `device` that ran.
    pub fn report(&self) -> Result<JsValue, JsError> {
        told_with(&self.bent.report, &self.bent.device)
    }

    /// Its shape with the movements made `scale` times as large: 1 is what happens, 0 is at rest. The triangles come in
    /// the same order whatever the scale.
    pub fn shape(&self, scale: f64) -> Shape {
        self.bent.shape(self.part.triangles(), scale).into()
    }
}

#[wasm_bindgen]
impl Warp {
    /// The report of the README, as plain objects, with the `device` that ran.
    pub fn report(&self) -> Result<JsValue, JsError> {
        told_with(&self.warped.report, &self.warped.device)
    }

    /// Its shape on a table, curled `scale` times as far as it does.
    pub fn shape(&self, scale: f64) -> Shape {
        self.warped.shape(self.part.triangles(), scale).into()
    }
}

impl From<strainworks::Shape> for Shape {
    fn from(shape: strainworks::Shape) -> Shape {
        Shape {
            positions: shape.positions,
            share: shape.share,
        }
    }
}

fn told_with(report: &impl Serialize, device: &strainworks::Ran) -> Result<JsValue, JsError> {
    #[derive(Serialize)]
    struct Ran<'a, R> {
        #[serde(flatten)]
        report: &'a R,
        device: &'a strainworks::Ran,
    }
    to_js(&Ran { report, device })
}

/// Check a clip: `{length, thickness, width, catch}` in mm, and any of the README's other sizes.
#[wasm_bindgen]
pub fn snap(clip: JsValue, material: JsValue) -> Result<JsValue, JsError> {
    let clip: Clip = serde_wasm_bindgen::from_value(clip)?;
    let given: Option<Plastic> = serde_wasm_bindgen::from_value(material)?;
    to_js(&clip.check(&plastic(given)?).map_err(told)?)
}

/// Shrinkage from a test print: `[{what: "outside" | "inside" | "height", drawn, measured}]` in mm.
#[wasm_bindgen]
pub fn shrinkage(sizes: JsValue) -> Result<JsValue, JsError> {
    let sizes: Vec<Size> = serde_wasm_bindgen::from_value(sizes)?;
    to_js(&strainworks::Shrinkage::from_sizes(&sizes).map_err(told)?)
}

/// The STL of the test print shrinkage is measured on.
#[wasm_bindgen]
pub fn gauge() -> Vec<u8> {
    strainworks::gauge().stl()
}

/// The STL of the two bars that `measured` is about.
#[wasm_bindgen]
pub fn bars() -> Vec<u8> {
    strainworks::bars().stl()
}

/// A material with your own figures: from what the bar printed lying down did, `{kg, sag, breaks}` (the last if it was
/// tried), what the one printed standing did, or both.
#[wasm_bindgen]
pub fn measured(material: JsValue, lying: JsValue, standing: JsValue) -> Result<JsValue, JsError> {
    let given: Option<Plastic> = serde_wasm_bindgen::from_value(material)?;
    let lying: Option<Hung> = serde_wasm_bindgen::from_value(lying)?;
    let standing: Option<Hung> = serde_wasm_bindgen::from_value(standing)?;
    to_js(&plastic(given)?.measured(lying, standing).map_err(told)?)
}

/// A material with your printer's curl: how far the ends of the bar printed lying down rise off a flat table, in mm.
#[wasm_bindgen]
pub fn curled(material: JsValue, rises: f64) -> Result<JsValue, JsError> {
    let given: Option<Plastic> = serde_wasm_bindgen::from_value(material)?;
    to_js(&plastic(given)?.curled(rises).map_err(told)?)
}

/// The plastics known by name, with where their figures are from.
#[wasm_bindgen]
pub fn materials() -> Result<JsValue, JsError> {
    let all = Material::NAMES.iter().filter_map(|n| Material::named(n));
    to_js(&all.collect::<Vec<_>>())
}

/// A material's figures, by its name or from an object that was kept: throws an Error when they are not (or no longer)
/// ones the rest of this takes.
#[wasm_bindgen]
pub fn material(given: JsValue) -> Result<JsValue, JsError> {
    to_js(&plastic(Some(serde_wasm_bindgen::from_value(given)?))?)
}

fn plastic(given: Option<Plastic>) -> Result<Material, JsError> {
    let name = match given {
        Some(Plastic::Own(material)) => {
            material.check().map_err(told)?;
            return Ok(*material);
        }
        Some(Plastic::Name(name)) => name,
        None => Material::NAMES[0].to_owned(),
    };
    Material::named(&name).ok_or_else(|| {
        let known = Material::NAMES.join(", ");
        JsError::new(&format!("{name:?} is not a material: use one of {known}"))
    })
}

fn told(error: impl ToString) -> JsError {
    JsError::new(&error.to_string())
}

/// Plain objects, as JSON.parse would give.
fn to_js(value: &impl Serialize) -> Result<JsValue, JsError> {
    Ok(value.serialize(&serde_wasm_bindgen::Serializer::json_compatible())?)
}
