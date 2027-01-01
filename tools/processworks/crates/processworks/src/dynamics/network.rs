//! A plant ready to run: names resolved to places, and the rates of change of everything in it.

use super::contents::{self, Known};
use super::plant::{
    Characteristic, Drainage, Draw, Fluid, Fractions, Hold, Lift, Plant, Pump, Relief, Rule, Vessel,
};
use super::stiff::{OFF, System};
use crate::choke::{self, Boiling};
use crate::flash::{self, Equilibrium, Kind};
use crate::quantity::{Conductance, MolarFlow, Power, Pressure, Temperature};
use crate::units::find;
use crate::{Compound, Error, Model, R, Result};
use serde::Deserialize;
use serde_json::Value;
use std::f64::consts::PI;

/// Standard gravity, m/s².
const GRAVITY: f64 = 9.80665;
/// How much of a vessel the mouth of an outlet covers.
const MOUTH: f64 = 0.01;
/// The volumes, over the critical one, up to which a fluid is all liquid and from which it is all gas. Boiling liquids
/// and their vapours are outside of these but for the last hundredths below the critical temperature.
const DENSE: [f64; 2] = [0.7, 1.6];
/// The pressure drop (Pa) below which the flow in a valve turns laminar, so that it is in proportion to the drop.
const LAMINAR: f64 = 10.0;
/// How far an equal-percentage valve can be turned down.
const RANGE: f64 = 50.0;
/// How high above the ground a fire of a pool heats a vessel, m (25 ft).
const FLAMES: f64 = 7.62;
/// How close to its largest head a pump begins to deliver, relative, so that it does so smoothly.
const SHUT: f64 = 1e-3;
/// How much a liquid may change before how it boils is worked out again, relative.
const SAME: f64 = 1e-10;

pub(super) struct Network<'a> {
    pub model: &'a dyn Model,
    /// Compounds.
    n: usize,
    /// The vessels first, then the boundaries.
    nodes: Vec<Node>,
    vessels: usize,
    links: Vec<Link>,
    heats: Vec<Heat>,
    reactions: Vec<Kinetics>,
    /// In the order they work: one that moves another's setpoint comes before it.
    loops: Vec<Loop>,
    pub settings: Vec<Setting>,
    /// The settings' values now.
    now: Vec<f64>,
    pub triggers: Vec<Trigger>,
    size: usize,
    held: usize,
}

/// Something that can be changed from outside.
pub(super) struct Setting {
    pub name: String,
    unit: Unit,
    /// Its place in `now`.
    at: usize,
    len: usize,
    /// It goes from one value to the other between these times.
    from: Vec<f64>,
    to: Vec<f64>,
    between: [f64; 2],
    /// Whether a controller moves it.
    moved: bool,
}

/// What a setting or a measured value is a number of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Temperature,
    Pressure,
    /// Either way through a valve.
    Flow,
    /// What a pump delivers.
    Delivery,
    Duty,
    Conductance,
    Opening,
    Fractions,
    /// Not negative, and 1 is the usual.
    Share,
    Number,
}

struct Node {
    name: String,
    place: Place,
    /// What `state` was worked out from.
    key: Vec<f64>,
    state: Option<Equilibrium>,
    all: Part,
    gas: Part,
    liquid: Part,
    /// The share of the volume that is liquid by name, that share for a reader, and the share that is taken at all.
    liquid_share: f64,
    level: f64,
    fill: f64,
    /// How its liquid boils, for liquid that flows out, and the liquid it was worked out for: temperature, volume and
    /// mole fractions.
    boiling: Option<Boiling>,
    boiled: Vec<f64>,
}

enum Place {
    Vessel {
        volume: f64,
        height: f64,
        hold: Hold,
        /// The pressure it is held at.
        p: f64,
        /// The setting of the temperature it is held at.
        t: usize,
        /// Where its moles are among the variables, and where its energy is among the rates.
        first: usize,
        energy: usize,
    },
    Boundary {
        t: usize,
        p: usize,
        z: usize,
    },
}

/// The liquid, the gas or all of what is in a place.
#[derive(Default)]
struct Part {
    /// mol
    amount: f64,
    x: Vec<f64>,
    /// m³/mol, J/mol, J/(mol K), kg/mol
    v: f64,
    h: f64,
    s: f64,
    mass: f64,
    /// How much it flows like a liquid, 0 to 1. The name of a dense fluid changes from one bar to the next above the
    /// critical point, where nothing else does; this goes by the density instead.
    wet: f64,
}

struct Link {
    name: String,
    from: usize,
    to: usize,
    draw: Draw,
    kind: LinkKind,
    /// mol/s, negative backwards, kg/s and W.
    flow: f64,
    mass: f64,
    work: f64,
}

enum LinkKind {
    Valve {
        /// `ṁ = c √(ρ Δp)`, m².
        c: f64,
        opening: usize,
        characteristic: Characteristic,
        xt: f64,
        fl: f64,
        backflow: Option<Draw>,
    },
    Relief {
        /// m²
        area: f64,
        /// For gas and for liquid.
        discharge: [f64; 2],
        opening: usize,
        /// The pressures at which a spring begins to lift it and has lifted it all the way.
        spring: Option<[f64; 2]>,
    },
    Pump {
        delivers: Delivers,
        efficiency: Option<f64>,
    },
}

/// Settings and constants that say how much a pump moves.
#[derive(Clone, Copy)]
enum Delivers {
    Flow(usize),
    /// At this speed, up to this head (J/kg) and this much (m³/s).
    Curve {
        speed: usize,
        head: f64,
        most: f64,
    },
}

struct Heat {
    name: String,
    vessel: usize,
    /// A duty, or a conductance and a temperature.
    kind: HeatKind,
    duty: f64,
}

enum HeatKind {
    Duty(usize),
    Exchange {
        ua: usize,
        t: usize,
    },
    Fire {
        factor: usize,
        /// W for one square metre.
        heat: f64,
        /// Wetted by the liquid when full, m².
        area: Wetted,
    },
}

enum Wetted {
    InAll(f64),
    /// The base and height of an upright cylinder.
    Cylinder(f64, f64),
}

impl Wetted {
    /// m² at this level; none when the liquid is gone.
    fn at(&self, level: f64) -> f64 {
        match *self {
            Wetted::InAll(area) => area * level,
            Wetted::Cylinder(base, height) => {
                base + (4.0 * PI * base).sqrt() * (height * level).min(FLAMES)
            }
        }
    }
}

struct Kinetics {
    name: String,
    vessel: usize,
    phase: Fluid,
    made: Vec<f64>,
    orders: Vec<f64>,
    k: f64,
    e: f64,
    /// J per mole of reaction.
    heat: f64,
    /// mol/s
    rate: f64,
}

struct Loop {
    name: String,
    measure: Measure,
    /// Places in `now`.
    set: usize,
    setpoint: usize,
    gain: f64,
    integral: Option<f64>,
    derivative: f64,
    filter: Option<f64>,
    min: f64,
    max: f64,
    /// The output it starts from.
    start: f64,
    /// Where its integral and its filtered measurement are among the variables.
    first: usize,
    measured: f64,
    output: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Measure {
    T(usize),
    P(usize),
    Level(usize),
    Moles(usize),
    X(usize, usize),
    Y(usize, usize),
    Z(usize, usize),
    Flow(usize),
    Output(usize),
}

/// A rule, resolved.
pub(super) struct Trigger {
    rule: Rule,
    measure: Measure,
    limit: f64,
    /// 1 to act above the limit, −1 below it.
    sign: f64,
    /// From when on it waits to act, s; infinite while it has acted and its value was not back since.
    ready: f64,
}

/// Goes smoothly from 0 to 1 as `u` does.
fn ease(u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

fn not_negative(what: &str, x: f64) -> Result<f64> {
    if x.is_finite() && x >= 0.0 {
        Ok(x)
    } else {
        Err(Error::input(format!("{what} can't be {x}")))
    }
}

fn positive(what: &str, x: f64) -> Result<f64> {
    if x.is_finite() && x > 0.0 {
        Ok(x)
    } else {
        Err(Error::input(format!("{what} can't be {x}")))
    }
}

fn fractions(model: &dyn Model, z: &Fractions) -> Result<Vec<f64>> {
    let mut out = vec![0.0; model.compounds().len()];
    for (name, x) in z {
        let x = not_negative("a mole fraction", *x)?;
        let cuts = crate::oil::meant(model.compounds(), name, false);
        if cuts.is_empty() {
            out[find(model, name)?] += x;
        }
        cuts.iter().for_each(|(i, part)| out[*i] += x * part);
    }
    let sum: f64 = out.iter().sum();
    positive("the sum of the mole fractions", sum)?;
    out.iter_mut().for_each(|x| *x /= sum);
    Ok(out)
}

impl Unit {
    fn read(self, model: &dyn Model, value: &Value) -> Result<Vec<f64>> {
        fn as_quantity<T: for<'de> Deserialize<'de>>(value: &Value) -> Result<T> {
            T::deserialize(value).map_err(|e| Error::unread(&e))
        }
        let x = match self {
            Unit::Temperature => positive("a temperature", as_quantity::<Temperature>(value)?.0)?,
            Unit::Pressure => positive("a pressure", as_quantity::<Pressure>(value)?.0)?,
            Unit::Flow => as_quantity::<MolarFlow>(value)?.0,
            Unit::Delivery => not_negative("a flow", as_quantity::<MolarFlow>(value)?.0)?,
            Unit::Duty => as_quantity::<Power>(value)?.0,
            Unit::Conductance => {
                not_negative("a conductance", as_quantity::<Conductance>(value)?.0)?
            }
            Unit::Opening => {
                let x = as_quantity::<f64>(value)?;
                if !(0.0..=1.0).contains(&x) {
                    return Err(Error::input(format!("an opening is 0 to 1, not {x}")));
                }
                x
            }
            Unit::Fractions => return fractions(model, &as_quantity::<Fractions>(value)?),
            Unit::Share => not_negative("a factor or a speed", as_quantity::<f64>(value)?)?,
            Unit::Number => as_quantity::<f64>(value)?,
        };
        if !x.is_finite() {
            return Err(Error::input(format!("{x} is not a number")));
        }
        Ok(vec![x])
    }
}

impl Part {
    fn clear(&mut self, n: usize) {
        (self.amount, self.v, self.h) = (0.0, 0.0, 0.0);
        (self.s, self.mass, self.wet) = (0.0, 0.0, 0.0);
        self.x.clear();
        self.x.resize(n, 0.0);
    }

    fn add(&mut self, amount: f64, phase: &flash::PhaseAt) {
        self.amount += amount;
        self.v += amount * phase.v;
        self.h += amount * phase.h;
        self.s += amount * phase.s;
        self.x
            .iter_mut()
            .zip(&phase.x)
            .for_each(|(a, x)| *a += amount * x);
    }

    fn finish(&mut self, model: &dyn Model) {
        if self.amount > 0.0 {
            let amount = self.amount;
            self.v /= amount;
            self.h /= amount;
            self.s /= amount;
            self.x.iter_mut().for_each(|x| *x /= amount);
            let compounds = model.compounds();
            self.mass = crate::models::molar_mass(compounds, &self.x);
            let critical = |c: &Compound| {
                if c.vc > 0.0 {
                    c.vc
                } else {
                    0.27 * R * c.tc / c.pc
                }
            };
            let critical: f64 = compounds
                .iter()
                .zip(&self.x)
                .map(|(c, x)| x * critical(c))
                .sum();
            self.wet = ease((DENSE[1] - self.v / critical) / (DENSE[1] - DENSE[0]));
        }
    }

    fn volume(&self) -> f64 {
        self.amount * self.v
    }
}

/// What an outlet takes.
struct Taken<'a> {
    part: &'a Part,
    /// Through how much of its mouth.
    share: f64,
    /// How much of it flows like a liquid, by volume, and like a gas, by mass.
    liquid: f64,
    dry: f64,
    boiling: Option<&'a Boiling>,
}

impl Node {
    fn new(name: String, place: Place) -> Self {
        Node {
            name,
            place,
            key: Vec::new(),
            state: None,
            all: Part::default(),
            gas: Part::default(),
            liquid: Part::default(),
            liquid_share: 0.0,
            level: 0.0,
            fill: 1.0,
            boiling: None,
            boiled: Vec::new(),
        }
    }

    fn e(&self) -> &Equilibrium {
        self.state
            .as_ref()
            .expect("every place is worked out before it is used")
    }

    /// Bring the state up to date for `amount` moles in all.
    fn update(&mut self, model: &dyn Model, state: Equilibrium, amount: f64) {
        let n = state.z.len();
        for part in [&mut self.all, &mut self.gas, &mut self.liquid] {
            part.clear(n);
        }
        for phase in &state.phases {
            let part = match phase.kind {
                Kind::Vapor => &mut self.gas,
                Kind::Liquid | Kind::Solid => &mut self.liquid,
            };
            part.add(amount * phase.fraction, phase);
            self.all.add(amount * phase.fraction, phase);
        }
        for part in [&mut self.all, &mut self.gas, &mut self.liquid] {
            part.finish(model);
        }
        if let Place::Vessel { volume, .. } = self.place {
            self.liquid_share = self.liquid.volume() / volume;
            self.fill = self.all.volume() / volume;
            self.level = if self.liquid.amount > 0.0 && self.gas.amount > 0.0 {
                self.liquid_share
            } else {
                self.fill * self.all.wet
            };
        }
        self.state = Some(state);
    }

    /// Find out how its liquid boils, unless that is known for next to the same liquid. (The small shifts by which
    /// derivatives are worked out don't count, which saves most of the work.)
    fn boil(&mut self, model: &dyn Model) -> Result<()> {
        if self.liquid.amount <= 0.0 {
            return Ok(());
        }
        let (t, v, x) = (self.e().t, self.liquid.v, &self.liquid.x);
        let now = [t, v].into_iter().chain(x.iter().copied());
        let same = |(a, b): (f64, &f64)| (a - b).abs() <= SAME * a.abs().max(1e-3);
        if self.boiled.len() == 2 + x.len() && now.clone().zip(&self.boiled).all(same) {
            return Ok(());
        }
        let boiled = now.collect();
        self.boiling = Boiling::of(model, t, x, v, self.boiling.as_ref())?;
        self.boiled = boiled;
        Ok(())
    }

    fn takes(&self, draw: Draw) -> [Taken<'_>; 2] {
        let one = |part, share, liquid, dry, boiling| Taken {
            part,
            share,
            liquid,
            dry,
            boiling,
        };
        let boiling = self.boiling.as_ref().filter(|_| self.liquid.amount > 0.0);
        let wet = |share: f64| {
            let rest = if self.gas.amount > 0.0 {
                1.0 - share
            } else {
                0.0
            };
            let (l, g) = (self.liquid.wet, self.gas.wet);
            [
                one(&self.liquid, share, l, 1.0 - l, boiling),
                one(&self.gas, rest, g, 1.0 - g, None),
            ]
        };
        match draw {
            Draw::Mixed => {
                let wet = |part: &Part| part.volume() * part.wet;
                let liquid = (wet(&self.liquid) + wet(&self.gas)) / self.all.volume();
                let dry = |part: &Part| part.amount * part.mass * (1.0 - part.wet);
                let dry = (dry(&self.liquid) + dry(&self.gas)) / (self.all.amount * self.all.mass);
                [
                    one(&self.all, ease(self.fill / MOUTH), liquid, dry, boiling),
                    one(&self.all, 0.0, 0.0, 1.0, None),
                ]
            }
            Draw::Liquid => wet(ease(self.liquid_share / MOUTH)),
            Draw::Vapor => wet(if self.liquid.amount > 0.0 {
                1.0 - ease((1.0 - self.liquid_share) / MOUTH)
            } else {
                0.0
            }),
        }
    }

    /// What the weight of the contents adds to the pressure at an outlet, Pa.
    fn head(&self, draw: Draw) -> f64 {
        match self.place {
            Place::Vessel { height, volume, .. } if draw == Draw::Liquid => {
                GRAVITY * height * self.all.mass * self.all.amount / volume
            }
            _ => 0.0,
        }
    }
}

/// How far a spring lets a relief valve open at the pressure `p`.
fn lifted(spring: Option<[f64; 2]>, p: f64) -> f64 {
    spring.map_or(1.0, |[from, to]| ((p - from) / (to - from)).clamp(0.0, 1.0))
}

/// What the size and kind of an opening are.
#[derive(Clone, Copy)]
enum Opening {
    /// `c`, `x_t` and `F_L`.
    Valve(f64, f64, f64),
    /// The area, and the discharge coefficients for gas and for liquid.
    Relief(f64, [f64; 2]),
}

/// kg/s of `taken` through an opening from the pressure `p`, with the pressure drop `drop`.
fn through(
    model: &dyn Model,
    t: f64,
    taken: &Taken,
    opening: Opening,
    p: f64,
    drop: f64,
) -> Result<f64> {
    if taken.share <= 0.0 || drop <= 0.0 {
        return Ok(0.0);
    }
    let part = taken.part;
    let void = 1.0 - taken.liquid;
    let inlet = choke::Inlet {
        p,
        void,
        dry: taken.dry,
        kappa: if void > 0.0 {
            choke::kappa(model, t, p, &part.x)?
        } else {
            1.4
        },
        boiling: taken.boiling,
    };
    // In proportion to the drop when that is small, instead of to its root.
    let calm = (1.0 + (LAMINAR / drop).powi(2)).powf(-0.25);
    let driven = match opening {
        Opening::Valve(c, xt, fl) => c * inlet.valve(drop, xt, fl),
        Opening::Relief(area, by) => area * p.sqrt() * inlet.relief(drop / p, by),
    };
    Ok(taken.share * (part.mass / part.v).sqrt() * driven * calm)
}

impl<'a> Network<'a> {
    /// Resolve every name in `plant`; also gives the variables at the start.
    pub fn new(model: &'a dyn Model, plant: &Plant) -> Result<(Self, Vec<f64>)> {
        let n = model.compounds().len();
        let mut net = Network {
            model,
            n,
            nodes: Vec::new(),
            vessels: plant.vessels.len(),
            links: Vec::new(),
            heats: Vec::new(),
            reactions: Vec::new(),
            loops: Vec::new(),
            settings: Vec::new(),
            now: Vec::new(),
            triggers: Vec::new(),
            size: 0,
            held: 0,
        };
        if plant.vessels.is_empty() {
            return Err(Error::input("a plant needs at least one vessel"));
        }
        net.names(plant)?;
        let mut y = Vec::new();
        for v in &plant.vessels {
            net.vessel(v, &mut y).map_err(|e| e.in_unit(&v.name))?;
        }
        for b in &plant.boundaries {
            let place = Place::Boundary {
                t: net.setting(&b.name, "t", Unit::Temperature, vec![b.t.0])?,
                p: net.setting(&b.name, "p", Unit::Pressure, vec![b.p.0])?,
                z: net.setting(&b.name, "z", Unit::Fractions, fractions(model, &b.z)?)?,
            };
            net.nodes.push(Node::new(b.name.clone(), place));
        }
        net.links(plant)?;
        net.heats(plant)?;
        for r in &plant.reactions {
            let kinetics = net.reaction(r).map_err(|e| e.in_unit(&r.name))?;
            net.reactions.push(kinetics);
        }
        net.loops(plant)?;
        net.size = y.len();
        net.start_loops(&mut y)?;
        // Relief devices act before the rules of the plant, which may stop the simulation.
        let own: Vec<Rule> = plant.reliefs.iter().flat_map(Relief::rules).collect();
        for (i, rule) in own.iter().chain(&plant.rules).enumerate() {
            let mut trigger = net.trigger(rule).map_err(|e| e.in_unit(&rule.name))?;
            // A relief valve is closed to begin with.
            if i < own.len() && rule.below.is_some() {
                trigger.ready = f64::INFINITY;
            }
            net.triggers.push(trigger);
        }
        // The energy of a vessel at a held temperature is not a variable but a total: how much came in.
        let mut held = 0;
        for node in &mut net.nodes[..net.vessels] {
            if let Place::Vessel { hold, energy, .. } = &mut node.place
                && matches!(hold, Hold::Temperature | Hold::Both)
            {
                *energy = net.size + 3 * n + 5 + held;
                held += 1;
            }
        }
        net.held = held;
        Ok((net, y))
    }

    fn names(&self, plant: &Plant) -> Result<()> {
        let mut names: Vec<&String> = Vec::new();
        names.extend(plant.vessels.iter().map(|x| &x.name));
        names.extend(plant.boundaries.iter().map(|x| &x.name));
        names.extend(plant.valves.iter().map(|x| &x.name));
        names.extend(plant.reliefs.iter().map(|x| &x.name));
        names.extend(plant.pumps.iter().map(|x| &x.name));
        names.extend(plant.heaters.iter().map(|x| &x.name));
        names.extend(plant.exchangers.iter().map(|x| &x.name));
        names.extend(plant.fires.iter().map(|x| &x.name));
        names.extend(plant.reactions.iter().map(|x| &x.name));
        names.extend(plant.controllers.iter().map(|x| &x.name));
        names.extend(plant.rules.iter().map(|x| &x.name));
        names.sort();
        for pair in names.windows(2) {
            if pair[0] == pair[1] {
                return Err(Error::input(format!(
                    "two things are called \"{}\"",
                    pair[0]
                )));
            }
        }
        match names.iter().find(|x| x.is_empty() || x.contains('.')) {
            Some(x) => Err(Error::input(format!(
                "\"{x}\" can't be a name: it must have letters and no dot"
            ))),
            None => Ok(()),
        }
    }

    /// A new setting; gives its place in `now`.
    fn setting(&mut self, name: &str, what: &str, unit: Unit, value: Vec<f64>) -> Result<usize> {
        // The same checks as for a value set later.
        if unit != Unit::Fractions {
            unit.read(self.model, &Value::from(value[0]))
                .map_err(|e| e.in_unit(name))?;
        }
        let at = self.now.len();
        self.now.extend(&value);
        self.settings.push(Setting {
            name: format!("{name}.{what}"),
            unit,
            at,
            len: value.len(),
            from: value.clone(),
            to: value,
            between: [f64::NEG_INFINITY; 2],
            moved: false,
        });
        Ok(at)
    }

    fn vessel(&mut self, v: &Vessel, y: &mut Vec<f64>) -> Result<()> {
        let volume = positive("a volume", v.volume.0)?;
        let height = v.height.map_or(Ok(0.0), |h| positive("a height", h.0))?;
        let z = fractions(self.model, &v.z)?;
        let t = positive("a temperature", v.t.0)?;
        let open = matches!(v.hold, Hold::Pressure | Hold::Both);
        let e = match (v.p, v.level) {
            (Some(p), _) => flash::tp(self.model, t, p.0, &z)?,
            (None, Some(_)) => flash::tv(self.model, t, 0.0, &z)?,
            (None, None) => return Err(Error::input("give its pressure, its level or both")),
        };
        let mut node = Node::new(v.name.clone(), Place::Boundary { t: 0, p: 0, z: 0 });
        node.update(self.model, e, 1.0);
        if !open && v.level.is_none_or(|l| l >= 1.0) && contents::rigid(self.model, node.e())? {
            return Err(Error::input(format!(
                "it is full of liquid, which the model {} can't compress: give it a level below 1, or `hold` the \
                 pressure if the tank is open",
                self.model.name()
            )));
        }
        let whole = |part: &Part| part.x.iter().map(|x| x / part.v).collect::<Vec<f64>>();
        let mut amounts = vec![0.0; self.n];
        let mut fill = |part: &Part, share: f64| {
            for (a, x) in amounts.iter_mut().zip(whole(part)) {
                *a += share * volume * x;
            }
            share * volume / part.v * part.h
        };
        let mut energy = match v.level {
            None => fill(&node.all, 1.0),
            Some(level) => {
                if !(0.0..=1.0).contains(&level) {
                    return Err(Error::input(format!("a level is 0 to 1, not {level}")));
                }
                // The phase at a bubble point has no moles, so nothing was added up for it: take it from the phase.
                let mut gas = Part::default();
                if let Some(vapor) = node.e().vapor() {
                    gas.clear(self.n);
                    gas.add(1.0, vapor);
                }
                let mut sum = 0.0;
                if level > 0.0 {
                    if node.liquid.amount == 0.0 {
                        return Err(Error::input("it has a level, but nothing in it is liquid"));
                    }
                    sum += fill(&node.liquid, level);
                }
                if level < 1.0 && !open {
                    if gas.amount == 0.0 {
                        return Err(Error::input(
                            "it has a level, but no vapour to fill the rest; a gas in `z`, a lower pressure, \
                             or `hold` the pressure if the tank is open",
                        ));
                    }
                    sum += fill(&gas, 1.0 - level);
                }
                sum
            }
        };
        let p = node.e().p;
        if !open {
            energy -= p * volume;
        }
        let first = y.len();
        y.extend(amounts);
        let mut held_at = 0;
        if matches!(v.hold, Hold::Temperature | Hold::Both) {
            held_at = self.setting(&v.name, "t", Unit::Temperature, vec![t])?;
        } else {
            y.push(energy);
        }
        // Where it starts from is close to where it is: a guess to begin with.
        let guess = node.state.take();
        node = Node::new(
            v.name.clone(),
            Place::Vessel {
                volume,
                height,
                hold: v.hold,
                p,
                t: held_at,
                first,
                energy: first + self.n,
            },
        );
        node.state = guess.filter(|_| v.level.is_none());
        self.nodes.push(node);
        Ok(())
    }

    fn node(&self, name: &str) -> Result<usize> {
        let mut all = self.nodes.iter();
        all.position(|x| x.name == name)
            .ok_or_else(|| Error::input(format!("there is no vessel or boundary \"{name}\"")))
    }

    fn a_vessel(&self, name: &str) -> Result<usize> {
        self.node(name)
            .ok()
            .filter(|k| *k < self.vessels)
            .ok_or_else(|| Error::input(format!("there is no vessel \"{name}\"")))
    }

    fn links(&mut self, plant: &Plant) -> Result<()> {
        for v in &plant.valves {
            let opening = self.setting(&v.name, "opening", Unit::Opening, vec![v.opening])?;
            let kv = not_negative("a kv", v.kv).map_err(|e| e.in_unit(&v.name))?;
            let kind = LinkKind::Valve {
                // m³/h of water (1000 kg/m³) at 1 bar.
                c: kv / 3600.0 / (1e5f64 / 1000.0).sqrt(),
                opening,
                characteristic: v.characteristic,
                xt: positive("xt", v.xt).map_err(|e| e.in_unit(&v.name))?,
                fl: positive("fl", v.fl).map_err(|e| e.in_unit(&v.name))?,
                backflow: v.backflow,
            };
            self.link(&v.name, &v.from, &v.to, v.draw, kind)?;
        }
        for r in &plant.reliefs {
            let kind = self.relief(r).map_err(|e| e.in_unit(&r.name))?;
            self.link(&r.name, &r.from, &r.to, r.draw, kind)?;
        }
        for p in &plant.pumps {
            let kind = LinkKind::Pump {
                delivers: self.delivers(p).map_err(|e| e.in_unit(&p.name))?,
                efficiency: p.efficiency,
            };
            self.link(&p.name, &p.from, &p.to, p.draw, kind)?;
        }
        Ok(())
    }

    fn relief(&mut self, r: &Relief) -> Result<LinkKind> {
        self.a_vessel(&r.from)?;
        let opens = positive("a set pressure", r.set.0)?;
        let over = positive("an overpressure", r.overpressure)?;
        if !(0.0..1.0).contains(&r.blowdown) {
            return Err(Error::input("its blowdown is a share of the set pressure"));
        }
        let discharge = [r.gas_discharge, r.liquid_discharge];
        for by in discharge {
            if !(by > 0.0 && by <= 1.0) {
                return Err(Error::input(
                    "a discharge coefficient is above 0 and at most 1",
                ));
            }
        }
        let area = match (r.area, r.capacity) {
            (Some(area), None) => positive("an area", area.0)?,
            (None, Some(capacity)) => {
                // Air at 15 °C out of the full pressure into the atmosphere.
                let (t, molar_mass, p) = (288.15, 0.028_965, opens * (1.0 + over));
                let air = choke::Inlet {
                    p,
                    void: 1.0,
                    dry: 1.0,
                    kappa: 1.4,
                    boiling: None,
                };
                let fall = 1.0 - crate::P_REF / p;
                let flux = p * (molar_mass / (R * t)).sqrt() * air.relief(fall, discharge);
                if flux <= 0.0 {
                    return Err(Error::input(
                        "its capacity is for air blown into the atmosphere, which takes a set pressure above that",
                    ));
                }
                positive("a capacity", capacity.0)? / flux
            }
            _ => return Err(Error::input("give it an `area` or a `capacity` for air")),
        };
        // One that pops starts closed: its rule opens it at once where the pressure is too high.
        let spring = (r.lift == Lift::Proportional).then_some([opens, opens * (1.0 + over)]);
        let start = if spring.is_some() { 1.0 } else { 0.0 };
        Ok(LinkKind::Relief {
            area,
            discharge,
            opening: self.setting(&r.name, "opening", Unit::Opening, vec![start])?,
            spring,
        })
    }

    fn delivers(&mut self, p: &Pump) -> Result<Delivers> {
        if p.efficiency.is_some_and(|e| !(e > 0.0 && e <= 1.0)) {
            return Err(Error::input("an efficiency is above 0 and at most 1"));
        }
        match (p.flow, &p.curve) {
            (Some(flow), None) => Ok(Delivers::Flow(self.setting(
                &p.name,
                "flow",
                Unit::Delivery,
                vec![flow.0],
            )?)),
            (None, Some(curve)) => Ok(Delivers::Curve {
                head: GRAVITY * positive("a head", curve.head.0)?,
                most: positive("a flow", curve.flow)? / 3600.0,
                speed: self.setting(&p.name, "speed", Unit::Share, vec![curve.speed])?,
            }),
            _ => Err(Error::input("give it either a `flow` or a `curve`")),
        }
    }

    fn link(&mut self, name: &str, from: &str, to: &str, draw: Draw, kind: LinkKind) -> Result<()> {
        let ends = self.node(from).and_then(|a| Ok((a, self.node(to)?)));
        let (from, to) = ends.map_err(|e| e.in_unit(name))?;
        let back = match kind {
            LinkKind::Valve { backflow, .. } => backflow.unwrap_or_default(),
            LinkKind::Relief { .. } | LinkKind::Pump { .. } => Draw::Mixed,
        };
        let wrong = if from == to || from.min(to) >= self.vessels {
            Some("it must join two places, one of them a vessel")
        } else if [(from, draw), (to, back)]
            .iter()
            .any(|(k, d)| *k >= self.vessels && *d != Draw::Mixed)
        {
            Some("a boundary gives all it has: only a vessel has liquid or vapour to draw")
        } else {
            None
        };
        if let Some(wrong) = wrong {
            return Err(Error::input(wrong).in_unit(name));
        }
        self.links.push(Link {
            name: name.to_owned(),
            from,
            to,
            draw,
            kind,
            flow: 0.0,
            mass: 0.0,
            work: 0.0,
        });
        Ok(())
    }

    fn heats(&mut self, plant: &Plant) -> Result<()> {
        for h in &plant.heaters {
            let kind = HeatKind::Duty(self.setting(&h.name, "duty", Unit::Duty, vec![h.duty.0])?);
            self.heat(&h.name, &h.vessel, kind)?;
        }
        for x in &plant.exchangers {
            let kind = HeatKind::Exchange {
                ua: self.setting(&x.name, "ua", Unit::Conductance, vec![x.ua.0])?,
                t: self.setting(&x.name, "t", Unit::Temperature, vec![x.t.0])?,
            };
            self.heat(&x.name, &x.vessel, kind)?;
        }
        for f in &plant.fires {
            let vessel = self.a_vessel(&f.vessel).map_err(|e| e.in_unit(&f.name))?;
            let Place::Vessel { volume, height, .. } = self.nodes[vessel].place else {
                unreachable!("a vessel")
            };
            let area = match f.area {
                Some(area) => {
                    Wetted::InAll(positive("an area", area.0).map_err(|e| e.in_unit(&f.name))?)
                }
                None if height > 0.0 => Wetted::Cylinder(volume / height, height),
                None => {
                    let wrong =
                        "give the `area` its liquid wets when full, or the vessel its `height`";
                    return Err(Error::input(wrong).in_unit(&f.name));
                }
            };
            let kind = HeatKind::Fire {
                factor: self.setting(&f.name, "factor", Unit::Share, vec![f.factor])?,
                heat: match f.drainage {
                    Drainage::Good => 43_200.0,
                    Drainage::Poor => 70_900.0,
                },
                area,
            };
            self.heat(&f.name, &f.vessel, kind)?;
        }
        Ok(())
    }

    fn heat(&mut self, name: &str, vessel: &str, kind: HeatKind) -> Result<()> {
        let vessel = self.a_vessel(vessel).map_err(|e| e.in_unit(name))?;
        if let Place::Vessel { hold, .. } = self.nodes[vessel].place
            && matches!(hold, Hold::Temperature | Hold::Both)
        {
            return Err(Error::input(
                "its vessel is held at a temperature, so the heat follows from that",
            )
            .in_unit(name));
        }
        self.heats.push(Heat {
            name: name.to_owned(),
            vessel,
            kind,
            duty: 0.0,
        });
        Ok(())
    }

    fn reaction(&self, r: &super::plant::Reaction) -> Result<Kinetics> {
        let compounds = self.model.compounds();
        let vessel = self.a_vessel(&r.vessel)?;
        let mut made = vec![0.0; self.n];
        for (name, x) in &r.stoichiometry {
            made[find(self.model, name)?] += x;
        }
        let mass = |sign: f64| -> f64 {
            made.iter()
                .zip(compounds)
                .map(|(m, c)| (sign * m).max(0.0) * c.molar_mass)
                .sum()
        };
        if !(mass(1.0) > 0.0 && (mass(-1.0) / mass(1.0) - 1.0).abs() < 2e-3) {
            return Err(Error::input(format!(
                "it uses up {:.6} kg to make {:.6} kg: the stoichiometry doesn't balance",
                mass(-1.0),
                mass(1.0)
            )));
        }
        let mut orders = vec![0.0; self.n];
        match &r.orders {
            None => orders
                .iter_mut()
                .zip(&made)
                .for_each(|(o, m)| *o = (-m).max(0.0)),
            Some(given) => {
                for (name, order) in given {
                    orders[find(self.model, name)?] = not_negative("an order", *order)?;
                }
            }
        }
        if let Some(i) = (0..self.n).find(|i| made[*i] < 0.0 && orders[*i] == 0.0) {
            return Err(Error::input(format!(
                "it uses up {} at any concentration, even none: give it an order above 0",
                compounds[i].name
            )));
        }
        let heat = match r.heat {
            Some(heat) => heat.0,
            None => {
                let mut sum = 0.0;
                for (m, c) in made.iter().zip(compounds).filter(|(m, _)| **m != 0.0) {
                    sum += m * c.h_formation.ok_or_else(|| Error::Missing {
                        compound: c.name.clone(),
                        what: "enthalpy of formation (or give the reaction its `heat`)",
                    })?;
                }
                sum
            }
        };
        if !(heat.is_finite() && r.e.0.is_finite()) {
            return Err(Error::input("its energies must be finite"));
        }
        Ok(Kinetics {
            name: r.name.clone(),
            vessel,
            phase: r.phase,
            made,
            orders,
            k: not_negative("k", r.k)?,
            e: r.e.0,
            heat,
            rate: 0.0,
        })
    }

    fn measure(&self, text: &str) -> Result<Measure> {
        let unknown = || {
            // Controllers are read before there are any: only a rule can go by an output.
            let (last, output) = if self.loops.is_empty() {
                (" and pump.flow", "")
            } else {
                (", pump.flow", " and controller.output")
            };
            Error::input(format!(
                "nothing measures \"{text}\"; there are vessel.t, .p, .level, .moles, .x.<compound>, .y.<compound>, \
                 .z.<compound>, valve.flow{last}{output}"
            ))
        };
        let (name, what) = text.split_once('.').ok_or_else(unknown)?;
        if let Some(l) = self.links.iter().position(|l| l.name == name) {
            return (what == "flow")
                .then_some(Measure::Flow(l))
                .ok_or_else(unknown);
        }
        if let Some(c) = self.loops.iter().position(|c| c.name == name) {
            return (what == "output")
                .then_some(Measure::Output(c))
                .ok_or_else(unknown);
        }
        let k = self.a_vessel(name).map_err(|_| unknown())?;
        Ok(match what.split_once('.') {
            None => match what {
                "t" => Measure::T(k),
                "p" => Measure::P(k),
                "level" => Measure::Level(k),
                "moles" => Measure::Moles(k),
                _ => return Err(unknown()),
            },
            Some((what, name)) => {
                let i = find(self.model, name)?;
                match what {
                    "x" => Measure::X(k, i),
                    "y" => Measure::Y(k, i),
                    "z" => Measure::Z(k, i),
                    _ => return Err(unknown()),
                }
            }
        })
    }

    fn unit(&self, measure: Measure) -> Unit {
        match measure {
            Measure::T(_) => Unit::Temperature,
            Measure::P(_) => Unit::Pressure,
            Measure::Flow(_) => Unit::Flow,
            _ => Unit::Number,
        }
    }

    fn read_measure(&self, measure: Measure) -> Result<f64> {
        let part = |k: usize, part: &Part, i: usize, what: &str| {
            if part.amount > 0.0 {
                Ok(part.x[i])
            } else {
                let name = &self.nodes[k].name;
                Err(Error::OutOfRange(format!(
                    "{name} has no {what} to measure"
                )))
            }
        };
        Ok(match measure {
            Measure::T(k) => self.nodes[k].e().t,
            Measure::P(k) => self.nodes[k].e().p,
            Measure::Level(k) => self.nodes[k].level,
            Measure::Moles(k) => self.nodes[k].all.amount,
            Measure::X(k, i) => part(k, &self.nodes[k].liquid, i, "liquid")?,
            Measure::Y(k, i) => part(k, &self.nodes[k].gas, i, "vapour")?,
            Measure::Z(k, i) => part(k, &self.nodes[k].all, i, "contents")?,
            Measure::Flow(l) => self.links[l].flow,
            Measure::Output(c) => self.loops[c].output,
        })
    }

    fn loops(&mut self, plant: &Plant) -> Result<()> {
        // Setpoints first: another controller may move them.
        let mut waiting = Vec::new();
        for c in &plant.controllers {
            let wrong = |e: Error| e.in_unit(&c.name);
            let measure = self.measure(&c.measure).map_err(wrong)?;
            let unit = self.unit(measure);
            let value = unit.read(self.model, &c.setpoint).map_err(wrong)?;
            let setpoint = self.setting(&c.name, "setpoint", unit, value)?;
            waiting.push((c, measure, setpoint));
        }
        for (c, measure, setpoint) in waiting {
            let made = self
                .make_loop(c, measure, setpoint)
                .map_err(|e| e.in_unit(&c.name))?;
            self.loops.push(made);
        }
        // One whose setpoint another moves works after it.
        let mut left = std::mem::take(&mut self.loops);
        while !left.is_empty() {
            let free = left
                .iter()
                .position(|a| left.iter().all(|b| b.set != a.setpoint))
                .ok_or_else(|| {
                    Error::input("controllers move each other's setpoints in a circle")
                })?;
            self.loops.push(left.remove(free));
        }
        Ok(())
    }

    fn make_loop(
        &mut self,
        c: &super::plant::Controller,
        measure: Measure,
        setpoint: usize,
    ) -> Result<Loop> {
        let s = self.find(&c.set)?;
        let (unit, at) = (self.settings[s].unit, self.settings[s].at);
        let held = |place: &Place| matches!(place, Place::Vessel { t, hold, .. } if *t == at && matches!(hold, Hold::Temperature | Hold::Both));
        if self.nodes.iter().any(|x| held(&x.place)) || unit == Unit::Fractions {
            return Err(Error::input(format!("a controller can't move {}", c.set)));
        }
        if self.settings[s].moved {
            return Err(Error::input(format!(
                "another controller already moves {}",
                c.set
            )));
        }
        self.settings[s].moved = true;
        let limit = |given: &Option<Value>, usual: Option<f64>, what| match (given, usual) {
            (Some(x), _) => Ok(unit.read(self.model, x)?[0]),
            (None, Some(x)) => Ok(x),
            (None, None) => Err(Error::input(format!("give its {what} output"))),
        };
        let (low, high) = match unit {
            Unit::Opening => (Some(0.0), Some(1.0)),
            Unit::Flow | Unit::Delivery | Unit::Conductance | Unit::Share => (Some(0.0), None),
            _ => (None, None),
        };
        let (min, max) = (limit(&c.min, low, "min")?, limit(&c.max, high, "max")?);
        if min >= max {
            return Err(Error::input("its min must be below its max"));
        }
        if !c.gain.is_finite() {
            return Err(Error::input("its gain must be a number"));
        }
        let time = |x: &Option<crate::quantity::Time>| match x {
            Some(x) => positive("a time constant", x.0).map(Some),
            None => Ok(None),
        };
        let filter = time(&c.filter)?;
        let derivative = time(&c.derivative)?;
        if filter.is_none() && (derivative.is_some() || matches!(measure, Measure::Flow(_))) {
            return Err(Error::input(
                "to control a flow or use a derivative it needs a `filter` time",
            ));
        }
        if derivative.is_some() && matches!(measure, Measure::Flow(_)) {
            return Err(Error::input(
                "the derivative of a flow is not something to control by",
            ));
        }
        Ok(Loop {
            name: c.name.clone(),
            measure,
            set: at,
            setpoint,
            gain: c.gain,
            integral: time(&c.integral)?,
            derivative: derivative.unwrap_or(0.0),
            filter,
            min,
            max,
            start: self.now[at].clamp(min, max),
            first: 0,
            measured: 0.0,
            output: self.now[at].clamp(min, max),
        })
    }

    /// Give the controllers their variables, starting from the plant as it is.
    fn start_loops(&mut self, y: &mut Vec<f64>) -> Result<()> {
        for i in 0..self.loops.len() {
            self.loops[i].first = y.len();
            let states = [
                self.loops[i].integral.is_some(),
                self.loops[i].filter.is_some(),
            ];
            y.extend(states.iter().filter(|s| **s).map(|_| 0.0));
        }
        self.size = y.len();
        // Work everything out with the controllers still, to see what they measure.
        let loops = std::mem::take(&mut self.loops);
        let mut rates = vec![0.0; self.size + self.totals_with(self.nodes.len())];
        let worked = self.rates(0.0, y, &mut rates);
        self.loops = loops;
        worked?;
        for i in 0..self.loops.len() {
            let measured = self.read_measure(self.loops[i].measure)?;
            let c = &mut self.loops[i];
            let error = self.now[c.setpoint] - measured;
            let mut at = c.first;
            if c.integral.is_some() {
                // So that the output is what it was.
                y[at] = -c.gain * error;
                at += 1;
            }
            if c.filter.is_some() {
                y[at] = measured;
            }
        }
        Ok(())
    }

    fn trigger(&self, rule: &Rule) -> Result<Trigger> {
        let measure = self.measure(&rule.when)?;
        let unit = self.unit(measure);
        let (sign, limit) = match (&rule.above, &rule.below) {
            (Some(x), None) => (1.0, x),
            (None, Some(x)) => (-1.0, x),
            _ => return Err(Error::input("give it either `above` or `below`")),
        };
        for (name, value) in &rule.set {
            self.change_of(name, value)?;
        }
        Ok(Trigger {
            rule: rule.clone(),
            measure,
            limit: unit.read(self.model, limit)?[0],
            sign,
            ready: 0.0,
        })
    }

    fn find(&self, name: &str) -> Result<usize> {
        self.settings
            .iter()
            .position(|s| s.name == name)
            .ok_or_else(|| {
                let known: Vec<&str> = self.settings.iter().map(|s| s.name.as_str()).collect();
                Error::input(format!(
                    "there is no setting \"{name}\"; there are {}",
                    known.join(", ")
                ))
            })
    }

    /// Check a new value for a setting: which one, and the value.
    pub fn change_of(&self, name: &str, value: &Value) -> Result<(usize, Vec<f64>)> {
        let s = self.find(name)?;
        if self.settings[s].moved {
            return Err(Error::input(format!(
                "a controller moves {name}: change its setpoint"
            )));
        }
        let value = self.settings[s].unit.read(self.model, value);
        Ok((s, value.map_err(|e| e.in_unit(name))?))
    }

    /// Bring a setting to a new value, from `t` on, over the time `over`.
    pub fn change(&mut self, t: f64, over: f64, (s, value): (usize, Vec<f64>)) {
        let setting = &mut self.settings[s];
        setting.from = (0..setting.len).map(|i| setting.at(t, i)).collect();
        setting.to = value;
        setting.between = [t, t + over];
    }

    /// The rules whose limit is passed now, at `t`, and that haven't acted yet.
    pub fn passed(&mut self, t: f64) -> Result<Vec<usize>> {
        // A step looks ahead for its alarms. Where one of them cut it short, what was seen later didn't happen.
        for trigger in self.triggers.iter_mut().filter(|x| x.ready > t) {
            trigger.ready = f64::INFINITY;
        }
        let beyond = self.beyond(t)?;
        Ok((0..beyond.len()).filter(|i| beyond[*i] >= 0.0).collect())
    }

    /// Rule `i` acts: it waits until its value was back. Gives the rule.
    pub fn act_on(&mut self, i: usize) -> Rule {
        self.triggers[i].ready = f64::INFINITY;
        self.triggers[i].rule.clone()
    }

    /// How far each measured value is beyond its rule's limit; less than nothing while the rule has acted. A value
    /// that is clearly back makes its rule ready again.
    fn beyond(&mut self, now: f64) -> Result<Vec<f64>> {
        (0..self.triggers.len())
            .map(|i| {
                let value = self.read_measure(self.triggers[i].measure)?;
                let t = &mut self.triggers[i];
                let beyond = t.sign * (value - t.limit);
                if beyond < -1e-6 * t.limit.abs().max(1e-3) {
                    t.ready = t.ready.min(now);
                }
                Ok(if t.ready <= now { beyond } else { OFF })
            })
            .collect()
    }

    /// The name of a vessel that holds more liquid than fits, if there is one.
    pub fn overflowing(&self) -> Option<&str> {
        let mut vessels = self.nodes[..self.vessels].iter();
        vessels
            .find(|v| v.liquid_share > 1.0 + 1e-6)
            .map(|v| v.name.as_str())
    }

    /// The absolute tolerance of every variable, and whether it can't be negative.
    pub fn scales(&self, y: &[f64], relative: f64) -> (Vec<f64>, Vec<bool>) {
        let (mut absolute, mut positive) = (vec![0.0; self.size], vec![false; self.size]);
        for node in &self.nodes[..self.vessels] {
            if let Place::Vessel { first, energy, .. } = node.place {
                let amount: f64 = y[first..first + self.n].iter().sum();
                absolute[first..first + self.n].fill(1e-3 * relative * amount);
                positive[first..first + self.n].fill(true);
                if energy < self.size {
                    absolute[energy] = relative * amount * R * node.e().t;
                }
            }
        }
        for c in &self.loops {
            let mut at = c.first;
            if c.integral.is_some() {
                absolute[at] = relative * (c.max - c.min);
                at += 1;
            }
            if c.filter.is_some() {
                let size = self.now[c.setpoint].abs().max(y[at].abs());
                absolute[at] = relative * if size > 0.0 { size } else { 1.0 };
            }
        }
        (absolute, positive)
    }

    fn totals_with(&self, held: usize) -> usize {
        3 * self.n + 5 + held
    }

    /// The moles of each compound and the energy in all vessels now, and per vessel at a held temperature its energy.
    pub fn stock(&self) -> (Vec<f64>, f64, Vec<f64>) {
        let (mut moles, mut energy, mut held) = (vec![0.0; self.n], 0.0, Vec::new());
        for node in &self.nodes[..self.vessels] {
            if let Place::Vessel { hold, volume, .. } = node.place {
                moles
                    .iter_mut()
                    .zip(&node.key[1..])
                    .for_each(|(m, a)| *m += a);
                let mut e = node.all.amount * node.all.h;
                if matches!(hold, Hold::Nothing | Hold::Temperature) {
                    e -= node.e().p * volume;
                }
                energy += e;
                if matches!(hold, Hold::Temperature | Hold::Both) {
                    held.push(e);
                }
            }
        }
        (moles, energy, held)
    }

    /// Give everything there is to know now to `tell`: the object, what of it, the unit, the value.
    pub fn read(&self, mut tell: impl FnMut(&str, &str, &str, &'static str, Option<f64>)) {
        for node in &self.nodes[..self.vessels] {
            let e = node.e();
            let name = &node.name;
            tell(name, "t", "", "K", Some(e.t));
            tell(name, "p", "", "Pa", Some(e.p));
            tell(name, "level", "", "1", Some(node.level));
            tell(name, "moles", "", "mol", Some(node.all.amount));
            for (what, part) in [("x", &node.liquid), ("y", &node.gas)] {
                for (i, c) in self.model.compounds().iter().enumerate() {
                    let x = (part.amount > 0.0).then(|| part.x[i]);
                    tell(name, what, &c.name, "1", x);
                }
            }
        }
        for link in &self.links {
            tell(&link.name, "flow", "", "mol/s", Some(link.flow));
            if let LinkKind::Relief { .. } = link.kind {
                tell(&link.name, "mass_flow", "", "kg/s", Some(link.mass));
            }
            if let LinkKind::Pump {
                efficiency: Some(_),
                ..
            } = link.kind
            {
                tell(&link.name, "work", "", "W", Some(link.work));
            }
        }
        for heat in &self.heats {
            tell(&heat.name, "duty", "", "W", Some(heat.duty));
        }
        for r in &self.reactions {
            tell(&r.name, "rate", "", "mol/s", Some(r.rate));
        }
        for c in &self.loops {
            tell(&c.name, "setpoint", "", "SI", Some(self.now[c.setpoint]));
            tell(&c.name, "measured", "", "SI", Some(c.measured));
            tell(&c.name, "output", "", "SI", Some(c.output));
        }
    }

    pub fn held_names(&self) -> impl Iterator<Item = &str> {
        self.nodes[..self.vessels]
            .iter()
            .filter_map(|v| match v.place {
                Place::Vessel {
                    hold: Hold::Temperature | Hold::Both,
                    ..
                } => Some(v.name.as_str()),
                _ => None,
            })
    }

    /// Bring the vessels up to date with the variables `y`.
    fn fill_vessels(&mut self, y: &[f64]) -> Result<()> {
        for node in &mut self.nodes[..self.vessels] {
            let Place::Vessel {
                volume,
                hold,
                p,
                t,
                first,
                energy,
                ..
            } = node.place
            else {
                continue;
            };
            let held = matches!(hold, Hold::Temperature | Hold::Both);
            let given = if held { self.now[t] } else { y[energy] };
            let amounts = &y[first..first + self.n];
            if node.key.len() == self.n + 1 && node.key[0] == given && node.key[1..] == *amounts {
                continue;
            }
            // A step may try a little less than nothing; there is nothing of that compound then.
            let amount: f64 = amounts.iter().map(|a| a.max(0.0)).sum();
            if !(amount > 0.0 && amount.is_finite()) {
                return Err(Error::OutOfRange("it is empty".into()).in_unit(&node.name));
            }
            let z: Vec<f64> = amounts.iter().map(|a| a.max(0.0) / amount).collect();
            let known = match hold {
                Hold::Nothing => Known::EnergyVolume {
                    u: given / amount,
                    v: volume / amount,
                },
                Hold::Temperature => Known::TemperatureVolume {
                    t: given,
                    v: volume / amount,
                },
                Hold::Pressure => Known::PressureEnthalpy {
                    p,
                    h: given / amount,
                },
                Hold::Both => Known::TemperaturePressure { t: given, p },
            };
            let state = contents::solve(self.model, known, &z, node.state.as_ref())
                .map_err(|e| e.in_unit(&node.name))?;
            node.key.clear();
            node.key.push(given);
            node.key.extend(amounts);
            node.update(self.model, state, amount);
        }
        Ok(())
    }

    fn fill_boundaries(&mut self) -> Result<()> {
        for node in &mut self.nodes[self.vessels..] {
            let Place::Boundary { t, p, z } = node.place else {
                continue;
            };
            let z = &self.now[z..z + self.n];
            let (t, p) = (self.now[t], self.now[p]);
            if node.key.len() == self.n + 2 && node.key[..2] == [t, p] && node.key[2..] == *z {
                continue;
            }
            let state = flash::tp(self.model, t, p, z).map_err(|e| e.in_unit(&node.name))?;
            node.key.clear();
            node.key.extend([t, p]);
            node.key.extend(z);
            node.update(self.model, state, 1.0);
        }
        Ok(())
    }

    fn control(&mut self, y: &[f64], dy: &mut [f64]) -> Result<()> {
        for i in 0..self.loops.len() {
            let filter = self.loops[i].filter;
            let raw = match self.loops[i].measure {
                // Not known yet, and not needed: it is the filtered value that counts.
                Measure::Flow(_) => 0.0,
                measure => self.read_measure(measure)?,
            };
            let c = &mut self.loops[i];
            let mut at = c.first;
            let sum = match c.integral {
                Some(_) => {
                    at += 1;
                    y[c.first]
                }
                None => 0.0,
            };
            c.measured = if filter.is_some() { y[at] } else { raw };
            let error = self.now[c.setpoint] - c.measured;
            let mut wanted = c.start + c.gain * error + sum;
            if let Some(filter) = filter
                && c.derivative > 0.0
            {
                wanted -= c.gain * c.derivative * (raw - c.measured) / filter;
            }
            c.output = wanted.clamp(c.min, c.max);
            if let Some(time) = c.integral {
                dy[c.first] = (c.gain * error + (c.output - wanted)) / time;
            }
            self.now[c.set] = c.output;
        }
        Ok(())
    }

    /// Find out how the liquid boils that is about to go through link `l`.
    fn boil(&mut self, l: usize) -> Result<()> {
        let link = &self.links[l];
        let (from, to) = (&self.nodes[link.from], &self.nodes[link.to]);
        let k = match link.kind {
            LinkKind::Valve {
                opening, backflow, ..
            } if self.now[opening] > 0.0 => {
                let here = from.e().p + from.head(link.draw);
                let there = to.e().p + backflow.map_or(0.0, |d| to.head(d));
                if here > there {
                    link.from
                } else if there > here && backflow.is_some() {
                    link.to
                } else {
                    return Ok(());
                }
            }
            LinkKind::Relief {
                opening, spring, ..
            } if self.now[opening] * lifted(spring, from.e().p) > 0.0 && from.e().p > to.e().p => {
                link.from
            }
            _ => return Ok(()),
        };
        let node = &mut self.nodes[k];
        node.boil(self.model).map_err(|e| e.in_unit(&node.name))
    }

    /// Work out what goes through link `l` and book it.
    fn pass(&mut self, l: usize, dy: &mut [f64]) -> Result<()> {
        self.boil(l)?;
        let link = &self.links[l];
        let (from, to) = (&self.nodes[link.from], &self.nodes[link.to]);
        let (mut flow, mut mass, mut work) = (0.0, 0.0, 0.0);
        // Book `amount` mol/s of `part`, with the enthalpy `h`, from one place to another.
        let (n, size) = (self.n, self.size);
        let mut book = |a: &Node, b: &Node, part: &Part, amount: f64, h: f64| {
            for (node, sign, side) in [(a, -1.0, 0), (b, 1.0, 1)] {
                match node.place {
                    Place::Vessel { first, energy, .. } => {
                        for (d, x) in dy[first..].iter_mut().zip(&part.x) {
                            *d += sign * amount * x;
                        }
                        dy[energy] += sign * amount * h;
                    }
                    // What leaves a boundary comes in, what reaches one goes out.
                    Place::Boundary { .. } => {
                        for (d, x) in dy[size + side * n..].iter_mut().zip(&part.x) {
                            *d += amount * x;
                        }
                        dy[size + 3 * n + side] += amount * h;
                    }
                }
            }
        };
        match link.kind {
            LinkKind::Valve {
                c,
                opening,
                characteristic,
                xt,
                fl,
                backflow,
            } => {
                let x = self.now[opening];
                let c = c * match characteristic {
                    Characteristic::Linear => x,
                    Characteristic::EqualPercentage => (RANGE.powf(x) - 1.0) / (RANGE - 1.0),
                };
                if c > 0.0 {
                    let here = from.e().p + from.head(link.draw);
                    let there = to.e().p + backflow.map_or(0.0, |d| to.head(d));
                    let (a, b, draw, sign, p, drop) = if here >= there {
                        (from, to, link.draw, 1.0, here, here - there)
                    } else if let Some(draw) = backflow {
                        (to, from, draw, -1.0, there, there - here)
                    } else {
                        (from, to, link.draw, 1.0, here, 0.0)
                    };
                    for taken in a.takes(draw) {
                        let opening = Opening::Valve(c, xt, fl);
                        let kg = through(self.model, a.e().t, &taken, opening, p, drop)?;
                        if kg > 0.0 {
                            let part = taken.part;
                            let amount = kg / part.mass;
                            book(a, b, part, amount, part.h);
                            flow += sign * amount;
                        }
                    }
                }
            }
            LinkKind::Relief {
                area,
                discharge,
                opening,
                spring,
            } => {
                let (p, drop) = (from.e().p, from.e().p - to.e().p);
                let area = area * self.now[opening] * lifted(spring, p);
                if area > 0.0 && drop > 0.0 {
                    let p = p + from.head(link.draw);
                    let drop = p - to.e().p;
                    for taken in from.takes(link.draw) {
                        let opening = Opening::Relief(area, discharge);
                        let kg = through(self.model, from.e().t, &taken, opening, p, drop)?;
                        if kg > 0.0 {
                            let amount = kg / taken.part.mass;
                            book(from, to, taken.part, amount, taken.part.h);
                            flow += amount;
                            mass += kg;
                        }
                    }
                }
            }
            LinkKind::Pump {
                delivers,
                efficiency,
            } => {
                let takes = from.takes(link.draw);
                // Only what it is made for: the liquid is the first, the vapour the second.
                let Taken {
                    part,
                    share,
                    liquid,
                    ..
                } = takes[usize::from(link.draw == Draw::Vapor)];
                let ideal = || {
                    let rise = to.e().p - from.e().p - from.head(link.draw);
                    if rise <= 0.0 || liquid == 1.0 {
                        return Ok(part.v * rise);
                    }
                    let out = flash::ps(self.model, to.e().p, part.s, &part.x)?;
                    Ok::<_, Error>(out.h() - part.h)
                };
                let mut needs = None;
                flow = share
                    * match delivers {
                        Delivers::Flow(set) => self.now[set],
                        Delivers::Curve { speed, head, most } if share > 0.0 => {
                            // The head falls with the square of the flow; both follow the speed. It can't run
                            // backwards: at too high a pressure nothing flows.
                            let work = ideal()?;
                            needs = Some(work);
                            let speed = self.now[speed];
                            let left = (speed * speed - work / (part.mass * head)).max(0.0);
                            most / part.v * left / (left * left + SHUT * SHUT).powf(0.25)
                        }
                        Delivers::Curve { .. } => 0.0,
                    };
                if flow > 0.0 {
                    if let Some(efficiency) = efficiency {
                        let ideal = needs.map_or_else(ideal, Ok)?;
                        work = flow * ideal.max(0.0) / efficiency;
                    }
                    book(from, to, part, flow, part.h);
                }
            }
        }
        if work > 0.0 {
            if let Place::Vessel { energy, .. } = to.place {
                dy[energy] += work;
            } else {
                dy[size + 3 * n + 1] += work;
            }
            dy[size + 3 * n + 3] += work;
        }
        let link = &mut self.links[l];
        (link.flow, link.mass, link.work) = (flow, mass, work);
        Ok(())
    }

    fn act(&mut self, dy: &mut [f64]) {
        let (n, size) = (self.n, self.size);
        for heat in &mut self.heats {
            let node = &self.nodes[heat.vessel];
            heat.duty = match heat.kind {
                HeatKind::Duty(duty) => self.now[duty],
                HeatKind::Exchange { ua, t } => self.now[ua] * (self.now[t] - node.e().t),
                HeatKind::Fire {
                    factor,
                    heat,
                    ref area,
                } => {
                    let level = node.level.clamp(0.0, 1.0);
                    self.now[factor] * heat * area.at(level).powf(0.82) * ease(level / MOUTH)
                }
            };
            if let Place::Vessel { energy, .. } = node.place {
                dy[energy] += heat.duty;
            }
            dy[size + 3 * n + 2] += heat.duty;
        }
        for r in &mut self.reactions {
            let node = &self.nodes[r.vessel];
            let part = match r.phase {
                Fluid::Liquid => &node.liquid,
                Fluid::Vapor => &node.gas,
            };
            r.rate = 0.0;
            if part.amount > 0.0 {
                let mut rate = r.k * (-r.e / (R * node.e().t)).exp() * part.volume();
                for (order, x) in r.orders.iter().zip(&part.x).filter(|(o, _)| **o > 0.0) {
                    rate *= (x / part.v).powf(*order);
                }
                r.rate = rate;
            }
            if let Place::Vessel { first, energy, .. } = node.place {
                for (i, made) in r.made.iter().enumerate() {
                    dy[first + i] += made * r.rate;
                    dy[size + 2 * n + i] += made * r.rate;
                }
                dy[energy] -= r.heat * r.rate;
                dy[size + 3 * n + 4] -= r.heat * r.rate;
            }
        }
    }
}

impl Setting {
    fn at(&self, t: f64, i: usize) -> f64 {
        let [start, end] = self.between;
        if t >= end {
            self.to[i]
        } else {
            let s = ((t - start) / (end - start)).max(0.0);
            self.from[i] + s * (self.to[i] - self.from[i])
        }
    }
}

impl System for Network<'_> {
    fn size(&self) -> usize {
        self.size
    }

    /// Per compound what came in, went out and was made; the energy that came in, went out, was put in as heat and as
    /// work and was given off by reactions; the energy each vessel at a held temperature got from its surroundings.
    fn totals(&self) -> usize {
        self.totals_with(self.held)
    }

    fn rates(&mut self, t: f64, y: &[f64], dy: &mut [f64]) -> Result<()> {
        for s in &self.settings {
            if !s.moved {
                for i in 0..s.len {
                    self.now[s.at + i] = s.at(t, i);
                }
            }
        }
        dy.fill(0.0);
        self.fill_vessels(y)?;
        self.control(y, dy)?;
        self.fill_boundaries()?;
        for l in 0..self.links.len() {
            self.pass(l, dy)
                .map_err(|e| e.in_unit(&self.links[l].name))?;
        }
        self.act(dy);
        for i in 0..self.loops.len() {
            if let Some(filter) = self.loops[i].filter {
                let raw = self.read_measure(self.loops[i].measure)?;
                let at = self.loops[i].first + usize::from(self.loops[i].integral.is_some());
                dy[at] = (raw - y[at]) / filter;
            }
        }
        Ok(())
    }

    /// The pressures. In a vessel full of liquid a millionth of the moles is thousands of pascals.
    fn watched(&mut self, y: &[f64], out: &mut Vec<f64>) -> Result<()> {
        self.fill_vessels(y)?;
        out.clear();
        out.extend(self.nodes[..self.vessels].iter().map(|v| v.e().p));
        Ok(())
    }

    fn alarms(&mut self, t: f64, y: &[f64], out: &mut Vec<f64>) -> Result<()> {
        out.clear();
        if self.triggers.is_empty() {
            return Ok(());
        }
        let mut dy = vec![0.0; self.size + self.totals()];
        self.rates(t, y, &mut dy)?;
        out.extend(self.beyond(t)?);
        Ok(())
    }
}
