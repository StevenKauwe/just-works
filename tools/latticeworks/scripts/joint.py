"""Replay synthetic joint room/time decisions against an independent enumeration."""
from itertools import product
import json
import random
import subprocess

from parity import TARGET, require, run_model


def verify(model, literal, courses):
    results, checked = run_model(model, wasm=True)
    # Only now enumerate the three choices for each course using literal times.
    best = min(score for k in product(range(3), repeat=courses) if (score := literal(k)) is not None)
    require(checked and checked["valid"] and checked["objectives"] == best, "wrong joint optimum")
    for result, status, sign in zip(results, ("optimal", "solved", "optimal"), (1, -1, 1), strict=True):
        require(result["status"] == status, "missing proof")
        x = result["values"]
        choices = [x[i:i+3] for i in range(0, courses*3, 3)]
        require(all(sum(row) == 1 for row in choices), "missing or multiple placements")
        require(literal([row.index(1) for row in choices]) == best, "invalid joint schedule")
        require(result["tiers"] == [dict(status="optimal", value=sign*v, bound=sign*v) for v in best],
                "wrong scores or bounds")


def walking(faculty, core):
    data = subprocess.check_output([TARGET/"examples/walking", f"{faculty}/100", f"{core}/100", "--model"])
    model = json.loads(data)

    def score(k):
        # Late West leaves five minutes for a seven-minute walk.
        # Late A followed by early B leaves only 55 minutes.
        if 1 in k or tuple(k) == (2, 0):
            return None
        return [sum(100*d + p*d*d for d in ((0, 400) if j == 0 else (220, 220)))
                for j, p in zip(k, (faculty, core))]

    verify(model, score, 2)
    if faculty == core == 1:
        for v, name in ((2, "pin A late"), (3, "pin B early")):
            model["constraints"].append(dict(name=name, kind=dict(exactly_one=[v])))
        results, checked = run_model(model, wasm=True)
        require(checked is None and results[0]["core_minimal"], "expected a minimal conflict")
        for r in results:
            require(r["status"] == "infeasible" and r["core"] == results[0]["core"], "wrong conflict")
            require({"pin A late", "pin B early", "B at least 60 min after A"} <= set(r["core"]),
                    "unexplained violation")


def moving_endpoints(seed):
    # A and B share a teacher. B and C share a core cohort. C and D have a
    # directed break. Each 45-minute course has three room/time alternatives.
    rng = random.Random(seed)
    routes = {(i, j): (0, 0) if i == j else (rng.randint(60, 450), rng.randint(1, 9))
              for i, j in product(range(5), repeat=2)}
    weights = (seed % 3, (seed // 3) % 3)
    options = [[(t+offset, room) for offset, room in zip((0, 2, 5), rng.sample(range(5), 3))]
               for t in (480, 530, 580, 685)]

    def score(k):
        chosen = [row[j] for row, j in zip(options, k)]
        if not 60 <= chosen[3][0] - chosen[2][0] - 45 <= 65:
            return None
        scores = []
        for i, weight in enumerate(weights):
            start, origin = chosen[i]
            next_start, destination = chosen[i+1]
            d, minutes = routes[origin, destination]
            if start + 45 + minutes > next_start:
                return None
            scores.append(100*d + weight*d*d)
        return scores

    rows = [dict(name=f"course {i}", kind=dict(exactly_one=list(range(i*3, i*3+3)))) for i in range(4)]
    goals = [[], []]
    n = 12
    for i, weight in enumerate(weights):
        for a, b in product(range(3), repeat=2):
            t, r = options[i][a]
            u, s = options[i+1][b]
            d, minutes = routes[r, s]
            x, y = i*3+a, (i+1)*3+b
            if u - t - 45 < minutes:
                rows.append(dict(name=f"travel {x}/{y}", kind=dict(at_most_one=[x, y])))
            elif d:
                # On Boolean domains 0 <= x+y-2z <= 1 means z = x AND y.
                terms = [[x, 1], [y, 1], [n, -2]]
                rows.append(dict(kind=dict(linear=dict(terms=terms, lo=0, hi=1))))
                goals[i].append([n, 100*d + weight*d*d])
                n += 1
    delta = [[9+j, t] for j, (t, _) in enumerate(options[3])]
    delta.extend([6+j, -t-45] for j, (t, _) in enumerate(options[2]))
    rows.append(dict(name="break", kind=dict(linear=dict(terms=delta, lo=60, hi=65))))
    verify(dict(vars=[dict(lo=0, hi=1)]*n, constraints=rows, minimize=goals), score, 4)


if __name__ == "__main__":
    for pair in product((0, 1), repeat=2):
        walking(*pair)
    for seed in range(48):
        moving_endpoints(seed)
    print("Joint room/time checks passed on CLI, backend and WASM (4 weights, 1 conflict, 48 moving cases)")
