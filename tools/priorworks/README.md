# PriorWorks

_Formerly **tabicl-anywhere**._

[![CI](https://github.com/StevenKauwe/just-works/actions/workflows/ci.yml/badge.svg)](https://github.com/StevenKauwe/just-works/actions/workflows/ci.yml)
[![Licence: MIT OR Apache-2.0](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue.svg)](#licences)

An independent implementation of the TabICL v2 tabular model (classification and regression) in safe Rust
(`#![forbid(unsafe_code)]` in the core). It runs natively on GPU or CPU, and in the
browser as WebAssembly. The published PyTorch implementation is used only as the thing to agree with.

* **Fit** runs the training table through the network once and writes one file (a "bundle"): preprocessing
  numbers, ensemble settings and the key/value cache, laid out in the order prediction reads it.
* **Predict** streams that bundle front to back, a bounded piece at a time, from a file, bytes in memory, or
  anything that serves a byte range (`store::ReadAt`), holding about 12 MB.
* Optional: 16-bit or 8-bit cache, encryption at rest that still streams, a warm in-memory tier with per-tenant
  budgets. Graphics-card support is always built in.

## Try it in your browser

**BrowserTabICL**, at https://stevenkauwe.github.io/tabicl-anywhere/, fits a model on your own CSV table and predicts new rows, entirely in
your browser; nothing is uploaded. `just priorworks web` builds it from `site/` into `dist/`, which any static
host serves as it is (see `site/README.md`).

## Everyday use

`cargo install --path crates/priorworks-cli` (in this folder) installs the command line, `priorworks`;
`priorworks help` lists its commands. `--json` makes `predict`, `fit` and the file commands print JSON.

`convert` and `fit` save what they make in the just-works store ([docs/store.md](../../docs/store.md)) as
`priorworks.weights` and `priorworks.model`, and print its id; `--name` names it, `--out FILE` also writes a plain
file and `--no-store` writes only that. Every file argument takes an id or `@name` as well, and a model in the
store remembers the weights it was fitted with. `list`, `show`, `export`, `rm`, `name` and `keep` manage them.

```
priorworks convert tabicl-classifier-v2-20260212.ckpt --name classifier     # once; no Python needed

priorworks fit @classifier train.csv --target grade --kv i16 --name grades
priorworks predict @grades new.csv --stats > predictions.csv

priorworks keygen key.txt
priorworks seal @grades model.sealed key.txt
priorworks predict model.sealed new.csv --weights @classifier --key key.txt --json
```

With the regression checkpoint the same two commands fit a numeric target and print mean, median and a 5-95% band.
Text columns become categories, empty cells are missing values, more than 10 classes are handled.

Library entry points: `table::{fit_classifier, Classifier, fit_regressor, Regressor}`; `predict::Stats` (atomic
counters for your metrics); `model::ModelBuilder` (load weights that arrive in pieces); `warm::Warm` (the in-memory tier); `store::{ReadAt, Storage, MemStore}` (bring your
own storage); `crypt::Sealed`; `gpu::Gpu`.

## Browser / Node

```
just priorworks wasm               # pkg/web-* and pkg/node-*: the relaxed-SIMD, SIMD and scalar builds
node scripts/test-wasm.cjs              # fits and predicts under Node and compares with the reference
```

```js
const loader = new WeightsBuilder();                       // takes a weight file in pieces, never holding it whole
for (let p = await pieces.read(); !p.done; p = await pieces.read()) loader.push(p.value);   // e.g. response.body.getReader()
const weights = loader.finish();                           // from a published .ckpt: toBundle(bytes, true) first
const fitted = weights.fitClassifier(x, y, rows, features, 8, "i16");   // Uint8Array you can store anywhere
const proba = weights.predictProba(fitted, xNew, newRows);
```

One thread per WebAssembly instance; the page in `site/` runs one worker per ensemble member, and, where the
browser offers WebGPU, one more that fits and predicts on the graphics card (`Card.open()`, then the `...Card`
methods, which return Promises). See `site/README.md`.

## Does it agree with the reference?

`cargo test -p priorworks --release` compares against numbers dumped from the reference (`scripts/dump_*.py`).
Two sets of data:

* **Committed or pinned, always run (CI too):** a tiny randomly initialised TabICL v2 checkpoint with the
  reference's numbers for it (`crates/priorworks/tests/data`, 0.6 MB), compared at full precision (differences about 1e-6, allowed 5e-5 per
  stage and 1e-5 on probabilities); and small tables with the reference's answers from the real weights, run
  with the web page's 16-bit weights in `models/` (`just priorworks weights`; allowed 5e-3 on probabilities, 1% of the targets' spread in
  regression; measured 7e-4 and 0.35%).
* **Generated, about 1.2 GB, not committed (`fixtures/`):** the full-precision published weights and larger tables.
  Without them those tests print `fixtures missing, skipping ...` and pass; CONTRIBUTING.md says how to make them.
  The table below is from these:

| what | worst difference |
|---|---|
| preprocessing (plain / power transform) | 1e-14 / 7e-8 |
| every cached key and value, raw scores | 5e-5 (the reference's own two paths differ by 5e-6) |
| class probabilities, 8-member ensemble, missing cells, skewed columns | 2e-6 |
| 14 and 120 classes (label digits + class tree) | 2e-5 |
| regression: mean, variance, median, quantiles incl. tails | 6e-5 |
| WebAssembly build, probabilities | 2e-6 |
| Rust checkpoint reader vs the Python export | byte-identical |

## Measured (i7-11700K, RTX 3090; 10,000 training rows x 100 features, 10 classes, one ensemble member)

| | priorworks | reference (PyTorch, CPU) |
|---|---|---|
| fit, CPU | 22.7 s, 263 MB peak | 20.5 s (54.6 s on one thread), 6.3 GB peak |
| cache on disk | 531 MB f32 / 287 MB i16 / 164 MB i8 | (in memory) |
| one row, one thread, streamed from disk | 57 ms f32 / 48 ms i16 / 42 ms i8, 12 MB | 31 ms, cache in memory |
| same, 4 reader threads | 40 / 30 / 29 ms, 14-15 MB | 27 ms (16 threads) |
| one row, warm tier (cache held in RAM) | 34 ms f32, 32 ms i16, 22 ms i16 with 4 threads | |
| 64 rows | 174 ms streamed, 145 ms warm | 88 ms (321 ms on one thread) |
| one row, model resident on the card | 8 ms | 16 ms (PyTorch CUDA, same 3090) |
| 64 / 256 / 2,048 rows on the card | 16 / 35 / 240 ms | 16 / 17 / 71 ms (PyTorch CUDA) |
| fit on the card | 2.4 s, 726 MB peak | 1.3 s (PyTorch CUDA) |
| card working memory after 2,048 rows | 1.46 GB, never above its 1.5 GB budget (was about 3 GB, unbounded) | |
| 2,048 rows with a 256 MB working budget | 327 ms (cut into sub-batches) | |
| model in graphics memory | 285 MB (16-bit) | |
| one row from an encrypted i16 cache | 261 ms (116 ms with 8 readers) | n/a |

i16 changes raw scores by 1e-4 and i8 by 1e-2 against f32; both gave the same answer on all 64 test rows.
The card's answers differ from the CPU's by at most 1e-4 in raw score (same answer on all 2,048 test rows), and a
cache fitted on the card predicts the same as one fitted on the CPU to 1e-4.
Low-memory fitting (`--mem`) writes a byte-identical cache and takes about twice as long.

## Graphics card

Every build includes graphics-card support through `jw-device` and wgpu (Vulkan, Metal, DirectX 12 and
WebGPU). The command line takes `--device auto|cpu|gpu`. The default, `auto`, tries a real GPU for every fit
and for predictions of **1,000 new rows or more**. Smaller predictions skip GPU startup. Choose `cpu` to use
the CPU directly or `gpu` to require a card even for a small batch. If the card is unavailable or fails,
`auto` uses the CPU and `gpu` reports an error. A fit with no eligible GPU stage or a model too large for
the card runs on the CPU. Fit and predict report the device and any CPU reason on stderr or in JSON's
`device` field. The card's shaders are written for TabICL v2's attention heads (16, 16 and 64 numbers
wide); a model with others, such as the tiny test checkpoints, is fitted and predicted on the CPU.

On an M2 Max, one ensemble member took these wall times in seconds, including opening the GPU for fit.
Prediction started in a fresh process. Uploading weights took about 140 ms and loading the fitted model
took about 70 ms for 1,000 training rows or 550 ms for 10,000.

| Training table | Fit CPU / GPU | Predict 100 rows CPU / GPU | Predict 2,000 rows CPU / GPU |
|---|---|---|---|
| 200 × 10 | 0.21 / 0.17 | — | — |
| 1,000 × 100 | 1.37 / 0.60 | 0.12 / ~0.25 | 1.75 / ~0.8 |
| 10,000 × 100 | 21.6 / 7.2 | 0.29 / ~0.8 | 3.6 / ~2.2 |

The CLI and page preload fitted models into `gpu::VramTier` for GPU prediction. The card can run all three
stages of fitting and prediction. Label-digit tables keep their column stage on the CPU during fitting.

* One code path for both: everything that waits for the card is `async` and waits in one place; the native,
  blocking functions are `wait::block_on` of the `_async` ones (the top of `src/gpu.rs` explains why).
* Memory, at worst: the tier's budget for fitted models + the card's working-memory budget
  (`Gpu::set_work_budget`, 1.5 GB by default) + about 81 MB of weights per model kind. Batches too large for the
  working budget are cut into sub-batches that run back to back; fitting sizes its batches to it.
  `Gpu::release` frees the idle working buffers, `VramTier::evict` fitted models.
* The tier's budgets hold for what is really on the card, models evicted but still in use by a prediction
  included; a model larger than its tenant's budget is never uploaded and is answered by the CPU. If the card
  fails (out of memory, lost) the CPU answers and `VramTier::fallbacks` / `last_error` say so.
* `cargo test -p priorworks --release` (tests/card.rs, where a GPU is available) compares the card with the CPU: prediction
  of 1, 64 and 300 rows, 14 classes, the 16-bit cache, the regression model (fit and predict), a cache fitted on
  the card; the working budget (never exceeded, sub-batches give the same answers, `release` frees it all); two
  tenants predicting at once from two threads while one is evicted throughout; a model over its tenant's budget.
  Worst differences: probabilities 1e-7 to 9e-5, regression 3e-5 on a spread of 50. Skipped, with a note, where
  there is no graphics adapter.

## Not done yet

* Graphics card: up to 64 rows it matches or beats PyTorch's CUDA build; at 2,048 rows it is 3.4x behind and
  fitting is 1.8x behind. What is left is mostly arithmetic the card does at about a seventh of its peak rate
  (PyTorch uses half precision and the card's matrix hardware, which WGSL cannot reach), plus, in fitting,
  about 0.5 s of copying cells between main and graphics memory. Tried and not kept: holding all attention
  scores in graphics memory between two passes, 4 x 8 register blocks, four queries per invocation in the
  in-context attention. Not tried: folding each layer norm into the matrix after it, half-precision floats where
  the card offers them. In a browser, more than 10 classes is left to the processor by default (the column stage
  then runs on one processor thread beside the card).
* Gradient training (pre-training or fine-tuning).
* Speed on batches: the reference's matrix library is still about 2x ahead on 64 rows.

## Layout

`kern` inner loops (generic over `pulp::Simd`: AVX2, AVX-512, NEON, WebAssembly SIMD) - `store` bundle file and
storage traits - `crypt` sealing - `warm` in-memory tier - `ckpt` checkpoint reader - `model` weights - `nn`
blocks - `fit` / `predict` network passes - `gpu` - `prep` preprocessing and Python-compatible shuffles -
`csv` - `table` classifier and regressor, all in `crates/priorworks`. `crates/priorworks-cli`: the command line.
`crates/priorworks-wasm`: the JavaScript bindings. `site/`: the web page. `scripts/`: the reference dumps
and the Node and browser tests.

## Contributing, security, changes

Building, testing and regenerating the test data: [CONTRIBUTING.md](CONTRIBUTING.md). Reporting a security problem,
and what the encryption does and does not protect: [SECURITY.md](SECURITY.md). Release notes:
[CHANGELOG.md](CHANGELOG.md).

## Licences

* The code is ours, Copyright (c) 2026, Steven Kauwe: MIT OR Apache-2.0, at your option, like the rest of
  just-works ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)).
* The model weights (a half-precision copy of the published TabICL v2 checkpoints, made by
  `just priorworks weights` and shipped with the web page in `dist/weights/`; never committed) are TabICL's,
  Copyright (c) 2025, Soda team @ Inria, and are redistributed under their BSD 3-Clause licence,
  [licenses/LICENSE-TabICL.txt](licenses/LICENSE-TabICL.txt), which the page ships beside them.
* priorworks is an independent implementation. It is not affiliated with or endorsed by the TabICL authors.
