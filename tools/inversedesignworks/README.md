# InverseDesignWorks

_Formerly **king-ddd**._

A decision engine driven by a workbook. You have a table of past records: things you chose (inputs, such as how
much to spend on each channel and which region) and what came of them (outcomes, such as new customers). You say
which values each input may take and how inputs constrain one another, and what outcome you want. inversedesignworks learns
the outcomes from your records with [TabICL](../priorworks), then searches for new input rows whose predicted
outcomes best meet your goals, and never proposes a row that breaks a rule.

The global `--device auto|cpu|gpu` flag controls TabICL fitting and prediction. The default `auto` uses the CPU
below 200 records (`CARD_ROWS`) and tries a real GPU from 200 records up, falling back to the CPU on failure.
The browser worker uses `auto` with WebGPU. `score` and fresh `run` jobs report the device on stderr. A fresh run
also includes `device` in its JSON summary, and the worker includes it as text in its `done` message.

How it works, in four parts:

- **Inputs and rules.** Each input column has a domain: numeric ranges (one or several) or a set of categories,
  and whether it must be filled, may be left empty, or must stay empty. *Collections* tie inputs together: how
  many of them are filled (say, two or three of the four channels) and what the filled ones must sum to (a budget).
  Sampling enumerates exactly which patterns of filled columns the counts allow, then finds numbers for each with
  a linear program ([microlp](https://crates.io/crates/microlp)), and checks every row against every rule.
- **Outcomes.** A numeric outcome gets a goal band (at least, at most, between, outside); TabICL predicts its
  median and 90% band, and the chance of landing in the goal band is read from them. A categorical outcome gets a
  desired class, and its chance is the predicted probability of that class.
- **Merits.** Computed columns with a small formula language over the numeric inputs and outcomes
  (`[new_customers] / ([email_k] + coalesce([search_k], 0))`; numbers, `+ - * /`, `abs`, `min`, `max`,
  `coalesce`), with their own goal band.
- **Tournament.** Each generation draws or breeds rows, predicts them, scores each by the chance of meeting all
  goals (their mean or product), drops the weakest share and breeds the rest: crossover keeps every linear sum
  (one shared mixing weight), mutation moves toward a feasible corner of the same box, and a third or so of each
  generation are fresh rows, to keep exploring. Everything is seeded: the same plan and seed give the same result.

Workbooks are xlsx, xlsm, xlsb, xls or ods (read with [calamine](https://crates.io/crates/calamine)) or delimited
text (comma, semicolon, tab or bar, whichever the header uses most); results are written as xlsx with
[rust_xlsxwriter](https://crates.io/crates/rust_xlsxwriter). The first row of a sheet names the columns. A table
may have up to 5,000 records and 64 columns.

## The command line

From the root of this repository:

```sh
examples=tools/inversedesignworks/examples
just inversedesignworks cli plan $examples/campaigns.csv > /tmp/my-plan.json     # every column as an input, with its ranges
# edit my-plan.json: roles, goals, collections, tournament (the examples' plan.json is a finished one)
just inversedesignworks cli sample $examples/campaigns.csv --plan $examples/plan.json --count 20 --seed 3
just inversedesignworks cli run $examples/campaigns.csv --plan $examples/plan.json \
    --regressor tools/priorworks/models/regressor-v2-half.json --name campaigns --out /tmp/campaigns
```

Or build it once (`cargo build --release -p inversedesignworks-cli`) and call `target/release/inversedesignworks`. Every command
prints JSON; progress goes to standard error.

`run` saves its result in the just-works store ([docs/store.md](../../docs/store.md)) as `inversedesignworks.run`:
`result.json` (what it prints) and `workbook.xlsx` (the workbook with the best rows on a new sheet, "Survivors").
The TabICL model it fits for each outcome is saved too, through the priorworks library, as a `priorworks.model`
(with the weights as `priorworks.weights`); the run prints their ids under `models` and lists them among what it
was made from, so `priorworks predict <model id> new.csv` predicts with one from a CSV of the input columns. The
same run again finds the saved one. `--out DIR` also writes the result's files to a folder, `--no-store` only
there; `--name` names it. Every file argument also takes an id or `@name`; `list`, `show`, `export`, `rm`, `name`
and `keep` manage the runs.

| Command | What it does |
|---|---|
| `plan BOOK [--sheet N]` | A starting plan: every column an input, with the ranges or classes its records hold. |
| `sample BOOK --plan P [--count N] [--seed S]` | N new input rows that keep every rule, with diagnostics. |
| `evolve BOOK --plan P --parents ROWS.json [--count N] [--seed S]` | N rows bred from parent rows (a JSON array of rows of input values). |
| `score BOOK --plan P --rows ROWS.json --regressor W` | Fit TabICL on the records, then predict and score the given rows. |
| `run BOOK --plan P --regressor W [--classifier W] [--out DIR] [--name N]` | The whole tournament, saved in the store with the models it fitted. |

A plan lists every column of the sheet in order, each with a `role`: `Input`, `Output` (an outcome), `Merit`,
`Id` or `Ignore`. Merits the sheet does not have go at the end. A collection's `columns` count among the inputs
only (0 is the first input). Leave out any field you don't need; the tournament defaults to a population of 48,
10 generations, 1 restart, the top quarter as parents, half reaped each generation, seed 7 and the mean of the
goals. `examples/plan.json` shows each part.

Weights: `--regressor` for numeric outcomes, `--classifier` for categorical ones. Either takes a published TabICL
v2 checkpoint (`.ckpt`), a bundle (`.tirs`), or the `.json` parts list of a split bundle, such as the ones
`just priorworks weights` puts in `tools/priorworks/models/`.

## The library

```rust
use inversedesignworks::{Book, Role, TournamentConfig, WorkRequest, run};

let book = Book::read(&std::fs::read("campaigns.xlsx")?)?;
let dataset = book.dataset(0)?;
let mut columns = dataset.infer_columns();
// ...set roles, goals and domains on `columns`...
let request = WorkRequest { dataset, columns, collections: vec![], tournament: TournamentConfig::default() };
let result = run(&request, Some(regressor_bytes), None, |generation| eprintln!("{:?}", generation.best))?;
```

`sample_result` and `evolve_result` work on the rules alone (`WorkRequest::constraint_request`), with no model;
`Oracle` fits and predicts; `score_candidates` turns predictions into chances; `compile_formula` compiles a merit.
`run_cancellable` takes a callback that stops the tournament between generations; `tournament` runs one with an
`Oracle` already fitted, whose `models()` are priorworks bundles that `priorworks predict` reads.

## In a browser

`just inversedesignworks wasm` builds `pkg/inversedesignworks_wasm.js` and its engine (plain 128-bit SIMD, which every current
browser runs). Load it as a module worker and post it a `WorkRequest` as a JSON string; it fits TabICL and runs the
tournament off the page's thread, posting back `ready`, `status`, one `generation` message per generation, then
`done` with the result or `error` (the protocol is at the top of `crates/inversedesignworks-wasm/src/lib.rs`). It fetches
the 16-bit weights it needs from `weights/` beside it. `read_workbook(bytes, sheet)` reads a workbook into its
sheets, records and inferred columns.

There is no page yet. One needs: a file picker that passes the workbook's bytes to `read_workbook`; an editor
for each column's role, domain and goal, the collections and the tournament settings; the worker, with the weights
(`just priorworks weights`, copied beside it into `weights/`); a view of each generation and of the archive;
and a download of the result as xlsx (which wants a small `export` binding around `Book::to_xlsx`).

## Tests

`just inversedesignworks check` runs what CI runs: formatting, clippy (native and wasm32), the tests and the docs, and
the browser build under Node. The tournament tests use TabICL's tiny test checkpoints from
`tools/priorworks`, so they need no download.

## Threads in the browser

`just inversedesignworks threads` builds `pkg-threaded/`: the same worker on every core (a thread per core, up to 32),
for pages served cross-origin isolated (`Cross-Origin-Opener-Policy: same-origin`,
`Cross-Origin-Embedder-Policy: require-corp`). It runs on the CPU only: WebGPU objects can't be shared between the
threads, so WebGPU stays in `pkg/`. A page picks by the same measurement `auto` uses:

```js
import init, { cardRows } from "./pkg/inversedesignworks_wasm.js";
await init();
const adapter = await navigator.gpu?.requestAdapter();
const gpu = adapter && adapter.info.isFallbackAdapter !== true && records >= cardRows();
const pkg = gpu || !crossOriginIsolated ? "pkg/" : "pkg-threaded/";
const worker = new Worker(pkg + "worker.js", { type: "module" });
```

The whole tournament in Chrome 159 (headless) on an M2 Max, `examples/plan.json` on synthetic tables, median of 5
interleaved runs (1-minute load 3–9):

| Records | `pkg/`, no GPU (1 thread) | `pkg-threaded/` (12 threads) | `pkg/` with WebGPU |
|---|---|---|---|
| 40 | 0.81 s | 0.59 s | 0.81 s (CPU: below `cardRows()`) |
| 100 | 0.97 s | 0.63 s | 0.98 s (CPU: below `cardRows()`) |
| 200 | 1.27 s | 0.73 s | 0.47 s |
| 1,000 | 4.32 s | 1.48 s | 0.68 s |
| 3,000 | 17.17 s | 3.62 s | 1.38 s |

## Licence

MIT OR Apache-2.0, like the rest of just-works. The example data in `examples/` is made up.
