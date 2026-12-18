"""Public competition instances, encoded outside the solver. No answer hints."""
import argparse
from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from parity import TARGET, require


def solve(model):
    with TemporaryDirectory() as folder:
        path = Path(folder) / "model.json"
        path.write_text(json.dumps(model))
        data = subprocess.check_output([TARGET / "lattice", "solve", path, "--time-ms", "30000", "--seed", "1729"])
        result = json.loads(data)
        require(result["status"] == "optimal", f"unproved: {result['stats']}")
        output = Path(folder) / "result.json"
        output.write_bytes(data)
        subprocess.check_output([TARGET / "lattice", "check", path, output])
        return result["values"]


def linear(terms, lo, hi):
    return {"kind": {"linear": {"terms": terms, "lo": lo, "hi": hi}}}


def magic_sequence(n):
    # MiniZinc Challenge 2008 nmseq. A histogram must equal its own input.
    # If k coordinates are positive, k distinct values occur. Their sum is
    # at least k(k-1)/2 and at most n. Also s[0]=n-k and sum(s[1:])=k.
    k = max(i for i in range(n) if i*(i-1) <= 2*n)
    domains = [{"lo": n-k, "hi": n-1}] + [{"lo": 0, "hi": min(k, n//i)} for i in range(1, n)]
    rows = [linear([(i, 1) for i in range(n)], n, n), linear([(i, i) for i in range(n)], n, n)]
    counts = defaultdict(list)
    for i in range(n):
        options = range(domains[i]["lo"], domains[i]["hi"]+1)
        flags = []
        for v in options:
            flags.append(len(domains))
            counts[v].append((len(domains), 1))
            domains.append({"lo": 0, "hi": 1})
        rows.append({"kind": {"table": {"vars": [i, *flags], "allowed": [
            [v] + [int(other == v) for other in options] for v in options]}}})
    for i in range(n):
        rows.append(linear(counts[i]+[(i, -1)], 0, 0))
    x = solve({"vars": domains, "constraints": rows})[:n]
    require(x == [x.count(i) for i in range(n)], "not a magic sequence")
    print(f"MiniZinc nmseq {n}: verified", flush=True)


# Public ITC-2007 Track 3. The upstream files are not redistributed here.
DIGEST = {
    "comp01": "4b50e0777c3f09d60e4265d72857ce82cfa2a4de4faff344ebdfe66d783ef0ba",
    "comp11": "ff1f4d56a494f59e6733770558bf0fd2ea4cf4de8df6c780c0a637fa333455d2",
}


def itc(folder, name, model_only=False):
    data = (folder / f"{name}.ctt").read_bytes()
    require(hashlib.sha256(data).hexdigest() == DIGEST[name], "unexpected ITC file")
    lines = [line.strip() for line in data.decode().splitlines() if line.strip()]
    header = dict(line.split(": ") for line in lines[:7])
    def records(first, last):
        return [line.split() for line in lines[lines.index(first)+1:lines.index(last)]]

    courses = {c: (t, int(n)) for c, t, n, _, _ in records("COURSES:", "ROOMS:")}
    curricula = [set(v[2:]) for v in records("CURRICULA:", "UNAVAILABILITY_CONSTRAINTS:")]
    rooms = [r for r, _ in records("ROOMS:", "CURRICULA:")]
    periods = int(header["Periods_per_day"])
    slots = range(periods*int(header["Days"]))
    blocked = {(c, int(d)*periods+int(h)) for c, d, h in records("UNAVAILABILITY_CONSTRAINTS:", "END.")}
    teachers = defaultdict(set)
    for c, (t, count) in courses.items():
        teachers[t].add(c)
    # Only the hard rules. Rooms are interchangeable here. A per-period
    # cardinality bound is equivalent to a distinct room for each lecture.
    x = {}
    rows = []
    for c, (_, count) in courses.items():
        cols = []
        for h in slots:
            if (c, h) not in blocked:
                cols.append((len(x), 1))
                x[c, h] = len(x)
        rows.append(linear(cols, count, count))
    for h in slots:
        rows.append(linear([(x[c, h], 1) for c in courses if (c, h) in x], 0, len(rooms)))
        for group in curricula+list(teachers.values()):
            ids = [x[c, h] for c in courses if c in group and (c, h) in x]
            if len(ids) > 1:
                rows.append({"kind": {"at_most_one": ids}})
    model = {"vars": [{"lo": 0, "hi": 1}]*len(x), "constraints": rows, "minimize": []}
    if model_only:
        return model
    values = solve(model)
    scheduled = [(c, h) for (c, h), j in x.items() if values[j]]
    require(Counter(c for c, _ in scheduled) == {c: v[1] for c, v in courses.items()}, "lecture count")
    used = set()
    for h in slots:
        for idx, c in enumerate(c for c, period in scheduled if h == period):
            require((c, h) not in blocked and idx < len(rooms), "room or availability")
            resources = [("room", rooms[idx]), ("teacher", courses[c][0])]
            resources += [("curriculum", i) for i, group in enumerate(curricula) if c in group]
            for resource in resources:
                require((resource, h) not in used, "resource overlap")
                used.add((resource, h))
    print(f"ITC {name}: verified all {len(scheduled)} lectures, hard rules only", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--itc", type=Path, help="directory holding the two public .ctt files")
    args = parser.parse_args()
    for n in (20, 40):
        magic_sequence(n)
    if args.itc:
        for name in DIGEST:
            itc(args.itc, name)
