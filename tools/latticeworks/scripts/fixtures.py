"""Test-only lowering for the supplied fictional packets. Never reads answers."""
import json
from collections import defaultdict
from datetime import date, timedelta
from pathlib import Path

HERE = Path(__file__).resolve().parents[1]
FIXTURES = HERE / "handoff/fixtures"


def lower(packet, review=False):
    cal = packet["calendar"]
    first = date.fromisoformat(cal["start"])
    days = [(first + timedelta(days=i)) for i in
            range((date.fromisoformat(cal["end"]) - first).days + 1)]

    def mask(row):
        if "dates" in row:
            return sum(1 << (date.fromisoformat(d) - first).days for d in row["dates"])
        return sum(1 << i for i, d in enumerate(days)
                   if "MTWRFSU"[d.weekday()] in row["days"]
                   and row.get("first_date", cal["start"]) <= str(d) <= row.get("last_date", cal["end"])
                   and str(d) not in cal["skip_dates"] and str(d) not in row.get("skip_dates", []))

    rooms = {r["room"]: r for r in packet["rooms"]}
    sections = {s["section"]: s for s in packet["sections"]}
    shared = {i: g for g in packet.get("shared_meetings", []) for i in g["members"]}
    leader = {i: shared[i]["members"][0] if i in shared else i for i in sections}
    closures = defaultdict(list)
    for row in packet["closures"]:
        closures[row["room"]].append((row["start"], row["end"], mask(row)))

    constraints, pairs, confirmed, preferred = [], [], [], []
    teachers, occurrences, columns = defaultdict(list), defaultdict(list), defaultdict(dict)

    def add(key, kind, indices):
        constraints.append({"name": key, "kind": {kind: list(indices)}})

    for i, s in sections.items():
        if s.get("timing") == "untimed":
            continue
        bits = mask(s)
        start, end = s["start"], s["end"]
        if not review and s.get("instructor"):
            busy = teachers[s["instructor"].lower()]
            if any(j != leader[i] and bits & m and a < end and start < b for j, m, a, b in busy):
                add("instructor:" + i, "exactly_one", [])
            busy.append((leader[i], bits, start, end))
        if leader[i] != i or s["room_demand"] != "required":
            continue
        group = shared.get(i, {})
        rows = [sections[j] for j in group.get("members", [i])]
        required = {f.lower() for x in rows for f in x["required"]}
        locks = {x["current"] for x in rows if x["locked"]}
        for r, room in rooms.items():
            if locks and locks != {r}:
                continue
            if group.get("approved_seats", s["seats"]) > room["capacity"]:
                continue
            if not required.issubset(f.lower() for f in room["features"]):
                continue
            if any(start < b and a < end and bits & m for a, b, m in closures[r]):
                continue
            j = len(pairs)
            columns[i][r] = j
            pairs.append((i, r))
            if not room.get("provisional") and not any(x.get("provisional") for x in rows):
                confirmed.append(j)
            if any(r in x.get("preferred_rooms", []) for x in rows):
                preferred.append(j)
        add("group:" + i, "exactly_one" if locks else "at_most_one", columns[i].values())
        if columns[i]:
            while bits:
                day = bits & -bits
                occurrences[day].append(i)
                bits -= day

    cliques = set()
    for series in sorted(set(tuple(d) for d in occurrences.values())):
        for t in sorted({sections[i]["start"] for i in series}):
            by_room = defaultdict(list)
            for i in series:
                if sections[i]["start"] <= t < sections[i]["end"]:
                    for r, j in columns[i].items():
                        by_room[r].append(j)
            cliques.update(tuple(v) for v in by_room.values() if len(v) > 1)
    for k, c in enumerate(sorted(cliques)):
        add(f"clique:{k}", "at_most_one", c)

    tiers = [range(len(pairs))]
    if len(confirmed) < len(pairs):
        tiers.insert(0, confirmed)
    if any(s.get("preferred_rooms") for s in sections.values()):
        tiers.append(preferred)
    model = {"vars": [{"lo": 0, "hi": 1}] * len(pairs), "constraints": constraints,
             "minimize": [[[j, -1] for j in vs] for vs in tiers]}

    def decode(values):
        if len(values) != len(pairs) or any(x not in (0, 1) for x in values):
            raise ValueError("malformed solution")
        assigned = {}
        for x, (i, r) in zip(values, pairs):
            if x:
                if i in assigned:
                    raise ValueError("multiple bookings")
                assigned[i] = r
        return {i: assigned.get(j) for i, j in leader.items()}

    return model, decode


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("packet", type=Path)
    parser.add_argument("--review", action="store_true")
    args = parser.parse_args()
    print(json.dumps(lower(json.loads(args.packet.read_text()), args.review)[0], separators=(",", ":")))
