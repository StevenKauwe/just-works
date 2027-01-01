//! Whole flowsheets: feeds, units and the streams between them, recycles and design specifications included.
//!
//! A flowsheet is a JSON file short enough to write by hand:
//!
//! ```json
//! {
//!   "name": "Solvent recovery",
//!   "compounds": ["toluene", "benzene"],
//!   "model": "pr",
//!   "feeds": {
//!     "feed": {"t": "80 C", "p": "1 atm", "flow": "100 mol/s", "composition": {"benzene": 0.5, "toluene": "rest"}}
//!   },
//!   "units": {
//!     "drum": {"kind": "flash", "in": ["feed"], "out": ["vapor", "liquid"],
//!              "temperature": "93 C", "pressure": "1 atm"}
//!   },
//!   "specs": [
//!     {"vary": "units.drum.temperature", "from": "85 C", "to": "105 C",
//!      "until": "streams.vapor.flow", "equals": "50 mol/s"}
//!   ]
//! }
//! ```
//!
//! A stream is a name: made by one feed or unit, taken by at most one unit. A number is SI, or text with its unit. A
//! model with options is an object, `{"kind": "pr", "pairs": [{"of": ["benzene", "toluene"], "k": 0.01}]}`. Each spec
//! changes one number of a feed or unit until a result (an [`Expression`]) comes to what is asked.

mod certificate;
pub(crate) mod file;
mod graph;
mod loops;
mod report;
mod solve;
#[cfg(test)]
mod tests;

pub use certificate::{Certificate, Kept, StreamBounds, UnitBounds};
pub use file::Amount;
pub use solve::{LoopReport, Progress, Solution};

use crate::expression::{Expression, Path};
use crate::suggest::suggest;
use crate::{Compound, Error, Model, Result, Stream, Unit, compounds, units};
use file::{File, Spec};
use graph::Edge;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// How a unit is read from its kind and settings: [`units::parse`], or a test's own units.
type ReadUnit = fn(&str, Value, &dyn Model) -> Result<Box<dyn Unit>>;

/// A flowsheet that has been read and checked, ready to solve.
#[derive(Clone)]
pub struct Flowsheet {
    pub name: String,
    /// What it is about, in the words of its author.
    pub about: String,
    model: Arc<dyn Model>,
    /// The feeds, then the units, by how far they are from a feed and by name: however a file is ordered, the numbers come
    /// out the same.
    nodes: Vec<Node>,
    /// Which of them comes when in the file.
    shown: Arc<[usize]>,
    shape: Arc<Shape>,
    read_unit: ReadUnit,
}

/// A feed or a unit with its settings.
#[derive(Clone)]
struct Node {
    name: String,
    /// The kind of unit; `None` for a feed.
    kind: Option<String>,
    settings: Value,
    work: Arc<Work>,
}

enum Work {
    Feed(Stream),
    Unit(Box<dyn Unit>),
}

/// What stays the same when settings change.
struct Shape {
    lines: Vec<Line>,
    /// The streams into and out of each node.
    inlets: Vec<Vec<usize>>,
    outlets: Vec<Vec<usize>>,
    specs: Vec<Spec>,
    /// Streams of recycles and what they are guessed to be, in the order of the streams.
    guesses: Vec<(usize, Stream)>,
    /// Each before the ones it feeds.
    blocks: Vec<Block>,
    /// Which blocks each block waits for.
    before: Vec<Vec<usize>>,
    /// Of each node: its block, and its place there.
    place: Vec<(usize, usize)>,
}

/// A stream: which node makes it, as which outlet, and which node takes it.
struct Line {
    name: String,
    from: (usize, usize),
    to: Option<usize>,
}

/// Nodes that have to be solved together: one alone, or a recycle, or whatever a spec ties together.
struct Block {
    nodes: Vec<usize>,
    /// The streams to guess.
    tears: Vec<usize>,
    specs: Vec<usize>,
    /// Which of its nodes each of its nodes waits for once the tears are guessed.
    before: Vec<Vec<usize>>,
}

impl Shape {
    /// The streams that `guesses` names, each of which has to be in a recycle.
    fn read_guesses(
        &self,
        guesses: &[(String, Value)],
        model: &dyn Model,
    ) -> Result<Vec<(usize, Stream)>> {
        let flows: Vec<Edge> = self
            .lines
            .iter()
            .filter_map(|l| Some((l.from.0, l.to?)))
            .collect();
        let mut found = Vec::new();
        for (name, settings) in guesses {
            let at = |e: Error| Error::input(format!("guess of {name}: {e}"));
            let line = self.lines.iter().position(|l| l.name == *name);
            let line = line.ok_or_else(|| {
                let known = self.lines.iter().map(|l| l.name.as_str());
                at(Error::input(format!(
                    "no stream has that name{}",
                    suggest(name, known)
                )))
            })?;
            let Line { from, to, .. } = &self.lines[line];
            if !to.is_some_and(|to| downstream(to, self.inlets.len(), &flows)[from.0]) {
                return Err(at(Error::input(
                    "it is not part of a recycle, so it is worked out without a guess",
                )));
            }
            found.push((line, file::feed(model, settings).map_err(at)?));
        }
        found.sort_by_key(|(line, _)| *line);
        Ok(found)
    }
}

/// What can be asked of a stream.
const STREAM_KEYS: &[&str] = &[
    "t",
    "p",
    "flow",
    "mass_flow",
    "vapor_fraction",
    "h",
    "s",
    "density",
    "z",
    "flows",
    "phases",
];

impl Flowsheet {
    /// Read a flowsheet from the text of its file and check everything that can be checked without solving it.
    pub fn parse(text: &str) -> Result<Self> {
        Self::assemble(&File::read(text)?, compounds::find, units::parse)
    }

    fn assemble(
        file: &File,
        find: fn(&str) -> Result<Compound>,
        read_unit: ReadUnit,
    ) -> Result<Self> {
        let model = file::bind(&file.compounds, &file.oils, file.model(), find)?;

        let mut nodes = Vec::new();
        let (mut inlets, mut outlets) = (Vec::new(), Vec::new());
        for (name, settings) in &file.feeds.0 {
            let node = Node::new(name, None, settings.clone(), &*model, read_unit)?;
            nodes.push(node);
            inlets.push(Vec::new());
            outlets.push(vec![name.clone()]);
        }
        for (name, settings) in &file.units.0 {
            let at = |e: Error| e.in_unit(name);
            let Value::Object(settings) = settings else {
                return Err(at(Error::input("a unit is an object with a \"kind\"")));
            };
            let mut settings = settings.clone();
            let kind = file::take_text(&mut settings, "kind").map_err(at)?;
            let into = file::take_streams(&mut settings, "in").map_err(at)?;
            let out = file::take_streams(&mut settings, "out").map_err(at)?;
            let node = Node::new(name, Some(kind), settings.into(), &*model, read_unit)?;
            if let Work::Unit(unit) = &*node.work {
                let ports = unit.ports();
                count("inlet", into.len(), ports.inlets).map_err(at)?;
                count("outlet", out.len(), ports.outlets).map_err(at)?;
            }
            nodes.push(node);
            inlets.push(into);
            outlets.push(out);
        }
        let specs = file
            .specs
            .iter()
            .map(|text| {
                Spec::read(text).map_err(|e| Error::input(format!("spec on {}: {e}", text.vary)))
            })
            .collect::<Result<_>>()?;
        // Worked out from the feeds on, whatever order the file has them in. A recycle is then guessed where it comes
        // back, past the units that a guess could be too much for.
        let steps = steps(&inlets, &outlets);
        let mut order: Vec<usize> = (0..nodes.len()).collect();
        order.sort_by_key(|i| (steps[*i], &nodes[*i].name));
        let mut shown = vec![0; nodes.len()];
        order
            .iter()
            .enumerate()
            .for_each(|(new, old)| shown[*old] = new);
        let nodes: Vec<Node> = order.iter().map(|i| nodes[*i].clone()).collect();
        let sorted =
            |names: &[Vec<String>]| order.iter().map(|i| names[*i].clone()).collect::<Vec<_>>();
        let mut shape = connect(&nodes, &sorted(&inlets), &sorted(&outlets), specs)?;
        shape.guesses = shape.read_guesses(&file.guesses.0, &*model)?;
        let mut sheet = Flowsheet {
            name: file.name.clone(),
            about: file.about.clone(),
            model,
            shape: Arc::new(shape),
            nodes,
            shown: shown.into(),
            read_unit,
        };
        sheet.plan()?;
        Ok(sheet)
    }

    pub fn model(&self) -> &dyn Model {
        &*self.model
    }

    /// The names of the streams: the feeds first, then in the order units make them.
    pub fn streams(&self) -> impl Iterator<Item = &str> {
        let made = self.shown.iter().flat_map(|n| &self.shape.outlets[*n]);
        made.map(|l| self.shape.lines[*l].name.as_str())
    }

    /// The names of the units, in the order of the file.
    pub fn units(&self) -> impl Iterator<Item = &str> {
        let nodes = self.shown.iter().map(|n| &self.nodes[*n]);
        nodes.filter(|n| n.kind.is_some()).map(|n| n.name.as_str())
    }

    /// The names of some of the nodes, in the order of the file.
    fn names(&self, of: &[usize]) -> Vec<&str> {
        let shown = self.shown.iter().filter(|n| of.contains(n));
        shown.map(|n| self.nodes[*n].name.as_str()).collect()
    }

    /// The number the file gives at `path`, such as `units.heater.t` or `feeds.feed.flow`.
    pub fn setting(&self, path: &Path) -> Result<Amount> {
        let (node, names) = self.find_setting(path)?;
        file::amount(&self.nodes[node].settings, names)
            .map_err(|e| Error::input(format!("{path}: {e}")))
    }

    /// Check that no spec changes the number at `path`.
    pub(crate) fn check_free(&self, path: &Path) -> Result<()> {
        match self.shape.specs.iter().find(|s| s.vary == *path) {
            Some(spec) => Err(Error::input(format!(
                "{path} is changed by the spec on {} already",
                spec.until
            ))),
            None => Ok(()),
        }
    }

    /// The same flowsheet with another number at `path`.
    pub fn with_setting(&self, path: &Path, amount: &Amount) -> Result<Self> {
        self.check_free(path)?;
        let (node, names) = self.find_setting(path)?;
        let mut sheet = self.clone();
        sheet.nodes[node] = self.nodes[node].changed(self, names, amount)?;
        Ok(sheet)
    }

    /// Check that `expression` asks for things that this flowsheet has.
    pub fn check_expression(&self, expression: &Expression) -> Result<()> {
        expression
            .paths()
            .try_for_each(|path| self.find_result(path).map(drop))
    }

    /// The node whose settings `path` leads into, and the rest of the path.
    fn find_setting<'a>(&self, path: &'a Path) -> Result<(usize, &'a [String])> {
        let (feeds, name, rest) = match path.names() {
            [root, name, rest @ ..] if root == "feeds" && !rest.is_empty() => (true, name, rest),
            [root, name, rest @ ..] if root == "units" && !rest.is_empty() => (false, name, rest),
            _ => {
                return Err(Error::input(format!(
                    "{path} is not a setting: write units.<name>.<setting> or feeds.<name>.<setting>"
                )));
            }
        };
        let node = self.find_node(path, name, feeds)?;
        Ok((node, rest))
    }

    fn find_node(&self, path: &Path, name: &str, feed: bool) -> Result<usize> {
        let all = || {
            self.nodes
                .iter()
                .enumerate()
                .filter(move |(_, n)| n.kind.is_none() == feed)
        };
        all()
            .find(|(_, n)| n.name == name)
            .map(|(i, _)| i)
            .ok_or_else(|| {
                Error::input(format!(
                    "{path}: no {} is called \"{name}\"{}",
                    if feed { "feed" } else { "unit" },
                    suggest(name, all().map(|(_, n)| n.name.as_str()))
                ))
            })
    }

    /// Which node has the result `path`.
    fn find_result(&self, path: &Path) -> Result<Asked> {
        match path.names() {
            [root, name, key, ..] if root == "streams" => {
                let lines = &self.shape.lines;
                let line = lines.iter().position(|l| l.name == *name).ok_or_else(|| {
                    Error::input(format!(
                        "{path}: no stream is called \"{name}\"{}",
                        suggest(name, self.streams())
                    ))
                })?;
                if !STREAM_KEYS.contains(&key.as_str()) {
                    return Err(Error::input(format!(
                        "{path}: a stream has no \"{key}\"{}; it has {} (and a minus needs a space before it)",
                        suggest(key, STREAM_KEYS.iter().copied()),
                        STREAM_KEYS.join(", ")
                    )));
                }
                if let ("z" | "flows", Some(of)) = (key.as_str(), path.names().get(3)) {
                    let known = || self.model.compounds().iter().map(|c| c.name.as_str());
                    if !known().any(|c| c == of) {
                        return Err(Error::input(format!(
                            "{path}: \"{of}\" is not one of the compounds{} (and a minus needs a space before it)",
                            suggest(of, known())
                        )));
                    }
                }
                Ok(Asked::Stream(line))
            }
            [root, name, _, ..] if root == "units" => {
                self.find_node(path, name, false).map(Asked::Unit)
            }
            _ => Err(Error::input(format!(
                "{path} is not a result: write streams.<name>.<what> or units.<name>.<what>"
            ))),
        }
    }

    /// Work out what has to be solved together, in which order, and which streams to guess.
    fn plan(&mut self) -> Result<()> {
        let n = self.nodes.len();
        let shape = &*self.shape;
        let flows: Vec<Edge> = shape
            .lines
            .iter()
            .filter_map(|l| Some((l.from.0, l.to?)))
            .collect();
        self.check_loops(&flows)?;
        // A spec ties what it measures back to what it changes.
        let mut edges = flows.clone();
        let mut varied = Vec::new();
        for (s, spec) in shape.specs.iter().enumerate() {
            let at = |e: Error| Error::input(format!("spec on {}: {e}", spec.vary));
            if shape.specs[..s].iter().any(|other| other.vary == spec.vary) {
                return Err(at(Error::input("another spec changes the same setting")));
            }
            let now = self.setting(&spec.vary).map_err(at)?;
            now.same_unit(&spec.from, &spec.vary).map_err(at)?;
            let (node, names) = self.find_setting(&spec.vary)?;
            self.nodes[node].changed(self, names, &now).map_err(at)?;
            let reached = downstream(node, n, &flows);
            let mut reaches = false;
            for path in spec.until.paths() {
                let measured = match self.find_result(path).map_err(at)? {
                    Asked::Stream(line) => shape.lines[line].from.0,
                    Asked::Unit(node) => node,
                };
                reaches |= reached[measured];
                edges.push((measured, node));
            }
            if !reaches {
                return Err(at(Error::input(format!(
                    "nothing it changes is connected to \"{}\"",
                    spec.until
                ))));
            }
            varied.push(node);
        }
        let groups = graph::components(n, &edges);
        let mut place = vec![(0, 0); n];
        for (b, group) in groups.iter().enumerate() {
            for (i, node) in group.iter().enumerate() {
                place[*node] = (b, i);
            }
        }
        let mut blocks = Vec::new();
        let mut before = vec![Vec::new(); groups.len()];
        for (b, nodes) in groups.into_iter().enumerate() {
            // The streams that stay inside.
            let (mut lines, mut inner) = (Vec::new(), Vec::new());
            for &node in &nodes {
                for &line in &shape.inlets[node] {
                    let from = place[shape.lines[line].from.0];
                    if from.0 == b {
                        lines.push(line);
                        inner.push((from.1, place[node].1));
                    } else if !before[b].contains(&from.0) {
                        before[b].push(from.0);
                    }
                }
            }
            // A pump takes no vapour, and a guess of a liquid that is about to boil has some: guess what leaves the pump,
            // which every cycle through its inlet goes through too.
            let after_a_pump = |line: usize| match shape.lines[line].to {
                Some(to) if self.nodes[to].kind.as_deref() == Some("pump") => shape.outlets[to][0],
                _ => line,
            };
            // In the order of the streams: they are looked up by it.
            // What the file guesses is guessed, and whatever else that leaves going round.
            let given = |line: &usize| shape.guesses.iter().any(|(l, _)| l == line);
            let open: Vec<usize> = (0..lines.len()).filter(|e| !given(&lines[*e])).collect();
            let left: Vec<Edge> = open.iter().map(|e| inner[*e]).collect();
            let mut tears: Vec<usize> = graph::tear(nodes.len(), &left)
                .into_iter()
                .map(|e| after_a_pump(lines[open[e]]))
                .chain(lines.iter().copied().filter(given))
                .collect();
            tears.sort_unstable();
            tears.dedup();
            let mut waits = vec![Vec::new(); nodes.len()];
            for (line, (from, to)) in lines.iter().zip(&inner) {
                if tears.binary_search(line).is_err() && !waits[*to].contains(from) {
                    waits[*to].push(*from);
                }
            }
            let mut specs: Vec<usize> = (0..varied.len())
                .filter(|s| place[varied[*s]].0 == b)
                .collect();
            specs.sort_by_key(|s| shape.specs[*s].vary.to_string());
            blocks.push(Block {
                tears,
                specs,
                before: waits,
                nodes,
            });
        }
        if let Some(shape) = Arc::get_mut(&mut self.shape) {
            (shape.blocks, shape.before, shape.place) = (blocks, before, place);
        }
        Ok(())
    }

    /// A recycle needs a way in and a way out, or no flow round it satisfies the balances.
    fn check_loops(&self, flows: &[Edge]) -> Result<()> {
        for group in graph::components(self.nodes.len(), flows) {
            let round = |n: &usize| group.binary_search(n).is_ok();
            let itself = flows.contains(&(group[0], group[0]));
            if group.len() == 1 && !itself {
                continue;
            }
            let names = self.names(&group).join(", ");
            let enters = flows.iter().any(|(a, b)| !round(a) && round(b));
            if !enters {
                return Err(Error::input(format!(
                    "the loop through {names} has no feed, so nothing says how much goes round it: cut it open, with \
                     a feed where it starts, and a stream of its own where it ends"
                )));
            }
            let leaves = self
                .shape
                .lines
                .iter()
                .any(|l| round(&l.from.0) && l.to.is_none_or(|to| !round(&to)));
            if !leaves {
                return Err(Error::input(format!(
                    "nothing leaves the loop through {names}, so what is fed to it builds up without end: give it a \
                     product or a purge"
                )));
            }
        }
        Ok(())
    }
}

impl fmt::Debug for Flowsheet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let units: Vec<&str> = self.units().collect();
        f.debug_struct("Flowsheet")
            .field("name", &self.name)
            .field("units", &units)
            .finish_non_exhaustive()
    }
}

/// Where a result is to be found.
#[derive(Clone, Copy)]
enum Asked {
    Stream(usize),
    Unit(usize),
}

impl Node {
    fn new(
        name: &str,
        kind: Option<String>,
        settings: Value,
        model: &dyn Model,
        read_unit: ReadUnit,
    ) -> Result<Self> {
        let work = match &kind {
            None => file::feed(model, &settings).map(Work::Feed),
            Some(kind) => read_unit(kind, settings.clone(), model).map(Work::Unit),
        };
        Ok(Node {
            work: Arc::new(work.map_err(|e| e.in_unit(name))?),
            name: name.to_owned(),
            kind,
            settings,
        })
    }

    /// The same node with another number at `names` in its settings.
    fn changed(&self, sheet: &Flowsheet, names: &[String], amount: &Amount) -> Result<Node> {
        let mut settings = self.settings.clone();
        file::set(&mut settings, names, amount).map_err(|e| e.in_unit(&self.name))?;
        let (model, read) = (&*sheet.model, sheet.read_unit);
        Node::new(&self.name, self.kind.clone(), settings, model, read)
    }
}

fn count(what: &str, has: usize, (least, most): (usize, usize)) -> Result<()> {
    if (least..=most).contains(&has) {
        return Ok(());
    }
    let takes = match (least, most) {
        (a, b) if a == b => format!("{a}"),
        (a, usize::MAX) => format!("{a} or more"),
        (a, b) => format!("{a} to {b}"),
    };
    Err(Error::input(format!(
        "it takes {takes} {what}(s), not {has}"
    )))
}

/// Which nodes can be reached from `start`, itself included.
fn downstream(start: usize, n: usize, flows: &[Edge]) -> Vec<bool> {
    let mut out = vec![Vec::new(); n];
    flows.iter().for_each(|(a, b)| out[*a].push(*b));
    let mut reached = vec![false; n];
    reached[start] = true;
    let mut todo = vec![start];
    while let Some(a) = todo.pop() {
        for &b in &out[a] {
            if !std::mem::replace(&mut reached[b], true) {
                todo.push(b);
            }
        }
    }
    reached
}

/// How many units at least lie between each node and a feed. What no feed reaches comes last.
fn steps(inlets: &[Vec<String>], outlets: &[Vec<String>]) -> Vec<usize> {
    let mut to: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (node, names) in inlets.iter().enumerate() {
        names
            .iter()
            .for_each(|name| to.entry(name).or_default().push(node));
    }
    let mut steps = vec![usize::MAX; inlets.len()];
    let mut now: Vec<usize> = (0..inlets.len())
        .filter(|n| inlets[*n].is_empty())
        .collect();
    for step in 0.. {
        now.retain(|n| steps[*n] == usize::MAX);
        if now.is_empty() {
            break;
        }
        now.iter().for_each(|n| steps[*n] = step);
        let names = now.iter().flat_map(|n| &outlets[*n]);
        now = names
            .filter_map(|name| to.get(name.as_str()))
            .flatten()
            .copied()
            .collect();
    }
    steps
}

/// Match up the stream names.
fn connect(
    nodes: &[Node],
    inlets: &[Vec<String>],
    outlets: &[Vec<String>],
    specs: Vec<Spec>,
) -> Result<Shape> {
    let mut lines: Vec<Line> = Vec::new();
    let mut number: BTreeMap<&str, usize> = BTreeMap::new();
    for (node, names) in outlets.iter().enumerate() {
        for (port, name) in names.iter().enumerate() {
            if let Some(line) = number.insert(name, lines.len()) {
                return Err(Error::input(format!(
                    "stream \"{name}\" comes out of both \"{}\" and \"{}\"",
                    nodes[lines[line].from.0].name, nodes[node].name
                )));
            }
            lines.push(Line {
                name: name.clone(),
                from: (node, port),
                to: None,
            });
        }
    }
    let mut taken = Vec::new();
    for (node, names) in inlets.iter().enumerate() {
        let mut into = Vec::new();
        for name in names {
            let Some(&line) = number.get(name.as_str()) else {
                return Err(Error::input(format!(
                    "no feed or unit makes the stream \"{name}\"{}",
                    suggest(name, number.keys().copied())
                ))
                .in_unit(&nodes[node].name));
            };
            if let Some(other) = lines[line].to.replace(node) {
                return Err(Error::input(format!(
                    "stream \"{name}\" goes to both \"{}\" and \"{}\": split it first",
                    nodes[other].name, nodes[node].name
                )));
            }
            into.push(line);
        }
        taken.push(into);
    }
    Ok(Shape {
        outlets: outlets
            .iter()
            .map(|names| names.iter().map(|name| number[name.as_str()]).collect())
            .collect(),
        inlets: taken,
        lines,
        specs,
        guesses: Vec::new(),
        blocks: Vec::new(),
        before: Vec::new(),
        place: Vec::new(),
    })
}
