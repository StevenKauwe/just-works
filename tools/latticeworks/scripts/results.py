"""Aggregate proofs, timeouts and paired wall times. All ratios use per-case medians."""
import argparse
import csv
import json
from pathlib import Path
from statistics import geometric_mean, median
from parity import require

SOLVERS = ("lattice", "highs", "cpsat")
COVER = {"scp41": [429], "scp42": [512], "scp43": [516]}


def read(path):
    with path.open() as f:
        config = json.loads(next(f))
        records = [json.loads(line) for line in f]
    require(len({r["name"] for r in records}) == len(records), "duplicate case")
    return config, records


def summarize(record, cfg, solvers=SOLVERS):
    limit = cfg["seconds"]*1000
    name = record["name"]
    optimum = COVER.get(name, record["expected"])
    result = dict(family=record["family"], case=name, variables=record["variables"], rows=record["rows"])
    for solver in solvers:
        sample = [x for x in record["trials"] if x["solver"] == solver]
        require(sorted(t["trial"] for t in sample) == list(range(1, cfg["runs"]+1)), "trials")
        for t in sample:
            if t["status"] == "optimal":
                if optimum is None:
                    optimum = t["obj"]
                require(optimum == t["obj"], f"proof disagreement {name}")
            require(t["request_ns"] >= t["call_ns"] > 0, "bad timing")
        times = [t["call_ns"]/1e6 for t in sample]
        complete = [t["status"] == "optimal" and ms <= limit for t, ms in zip(sample, times)]
        result[solver+"_proved"] = sum(complete)
        result[solver+"_witnesses"] = sum(t["obj"] is not None for t in sample)
        result[solver+"_call"] = median(times) if all(complete) else None
        result[solver+"_request"] = median(t["request_ns"]/1e6 for t in sample) if all(complete) else None
        result[solver+"_par2"] = sum(ms if ok else 2*limit for ok, ms in zip(complete, times))/len(times)
    for t in record["trials"]:
        obj = t["obj"]
        require(obj is None or optimum is None or obj >= optimum, f"conflicting solution {name}")
        if optimum is not None:
            for j, bound in enumerate(t["bounds"]):
                if bound is not None:
                    require(bound <= optimum[j]+cfg["eps"], f"invalid bound {name}")
    return result


def report(rows, metric):
    common = [r for r in rows if all(r[s+"_call"] is not None for s in SOLVERS)]
    def comparisons(s):
        f = s+"_"+metric
        proved = sum(r[s+"_call"] is not None for r in rows)
        wins = sum(r[f] == min(r[v+"_"+metric] for v in SOLVERS) for r in common)
        num = sum(r[s+"_proved"] for r in rows)
        par2 = sum(r[s+"_par2"] for r in rows)/len(rows)
        witnesses = sum(r[s+"_witnesses"] for r in rows)
        p = dict(proved=proved, trials=num, witnesses=witnesses, wins=wins, par2_ms=round(par2, 3))
        if common:
            ratios = [r[f]/r["lattice_"+metric] for r in common]
            p.update(gmean=round(geometric_mean(ratios), 3), median=round(median(ratios), 3),
                     faster=sum(q > 1 for q in ratios))
        return p
    return dict(n=len(rows), shared=len(common), **{s: comparisons(s) for s in SOLVERS})


def groups(rows):
    yield "all", rows
    if len(rows) == 61:
        yield "public", rows[:31]
        yield "generated", rows[31:]
    for f in dict.fromkeys(r["family"] for r in rows):
        yield f, [r for r in rows if r["family"] == f]


def analyze(path, table=None, cp_data=None):
    config, records = read(path)
    if cp_data:
        other, alternate = read(cp_data)
        for attr in ("threads", "seconds", "runs", "seed", "eps", "gap", "versions"):
            require(other[attr] == config[attr], f"different {attr}")
        for r, a in zip(records, alternate, strict=True):
            require(r["sha256"] == a["sha256"], "different input")
            r["trials"] = [t for t in r["trials"] if t["solver"] != "cpsat"] + a["trials"]
        config["variant"] = "CP-SAT " + other["variant"]
    rows = [summarize(r, config) for r in records]
    print(path.name, config)
    for name, group in groups(rows):
        print(name, json.dumps(report(group, "call")))
    print("request", report(rows, "request"))
    if table:
        with table.open("w", newline="") as f:
            writer = csv.DictWriter(f, fieldnames=rows[0], lineterminator="\n")
            writer.writeheader()
            for row in rows:
                writer.writerow({k: round(v, 6) if isinstance(v, float) else v for k, v in row.items()})
    for solver in SOLVERS:
        print(solver, "missed", [r["case"] for r in rows if r[solver+"_call"] is None])
        trials = [[t for t in r["trials"] if t["solver"] == solver] for r in records]
        print("proofs by ms", {ms: sum(all(t["status"] == "optimal" and
              t["call_ns"] <= ms*1e6 for t in ts) for ts in trials)
              for ms in (1, 10, 20, 50, 100, 500, 1000, 2000) if ms <= 1000*config["seconds"]})


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("data", type=Path)
    parser.add_argument("--csv", type=Path)
    parser.add_argument("--replace-cp", type=Path)
    args = parser.parse_args()
    analyze(args.data, args.csv, args.replace_cp)
