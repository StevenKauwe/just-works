"""Run all fictional packets through shipped entry points, then consult receipts."""
import argparse
import json
import os
import subprocess
import sys
import tempfile
from collections import defaultdict
from datetime import date, timedelta
from pathlib import Path

from fixtures import HERE, FIXTURES, lower

TARGET = Path(os.environ.get("CARGO_TARGET_DIR", HERE.parents[1] / "target")).resolve() / "release"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def replay(packet, assignment, review):
    """Direct member-by-member replay on literal dates, independent of columns and cliques."""
    cal = packet["calendar"]

    def dates(row):
        if "dates" in row:
            return set(row["dates"])
        result = set()
        day = date.fromisoformat(row.get("first_date", cal["start"]))
        while str(day) <= row.get("last_date", cal["end"]):
            if "MTWRFSU"[day.weekday()] in row["days"]:
                result.add(str(day))
            day += timedelta(days=1)
        return result.difference(cal["skip_dates"], row.get("skip_dates", ()))

    rooms = {r["room"]: r for r in packet["rooms"]}
    sections = {s["section"]: s for s in packet["sections"]}
    require(assignment.keys() == sections.keys(), "incomplete roster")
    members = {i: g for g in packet.get("shared_meetings", []) for i in g["members"]}
    occupied = defaultdict(list)
    for c in packet["closures"]:
        for day in dates(c):
            occupied["room", c["room"], day].append((c["start"], c["end"], None))
    confirmed = placed = preferred = 0
    for i, s in sections.items():
        group = members.get(i, {})
        ids = group.get("members", [i])
        leader = ids[0]
        r = assignment[i]
        require(r == assignment[leader], "split shared meeting")
        if s["locked"]:
            require(r == s["current"], "broken lock")
        if r is not None:
            require(r in rooms and s["room_demand"] == "required" and s.get("timing") != "untimed",
                    "invalid booking")
            room = rooms[r]
            require(room["capacity"] >= group.get("approved_seats", s["seats"]), "capacity")
            require(set(map(str.lower, s["required"])) <= set(map(str.lower, room["features"])), "features")
            if i == leader:
                placed += 1
                confirmed += not room.get("provisional") and not any(sections[j].get("provisional") for j in ids)
                preferred += any(r in sections[j].get("preferred_rooms", ()) for j in ids)
        if s.get("timing") == "untimed":
            continue
        if i != leader:
            ref = sections[leader]
            require((s["start"], s["end"], dates(s)) == (ref["start"], ref["end"], dates(ref)), "shared time")
        for day in dates(s):
            resources = []
            if r and i == leader:
                resources.append(("room", r, day))
            if not review and s.get("instructor"):
                resources.append(("person", s["instructor"].lower(), day))
            for k in resources:
                for start, end, owner in occupied[k]:
                    require(owner == leader or s["start"] >= end or s["end"] <= start, f"overlap or closure {k}")
                occupied[k].append((s["start"], s["end"], leader))
    return confirmed, placed, preferred


def run_model(model, wasm):
    """Exercise the native CLI, the Boolean handoff trait, the checker and optionally WASM."""
    data = json.dumps(model, separators=(",", ":")).encode()
    with tempfile.TemporaryDirectory() as folder:
        inp, out = Path(folder) / "model.json", Path(folder) / "solution.json"
        inp.write_bytes(data)
        raw = subprocess.check_output([TARGET / "lattice", "solve", inp, "--seed", "1729", "--time-ms", "60000"])
        out.write_bytes(raw)
        native = json.loads(raw)
        adapter = json.loads(subprocess.check_output([TARGET / "examples/backend"], input=data))
        results = [native, adapter]
        if wasm:
            results.append(json.loads(subprocess.check_output(["node", HERE / "scripts/wasm.mjs", inp, out])))
        checked = None
        if native["values"] is not None:
            checked = json.loads(subprocess.check_output([TARGET / "lattice", "check", inp, out]))
    return results, checked


def check_hints(wasm):
    def command(model):
        return [TARGET / "lattice", "solve", model, "--seed", "1729", "--time-ms", "60000"]

    def solve_hints(model, cases, folder):
        cmd = command(model)
        baseline = json.loads(subprocess.check_output(cmd))
        require(baseline["hint"] is None, "unexpected hint report")
        hint, out = folder / "hint.json", folder / "solution.json"
        for values, report in cases:
            hint.write_text(json.dumps(values))
            raw = subprocess.check_output([*cmd, "--hint", hint])
            answer = json.loads(raw)
            require(answer["hint"] == report, f"wrong hint report for {values}")
            require(answer["status"] == baseline["status"] and answer["tiers"] == baseline["tiers"],
                    "hint changed proof")
            if wasm:
                out.write_bytes(raw)
                subprocess.check_output(["node", HERE / "scripts/wasm.mjs", model, out, hint])

    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        example = HERE / "example.json"
        solve_hints(example, (
            ([1, 0, 0], dict(given=3, feasible=True, objectives=[-1, 0], kept=2)),
            ([0, 0, 0], dict(given=3, feasible=False, objectives=None, kept=1)),
            ([None, 1, None], dict(given=1, feasible=False, objectives=None, kept=0)),
        ), folder)
        hint = folder / "hint.json"
        cmd = command(example)
        for value in ("{", "[1]", "[2,0,0]"):
            hint.write_text(value)
            failed = subprocess.run([*cmd, "--hint", hint], capture_output=True, text=True)
            require(failed.returncode == 1 and failed.stderr.startswith("lattice:") and not failed.stdout,
                    f"accepted invalid hint: {value}")
        hint.write_text("[1,0,0]")
        early = json.loads(subprocess.check_output([*cmd, "--max-nodes", "0", "--hint", hint]))
        require(early["status"] == "feasible" and early["values"] == [1, 0, 0] and early["hint"]["kept"] == 3,
                "lost checked incumbent at zero search budget")

        # Two sections share a room at two times. When the first section's
        # old time is closed to it, both must move; a third remains unchanged.
        closure = folder / "room_closure.json"
        closure.write_text(json.dumps({
            "vars": [dict(lo=0, hi=1)] * 6,
            "constraints": [
                {"kind": {"exactly_one": [i, i + 1]}} for i in (0, 2, 4)
            ] + [
                {"kind": {"at_most_one": [0, 2]}},
                {"kind": {"at_most_one": [1, 3]}},
                {"kind": {"clause": [dict(var=0, positive=False)]}},
            ],
            "minimize": [[[4, -1]]],
        }))
        solve_hints(closure, (
            ([1, 0, 0, 1, 1, 0], dict(given=6, feasible=False, objectives=None, kept=2)),
            ([None, None, 0, 1, 1, 0], dict(given=4, feasible=False, objectives=None, kept=2)),
        ), folder)
    print(f"CLI hint reports, invalid input and room repair passed (WASM parity={wasm})")


def check_case(path, review, wasm, external):
    name = path.name.split(".")[0]
    mode = "review" if review else "strict"
    packet = json.loads(path.read_text())
    model, decode = lower(packet, review)
    results, checked = run_model(model, wasm)
    native, adapter = results[:2]
    # No answer or reference assignment is supplied to either solver.
    receipt = json.loads((FIXTURES / f"{name}.{mode}.receipt.json").read_text())
    require(native["status"] == receipt["status"].lower(), "wrong status")
    if native["status"] == "infeasible":
        require(adapter["status"] == "infeasible" and adapter["core"] == native["core"] and
                len(native["core"]) == 1 and checked is None, "wrong contradiction")
        locks = {s["section"]: s.get("current") if s["locked"] else None for s in packet["sections"]}
        try:
            replay(packet, locks, review)
        except ValueError:
            return False
        raise ValueError("fixed events are feasible")
    require(checked["valid"] and adapter["status"] == "solved", "missing solution")
    expected = replay(packet, receipt["assignment"], review)
    require(expected[1] == receipt["incumbent"], "inconsistent receipt")
    for result in results:
        actual = decode(result["values"])
        scores = replay(packet, actual, review)
        require(scores == expected, f"tier mismatch {scores} vs {expected}")
        if external:
            audit, _ = external(packet, actual, review_instructors=review)
            require(audit["hard_violations"] == 0 and audit.get("placed_meetings", audit["placed"]) == scores[1],
                    "external replay mismatch")
    objectives = checked["objectives"]
    require(len(objectives) == len(model["minimize"]), "missing objectives")
    require(native["tiers"] == [dict(status="optimal", value=v, bound=v) for v in objectives], "unproven tier")
    require(adapter["tiers"] == [dict(status="optimal", value=-v, bound=-v) for v in objectives], "wrong sign")
    return True


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--wasm", action="store_true")
    parser.add_argument("--exact", type=Path, help="optional local Python checker directory")
    args = parser.parse_args()
    check_hints(args.wasm)
    external = None
    if args.exact:
        sys.path.insert(0, str(args.exact.resolve()))
        from check_rooms import replay as external
    files = sorted(FIXTURES.glob("*.packet.json"))
    require(len(files) == 33, "missing packets")
    total = solved = 0
    for path in files:
        for review in (False, True):
            try:
                solved += check_case(path, review, args.wasm, external)
            except Exception as error:
                raise RuntimeError(f"{path.name} review={review}") from error
            total += 1
    print(f"{total} cases, {solved} optimal and replayed, {total-solved} verified infeasible. "
          f"CLI + backend, WASM={args.wasm}, external replay={bool(external)}")
