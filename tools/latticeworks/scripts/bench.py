"""Single-threaded solve timing on identical, preloaded strict Boolean models."""
import argparse
import hashlib
import json
import os
import platform
import statistics
import subprocess
import sys
from importlib.metadata import version
from pathlib import Path
from time import perf_counter

for key in ("OPENBLAS_NUM_THREADS", "OMP_NUM_THREADS", "MKL_NUM_THREADS", "VECLIB_MAXIMUM_THREADS"):
    os.environ[key] = "1"

import highspy
import numpy as np
from ortools.sat.python import cp_model

from fixtures import FIXTURES, lower
from parity import TARGET, replay, require

SECONDS = 60.
EPS = 1e-8
SEED = 1729


def rows(model):
    for row in model["constraints"]:
        (kind, indices), = row["kind"].items()
        require(kind in ("exactly_one", "at_most_one"), "expected cardinality rows")
        yield indices, int(kind == "exactly_one")


def cpsat(model, threads):
    p = cp_model.CpModel()
    xs = [p.new_bool_var("") for _ in model["vars"]]
    for ids, lo in rows(model):
        (p.add_exactly_one if lo else p.add_at_most_one)(xs[j] for j in ids)
    s = cp_model.CpSolver()
    s.parameters.num_search_workers = threads
    s.parameters.linearization_level = 2
    s.parameters.random_seed = SEED
    s.parameters.absolute_gap_limit = 0
    s.parameters.relative_gap_limit = 0
    elapsed, scores = 0., []
    for terms in model["minimize"]:
        expr = cp_model.LinearExpr.weighted_sum([xs[j] for j, _ in terms], [a for _, a in terms])
        p.minimize(expr)
        s.parameters.max_time_in_seconds = max(0., SECONDS - elapsed)
        start = perf_counter()
        status = s.solve(p)
        elapsed += perf_counter() - start
        require(status == cp_model.OPTIMAL, s.status_name(status))
        optimum = s.value(expr)
        require(abs(optimum - s.best_objective_bound) <= EPS, "CP-SAT gap")
        scores.append(optimum)
        p.add(expr == optimum)
    return elapsed, scores, [s.value(x) for x in xs]


def highs(model, threads):
    solver = highspy.Highs()

    def ok(status):
        require(status == highspy.HighsStatus.kOk, str(status))

    for k, value in dict(output_flag=False, threads=threads, random_seed=SEED, mip_abs_gap=0.,
                         mip_rel_gap=0., mip_feasibility_tolerance=EPS,
                         primal_feasibility_tolerance=EPS, dual_feasibility_tolerance=EPS).items():
        ok(solver.setOptionValue(k, value))
    n = len(model["vars"])
    cols = np.arange(n, dtype=np.int32)
    ok(solver.addVars(n, np.zeros(n), np.ones(n)))
    ok(solver.changeColsIntegrality(n, cols, np.ones(n, dtype=np.uint8)))
    starts, indices, lo = [], [], []
    for ids, lower_bound in rows(model):
        starts.append(len(indices))
        indices.extend(ids)
        lo.append(lower_bound)
    ok(solver.addRows(len(lo), lo, np.ones(len(lo)), len(indices), starts, indices, np.ones(len(indices))))
    elapsed, scores = 0., []
    for i, terms in enumerate(model["minimize"]):
        cost = np.zeros(n)
        for j, a in terms:
            cost[j] += a
        ok(solver.changeColsCost(n, cols, cost))
        ok(solver.setOptionValue("time_limit", max(0., SECONDS - elapsed)))
        start = perf_counter()
        status = solver.run()
        elapsed += perf_counter() - start
        ok(status)
        require(solver.getModelStatus() == highspy.HighsModelStatus.kOptimal, str(solver.getModelStatus()))
        x = np.array(solver.getSolution().col_value)
        require(np.all(np.abs(x - np.rint(x)) <= EPS), "fractional HiGHS assignment")
        score = int(np.rint(x) @ cost)
        require(abs(score - solver.getInfo().mip_dual_bound) <= EPS, "HiGHS gap")
        scores.append(score)
        if i+1 < len(model["minimize"]):
            ids = np.flatnonzero(cost)
            ok(solver.addRow(score, score, len(ids), ids, cost[ids]))
    return elapsed, scores, np.rint(x).astype(int).tolist()


def lattice(exe, data, threads):
    result = json.loads(subprocess.check_output([exe, str(threads)], input=data))
    require(result["status"] == "solved", str(result["status"]))
    require(all(t["status"] == "optimal" and t["bound"] == t["value"] for t in result["tiers"]),
            "LatticeWorks gap")
    return result["seconds"], [-t["value"] for t in result["tiers"]], result["values"]


def run(args):
    report = {"platform": platform.platform(), "python": sys.version.split()[0], "threads": args.threads,
              "seed": SEED, "seconds": SECONDS, "gap": 0, "eps": EPS, "cpsat_linearization_level": 2,
              "versions": {p: version(p) for p in ("highspy", "ortools", "numpy")}, "cases": {}}
    solvers = {"latticeworks": lambda m, data: lattice(args.backend, data, args.threads)}
    if args.baseline:
        require(args.threads == 1, 'baseline is single-worker only')
        solvers["baseline"] = lambda m, data: lattice(args.baseline, data, 1)
    if not args.local_only:
        solvers.update(highs=lambda m, _: highs(m, args.threads), cpsat=lambda m, _: cpsat(m, args.threads))
    for name in ("campus", "campus_preferred"):
        packet = json.loads((FIXTURES / f"{name}.packet.json").read_text())
        model, decode = lower(packet)
        data = json.dumps(model, separators=(",", ":")).encode()
        trials = {k: [] for k in solvers}
        order = list(solvers)
        record = {"sha256": hashlib.sha256(data).hexdigest(), "columns": len(model["vars"]),
                  "rows": len(model["constraints"]), "trials_s": trials, "load_start": os.getloadavg()}
        for i in range(args.runs + 1):
            for k in order:
                elapsed, scores, x = solvers[k](model, data)
                _, placed, preferred = replay(packet, decode(x), False)
                actual = [sum(x[j] * a for j, a in expr) for expr in model["minimize"]]
                require(scores == actual == [-placed, -preferred][:len(scores)], "incorrect objectives")
                require(scores == record.setdefault("minima", scores), "disagreement")
                require(elapsed <= SECONDS, "time budget exceeded")
                if i:
                    trials[k].append(round(elapsed, 6))
                print(f"{name} {i} {k} {elapsed:.6f}s {scores}", file=sys.stderr, flush=True)
            order = order[1:] + order[:1]
        record["load_end"] = os.getloadavg()
        record["median_s"] = {k: statistics.median(v) for k, v in trials.items()}
        report["cases"][name] = record
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--threads", type=int, default=1)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--backend", type=Path, default=TARGET / "examples/backend")
    parser.add_argument("--baseline", type=Path, help="another build of the same adapter for interleaved timing")
    parser.add_argument("--local-only", action="store_true")
    print(json.dumps(run(parser.parse_args()), indent=2))
