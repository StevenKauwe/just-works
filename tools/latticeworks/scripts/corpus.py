"""Deterministic, solver-neutral inputs for the comparison. No optimization here."""
from collections import defaultdict
from fractions import Fraction
import gzip
import hashlib
from itertools import islice
import json
import math
from pathlib import Path
import random
import subprocess

from fixtures import HERE, FIXTURES, lower
from parity import require
from fidelity import linear, itc

MANIFEST = HERE / "benchmarks/audit/inputs.json"
SEEDS = (101, 313, 941)


def verify_files(folder, download=False):
    for name, item in json.loads(MANIFEST.read_text()).items():
        path = folder / name
        if download and not path.exists():
            folder.mkdir(parents=True, exist_ok=True)
            data = subprocess.check_output(["curl", "--fail", "--silent", "--show-error",
                "--location", "--proto", "=https", "--max-time", "30", "--max-filesize", "1000000",
                item["url"]])
            require(hashlib.sha256(data).hexdigest() == item["sha256"], name)
            path.write_bytes(data)
        require(hashlib.sha256(path.read_bytes()).hexdigest() == item["sha256"], name)


def boolean(n, rows, *tiers):
    return dict(vars=[dict(lo=0, hi=1)]*n, constraints=rows, minimize=list(tiers))


def amo(ids, exactly=False):
    return {"kind": {"exactly_one" if exactly else "at_most_one": list(ids)}}


def numbers(path):
    return iter(map(int, path.read_text().split()))


def public(folder):
    # Pricing and constraints in OR-Library files are laid out row-major.
    it = iter((folder / "mknap1.txt").read_text().split())
    for i in range(1, int(next(it))+1):
        n, m, optimum = int(next(it)), int(next(it)), Fraction(next(it))
        costs = list(map(Fraction, islice(it, n)))
        scale = math.lcm(*(c.denominator for c in costs))
        profit = [(j, -int(scale*c)) for j, c in enumerate(costs)]
        weights = [[(j, w) for j, w in enumerate(map(int, islice(it, n))) if w] for _ in range(m)]
        model = boolean(n, [linear(row, 0, int(next(it))) for row in weights], profit)
        yield "knapsack", f"mk-{i}", model, [-int(optimum*scale)]
    require(next(it, None) is None, "extra knapsack fields")
    for file, optima in [("gap1", [336, 327, 339, 341, 326]), ("gap4", [656, 644, 673, 647, 664])]:
        it = numbers(folder / (file+".txt"))
        require(next(it) == len(optima), file)
        for i, optimum in enumerate(optima, 1):
            m, n = next(it), next(it)
            profit = [(j, -next(it)) for j in range(n*m)]
            weights = [[(a*n+j, next(it)) for j in range(n)] for a in range(m)]
            rows = [amo(range(j, m*n, n), True) for j in range(n)]
            rows.extend(linear(row, 0, next(it)) for row in weights)
            yield "generalized assignment", f"{file}-{i}", boolean(m*n, rows, profit), [-optimum]
        require(next(it, None) is None, "extra assignment fields")
    for name in ("scp41", "scp42", "scp43"):
        it = numbers(folder / (name+".txt"))
        m, n = next(it), next(it)
        cost = [(v, next(it)) for v in range(n)]
        rows = []
        for _ in range(m):
            k = next(it)
            rows.append(linear([(next(it)-1, 1) for _ in range(k)], 1, k))
        require(next(it, None) is None, "extra cover fields")
        yield "set cover", name, boolean(n, rows, cost), None
    for path in sorted(folder.glob("*.mps.gz")):
        if path.name not in json.loads(MANIFEST.read_text()):
            continue
        yield "MIPLIB 3", path.name.split(".")[0], *read_mps(path)
    for name in ("comp01", "comp11"):
        yield "ITC feasibility", name, itc(folder, name, model_only=True), []


def read_mps(path):
    # Use the bundled MPS reader only for parsing. Require pure binary,
    # zero offset and integer cost. Scale decimal rows by their common
    # denominator so the same integers reach all three solvers.
    import highspy as h
    with gzip.open(path, "rt") as f:
        optimum = next(int(Fraction(line.split()[2])) for line in f if line.startswith("*BEST SOLN:"))
    reader = h.Highs()
    reader.silent()
    require(reader.readModel(str(path)) == h.HighsStatus.kOk, path.name)
    reader.ensureRowwise()
    lp = reader.getLp()
    require(lp.offset_ == 0 and lp.sense_ == h.ObjSense.kMinimize, path.name)
    require(len(lp.integrality_) == lp.num_col_ and all(
        k == h.HighsVarType.kInteger and a == 0 and b == 1
        for k, a, b in zip(lp.integrality_, lp.col_lower_, lp.col_upper_)), "binary input required")
    require(all(v == int(v) for v in lp.col_cost_), "nonintegral objective")
    cost = [(j, int(c)) for j, c in enumerate(lp.col_cost_) if c]
    a = lp.a_matrix_
    offsets, ids, values = a.start_, a.index_, a.value_
    rows = []
    for i, (lo, hi) in enumerate(zip(lp.row_lower_, lp.row_upper_)):
        coefs = [(ids[j], Fraction(str(values[j]))) for j in range(offsets[i], offsets[i+1])]
        lo = Fraction(str(lo)) if math.isfinite(lo) else sum(min(c, 0) for _, c in coefs)
        hi = Fraction(str(hi)) if math.isfinite(hi) else sum(max(c, 0) for _, c in coefs)
        scale = math.lcm(lo.denominator, hi.denominator, *(c.denominator for _, c in coefs))
        require(scale <= 10**7, "unexpected decimal precision")
        rows.append(linear([(j, int(scale*c)) for j, c in coefs], int(scale*lo), int(scale*hi)))
    return boolean(lp.num_col_, rows, cost), [optimum]


def matching(n, rng, weighted):
    # Start with a random perfect matching, then add alternative edges.
    perm = list(range(n))
    rng.shuffle(perm)
    left, right, terms = [[] for _ in perm], [[] for _ in perm], []
    for i in range(n):
        for j in sorted(set(rng.sample(range(n), min(12, n))) | {perm[i]}):
            left[i].append(len(terms))
            right[j].append(len(terms))
            terms.append((len(terms), rng.randint(1, 100) if weighted else -1))
    return boolean(len(terms), [amo(vs, weighted) for vs in left+right], terms)


def independent(n, rng):
    rows = [amo((i, j)) for i in range(n) for j in range(i) if rng.random() < .22]
    return boolean(n, rows, [(i, -1) for i in range(n)])


def transport(n, rng):
    # Balanced, bounded integer flows. Row/column totals are compatible
    # by construction. The underlying shipment is never supplied as a hint.
    flow = [[rng.randint(0, 4) for _ in range(n)] for _ in range(n)]
    rows = []
    for i in range(n):
        supply = sum(flow[i])
        demand = sum(row[i] for row in flow)
        rows += [linear([(i*n+j, 1) for j in range(n)], supply, supply),
                 linear([(n*j+i, 1) for j in range(n)], demand, demand)]
    return dict(vars=[dict(lo=0, hi=8)]*(n*n), constraints=rows,
                minimize=[[(v, rng.randint(1, 50)) for v in range(n*n)]])


def booking(n, rng):
    # Alternate venues with overlapping one- or two-slot requests.
    slots, rooms = 8, max(8, n//6)
    rows, use, prefer = [], defaultdict(list), []
    count = 0
    for _ in range(n):
        t = rng.randrange(slots-1)
        length = rng.randint(1, 2)
        choices = rng.sample(range(rooms), min(rooms, rng.randint(2, 10)))
        prefer.append((count, -1))
        rows.append(amo(range(count, count+len(choices))))
        for r in choices:
            for s in range(t, t+length):
                use[s, r].append(count)
            count += 1
    rows += [amo(vs) for vs in use.values() if len(vs)>1]
    return boolean(count, rows, [(i, -1) for i in range(count)], prefer)


def generated():
    for seed in SEEDS:
        for n in (60, 240):
            yield "matching", f"match-{n}-{seed}", matching(n, random.Random(seed), False), [-n]
        for n in (16, 64):
            yield "weighted assignment", f"cost-{n}-{seed}", matching(n, random.Random(seed), True), None
        for n in (24, 55):
            yield "independent set", f"graph-{n}-{seed}", independent(n, random.Random(seed)), None
        for n in (6, 14):
            yield "integer transport", f"flow-{n}-{seed}", transport(n, random.Random(seed)), None
        for n in (40, 120):
            yield "ranked bookings", f"book-{n}-{seed}", booking(n, random.Random(seed)), None


def campus(name):
    packet = json.loads((FIXTURES / (name+".packet.json")).read_text())
    model, decode = lower(packet)
    return model, lambda x: (packet, decode(x))


def weighted(model):
    primary, secondary = model["minimize"]
    scale = 1+sum(abs(c) for _, c in secondary)
    cost = defaultdict(int)
    for v, c in primary:
        cost[v] += c*scale
    for v, c in secondary:
        cost[v] += c
    return dict(model, minimize=[list(cost.items())])


def permute(model, seed, rows, columns):
    rng = random.Random(seed)
    n = len(model["vars"])
    new = list(range(n))
    if columns:
        rng.shuffle(new)
    order = list(model["constraints"])
    if rows:
        rng.shuffle(order)
    result = []
    for c in order:
        (key, ids), = c["kind"].items()
        result.append(dict(c, kind={key: sorted(new[i] for i in ids)}))
    return dict(model, constraints=result, minimize=[sorted((new[v], c) for v, c in expr)
                                                     for expr in model["minimize"]]), new

def scaled():
    """Separate stress tests. Keep the same seeds and increase every generated size."""
    for seed in SEEDS:
        yield "matching", f"match-1200-{seed}", matching(1200, random.Random(seed), False), [-1200]
        yield "weighted assignment", f"cost-500-{seed}", matching(500, random.Random(seed), True), None
        yield "independent set", f"graph-85-{seed}", independent(85, random.Random(seed)), None
        yield "integer transport", f"flow-50-{seed}", transport(50, random.Random(seed)), None
        yield "ranked bookings", f"book-1000-{seed}", booking(1000, random.Random(seed)), None
