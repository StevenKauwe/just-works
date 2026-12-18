# LatticeWorks measurements

See the [independent comparison and sensitivity tests](benchmarks/audit/README.md) before applying
these figures to another problem. Across 61 additional cases at two seconds each, LatticeWorks
proved 50, and HiGHS and CP-SAT each proved 60. The campus ratios depend on how the objectives
and rows are presented.

## What improved

The synthetic placement model went from 111 ms to 22 ms on one worker. Adding a preference tier took
1,726 ms in the baseline and 43 ms in the improved solver. Using the machine's parallel pool brought those
times to 16 ms and 34 ms. The larger gain came from changing the simplex work. The parallel pool added
another 29% and 22% reduction in latency respectively.

Median solver-call wall time in milliseconds on the same Apple M2 Max, 12 CPU cores, 32 GiB, macOS 27.2 arm64.
Each solver proved 632 placements on both instances and 61 preferred rooms on the second. The two cases
share the same 31,287 variables and 4,190 input constraints. These results describe one packing model and a
second objective on it. They do not establish performance on general integer optimization or other hardware.

| Strict case | Worker cap | Frozen baseline | LatticeWorks | HiGHS | OR-Tools CP-SAT |
|---|---:|---:|---:|---:|---:|
| campus | 1 | 111.137 | 22.442 | 706.658 | 1,752.406 |
| campus_preferred | 1 | 1,726.425 | 43.349 | 1,218.505 | 37,901.708 |
| campus | 12 | — | 15.883 | 759.803 | 2,102.010 |
| campus_preferred | 12 | — | 33.786 | 1,312.247 | 5,823.065 |

[Single-worker trials](benchmarks/single.json) and [parallel trials](benchmarks/parallel.json) include input
hashes, individual times, versions and load averages. One-minute system load ranged from 1.42 to 3.92
at the case boundaries. The original baseline supports one worker only.

## Protocol

* Release build with pinned Rust 1.99.1 and the workspace release profile. LatticeWorks runs through the
  reference `Solver::solve` adapter. HiGHS 1.16.1 and OR-Tools 9.15.6755 run through their Python bindings
  on Python 3.12.16 with NumPy 2.5.5. Each run has a fresh model. One warmup then three samples per solver
  per case, rotating the order each round. Runs were sequential.
* Same serialized Boolean problem, strict mode, seed 1729, same worker cap per comparison, 60-second
  model budget, zero absolute and relative objective gap. Each solver fixes an optimal tier before proceeding.
  No incumbent hints. Parallel engines can use fewer threads and may vary by run.
* Wall time covers the solver call(s). Rust includes the trait adapter and its internal checking. Python
  model construction and tier-row insertion occur outside the timed calls. All exclude application startup,
  data lowering, JSON I/O and external replay. Browser and service latency require separate measurements.
* HiGHS primal, dual and MIP feasibility tolerances and LatticeWorks LP residual tolerance were 1e-8.
  CP-SAT and LatticeWorks require integral assignments. HiGHS values more than 1e-8 from an integer fail.
  Every result must have the exact same integer objectives, pass independent dated replay, and match its
  proof bound within 1e-8. The solvers differ internally. CP-SAT used linearization level 2 throughout the
  recorded runs. Its default single-worker configuration returned only a feasible incumbent in a separate
  60-second pilot on the preference case.
* Neither the models nor the solvers read expected receipts. Independent parity checks compare with the
  handoff after solving. Reference optimizers are used only by the development benchmark.

## Reproduce

From the workspace root, create a temporary local build of the frozen baseline without switching the current
checkout. The workspace pins the Rust toolchain. The commands assume Python 3.12 is installed.

```sh
scratch=$(mktemp -d)
git archive 7b48fe2e0420d6a2d821d0d208787a1e68fd7b34 | tar -x -C "$scratch"
(cd "$scratch" && CARGO_TARGET_DIR="$scratch/target" cargo build --locked --release -p latticeworks --example backend)
python3.12 -m venv "$scratch/venv"
"$scratch/venv/bin/python" -m pip install highspy==1.16.1 ortools==9.15.6755 numpy==2.5.5
just latticeworks native
cd tools/latticeworks
"$scratch/venv/bin/python" -B scripts/bench.py --runs 3 --threads 1 --baseline "$scratch/target/release/examples/backend"
"$scratch/venv/bin/python" -B scripts/bench.py --runs 3 --threads 12
```

## Why CPU for these solves

Profiling the frozen two-tier solve attributed about 636 ms of the second tier to looking for affected rows,
743 ms to sparse substitutions and 121 ms to choosing a leaving row. The new path partitions the continuous
relaxation without separating coupled integer constraints. It drops constant columns between tiers and, when
dual ratios tie, estimates how much each candidate pivot would repair the other rows' bound violations.
Total pivots on the two-tier case fell from 29,512 to 1,654. The root proved both tiers without integer branching.

The [hardware probe](crates/latticeworks/examples/row_activity.rs) uses the repository's real GPU selection,
queue and wgpu stack. It measures a simple operation favorable to parallel execution, summing the original
110,960 Boolean entries across all 4,190 rows. Each measured GPU pass uses resident inputs, one dispatch,
synchronous readback and a comparison of every integer output with CPU results. Three runs of 200 passes each
gave the following mean times. The cold column includes device creation, shader preparation, upload and the
first verified pass.

| Run | CPU per pass, µs | Metal per pass, µs | Metal cold, ms |
|---|---:|---:|---:|
| 1 | 86.054 | 380.086 | 292.605 |
| 2 | 64.811 | 373.807 | 17.239 |
| 3 | 59.090 | 308.918 | 17.482 |

The solve needs the result of one pivot before choosing the next. The probe measures the cost of that kind
of synchronization for a regular integer workload. It does not time a GPU simplex implementation. Reassess
for a different workload such as batches of independent solves or a different GPU.

From the tool folder, reproduce the probe on a machine with a hardware GPU.

```sh
python3 -B scripts/fixtures.py handoff/fixtures/campus_preferred.packet.json | cargo run --locked --release -p latticeworks --example row_activity
```
