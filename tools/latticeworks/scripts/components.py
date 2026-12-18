"""Give all engines the same disjoint subproblems. Diagnostic only, one worker."""
from collections import defaultdict
import hashlib
import json
from compare import SOLVERS, SEED, campus, encode, check, preflight, require, timed


def split(m):
    n = len(m["vars"])
    parent = list(range(n))

    def root(v):
        while v != parent[v]:
            parent[v] = parent[parent[v]]
            v = parent[v]
        return v

    for row in m["constraints"]:
        (k, ids), = row["kind"].items()
        require(k in ("exactly_one", "at_most_one"), "campus rows only")
        for v in ids[1:]:
            parent[root(v)] = root(ids[0])
    columns, rows = defaultdict(list), defaultdict(list)
    for v in range(n):
        columns[root(v)].append(v)
    for row in m["constraints"]:
        (k, ids), = row["kind"].items()
        if ids:
            rows[root(ids[0])].append(row)
        else:
            require(k == "at_most_one", "empty equality")
    for key, ids in columns.items():
        local = {v: j for j, v in enumerate(ids)}
        sub = dict(vars=[m["vars"][v] for v in ids], constraints=[], minimize=[])
        for row in rows[key]:
            (k, vs), = row["kind"].items()
            sub["constraints"].append(dict(row, kind={k: [local[v] for v in vs]}))
        for expr in m["minimize"]:
            terms = [[local[v], a] for v, a in expr if v in local]
            if terms:
                sub["minimize"].append(terms)
        require(sub["minimize"] and len(sub["minimize"][0]) == len(ids), "missing primary")
        preflight(sub)
        yield ids, sub, encode(sub)


def run():
    m, decode = campus("campus_preferred")
    parts = list(split(m))
    report = dict(seed=SEED, threads=1, seconds=60, sizes=[len(ids) for ids, _, _ in parts],
                  sha256=hashlib.sha256(encode(m)).hexdigest(), trials=[])
    for i in range(4):
        for solver in SOLVERS[i % 3:]+SOLVERS[:i % 3]:
            x = [None]*len(m["vars"])
            totals = [0]*len(m["minimize"])
            call = request = 0
            for ids, sub, data in parts:
                raw, ns, total = timed(data, solver, 60-call/1e9, 1, "standard")
                call += ns
                request += total
                result = json.loads(raw)
                require(result["status"] == "optimal" and call <= 60e9, "incomplete proof")
                for j, value in enumerate(check(sub, result, None)):
                    totals[j] += value
                for v, value in zip(ids, result["values"], strict=True):
                    x[v] = value
            tiers = [dict(value=z, bound=z, status="optimal") for z in totals]
            check(m, dict(status="optimal", values=x, tiers=tiers), [-632, -61], decode)
            if i:
                report["trials"].append(dict(solver=solver, trial=i, call_ns=call,
                                              request_ns=request, obj=totals))
    return report


if __name__ == "__main__":
    print(json.dumps(run(), indent=2))
