use std::{collections::BTreeMap, sync::Arc};

use crate::{
    Brush, Brushstroke, Error, ExpandedPass, MAX_STROKES, Region, StrokeWidth, check_number,
    check_points, check_width,
    color::{Palette, hex},
    figure::{Canon, Construction},
    generate,
    schema::{self, FORMAT, Item, Named, Pass, Program, RegionRef, Stroke},
};
use brushworks::{ALT_SHARE, Tool};

pub(crate) struct Names<'a> {
    pub colors: Palette<'a>,
    brushes: &'a BTreeMap<String, schema::Brush>,
    regions: &'a BTreeMap<String, Arc<Region>>,
}

impl Names<'_> {
    pub fn region(&self, region: &RegionRef, path: &str) -> Result<Arc<Region>, Error> {
        match region {
            Named::Name(name) => self
                .regions
                .get(name)
                .cloned()
                .ok_or_else(|| Error::at(path, format!("unknown region {name:?}"))),
            Named::Inline(polygon) => {
                polygon.validate(path)?;
                Ok(Arc::clone(polygon))
            }
        }
    }

    pub fn brush<B>(
        &self,
        name: Option<&str>,
        fields: &schema::Brush<B>,
        bend: Option<f32>,
        path: &str,
    ) -> Result<Brush, Error> {
        let empty = schema::Brush::default();
        let base = match name {
            Some(name) => self.brushes.get(name).ok_or_else(|| {
                Error::at(&format!("{path}.brush"), format!("unknown brush {name:?}"))
            })?,
            None => &empty,
        };
        check_brush(fields, bend, path)?;
        let tool = fields
            .tool
            .as_ref()
            .or(base.tool.as_ref())
            .ok_or_else(|| Error::at(&format!("{path}.tool"), "a stroke needs a tool"))?;
        let tool = parse_tool(tool, path)?;
        let end = fields.end.or(base.end);
        if end.is_some() && tool != Tool::Knife {
            return Err(Error::at(&format!("{path}.end"), "end is for the knife"));
        }
        Ok(Brush {
            tool,
            load: fields.load.or(base.load).unwrap_or(1.),
            opacity: fields.opacity.or(base.opacity).unwrap_or(1.),
            pickup: fields.pickup.or(base.pickup).unwrap_or(0.),
            wet: fields.wet.or(base.wet).unwrap_or(0.),
            tooth: fields.tooth.or(base.tooth).unwrap_or(0.),
            alt_share: fields.alt_share.or(base.alt_share).unwrap_or(ALT_SHARE),
            bend: bend.or(base.bend).unwrap_or(0.),
            softness: fields.softness.or(base.softness),
            ridges: fields.ridges.or(base.ridges),
            end,
        })
    }
}

fn parse_tool(name: &str, path: &str) -> Result<Tool, Error> {
    match name {
        "filbert" => Ok(Tool::Filbert),
        "flat" => Ok(Tool::Flat),
        "knife" => Ok(Tool::Knife),
        "round" => Ok(Tool::Round),
        _ => Err(Error::at(
            &format!("{path}.tool"),
            format!("unknown tool {name:?}"),
        )),
    }
}

fn check_brush<B>(brush: &schema::Brush<B>, bend: Option<f32>, path: &str) -> Result<(), Error> {
    let tool = brush
        .tool
        .as_deref()
        .map(|t| parse_tool(t, path))
        .transpose()?;
    for (field, value, min, max) in [
        ("load", brush.load, 0., 4.),
        ("opacity", brush.opacity, 0., 1.),
        ("pickup", brush.pickup, 0., 2.),
        ("wet", brush.wet, 0., 1.),
        ("tooth", brush.tooth, 0., 2.),
        ("alt_share", brush.alt_share, 0., 1.),
        ("bend", bend, -2., 2.),
    ] {
        if let Some(value) = value
            && !(min..=max).contains(&value)
        {
            return Err(Error::at(
                &format!("{path}.{field}"),
                format!("expected {min} to {max}"),
            ));
        }
    }
    if let Some(end) = brush.end {
        check_number(
            end,
            (-60.0..=60.0).contains(&end),
            &format!("{path}.end"),
            "end must be -60 to 60 degrees",
        )?;
        if tool.is_some_and(|t| t != Tool::Knife) {
            return Err(Error::at(&format!("{path}.end"), "end is for the knife"));
        }
    }
    if let Some(soft) = brush.softness {
        check_number(
            soft,
            soft > 0. && soft <= 600.,
            &format!("{path}.softness"),
            "softness must be greater than 0 and at most 600 px",
        )?;
    }
    if let Some(ridges) = brush.ridges {
        check_number(
            ridges,
            (0.0..=1.0).contains(&ridges),
            &format!("{path}.ridges"),
            "ridges must be from 0 to 1",
        )?;
    }
    Ok(())
}

pub(crate) struct Resolved<'a> {
    pub ground: [f32; 3],
    pub passes: Vec<ExpandedPass>,
    pub item_ends: Vec<Vec<usize>>,
    pub construction: Construction<'a>,
}

impl Program {
    pub fn validate(&self) -> Result<(), Error> {
        self.resolve().map(drop)
    }

    pub fn expand(&self) -> Result<Vec<ExpandedPass>, Error> {
        Ok(self.resolve()?.1)
    }

    /// The canvas ground and the expanded passes (the program's rest pose when it is animated).
    pub fn resolve(&self) -> Result<([f32; 3], Vec<ExpandedPass>), Error> {
        if let Some(animation) = &self.animation {
            return Ok((animation.ground, animation.rest.clone()));
        }
        self.resolve_items().map(|r| (r.ground, r.passes))
    }

    /// As `resolve`, with each pass's item ends: the number of strokes laid by its items so far, item by item.
    pub(crate) fn resolve_items(&self) -> Result<Resolved<'_>, Error> {
        if self.format != FORMAT {
            return Err(Error::at("format", format!("expected {FORMAT:?}")));
        }
        for (key, side) in [
            ("canvas.width", self.canvas.width),
            ("canvas.height", self.canvas.height),
        ] {
            if !(16..=2048).contains(&side) {
                return Err(Error::at(key, "expected 16 to 2048 pixels"));
            }
        }
        for (key, value) in [
            ("canvas.body", self.canvas.body),
            ("canvas.weave", self.canvas.weave),
            ("canvas.varnish", self.canvas.varnish),
        ] {
            check_number(value, true, key, "expected a finite number")?;
        }
        let construction = Construction::new(self)?;
        let mut names = Names {
            colors: Palette::new(&construction.palette),
            brushes: &self.brushes,
            regions: &construction.regions,
        };
        names.colors.validate()?;
        let ground = names.colors.color(&self.canvas.ground, "canvas.ground")?;
        for (name, brush) in &self.brushes {
            check_brush(brush, brush.bend, &format!("brushes.{name}"))?;
        }
        for (name, region) in &self.regions {
            region.validate(&format!("regions.{name}"))?;
        }

        let mut passes = Vec::with_capacity(self.passes.len());
        let mut item_ends = Vec::with_capacity(self.passes.len());
        let mut remaining = MAX_STROKES;
        let mut ids = BTreeMap::new();
        for (p, pass) in self.passes.iter().enumerate() {
            let mut strokes = Vec::new();
            let mut ends = Vec::with_capacity(pass.items.len());
            for (i, item) in pass.items.iter().enumerate() {
                let path = format!("passes[{p}].items[{i}].{}", item.binding().0);
                item.check_binding(&path, &mut ids, &construction.canons)?;
                let before = strokes.len();
                match item {
                    Item::Stroke(stroke) => {
                        if remaining == 0 {
                            return Err(stroke_limit(&path));
                        }
                        strokes.push(stroke.resolve(&mut names, &path)?);
                    }
                    Item::Fill(fill) => generate::Layout::Fill(fill).expand(
                        &mut names,
                        &path,
                        remaining,
                        &mut strokes,
                    )?,
                    Item::Scatter(scatter) => generate::Layout::Scatter(scatter).expand(
                        &mut names,
                        &path,
                        remaining,
                        &mut strokes,
                    )?,
                    Item::Stream(stream) => {
                        stream.expand(&mut names, &path, remaining, &mut strokes)?
                    }
                }
                remaining -= strokes.len() - before;
                ends.push(strokes.len());
            }
            passes.push(ExpandedPass {
                name: pass.name.clone(),
                dry: pass.dry,
                strokes,
            });
            item_ends.push(ends);
        }
        Ok(Resolved {
            ground,
            passes,
            item_ends,
            construction,
        })
    }

    pub fn expanded_program(&self) -> Program {
        let (ground, passes) = self
            .resolve()
            .expect("Program is validated on construction");
        self.explicit(ground, passes)
    }

    /// This program with `passes` (resolved from it) as explicit strokes on `ground`: what `expanded_program` gives.
    pub fn explicit(&self, ground: [f32; 3], passes: Vec<ExpandedPass>) -> Program {
        Program {
            format: self.format.clone(),
            title: self.title.clone(),
            notes: self.notes.clone(),
            canvas: schema::Canvas {
                ground: hex(ground),
                ..self.canvas.clone()
            },
            palette: BTreeMap::new(),
            brushes: BTreeMap::new(),
            regions: BTreeMap::new(),
            figures: BTreeMap::new(),
            timeline: None,
            animation: None,
            passes: passes
                .into_iter()
                .map(|p| Pass {
                    name: p.name,
                    dry: p.dry,
                    items: p.strokes.into_iter().map(Item::from).collect(),
                })
                .collect(),
        }
    }
}

pub(crate) fn stroke_limit(path: &str) -> Error {
    Error::at(path, "program exceeds 200000 brushstrokes")
}

impl Item {
    fn check_binding<'a>(
        &'a self,
        path: &str,
        ids: &mut BTreeMap<&'a str, String>,
        canons: &BTreeMap<String, Canon>,
    ) -> Result<(), Error> {
        let (_, id, on) = self.binding();
        if let Some(id) = id {
            let field = format!("{path}.id");
            if id.is_empty() {
                return Err(Error::at(&field, "expected a nonempty item id"));
            }
            if let Some(first) = ids.insert(id, field.clone()) {
                return Err(Error::at(
                    &field,
                    format!("duplicate id {id:?}, first used at {first}"),
                ));
            }
        }
        if let Some(on) = on {
            let known = on.split_once('.').is_some_and(|(figure, name)| {
                canons
                    .get(figure)
                    .is_some_and(|canon| canon.solids.iter().any(|solid| solid.name == name))
            });
            if !known {
                return Err(Error::at(
                    &format!("{path}.on"),
                    format!("unknown figure solid {on:?}"),
                ));
            }
        }
        Ok(())
    }
}

impl Stroke {
    fn resolve(&self, names: &mut Names<'_>, path: &str) -> Result<Brushstroke, Error> {
        check_points(&self.path, 2, &format!("{path}.path"))?;
        let width = match (&self.width, &self.widths, self.nib) {
            (Some(w), None, None) => {
                check_width(*w, &format!("{path}.width"))?;
                StrokeWidth::Even(*w)
            }
            (None, Some(ws), None) => {
                if ws.len() != self.path.len() {
                    return Err(Error::at(
                        &format!("{path}.widths"),
                        "expected one width per path point",
                    ));
                }
                for (i, &w) in ws.iter().enumerate() {
                    check_width(w, &format!("{path}.widths[{i}]"))?;
                }
                StrokeWidth::Points(ws.clone())
            }
            (None, None, Some(nib)) => {
                check_width(nib.width, &format!("{path}.nib.width"))?;
                check_number(
                    nib.angle,
                    true,
                    &format!("{path}.nib.angle"),
                    "angle must be finite",
                )?;
                check_number(
                    nib.edge,
                    (0.0..=1.0).contains(&nib.edge),
                    &format!("{path}.nib.edge"),
                    "edge must be 0 to 1",
                )?;
                StrokeWidth::Nib(nib)
            }
            _ => {
                return Err(Error::at(
                    &format!("{path}.width"),
                    "supply exactly one of width, widths and nib",
                ));
            }
        };
        let color = names.colors.color(&self.color, &format!("{path}.color"))?;
        let alt = self
            .alt
            .as_ref()
            .map(|c| names.colors.color(c, &format!("{path}.alt")))
            .transpose()?
            .unwrap_or(color);
        let carry = self
            .carry
            .as_ref()
            .map(|c| names.colors.color(c, &format!("{path}.carry")))
            .transpose()?;
        let clip = self
            .clip
            .as_ref()
            .map(|r| names.region(r, &format!("{path}.clip")))
            .transpose()?;
        let brush = names.brush(self.brush.as_deref(), &self.fields, self.fields.bend, path)?;
        Ok(Brushstroke {
            seed: self.seed,
            path: self.path.clone(),
            width,
            color,
            alt,
            carry,
            brush,
            clip,
        })
    }
}

impl From<Brushstroke> for Item {
    fn from(s: Brushstroke) -> Self {
        let (width, widths, nib) = match s.width {
            StrokeWidth::Even(w) => (Some(w), None, None),
            StrokeWidth::Points(ws) => (None, Some(ws), None),
            StrokeWidth::Nib(n) => (None, None, Some(n)),
        };
        let b = s.brush;
        let tool = match b.tool {
            Tool::Flat => "flat",
            Tool::Filbert => "filbert",
            Tool::Round => "round",
            Tool::Knife => "knife",
        };
        Item::Stroke(Stroke {
            id: None,
            on: None,
            seed: s.seed,
            path: s.path,
            width,
            widths,
            nib,
            color: hex(s.color),
            alt: Some(hex(s.alt)),
            carry: s.carry.map(hex),
            clip: s.clip.map(Named::Inline),
            brush: None,
            fields: schema::Brush {
                tool: Some(tool.into()),
                load: Some(b.load),
                opacity: Some(b.opacity),
                pickup: Some(b.pickup),
                wet: Some(b.wet),
                tooth: Some(b.tooth),
                alt_share: Some(b.alt_share),
                softness: b.softness,
                ridges: b.ridges,
                end: b.end,
                bend: Some(b.bend),
            },
        })
    }
}

impl TryFrom<Item> for Brushstroke {
    type Error = Error;
    fn try_from(item: Item) -> Result<Self, Error> {
        let Item::Stroke(s) = &item else {
            return Err(Error::at("stroke", "expected an explicit stroke item"));
        };
        item.check_binding("stroke", &mut BTreeMap::new(), &BTreeMap::new())?;
        let palette = BTreeMap::new();
        s.resolve(
            &mut Names {
                colors: Palette::new(&palette),
                brushes: &BTreeMap::new(),
                regions: &BTreeMap::new(),
            },
            "stroke",
        )
    }
}
