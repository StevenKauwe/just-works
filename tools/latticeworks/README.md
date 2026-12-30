# LatticeWorks

LatticeWorks minimizes ordered integer objectives subject to Boolean, bounded integer and interval
constraints. The same safe Rust engine runs natively and in a Web Worker. The assignment checker evaluates
the original model separately. The solver contains no scheduling rules, reference solution or native solver
dependency.

## Hardware and portability

The native CLI and both WASM builds use the [same hardware policy](../../docs/devices.md). One Rust
implementation partitions the linear relaxation into independent components. Rayon runs them in parallel
and merges the results in a fixed order. The full model, including any non-linear constraints across
components, still has to pass the checker. Only integer-certified bounds can prune search.

* **Default `auto`** runs on CPU cores. On an M2 Max the two-tier synthetic benchmark took 43 ms with one
  worker and 34 ms with a 12-worker budget. A sparse row pass took 59–86 µs on CPU and 309–380 µs on
  Metal including readback. See [measurements and limitations](BENCHMARKS.md).
* **Explicit selection** uses the shared `jw-device` choices and `Ran` reports. Use `--device cpu`
  to request CPU execution and `--threads 1` for a single worker. The default pool is sized to the machine.
  `device.threads` reports the maximum worker budget used for a batch of blocks. A connected LP or small
  model stays on one worker. `--device gpu` returns an error. The GPU probe is test-only.
* **Browser execution** uses the repository's `wasm-threaded.sh` build on cross-origin-isolated pages
  and a portable single-worker build elsewhere. Both support the same JSON, limits, callbacks and
  device options. A pool startup failure leaves a `fallback` message alongside the single-worker result.

## Run it

Run these commands from the workspace root with the pinned Rust toolchain, wasm-bindgen CLI, Node 22+ and Python 3.10+ installed.

```sh
just latticeworks check
just latticeworks native
target/release/lattice solve tools/latticeworks/example.json > /tmp/lattice-result.json
target/release/lattice check tools/latticeworks/example.json /tmp/lattice-result.json
```

The example returns `[1,0,1]` with proven minima `[-2,0]`. Use `--seed`, `--time-ms` or `--max-nodes` on
`solve`. A node budget is reproducible. Wall time depends on host load. Output is always JSON on stdout.
`check` accepts a raw values array or a solution object and recomputes every objective. It certifies feasibility
only. The CLI reads plain paths and avoids the store because its TLS dependencies would bring C into the build.

## Model

Use `latticeworks::{Model, Kind, Constraint, Lit, IntervalVar, Limits, Hint, solve, solve_with, solve_hinted, check}`.
[example.json](example.json) shows the serde representation. See [the public types](crates/latticeworks/src/model.rs)
for the complete schema and [the tests](crates/latticeworks/tests/solver.rs) for examples.

* Variable ids index `vars` from zero. Domains are closed integer ranges and Boolean domains are 0 through 1.
  A literal has `var` and `positive`. Every assumption must hold. Every literal in a constraint's optional
  `enforce` list must hold to activate it. Use both directions for equivalence.
* `linear` uses inclusive `lo` and `hi`, with `terms` made of `[variable, coefficient]` pairs. Use equal
  bounds for equality. Also available are `at_most_one`, `exactly_one`, `clause`, `implies`, `all_different`,
  `element` (zero-based constant array), `table` (allowed tuples) and `no_overlap` (half-open intervals with
  a start variable, constant nonnegative size and optional presence literal). Empty intervals occupy no time.
* Each member of `minimize` is a separate expression. Negate coefficients to maximize. Tiers run in order.
  A completed tier is fixed by equality or equivalent tight reduced-cost bounds. Expressions are evaluated
  with checked range limits for i128 intermediates and i64 objective results.
* `optimal` means all tiers are proved, or feasibility was established with no objectives. `feasible` retains
  a checked incumbent on interruption. A running tier reports a lower bound. Later tiers are `not_run`.
  `unknown` means there was no checked solution or proof before the limit. This alone says nothing
  about whether the constraints conflict. A bounded solve of a coupled Boolean packing problem can
  supply a checked greedy plan before optimizing. It never relaxes a hard rule.
* `infeasible` means there is a proof of contradiction. The names in `core` conflict together with
  the unnamed rules, variable domains and assumptions. Duplicate names form one group. An empty core
  is possible. If `core_minimal` is true, dropping any one name from that set restores feasibility
  relative to the unnamed background. Other independent conflicts may exist in the full model. If
  shrinking ran out of budget, `core_minimal` is false and the proven set may contain extra names.
  The handoff trait can express only minimal conflicts and reports `Unknown` in that last case.
* `solve_with` takes an `Observer` for progress, incumbent and cooperative cancellation callbacks.
  Time is checked between pivots, search nodes and propagation passes. Observer callbacks stay on the caller and can be delayed during parallel batches. Use a process deadline for a hard stop.

The search learns clauses over Boolean and integer bounds, backjumps at the first unique implication point,
and tightens the objective after a new incumbent. The internal bounded dual simplex uses a sparse dictionary,
residual and reduced-cost checks, and reuses the basis across domain changes. For any row prices p, the objective
equals `(c - Aᵀp)·x + p·(Ax)`. Rebuilding this identity in fixed-point integer arithmetic gives a safe lower bound
and reduced-cost fixings on both variables and row activities. Ill-scaled, interrupted and infeasible LPs
cannot by themselves establish integer infeasibility. Search falls back to propagation and branching.
A dictionary that fills past 2,000,000 nonzeros is given up, and the
search goes on without it. Large tightly coupled models can still require exponential search.

## Start from a known assignment

A hint is a JSON array in model variable order, with one integer or `null` per variable.
Use `null` to leave a choice unspecified. The length must equal `vars.len()`, and every
supplied integer must be in its original domain; otherwise the solver returns an input error.

```sh
printf '%s\n' '[1, 0, 1]' > /tmp/lattice-hint.json
target/release/lattice solve tools/latticeworks/example.json --hint /tmp/lattice-hint.json
```

In Rust pass `Some(&Hint { values: vec![Some(1), Some(0), None] })` to
`solve_hinted(&model, limits, hint, observer)`; `solve_with` is the same path without a hint.
A complete assignment that satisfies all constraints and assumptions becomes the first incumbent
and produces an ordinary `solution` callback. The solver never emits a complete but infeasible
hint as a solution event. With a partial or infeasible hint it briefly tries to keep suggested
values and fill the gaps before ordinary search. Only a completed, independently checked
assignment can emit an event. That attempt shares the search budget; its restrictions are
discarded before exact search, so it cannot change feasibility or justify an objective proof.
For a changed one-hot choice, use `null` for the whole group if the old choice no longer applies.
The solver retains a checked hint even with a zero-node or zero-time search budget. If there
are no objectives, a checked hint already proves feasibility and no search is needed.

The result has `hint: null` when no hint is passed. Otherwise `hint.given` counts the non-null
entries, `hint.feasible` says whether the supplied assignment was complete and checked feasible,
and `hint.objectives` holds its scores in model tier order (or `null` if it was not feasible).
These fields describe the supplied hint, not the final solution. With no objectives, a feasible
hint has `objectives: []`. The report's `hint.kept` is the number of supplied values that match
the final assignment (or `null` if none was found). It counts variables, not groups or sections,
and is not a tie-breaker.

## Relative times and adjustable penalties

Use the same time units and origin for both endpoints. For example, with minute-valued
`IntervalVar`s, require B to start at least one hour after A ends.

```rust
model.add(model.end_to_start_gap(&a, &b, 60, None)?.named("B follows A"));
```

Use `Some(90)` instead of `None` for an inclusive 60–90 minute window. The method accounts for
A's duration and both presence literals. For time variables or expressions over mutually exclusive
room-and-time choices, use `model.delta_range(&a_ends, &b_starts, 60, None)?`. This constrains
`b_starts − a_ends`. The builder uses the current domains to bound an open upper end. Set domains
before building the row. Callers pair the actual occurrences and choose the date and time origin.

For known costs such as walking distances, supply a rational weight per objective.

```rust
use latticeworks::l2_regularized_costs;

// Append after any higher-priority placement or curriculum objectives.
model.minimize(l2_regularized_costs(&faculty_legs, 1, 100)?);
model.minimize(l2_regularized_costs(&core_legs, 0, 1)?);
```

Each leg is a `(choice_variable, distance)` pair. The weight `p/q` minimizes the sum of
`d + (p/q) × d²` over selected legs. Reported values and bounds are multiplied by `q` to stay
integral. Divide by the corresponding denominator when comparing unscaled scores. `0/1` keeps
ordinary distance. Omit the tier to ignore distance altogether. To adjust an existing tier, replace
its expression in `model.minimize` using the original legs. Calling `minimize` again appends a tier.
The expression stays linear in the choices. Each known distance is squared individually.

The [walking example](crates/latticeworks/examples/walking.rs) jointly assigns rooms and times
to two required courses between fixed neighboring meetings on one synthetic day. A's neighbors
share its instructor. B's neighbors share a core student group. B must start at least an hour
after A ends. Verified travel times are hard constraints even at zero penalty. Run from the
repository root with the faculty weight first, then the core group weight.

```sh
cargo run --locked -p latticeworks --example walking -- 0/1 0/1
cargo run --locked -p latticeworks --example walking -- 0/1 1/100
cargo run --locked -p latticeworks --example walking -- 1/100 1/100
```

Use `--model` after the weights to emit the standard JSON model for the CLI, WASM or Boolean
reference adapter. The application supplies routes, verified travel times and cohort membership.
When both endpoints vary, use one indicator per possible directed pair, true exactly when both
placements are chosen. Count its distance only when the pair is back-to-back. Encode impossible
pairs as hard exclusions. Keep unknown routes distinct from zero distance.

## Worker

`just latticeworks wasm` builds the single-worker package in `pkg/web`. Run `just latticeworks threads`
for `pkg-threaded` with the pinned nightly. Serve these directories and [the worker](web/worker.mjs)
together with WebAssembly MIME support. Cross-origin isolation needs the headers
`Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp`.
Without them only the single-worker package is needed. Keep JSON as strings for integers beyond JS safe precision.

```js
const worker = new Worker("./web/worker.mjs", {type: "module"});
worker.onmessage = ({data}) => console.log(data.id, data.event ?? data.result ?? data.error);
const model = await (await fetch("./example.json")).text();
worker.postMessage({id: 1, model, device: "auto", limits: '{"time_ms":5000}', hint: "[1,0,1]"});
```

To cancel in isolation-enabled browsers, pass a four-byte SharedArrayBuffer as `cancel` and call
`Atomics.store(new Int32Array(cancel), 0, 1)` from the main thread. Otherwise terminate the worker.
The direct wasm-bindgen exports are `solve(model, limits, device, callback?, hint?)` and
`check(model, values)`. Pass the optional hint as JSON text, just like the model. If no callback
is needed, pass `undefined` before the hint.
The callback gets an empty string on cancellation polls and JSON on progress and solutions.

## Fidelity and handoff

[The one-file example adapter](crates/latticeworks/examples/backend/latticeworks.rs) implements the
[reference trait](handoff/solver_trait.rs) in an example target. Its harness takes the Boolean subset as JSON on
stdin, calls `backend().solve(...)` and prints maximizing values and bounds. The consuming service keeps
ownership of its backend selection, packet translation and approval.

`just latticeworks parity` lowers all 33 fictional packets in both modes using only packet data, runs the CLI,
adapter and WASM, checks the assignment on literal dates, and compares statuses and tiers after solving.
Add `--exact /path/to/checker` for another independent replay with a local Python checker. No private
packets are required. The test-only lowering covers the supplied synthetic schema. Never use it for intake.

## Additional checks

Run the following from the tool directory after `just latticeworks check` at the workspace root.

* `python3 -B scripts/browser.py /path/to/chromium` runs the large two-tier model in a disposable headless
  Chromium profile, with isolation off, isolation on, and the threaded package deliberately missing.
* `python3 -B scripts/fidelity.py` solves the [MiniZinc Challenge 2008 magic sequence](https://benchmarks.minizinc.org/problems/nmseq/)
  instances of lengths 20 and 40. The test encodes the histogram identity with allowed tuples and implied
  sum bounds and recounts the result. These are satisfaction cases.
* `python3 -B scripts/fidelity.py --itc /path/to/public-inputs` additionally verifies all hard rules from
  [ITC 2007 Track 3](https://www.eeecs.qub.ac.uk/itc2007/curriculmcourse/report/curriculumtechreport.pdf)
  on [comp01.ctt](https://raw.githubusercontent.com/walacesrocha/Timetabling/master/instancias/comp01.ctt)
  and [comp11.ctt](https://raw.githubusercontent.com/walacesrocha/Timetabling/master/instancias/comp11.ctt).
  Download those public files without changing line endings. The harness checks their SHA-256 digests,
  models lecture counts, conflicts, availability and room supply, assigns distinct rooms within each period
  and replays all 160 and 162 lectures. It does not optimize soft penalties.
* [BENCHMARKS.md](BENCHMARKS.md) gives exact commands, versions, raw trial logs and input hashes for
  comparing the solver with its frozen baseline, HiGHS and OR-Tools CP-SAT.
