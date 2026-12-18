"""An independent bound on the two campus optima, with no MIP proof assumptions."""
import json
from compare import (SEED, EPS, campus, matrix, highs_model, costs, check, clock, encode, timed,
                     h, ok, np, require)

SCALE = 10**6


def lower_bound(m, extra, cost, prices):
    # For any p, c.x = p.(Ax) + (c - p.A).x. Independently minimize
    # each term over its interval, using Python integers throughout.
    reduced = [SCALE*int(c) for c in cost]
    bound = 0
    for (lo, hi, row), value in zip([*matrix(m), *extra], prices, strict=True):
        price = round(SCALE*value)
        bound += min(lo*price, hi*price)
        for j, c in row:
            reduced[j] -= price*c
    for x, r in zip(m["vars"], reduced, strict=True):
        bound += min(x["lo"]*r, x["hi"]*r)
    return -(-bound//SCALE)


def certify():
    m, decode = campus("campus_preferred")
    # Witness checked without consulting either a target or a dual bound.
    raw, _, _ = timed(encode(m), "lattice", 60, 1, "standard")
    x = json.loads(raw)
    scores = check(m, x, None, decode)
    p, cols = highs_model(m, 1, "relax")
    ok(p.setOptionValue("solver", "simplex"))
    extra, proofs = [], []
    for i, expr in enumerate(m["minimize"]):
        cost = costs(p, cols, expr)
        start = clock()
        ok(p.run())
        elapsed = clock()-start
        require(p.getModelStatus() == h.HighsModelStatus.kOptimal, "LP failed")
        sol = p.getSolution()
        bound = lower_bound(m, extra, cost, sol.row_dual)
        require(bound == scores[i], "LP bound does not close the integer gap")
        fractional = sum(abs(v-round(v)) > EPS for v in sol.col_value)
        proofs.append(dict(integer_lower=bound, witness=scores[i], lp=p.getObjectiveValue(),
                           fractional_columns=fractional, lp_ns=elapsed))
        if i+1 < len(scores):
            ids = np.flatnonzero(cost)
            ok(p.addRow(bound, bound, len(ids), ids, cost[ids]))
            extra.append((bound, bound, expr))
    return dict(seed=SEED, price_scale=SCALE, proofs=proofs)


if __name__ == "__main__":
    print(json.dumps(certify(), indent=2))
