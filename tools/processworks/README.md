# ProcessWorks

Chemical processes worked out on the device, natively or in the browser: phase equilibrium, distillation, reactors and
whole flowsheets with recycles, sweeps and optimisation over them, and vessels with valves and controllers over time.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works; the compound data has its own notices
([NOTICES.md](NOTICES.md)).

**Use at your own risk.** It comes as is, with no warranty and no guarantee that a result is right or that it performs in
any particular way. It is for studies and learning, not for designing or running real equipment, least of all for safety.
Have a qualified engineer check anything you mean to act on. The full text is in [DISCLAIMER.md](DISCLAIMER.md).

## On the command line

```sh
just processworks cli new plant.json                   # a small flowsheet to start from
just processworks cli run plant.json                   # every stream and unit
just processworks cli sweep plant.json --vary "units.splitter.ratios.0=0..0.8:5" --show units.drum.heat
just processworks cli optimize plant.json --vary "units.splitter.ratios.0=0..0.8" --minimize units.drum.heat
just processworks cli simulate drum.json --show drum.p --show drum.level
just processworks cli flash "ethanol=0.4,water=rest" --model nrtl --p "1 atm" --vapor-fraction 0.5
just processworks cli compounds butanol
```

Results go by their names in a file, joined by dots, with arithmetic and `min`, `max`, `abs`, `sqrt`, `exp` and `ln`. A
minus needs a space before it, and a name with a space in it quotes: `streams.top.flows.'carbon dioxide'`.

`--json` prints everything, in SI. Results are saved in [the store](../../docs/store.md), and every file argument can be
a path, store id or `@name`. An error says what is wrong and where; there is no result that is only nearly solved.
A sweep in which some rows have no solution prints and saves the others, and ends with exit code 3.

## A flowsheet

A JSON file: compounds, a property model, feeds, units, and optionally specs, each of which varies one number until a
result is what you ask. A stream is a name that one unit's `out` and another's `in` share; recycles are found by
themselves. When one doesn't converge, or could settle in more than one way, `"guesses"` says where to start: the
streams to begin with, each written like a feed. A row of a sweep is what a run with its settings gives, to the last
digit, and the order of the units in the file changes nothing either. The feeds set the pressure of a recycle that no
unit sets, whatever a guess says. Where that leaves no steady state, as when a liquid flows back through a valve only
at a pressure that its flowing would take away, the error names the recycle, the stream and what to set. Numbers are
SI, or text with a unit; pressures are absolute.

```json
{
  "compounds": ["toluene", "benzene"],
  "model": "pr",
  "feeds": {
    "feed": {"t": "80 C", "p": "1 atm", "flow": "100 mol/s", "composition": {"benzene": 0.5, "toluene": "rest"}}
  },
  "units": {
    "drum": {"kind": "flash", "in": ["feed"], "out": ["vapor", "liquid"], "temperature": "93 C", "pressure": "1 atm"}
  },
  "specs": [
    {"vary": "units.drum.temperature", "from": "85 C", "to": "105 C", "until": "streams.vapor.flow", "equals": "50 mol/s"}
  ]
}
```

The [examples](examples) are larger:

- [starter.json](examples/starter.json): a drum, a recycle and a spec
- [distillation.json](examples/distillation.json): two columns that part three aromatics
- [hydrodealkylation.json](examples/hydrodealkylation.json): a reactor with a gas and a liquid recycle
- [drum.json](examples/drum.json): a drum with controllers and a relief valve over time, for `simulate`
- [evaporator.json](examples/evaporator.json): brine boiled down until salt comes out
- [wellhead.json](examples/wellhead.json): an oil cut into fractions, with gas and water, and where hydrates would form

| Kind | What it needs (besides `in` and `out`) |
| --- | --- |
| `mixer` | nothing, or `outlet-pressure` |
| `splitter` | `ratios`, `flows` or `mass-flows`, one fewer than outlets |
| `component-separator` | `recoveries` by compound to the first outlet, `other-recovery` |
| `heater` | `outlet-temperature`, `temperature-step`, `vapor-fraction` or `duty`; negative duty cools |
| `valve` | `outlet-pressure`, `pressure-drop` or a size, `kv` ([more](docs/flow.md)) |
| `pump` | `outlet-pressure`, `pressure-rise` or `power`; `efficiency` |
| `compressor`, `expander` | `outlet-pressure`, `pressure-ratio` or `power`; `isentropic-efficiency` or `polytropic-efficiency` |
| `flash` | `temperature`, `vapor-fraction` or `duty`; `pressure` or `pressure-drop`; a third outlet takes a second liquid |
| `heat-exchanger` | `duty`, an outlet temperature or vapour fraction, `approach` or `ua` |
| `pipe` | `length`, `diameter`, and optionally `elevation`, `roughness`, heat loss ([how good it is](docs/flow.md)) |
| `column` | `stages`, `feeds` (their stages), `pressure`, one of `specs` for each of condenser and reboiler; a `decanter`, `reactive` stages ([more](docs/columns.md)) |
| `shortcut-column` | `light-key`, `heavy-key`, their recoveries, `reflux`, `pressure` |
| `conversion-reactor` | `reactions` with a `compound` and its `conversion` |
| `equilibrium-reactor`, `gibbs-reactor` | `reactions`; the second finds them by itself |
| `cstr`, `pfr` | `volume` (or a tube's `length` and `diameter`), `reactions` with kinetics |
| `crystallizer` | `temperature`, `vapor-fraction` or `duty` ([solids](docs/substances.md)) |
| `hydrate-check` | nothing, or the brine's `salt` ([hydrates](docs/substances.md)) |

## Which model

| Model | For |
| --- | --- |
| `pr`, `pr78`, `srk` | gases, hydrocarbons, high pressure |
| `prsv2` | the same with better vapour pressures of polar compounds |
| `nrtl`, `uniquac`, `wilson` | liquids that aren't ideal, at low pressure; `wilson` can't part two liquids |
| `unifac` | the same without measured pairs: an estimate from the molecules' groups |
| `pc-saft`, `cpa` | molecules that bond to each other, at any pressure |
| `gerg` | natural gas, to custody-transfer accuracy in its range |
| `steam` | water and steam alone (IAPWS) |
| `pitzer` | water with one salt ([salts](docs/substances.md)) |
| `ideal` | teaching and quick checks |

Crude oils and heavy ends are described in the file and act as compounds: [oils](docs/substances.md).

There are 973 compounds, all from openly licensed sources: `processworks compounds NAME` finds them by name, synonym,
formula or CAS number, and [the data's page](docs/compounds.md) says what is covered and how good it is. An activity model
with a pair it knows nothing about refuses, and common pairs such as acetone and water are among those: give the pair in
the file, use `unifac` or `pc-saft`, or say `"missing": "ideal"`. Where a compound's sources disagree, or a value is an
estimate, the results say `doubtful`: check that value before you rely on it.

### Your own pairs

```json
"model": {"kind": "nrtl", "pairs": [{"of": ["ethanol", "water"], "b12": -242.5, "b21": 5195.4, "alpha": 0.2937}]}
```

Each way of a pair is `a + b/(R T)`, with `a12` and `a21` 0 if not given and `b` in **J/mol**. Published `b` in kelvin
have to be multiplied by 8.314, those in cal/mol by 4.184. That is `τ` of NRTL, `ln τ` of UNIQUAC and `ln Λ` of
Wilson; only NRTL has `alpha`. An equation of state takes `{"of": [...], "k": 0.01}`.

### Your own ChemSep

ChemSep has a few hundred more measured pairs for `nrtl`, `uniquac`, `wilson`, `pr` and `srk`, acetone and water among
them. They are not included here: they go back to a published collection, and nobody has said that they may be passed on.
You can get them with [ChemSep](http://www.chemsep.org) itself: its free LITE version is on the
[download page](http://www.chemsep.org/downloads/index.html). ProcessWorks can then use your copy:

```sh
processworks chemsep "path/to/ChemSep/ipd" plant.json --out mine.json
processworks run mine.json
```

It takes the file for the flowsheet's model from ChemSep's folder `ipd` (`nrtl.ipd` and so on; you can name the file
itself), converts it, and writes the flowsheet again with those pairs in its `model`. They go before the built-in ones, and
pairs that you gave yourself go before them. It prints where each came from; where ChemSep has several for a pair, it takes
the first. Simulations work too. `mine.json` then holds ChemSep's values, so mind their terms before you share it.

## Rates of reaction

```json
"reactions": [{"stoichiometry": {"ethane": -1, "ethylene": 1, "hydrogen": 1}, "basis": "concentration",
               "forward": {"constant": 6.0e16, "activation-energy": "82 kcal/mol", "orders": {"ethane": 1}}}]
```

A rate is in mol/(m³ s): `constant · T^temperature-exponent · exp(−activation-energy/(R T))` times each compound's amount
to its order. `basis` says what the amounts are: `concentration` (mol/m³), `partial-pressure` (Pa) or `activity` (of a
liquid). `reverse` is written like `forward`; `"reversible": true` finds it from the equilibrium instead. `inhibition` is
a list of such terms, which divide the rate by one plus their sum, to the `inhibition-exponent`.

## What is proved

Every solved flowsheet comes with a certificate: bounds on what any unit, and the whole plant, can lose of any compound,
element and of energy, and on how far phases can be from equilibrium, rounding included. The checks behind it, and the core
formulas of property curves, cubic equations of state, NRTL, rate laws, solvers and time steps, are formally proved, and a
change of their code fails the tests until the proofs pass again. That the equations describe your mixture is not proved,
and can't be. [The whole list](docs/proofs.md), with what is assumed and what is left out.

## In a browser

```js
import init, { run, simulate } from './pkg/web/processworks_wasm.js';
await init();
const { streams, units } = JSON.parse(run(await (await fetch('plant.json')).text()));
```

`just processworks wasm` builds `pkg/web/`. `run`, `sweep`, `optimize`, `simulate` and `compounds` take text and return
JSON. They work until they are done, on one thread, so call them in a Web Worker.

## In Rust

```rust
use processworks::{Flowsheet, compounds, flash, models};

let mixture = vec![compounds::find("methane")?, compounds::find("propane")?];
let model = models::build("pr", mixture, Default::default())?;
let state = flash::tp(&*model, 250.0, 20e5, &[0.6, 0.4])?;      // K, Pa, mole fractions
println!("{} vapour", state.vapor_fraction());

let solution = Flowsheet::parse(&std::fs::read_to_string("plant.json")?)?.solve(None, &|_| ())?;
```

## Speed

It runs on the CPU, on every core where the work splits (sweeps, optimisation, big recycles), and says so with
[`--device`](../../docs/devices.md). There is no GPU path: a flash branches and iterates in double precision, which
WebGPU's shaders don't have.

One thread of an Apple M2 Max, natural gas of six compounds at 250 K and 30 bar (the bubble point at 200 K), best of
several runs, µs. `cargo run --release -p processworks --example speed` measures it.

| | ProcessWorks | thermo | CoolProp | FeOs |
|---|---|---|---|---|
| Peng–Robinson: temperature and pressure | 32 | 642 | 1053 | |
| Peng–Robinson: pressure and enthalpy | 112 | 4312 | 89,716 | |
| Peng–Robinson: bubble point | 33 | 302 | 554 | |
| PC-SAFT: temperature and pressure | 161 | | | 468 |
| PC-SAFT: bubble point | 169 | | | 339 |
| GERG-2008: temperature and pressure | 232 | | 507 | |
| GERG-2008: bubble point | 258 | | 374 | |

The others are called from Python, which costs them a few µs a call. Two distillation columns with 66 stages take
20 ms; a plant of ten units with two recycles 14 ms. The browser's file is 4.2 MB, 1.5 MB compressed, a third of it
compounds.

## What it leaves out

Mixed salts, and gases beside a salt; solids in columns and over time; three liquids; momentum in pipes over time; the
size and price of equipment. A column that can't be solved says how near it came, and whether it is known to be out of
reach. The pages above say how far each part was checked against measurements, and where it is weak.

## Licence

The code is MIT OR Apache-2.0. Part of the compounds' data inside it is under the Artistic License 2.0 and CC BY 4.0, which
Cargo's `license` field doesn't say: [NOTICES.md](NOTICES.md) has every source and what it asks of whoever passes it on.
