"""Audit equivalent integer models, run sequentially, and replay every incumbent."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import subprocess
import sys
from time import perf_counter_ns as clock
from importlib.metadata import version

# bench sets the same BLAS thread caps as the original comparison before imports.
from bench import EPS, SEED, highspy as h, np, cp_model as cp
from corpus import campus, generated, scaled, public, verify_files, permute, weighted, SEEDS
from parity import TARGET, replay, require

SOLVERS = ("lattice", "highs", "cpsat")


def encode(obj):
    return json.dumps(obj, separators=(",", ":"), allow_nan=False).encode()


def matrix(model):
    for row in model["constraints"]:
        (k, arg), = row["kind"].items()
        if k == "linear":
            yield arg["lo"], arg["hi"], arg["terms"]
        else:
            require(k in ("at_most_one", "exactly_one"), k)
            yield int(k == "exactly_one"), 1, [(j, 1) for j in arg]


def ok(code):
    require(code == h.HighsStatus.kOk, str(code))


def highs_model(m, workers, variant):
    p = h.Highs()
    for k, v in dict(output_flag=False, threads=workers, random_seed=SEED, mip_abs_gap=0.,
                     mip_rel_gap=0., mip_feasibility_tolerance=EPS,
                     primal_feasibility_tolerance=EPS, dual_feasibility_tolerance=EPS).items():
        ok(p.setOptionValue(k, v))
    if variant == "no-presolve":
        ok(p.setOptionValue("presolve", "off"))
    n = len(m["vars"])
    cols = np.arange(n, dtype=np.int32)
    ok(p.addVars(n, [x["lo"] for x in m["vars"]], [x["hi"] for x in m["vars"]]))
    if variant != "relax":
        ok(p.changeColsIntegrality(n, cols, np.ones(n, dtype=np.uint8)))
    starts, ids, coefs, lo, hi = [], [], [], [], []
    for a, b, row in matrix(m):
        starts.append(len(ids))
        lo.append(a)
        hi.append(b)
        for j, c in row:
            ids.append(j)
            coefs.append(c)
    ok(p.addRows(len(lo), lo, hi, len(ids), starts, ids, coefs))
    return p, cols


def costs(p, cols, expr):
    cost = np.zeros(len(cols))
    for j, a in expr:
        cost[j] += a
    ok(p.changeColsCost(len(cost), cols, cost))
    return cost


def cp_model(m, workers, variant):
    p = cp.CpModel()
    xs = [p.new_bool_var("") if (x["lo"], x["hi"]) == (0, 1)
          else p.new_int_var(x["lo"], x["hi"], "") for x in m["vars"]]
    for row in m["constraints"]:
        (kind, arg), = row["kind"].items()
        if kind == "linear":
            p.add_linear_constraint(expression(xs, arg["terms"]), arg["lo"], arg["hi"])
        else:
            add = p.add_exactly_one if kind == "exactly_one" else p.add_at_most_one
            add(xs[j] for j in arg)
    s = cp.CpSolver()
    s.parameters.num_search_workers = workers
    s.parameters.random_seed = SEED
    s.parameters.absolute_gap_limit = 0.
    s.parameters.relative_gap_limit = 0.
    if variant != "default":
        s.parameters.linearization_level = 2
    if variant == "no-presolve":
        s.parameters.cp_model_presolve = False
    return p, xs, s


def expression(xs, terms):
    return cp.LinearExpr.weighted_sum([xs[j] for j, _ in terms], [c for _, c in terms])


def preflight(m):
    """Read coefficients/domains back from the two constructed models, off the clock."""
    p, cols = highs_model(m, 1, "")
    q, xs, _ = cp_model(m, 1, "")
    ok(p.ensureRowwise())
    lp = p.getLp()
    expected = [(x["lo"], x["hi"]) for x in m["vars"]]
    require(list(zip(lp.col_lower_, lp.col_upper_)) == expected and
            list(lp.integrality_) == [h.HighsVarType.kInteger]*len(cols), "HiGHS domains")
    require([tuple(x.domain) for x in q.proto.variables] == expected, "CP domains")
    a = lp.a_matrix_
    starts, ids, vals = a.start_, a.index_, a.value_
    require(lp.num_row_ == len(q.proto.constraints) == len(m["constraints"]), "row count")
    for i, ((lo, hi, terms), u, v, r) in enumerate(zip(
            matrix(m), lp.row_lower_, lp.row_upper_, q.proto.constraints, strict=True)):
        terms = sorted((j, c) for j, c in terms if c)
        require((u, v) == (lo, hi) and sorted((ids[j], vals[j]) for j in
                range(starts[i], starts[i+1])) == terms, f"HiGHS row {i}")
        if r.has_linear():
            row = (tuple(r.linear.domain), sorted(zip(r.linear.vars, r.linear.coeffs)))
        else:
            require(r.has_at_most_one() or r.has_exactly_one(), f"CP encoding {i}")
            card = r.exactly_one if r.has_exactly_one() else r.at_most_one
            row = ((int(r.has_exactly_one()), 1), sorted((j, 1) for j in card.literals))
        require(row == ((lo, hi), terms), f"CP row {i}")
    for expr in m["minimize"]:
        costs(p, cols, expr)
        want = sorted((j, c) for j, c in expr if c)
        require([(j, c) for j, c in enumerate(p.getLp().col_cost_) if c] == want, "HiGHS cost")
        q.minimize(expression(xs, expr))
        obj = q.proto.objective
        require(sorted(zip(obj.vars, obj.coeffs)) == want and obj.offset == 0 and
                obj.scaling_factor == 1 and not q.validate(), "CP cost")
    require(not q.validate(), "invalid CP model")


def reference(data, solver, seconds, workers, variant):
    start = clock()
    m = json.loads(data)
    is_cp = solver == "cpsat"
    if is_cp:
        p, xs, s = cp_model(m, workers, variant)
    else:
        p, cols = highs_model(m, workers, variant)
    elapsed = 0
    values, tiers = None, []
    status = "unknown"
    for i, terms in enumerate(m["minimize"] or [[]]):
        left = seconds - elapsed/1e9
        if left <= 0:
            status = "feasible" if values is not None else "unknown"
            break
        if is_cp:
            expr = expression(xs, terms)
            if m["minimize"]:
                p.minimize(expr)
            s.parameters.max_time_in_seconds = left
            call = clock()
            code = s.solve(p)
            elapsed += clock()-call
            require(code in (cp.OPTIMAL, cp.FEASIBLE, cp.UNKNOWN), s.status_name(code))
            optimal = code == cp.OPTIMAL
            found = code != cp.UNKNOWN
            if found:
                values = [s.value(x) for x in xs]
                obj, bound = s.objective_value, s.best_objective_bound
        else:
            cost = costs(p, cols, terms)
            ok(p.setOptionValue("time_limit", left))
            call = clock()
            code = p.run()
            elapsed += clock()-call
            state = p.getModelStatus()
            require(code != h.HighsStatus.kError and state in
                    (h.HighsModelStatus.kOptimal, h.HighsModelStatus.kTimeLimit), str(state))
            optimal = state == h.HighsModelStatus.kOptimal
            sol = p.getSolution()
            found = sol.value_valid
            if found:
                x = np.asarray(sol.col_value)
                require(np.max(np.abs(x-np.rint(x))) <= EPS, "fractional incumbent")
                values = np.rint(x).astype(int).tolist()
                obj, bound = p.getObjectiveValue(), p.getInfo().mip_dual_bound
        status = "optimal" if optimal else ("feasible" if values is not None else "unknown")
        if found and m["minimize"]:
            require(abs(obj-round(obj)) <= EPS, "noninteger objective")
            tiers.append(dict(status=status, value=round(obj),
                              bound=bound if math.isfinite(bound) else None))
        if not optimal:
            break
        require(found, "missing optimum")
        if i+1 < len(m["minimize"]):
            z = round(obj)
            if is_cp:
                p.add(expr == z)
            else:
                ids = np.flatnonzero(cost)
                ok(p.addRow(z, z, len(ids), ids, cost[ids]))
    result = encode(dict(status=status, values=values, tiers=tiers))
    return result, elapsed, clock()-start


def timed(data, solver, seconds, workers, variant):
    if solver != "lattice":
        return reference(data, solver, seconds, workers, variant)
    r = subprocess.run([TARGET/"examples/compare", str(round(1000*seconds)), str(workers), str(SEED)],
                       input=data, capture_output=True, timeout=seconds+10)
    require(r.returncode == 0, r.stderr.decode())
    call, request = map(int, r.stderr.split())
    return r.stdout, call, request

def evaluate(expr, x):
    return sum(x[j]*a for j, a in expr)


def check(m, result, expected, decode=None):
    """Use the original input, Python integers and no optimizer APIs."""
    x = result["values"]
    status = result["status"]
    require(status in ("optimal", "feasible", "unknown"), f"unexpected {status}")
    if x is None:
        require(status == "unknown", "missing witness")
        return None
    require(status != "unknown" and len(x) == len(m["vars"]), "wrong witness shape")
    for v, d in zip(x, m["vars"]):
        require(type(v) is int and d["lo"] <= v <= d["hi"], "bad domain")
    for row in m["constraints"]:
        (k, arg), = row["kind"].items()
        if k == "linear":
            require(arg["lo"] <= evaluate(arg["terms"], x) <= arg["hi"], "violated linear row")
        else:
            require(int(k == "exactly_one") <= sum(x[j] for j in arg) <= 1, "violated cardinality")
    obj = [evaluate(e, x) for e in m["minimize"]]
    if status == "optimal":
        require(len(result["tiers"]) == len(obj), "missing tier")
    for i, t in enumerate(result["tiers"]):
        if t["value"] is not None:
            require(obj[i] == t["value"], "mispriced incumbent")
        if t["status"] == "optimal" or status == "optimal":
            require(t["status"] == "optimal" and t["value"] is not None and
                    t["bound"] is not None and abs(obj[i]-t["bound"]) <= EPS, "proof gap")
    if expected is not None:
        require(obj >= expected and (status != "optimal" or obj == expected),
                f"{status} {obj}, expected {expected}")
    if decode:
        packet, assignment = decode(x)
        _, placed, preferred = replay(packet, assignment, False)
        scores = [-placed, -preferred]
        require(scores[:len(obj)] == obj or obj == [-74*placed-preferred], "packet mismatch")
    return obj


def cases(args):
    if args.suite == "scaled":
        for f, name, m, expected in scaled():
            yield f, name, m, expected, None
        return
    if args.suite == "broad":
        verify_files(args.inputs, args.download)
        for f, name, m, expected in (*public(args.inputs), *generated()):
            yield f, name, m, expected, None
        return
    for name in ("campus", "campus_preferred"):
        m, decode = campus(name)
        if args.suite == "campus":
            yield "original", name, m, [-632, -61][:len(m["minimize"])], decode
        elif name == "campus_preferred":
            yield "scalar", "weighted", weighted(m), [-46829], decode
        else:
            for a, b, label in ((True, False, "rows"), (False, True, "cols"), (True, True, "both")):
                for seed in SEEDS:
                    pm, new = permute(m, seed, a, b)
                    yield label, f"{label}-{seed}", pm, [-632], (
                        lambda x, d=decode, order=new: d([x[v] for v in order]))


def run(args):
    print(json.dumps(dict(suite=args.suite, variant=args.variant, threads=args.threads, seed=SEED,
                          seconds=args.seconds, runs=args.runs, eps=EPS, gap=0,
                          platform=platform.platform(), python=platform.python_version(),
                          versions={p: version(p) for p in ("ortools", "highspy", "numpy")})), flush=True)
    warm = encode(next(generated())[2])
    for s in args.solvers:
        timed(warm, s, 2, args.threads, args.variant)
    for k, (family, name, m, expected, decode) in enumerate(cases(args)):
        if args.only and name not in args.only:
            continue
        data = encode(m)
        m = json.loads(data)
        preflight(m)
        best = expected
        record = dict(name=name, family=family, sha256=hashlib.sha256(data).hexdigest(),
                      variables=len(m["vars"]), rows=len(m["constraints"]), expected=expected,
                      load=round(os.getloadavg()[0], 2), trials=[])
        print(name, file=sys.stderr, end=" ", flush=True)
        for i in range(args.runs):
            start = (k+i) % len(args.solvers)
            for s in args.solvers[start:]+args.solvers[:start]:
                raw, call, request = timed(data, s, args.seconds, args.threads, args.variant)
                result = json.loads(raw)
                obj = check(m, result, best, decode)
                status = result["status"]
                if status == "optimal":
                    best = obj
                record["trials"].append(dict(solver=s, trial=i+1, call_ns=call, request_ns=request,
                    status=status, obj=obj, bounds=[t["bound"] for t in result["tiers"]],
                    **({"stats": result["stats"]} if "stats" in result else {})))
                print(f"{s[0]}{status[0]}{call/1e6:.2f}", file=sys.stderr, end=" ", flush=True)
        for t in record["trials"]:
            require(t["obj"] is None or best is None or t["obj"] >= best, "contradicted proof")
        print(file=sys.stderr, flush=True)
        print(encode(record).decode(), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--inputs", type=Path, default=Path("inputs"))
    parser.add_argument("--download", action="store_true")
    parser.add_argument("--threads", type=int, default=1)
    parser.add_argument("--seconds", type=float, default=2)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--suite", choices=("broad", "scaled", "campus", "sensitivity"), default="broad")
    parser.add_argument("--variant", choices=("standard", "default", "no-presolve"), default="standard")
    parser.add_argument("--only", nargs="+")
    parser.add_argument("--solvers", choices=SOLVERS, nargs="+", default=SOLVERS)
    run(parser.parse_args())
