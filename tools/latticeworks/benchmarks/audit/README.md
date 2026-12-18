# LatticeWorks benchmark audit

**The large campus gap reproduces. It depends on the formulation, the constraint order and how often the LP already provides an integer answer.** On 61 additional cases, LatticeWorks finished quickly when it could certify the answer at the root. HiGHS and CP-SAT proved ten more cases each. For a workload with an unknown mix of integer problems, the references are safer choices on these measurements.

Tested on 18 December 2026 with the solver frozen at `9b234a15d6a630c8609490401347b294acd0fd7e`. No solver changes between runs. All times below are milliseconds of wall time on one Apple M2 Max. The campus replay uses the handoff interface. The broader tests call the generic integer model API.

### Follow-up on bounded solves

After freezing the comparison, a checked greedy start was added for bounded, coupled Boolean
packing problems. The [one-run regression pass](recheck-broad.jsonl) retained all 50 proofs
in the main set and [all nine](recheck-scaled.jsonl) in the larger set with the same two-second
budget. On the three large booking cases the first version had no witness. The updated solver
returned feasible plans for 725, 735 and 741 bookings respectively, with no claim of optimality.
The [campus recheck](recheck-campus.jsonl) confirmed both scores. The comparative figures below
retain the original measurements. To repeat the follow-up, append `--solvers lattice --runs 1` to
each broad and scaled command and use `--solvers lattice --runs 3` for the campus control.

## How far the speedup carries

All three engines got the same two-second solver budget per case. Each case counts as proved only when **every one of three trials** finished with an optimal status, a checked witness and a matching bound by the deadline. For the two feasibility problems, a checked solution suffices. Times for comparisons use the median per case. A worker cap is a maximum.

| Worker cap | Solver | Proved out of 61 | Fastest of 50 shared cases | Mean observed ms, all attempts | PAR-2 ms ↓ |
|---:|---|---:|---:|---:|---:|
| 1 | LatticeWorks | 50 | 41 | 388.0 | 748.6 |
| 1 | HiGHS | 60 | 2 | 90.3 | 123.1 |
| 1 | CP-SAT | 60 | 7 | 64.1 | 96.9 |
| 12 | LatticeWorks | 50 | 43 | 387.6 | 748.2 |
| 12 | HiGHS | 60 | 0 | 89.4 | 122.1 |
| 12 | CP-SAT | 60 | 7 | 55.6 | 88.2 |

PAR-2 charges 4,000 ms per missed proof, then averages over all 183 trials per engine. The unpenalized mean includes actual time spent on timeouts. **Both ways of scoring the full set favor the references.** The single-worker LatticeWorks runs returned 177 feasible witnesses out of 183 attempts, including 150 proofs. Each reference returned 183 witnesses and proved 180. No checked assignment, claimed optimum or reported proof bound failed verification.

For the 50 cases all three proved, the geometric mean of the per-case reference time divided by LatticeWorks time was **8.49× for HiGHS and 6.26× for CP-SAT** on one worker. Counting JSON parsing, construction, tier transitions and result serialization gave 8.23× and 7.05×. At 12 workers the solver-call ratios were 8.48× and 7.30×. Excluding misses selects the easier cases. Those ratios overstate the benefit on the whole set.

| Completed by, one worker | 1 ms | 10 ms | 20 ms | 50 ms | 100 ms | 500 ms | 2,000 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| LatticeWorks | 26 | 40 | 43 | 45 | 45 | 49 | 50 |
| HiGHS | 0 | 24 | 36 | 46 | 51 | 59 | 60 |
| CP-SAT | 6 | 24 | 38 | 47 | 55 | 60 | 60 |

These are cutoffs applied to the slowest trial in each two-second experiment. No search parameters changed at the shorter cutoffs. Sub-millisecond results are particularly sensitive to API overhead.

### Which problems benefit

Single worker, solver calls. The last column counts outright LatticeWorks wins among cases that all three proved. All eleven misses for LatticeWorks came from the public files.

| Family | Cases | LW proved | HiGHS proved | CP-SAT proved | LW fastest / shared |
|---|---:|---:|---:|---:|---:|
| Public multidimensional knapsack | 7 | 7 | 7 | 7 | 7 / 7 |
| Public generalized assignment | 10 | 6 | 10 | 10 | 4 / 6 |
| Public set cover | 3 | 3 | 3 | 3 | 3 / 3 |
| MIPLIB 3 binary programs | 9 | 2 | 8 | 8 | 0 / 2 |
| Public ITC hard constraints | 2 | 2 | 2 | 2 | 2 / 2 |
| Generated bipartite matching | 6 | 6 | 6 | 6 | 6 / 6 |
| Generated weighted assignment | 6 | 6 | 6 | 6 | 6 / 6 |
| Generated independent set | 6 | 6 | 6 | 6 | 1 / 6 |
| Generated bounded transport | 6 | 6 | 6 | 6 | 6 / 6 |
| Generated ranked bookings | 6 | 6 | 6 | 6 | 6 / 6 |

LatticeWorks required at most one search node per tier for 29 of the 50 shared cases. On the **31 public cases** the proof counts were 20, 30 and 30. On the 20 shared public cases the paired speed ratios were 4.58× and 3.18×. For the 30 generated cases those ratios rose to 12.82× and 9.85×. CP-SAT won five of six independent sets. On `gap1-2` LatticeWorks found the known optimum but lacked a tight bound after two seconds. HiGHS and CP-SAT proved it in 15.8 and 13.9 ms. On `enigma` and `p0548` LatticeWorks found no witness by the deadline. All three timed out on `stein45`.

The [12-worker log](broad-12.jsonl) shows LatticeWorks used one worker on every broad trial, even with twelve allowed. Its parallel path splits independent LP blocks. Most of the new models are small or connected. Raising the cap did not improve its proof coverage. The [CP-SAT default control](default-1.jsonl) used the same 61 one-worker cases. Default linearization proved 56, including four fewer cases than level 2. The missed cases were three set covers, `p0548` and `stein45`. Other CP-SAT settings stayed fixed.

### Scale and time limit controls

The [15 larger generated cases](scaled-1.jsonl) use the same three seeds, two seconds, one worker and three trials. Proof counts fell to **9 / 15 LW, 13 / 15 HiGHS and 9 / 15 CP-SAT**. Only six cases were common completions. LW won five of those six.

* LW solved all three 1,200-by-1,200 sparse matchings in 70–203 ms, ahead of HiGHS at 168–256 ms. CP-SAT timed out on all three. LW also won all three 500-by-500 sparse cost assignments and two of three 50-by-50 transport cases.
* Both references proved the three 85-vertex independent sets. LW returned solutions without proofs. For the three 1,000-request bookings, LW found no witness, CP-SAT found feasible schedules and HiGHS proved one while finding feasible schedules for the others. The small booking advantage disappeared.

A [ten-second retry](extended-1.jsonl) gave each engine one new run on all eleven cases where any solver missed the original single-worker limit. LW proved only `enigma` (7.02 s), returned nine unproved incumbents and still had no witness on `p0548`. Each reference proved ten cases. All three again missed `stein45`. These are additional attempts on a deliberately difficult subset, excluded from the 61-case score.

## Why the original numbers looked extraordinary

The [old harness](../../scripts/bench.py) ran again unchanged against the same hashed JSON. [One-worker](replay-1.json) and [12-worker](replay-12.json) replays used one warm-up and three timed trials per engine, rotating the order. Each engine proved exactly 632 placements, and then 61 preferred rooms when requested. Both cases have **identical constraints and variables**. There are 31,287 binary decisions, 4,190 rows and only one extra objective in the second case.

| Original trait benchmark | Cap | LW | HiGHS | CP-SAT level 2 |
|---|---:|---:|---:|---:|
| Placement | 1 | 22.62 | 706.64 | 1,752.06 |
| Placement then preference | 1 | 44.07 | 1,227.30 | 38,275.92 |
| Placement | 12 | 16.71 | 906.59 | 2,485.37 |
| Placement then preference | 12 | 35.35 | 1,476.99 | 6,525.11 |

**Timer audit.** Rust included its conversion from the handoff trait to the internal model. The Python reference timers covered `run` or `solve` only, excluding construction, extraction and the insertion of a row to fix the previous optimum. That difference gave the references some advantage. The original comparison also let each solver handle the exact lexicographic problem differently. LatticeWorks used certified row and variable fixings to avoid a dense equality. The reference drivers added the equality and optimized again.

The new [timing control](campus-1.jsonl) measured both a solver-call boundary and the entire conversion from the same JSON bytes to an encoded result. This is **one observation** per cell. The latter includes Python vs Rust adapter and serialization costs.

| One-worker control | LW | HiGHS | CP-SAT level 2 |
|---|---:|---:|---:|
| Placement, solver | 22.32 | 725.97 | 1,798.16 |
| Placement, JSON to result | 26.44 | 760.47 | 1,967.93 |
| Two tiers, solver | 43.73 | 1,237.95 | 38,734.62 |
| Two tiers, JSON to result | 47.92 | 1,275.40 | 38,922.76 |

**Independent optimality check.** [A separate script](../../scripts/certify.py) solved a continuous relaxation with HiGHS. It multiplied each row price by a million and rounded it. For any prices `p` the objective equals `p·(Ax) + (c − Aᵀp)·x`. Taking the minimum of every term over its allowed interval gives a valid lower bound. Python integer arithmetic and upward rounding for integral costs gave −632 and then −61 after fixing the first score. A dated, feasible integer witness attained both. The [LP alone](certificate.json) returned an integral first solution but had 50 fractional columns on the second. Its objective values alone would not establish feasible schedules.

### Same decisions, different presentation

* **One weighted objective.** There are 73 unit preference terms, so maximizing `74 × placed + preferred` preserves the exact lexicographic ranking. One extra placement outweighs every possible change in preferences. All three engines proved 46,829, and replay verified the separate scores. The [one-worker medians](weighted-1.jsonl) were **752.23 ms LW, 673.52 ms HiGHS and 1,718.70 ms CP-SAT**. Compared with two tiers, HiGHS overtook LW and CP-SAT got about 22× faster. LatticeWorks took 39,876 pivots instead of 1,654. The initial basis heuristic looks for disjoint unit-cost packing rows. The weighted costs prevent it from using that shortcut.
* **Row order.** In the [placement permutations](permuted-1.jsonl), changing only row order raised LW to 363–472 ms (median 392). HiGHS took a median 716 ms, CP-SAT 1,916 ms. Changing only variable order gave LW 25–30 ms. Changing both gave 359–434 ms. Each group used one run for each of three seeds, and every witness was mapped back and replayed. The row shuffle changes which disjoint rows are selected first. LW needed 15,804–18,355 pivots instead of 865.
* **Reference settings.** With a ten-second limit, [default CP-SAT linearization](default-campus.jsonl) took 2,779 ms on placement and missed the preference proof. [Disabling presolve](presolve-campus.jsonl) gave 586 ms for CP-SAT level 2 on placement, but it still missed the preference proof. HiGHS with presolve off took 728 and 1,032 ms. Each of those settings was tested once.
* **Combine the controls.** In three more single-worker trials of the same [weighted objective with reference presolve disabled](presolve-weighted.jsonl), CP-SAT took **543.05 ms** and HiGHS **644.85 ms**. Both beat LW's 752.23 ms on that encoding. Counting JSON conversion and extraction gave 723.04, 678.71 and 756.29 ms respectively. With a [12-worker cap and standard settings](weighted-12.jsonl), LW took 332.98 ms, HiGHS 774.64 ms and CP-SAT 2,048.15 ms on the weighted model.
* **Shared decomposition.** [Splitting all engines into the same 24 independent parts](components.json) produced median sums of one-worker solve times of 46.91 ms for LW, 937.25 ms for HiGHS and 16,739.90 ms for CP-SAT. The diagnostic excludes graph splitting and reassembly. Each part kept its local tiers. Every reassembled solution passed the original replay.

Comparing good configurations for each solver, 543 ms versus 44 ms is about **12×**. That comparison allows different encodings of the same mathematical objective. The replay ratio of 868× against CP-SAT applies only to the original two-stage driver, one worker and this particular input. It is especially misleading as a prediction for a user who can choose an equivalent encoding. A production comparison should use each solver's best tested exact formulation for the target problem and include the cost of any conversion.

## Audit method and limits

* Hardware was a 12-core Apple M2 Max, 32 GiB, macOS 27.2 arm64. Release build using Rust 1.99.1. Python 3.12.16, highspy 1.16.1, OR-Tools 9.15.6755 and NumPy 2.5.5. Native CPU only. No cloud, GPU, service or browser timing. No private data.
* [The comparison driver](../../scripts/compare.py) builds fresh models from identical bytes, with a small initialization run per engine, then rotates solver order across trials. Runs were sequential. No target, receipt, warm start or solution hint crossed the solver boundary. Host load was uncontrolled. One-minute load averages ranged from 1.71 to 5.58 at single-worker broad case starts. The 12-worker campus replay includes a 4.93 s HiGHS outlier. Only three repetitions, one machine and a fixed solver seed were used.
* One or twelve allowed workers. Auxiliary BLAS thread pools capped at one. Seed 1729, zero absolute and relative objective gap, CP-SAT level 2 unless labeled otherwise. HiGHS primal, dual and MIP feasibility tolerances and the LW LP residual tolerance were 1e−8. The algorithms use different internal numerics. We require all HiGHS integer values within 1e−8 before rounding, then verify the integer solution exactly. Each tier must meet its bound within 1e−8 to count as proved.
* Calls include every tier and share the same budget. Native LW handles tiers internally. Each reference driver pins the optimum with a linear equality and decrements the remaining time by measured prior calls. The [Rust timing example](../../crates/latticeworks/examples/compare.rs) and both Python bindings also time the wider JSON-to-result boundary. Both timers exclude process startup, pipe latency, external checks and packet lowering. Limits are cooperative. Slight overruns are recorded and count as misses.
* Before timing, the driver reads every variable domain, row, sense and objective back from the HiGHS and CP-SAT models and compares them to the common input. Each returned vector is checked against original domains, cardinalities, linear constraints and objectives using Python integers. The campus checks also replay literal dates and resources independently. Disagreement with a known optimum or another solver's proof aborts the comparison. Raw logs retain objectives, bounds, status, timings, model hashes and LW counters. Rerun to regenerate assignments.
* [Inputs and hashes](inputs.json) cover 17 public source files. The [loader](../../scripts/corpus.py) extracts seven [OR-Library knapsacks](https://people.brunel.ac.uk/~mastjjb/jeb/orlib/mknapinfo.html), ten [generalized assignments](https://people.brunel.ac.uk/~mastjjb/jeb/orlib/gapinfo.html), three [set covers](https://people.brunel.ac.uk/~mastjjb/jeb/orlib/scpinfo.html), nine binary [MIPLIB 3 files](https://miplib2010.zib.de/miplib3/miplib3/) and two public [ITC 2007 curriculum timetables](https://www.eeecs.qub.ac.uk/itc2007/winner/ITC2007_Background_Techreportv2.pdf#page=18). Scores are expressed as minimization. The second knapsack profit uses tenths and decimal MPS rows use integer denominator scaling. Published costs are checks only, including [the set-cover scores](https://www.dei.unipd.it/~fisch/papers/slides/2007%20Utrecht%20%5Blight_robustness%5D.pdf#page=10). ITC exercises hard constraints with interchangeable rooms. It excludes the competition's soft score.
* Generated cases use seeds 101, 313 and 941 with two sizes per family. The public subset was selected for compatibility with the supported constraints. Small instances, related seeds, two previously tested timetables and a single machine limit generalization. The scale, setting, order and longer-budget controls are exploratory and are kept separate from the main 61 cases. This evidence supports a fast path for some workloads. It cannot establish a general solver ranking.

## Reproduce

Start at the repository root with the pinned Rust toolchain and Python 3.12 and curl. Run the commands sequentially. Raw comparison files have one JSON configuration line, then one JSON line per case. Model SHA-256 values should match. Wall times, timeouts, incumbents and parallel search paths can vary.

```sh
scratch=$(mktemp -d)
python3.12 -m venv "$scratch/venv"
py="$scratch/venv/bin/python"
"$py" -m pip install highspy==1.16.1 ortools==9.15.6755 numpy==2.5.5
cargo build --release --locked -p latticeworks --example backend --example compare
cd tools/latticeworks
for cap in 1 12
do
    "$py" -B scripts/bench.py --runs 3 --threads "$cap" > "$scratch/replay-$cap.json"
    "$py" -B scripts/compare.py --inputs "$scratch/inputs" --download --threads "$cap" > "$scratch/broad-$cap.jsonl"
    "$py" -B scripts/results.py "$scratch/broad-$cap.jsonl" --csv "$scratch/broad-$cap.csv"
done
"$py" -B scripts/compare.py --inputs "$scratch/inputs" --variant default --solvers cpsat > "$scratch/default-1.jsonl"
"$py" -B scripts/results.py "$scratch/broad-1.jsonl" --replace-cp "$scratch/default-1.jsonl"
"$py" -B scripts/compare.py --suite scaled > "$scratch/scaled-1.jsonl"
"$py" -B scripts/compare.py --inputs "$scratch/inputs" --runs 1 --seconds 10 --only gap1-2 gap1-4 gap4-1 gap4-2 enigma lseu mod008 p0201 p0282 p0548 stein45 > "$scratch/extended-1.jsonl"
"$py" -B scripts/certify.py
"$py" -B scripts/components.py
"$py" -B scripts/compare.py --suite campus --seconds 60 --runs 1
"$py" -B scripts/compare.py --suite campus --seconds 10 --runs 1 --variant default --solvers cpsat
"$py" -B scripts/compare.py --suite campus --seconds 10 --runs 1 --variant no-presolve --solvers highs cpsat
"$py" -B scripts/compare.py --suite sensitivity --seconds 5 --runs 1 --only rows-101 rows-313 rows-941 cols-101 cols-313 cols-941 both-101 both-313 both-941
for cap in 1 12
do
    "$py" -B scripts/compare.py --suite sensitivity --only weighted --seconds 15 --threads "$cap"
done
"$py" -B scripts/compare.py --suite sensitivity --only weighted --seconds 15 --variant no-presolve --solvers highs cpsat
```

To review the [single-worker trials](broad-1.jsonl) offline with standard Python, run `python3 -B scripts/results.py benchmarks/audit/broad-1.jsonl` from the tool folder. Add `--csv /tmp/lattice-times.csv` to save per-case medians in milliseconds. Blanks mean a proof missed its deadline.
