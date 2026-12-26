//! How large each picture is shown, by following every drawing instruction that can place one.
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::content::UntypedIter;
use hayro::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name, Object, ObjectIdentifier as Id, Rect as Sides, Stream,
};
use hayro::hayro_syntax::page::Resources;
use hayro::kurbo::{Affine, Rect};
use std::collections::{HashMap, HashSet};

/// The most bytes of drawing instructions a file may add up to, counted as often as they are drawn: a few forms that
/// each draw the next one ten times would otherwise take for ever.
pub(super) const MOST_DRAWN: u64 = 2 << 30;
/// Forms within forms. hayro follows as many.
const DEEPEST: usize = 50;

/// What is known about the places a picture is shown.
#[derive(Default)]
pub(super) struct Placed {
    /// The longest each side of a picture is drawn anywhere, in points.
    sizes: HashMap<Id, (f64, f64)>,
    /// How many lists of things to draw, all of them followed, name each picture.
    named: HashMap<Id, usize>,
    /// Bytes of drawing instructions, each counted as often as it is drawn.
    pub drawn: u64,
    /// Something couldn't be followed, so no size is sure.
    lost: bool,
    /// The lists in resources that were gone through.
    lists: HashSet<usize>,
    /// The fonts made of drawings that were looked into.
    fonts: HashSet<Id>,
    /// Bytes of drawing instructions read here.
    read: u64,
    /// What it takes to draw each form followed, with its scale and the resources it falls back on.
    done: HashMap<(Id, [u64; 4], usize), u64>,
}

impl Placed {
    pub fn read(pdf: &Pdf) -> Self {
        let mut all = Placed::default();
        for page in pdf.pages().iter() {
            let unit: f64 = page.raw().get::<f32>("UserUnit").unwrap_or(1.0).into();
            let base = Affine::scale(unit);
            match page.page_stream() {
                Some(content) => {
                    let drawn = all.follow(content, page.resources(), base, base, 0);
                    all.drawn = all.drawn.saturating_add(drawn);
                }
                None => all.lost |= page.raw().contains_key("Contents"),
            }
            let notes = page.raw().get::<Array<'_>>("Annots").unwrap_or_default();
            for note in notes.iter::<Object<'_>>().filter_map(Object::into_dict) {
                all.note(&note, page.resources(), base);
            }
        }
        all
    }

    /// The longest sides of picture `id` in points, if every place that names it (`refs` of them) was followed.
    pub fn size(&self, id: Id, refs: usize) -> Option<(f64, f64)> {
        let sure = !self.lost && self.named.get(&id) == Some(&refs);
        self.sizes.get(&id).copied().filter(|_| sure)
    }

    /// Every look a note or form field can take on.
    fn note(&mut self, note: &Dict<'_>, resources: &Resources<'_>, base: Affine) {
        let Some(looks) = note.get::<Dict<'_>>("AP") else {
            return;
        };
        let place = note.get::<Sides>("Rect");
        let forms = looks
            .entries()
            .flat_map(|(key, _)| match looks.get::<Object<'_>>(&key) {
                Some(Object::Stream(form)) => vec![form],
                Some(Object::Dict(states)) => states
                    .keys()
                    .filter_map(|state| states.get::<Stream<'_>>(&state))
                    .collect(),
                _ => Vec::new(),
            });
        for form in forms {
            // The form's box, turned by its matrix, is stretched over the note's place.
            let sides = form.dict().get::<Sides>("BBox");
            let (Some(place), Some(b)) = (place, sides) else {
                self.lost = true;
                return;
            };
            let turned = matrix(form.dict()).transform_rect_bbox(Rect::new(b.x0, b.y0, b.x1, b.y1));
            let (x, y) = (
                place.width().abs() / turned.width(),
                place.height().abs() / turned.height(),
            );
            if !(x.is_finite() && y.is_finite()) {
                continue; // An empty box shows nothing.
            }
            let at = base * Affine::scale_non_uniform(x, y);
            let drawn = self.form(&form, resources, at, base, 0);
            self.drawn = self.drawn.saturating_add(drawn);
        }
    }

    /// Follow a form, and say how much there is to draw in it.
    fn form(
        &mut self,
        form: &Stream<'_>,
        parent: &Resources<'_>,
        at: Affine,
        page: Affine,
        depth: usize,
    ) -> u64 {
        let own = form.dict().get::<Dict<'_>>("Resources").map(Resources::new);
        let resources = own.as_ref().unwrap_or(parent);
        let at = at * matrix(form.dict());
        let [a, b, c, d, ..] = at.as_coeffs().map(f64::to_bits);
        let falls_back = match own {
            Some(_) => 0,
            None => parent.x_objects.data().as_ptr().addr(),
        };
        // Where a form is doesn't matter here, only its scale.
        let key = (form.obj_id(), [a, b, c, d], falls_back);
        if let Some(&drawn) = self.done.get(&key) {
            return drawn;
        }
        // A form that draws itself finds this.
        self.done.insert(key, 0);
        let drawn = match form.decoded_data() {
            Ok(content) if depth < DEEPEST => self.follow(&content, resources, at, page, depth + 1),
            _ => {
                self.lost = true;
                0
            }
        };
        self.done.insert(key, drawn);
        drawn
    }

    fn follow(
        &mut self,
        content: &[u8],
        resources: &Resources<'_>,
        start: Affine,
        page: Affine,
        depth: usize,
    ) -> u64 {
        let mut drawn = content.len() as u64;
        self.read = self.read.saturating_add(drawn);
        if self.read > MOST_DRAWN {
            self.lost = true;
            return u64::MAX;
        }
        // Each list is counted once, however many pages share it.
        if self.first(&resources.x_objects) {
            for (_, value) in resources.x_objects.entries() {
                if let MaybeRef::Ref(r) = value {
                    *self.named.entry(r.into()).or_default() += 1;
                }
            }
        }
        if self.first(&resources.fonts) | self.first(&resources.ext_g_states) {
            self.fonts(resources);
        }
        // A pattern starts from where its page or form does; readers differ on which.
        for (name, _) in resources.patterns.entries() {
            if let Some(tile) = resources.patterns.get::<Stream<'_>>(&name) {
                let one = self.form(&tile, resources, start, page, depth);
                self.form(&tile, resources, page, page, depth);
                drawn = drawn.saturating_add(one);
            }
        }
        let mut at = start;
        let mut saved = Vec::new();
        let mut steps = UntypedIter::new(content);
        while let Some(step) = steps.next() {
            let mut operands = step.operands();
            let mut within = 0;
            match &**step.operator {
                b"q" => saved.push(at),
                b"Q" => at = saved.pop().unwrap_or(at),
                b"cm" => {
                    let sides: Vec<f64> = operands
                        .filter_map(|o| o.clone().into_number())
                        .map(|n| n.as_f64())
                        .collect();
                    if let Ok(sides) = sides.try_into() {
                        at *= Affine::new(sides);
                    }
                }
                b"Do" => {
                    let name = operands.next().and_then(|o| o.clone().into_name());
                    let Some(shown) = name.and_then(|n| resources.get_x_object(&n)) else {
                        continue;
                    };
                    let kind = shown.dict().get::<Name<'_>>("Subtype");
                    match kind.as_deref() {
                        Some(b"Image") => self.picture(shown.obj_id(), at),
                        Some(b"Form") => within = self.form(&shown, resources, at, page, depth),
                        _ => {}
                    }
                }
                b"gs" => {
                    // A soft mask is a form drawn from here.
                    let name = operands.next().and_then(|o| o.clone().into_name());
                    let mask = name
                        .and_then(|n| resources.get_ext_g_state(&n))
                        .and_then(|g| g.get::<Dict<'_>>("SMask"))
                        .and_then(|m| m.get::<Stream<'_>>("G"));
                    if let Some(mask) = mask {
                        within = self.form(&mask, resources, at, page, depth);
                    }
                }
                _ => {}
            }
            drawn = drawn.saturating_add(within);
        }
        drawn
    }

    /// Whether a list wasn't gone through before.
    fn first(&mut self, list: &Dict<'_>) -> bool {
        self.lists.insert(list.data().as_ptr().addr())
    }

    /// Where a glyph is drawn isn't followed, so one that draws something by its name leaves every size unsure: without
    /// resources of its own, the name is one of the page's.
    fn fonts(&mut self, resources: &Resources<'_>) {
        let (fonts, states) = (&resources.fonts, &resources.ext_g_states);
        let listed = fonts
            .entries()
            .filter_map(|(name, _)| fonts.get::<Dict<'_>>(&name));
        let set = states.entries().filter_map(|(name, _)| {
            let font = states.get::<Dict<'_>>(&name)?.get::<Array<'_>>("Font")?;
            font.flex_iter().next::<Dict<'_>>()
        });
        for font in listed.chain(set) {
            let drawn = font.get::<Name<'_>>("Subtype").as_deref() == Some(b"Type3");
            if !drawn || font.obj_id().is_some_and(|id| !self.fonts.insert(id)) {
                continue;
            }
            let glyphs = font.get::<Dict<'_>>("CharProcs").unwrap_or_default();
            for (name, _) in glyphs.entries() {
                let Some(glyph) = glyphs.get::<Stream<'_>>(&name) else {
                    continue;
                };
                let content = glyph.decoded_data();
                let length = content.as_ref().map_or(0, |c| c.len());
                self.read = self.read.saturating_add(length as u64);
                self.lost |= self.read > MOST_DRAWN || content.map_or(true, |c| names(&c));
                if self.lost {
                    return;
                }
            }
        }
    }

    fn picture(&mut self, id: Id, at: Affine) {
        let [a, b, c, d, ..] = at.as_coeffs();
        // A picture fills the unit square. On a slant this is more than it needs, never less.
        let (w, h) = (a.hypot(b), c.hypot(d));
        let size = self.sizes.entry(id).or_default();
        if w.is_finite() && h.is_finite() {
            *size = (size.0.max(w), size.1.max(h));
        } else {
            self.lost = true;
        }
    }
}

/// Whether drawing instructions use anything they have to name that can show a picture.
fn names(content: &[u8]) -> bool {
    let mut steps = UntypedIter::new(content);
    while let Some(step) = steps.next() {
        match &**step.operator {
            b"Do" | b"gs" | b"Tf" => return true,
            // A pattern, where a colour would be numbers.
            b"scn" | b"SCN" if step.operands().any(|o| matches!(o, Object::Name(_))) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn matrix(form: &Dict<'_>) -> Affine {
    let sides: Vec<f32> = form
        .get::<Array<'_>>("Matrix")
        .map(|m| m.iter::<f32>().collect())
        .unwrap_or_default();
    match <[f32; 6]>::try_from(sides) {
        Ok(m) => Affine::new(m.map(f64::from)),
        Err(_) => Affine::IDENTITY,
    }
}
