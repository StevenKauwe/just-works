"""The downloaded sources of compounds.py: fetched once from a fixed address, checked against a fixed hash, and kept in
target/compound-sources."""

import hashlib
import json
import math
import tarfile
import urllib.request
from collections import defaultdict
from pathlib import Path

CACHE = Path(__file__).resolve().parent.parent / "target/compound-sources"
FEOS = "https://raw.githubusercontent.com/feos-org/feos/81825407bd963c3ef54e7be9d861e1934e026ccd/parameters/"
FILES = {
    "pure.json": (FEOS + "pcsaft/esper2023.json", "sha256:87fdcd8733245d90cd6ad9e9d7d0583bd3f7ffb3c4d67a25197190f289e2a679"),
    "binary.json": (FEOS + "pcsaft/rehner2023_binary.json", "sha256:8b7d008b2bdf7ec49542eb443e36078fbe46e2737775126589c1718dfa13c335"),
    "cp.json": (FEOS + "ideal_gas/burkhardt2025.json", "sha256:4f0399296b25b74f183e7a86ad636f89754a356853a63c3bffe9134bdb57f7c6"),
    "thermo.inp": ("https://raw.githubusercontent.com/nasa/cea/7640d8fc756a503db60090ede94a7079209ce305/data/thermo.inp", "sha256:fa7746572952d74e249e818a82a35c113829742fb421a308e167185528884363"),
    "archive.tgz": ("https://data.nist.gov/od/ds/mds2-2422/ThermoML.v2020-09-30.tgz", "sha256:231161b5e443dc1ae0e5da8429d86a88474cb722016e5b790817bb31c58d7ec2"),
}  # fmt: skip


def fetch(name):
    """The path of one of the files, downloaded if need be."""
    address, wanted = FILES[name]
    path = CACHE / name
    if not path.exists():
        CACHE.mkdir(parents=True, exist_ok=True)
        print(f"downloading {address}")
        part = path.with_suffix(".part")
        with urllib.request.urlopen(address, timeout=60) as source, open(part, "wb") as out:
            while block := source.read(1 << 20):
                out.write(block)
        part.rename(path)
    with open(path, "rb") as f:
        found = "sha256:" + hashlib.file_digest(f, "sha256").hexdigest()
    if found != wanted:
        raise SystemExit(f"{path} is not the file this script was written for: {found}, not {wanted}")
    return path


def fluid_constants():
    """PCP-SAFT constants, their interactions, and ideal-gas heat capacities, by CAS number."""
    read = lambda name: json.loads(fetch(name).read_text())
    pure = {x["identifier"]["cas"]: x for x in read("pure.json")}
    heat = {x["identifier"]["cas"]: x for x in read("cp.json")}
    return pure, read("binary.json"), heat


# Properties kept of the archive's measurements: its name for them, the factor to SI.
KEPT = {
    "Mass density, kg/m3": ("mass_density", 1.0),
    "Vapor or sublimation pressure, kPa": ("vapor_pressure", 1e3),
    "Boiling temperature at pressure P, K": ("boiling_temperature", 1.0),
    "Viscosity, Pa*s": ("liquid_viscosity", 1.0),
    "Thermal conductivity, W/m/K": ("liquid_conductivity", 1.0),
    "Surface tension liquid-gas, N/m": ("surface_tension", 1.0),
    "Critical temperature, K": ("tc", 1.0),
    "Critical pressure, kPa": ("pc", 1e3),
    "Normal boiling temperature, K": ("tb", 1.0),
    "Normal melting temperature, K": ("tm", 1.0),
    "Triple point temperature, K": ("tm", 1.0),
}
BINARY = {
    "Vapor or sublimation pressure, kPa": "p",
    "Boiling temperature at pressure P, K": "t",
    "Mole fraction": "x",
    "Activity coefficient": "gamma",
}


def number(x):
    return float(x) if x not in (None, "") else None


def inner(of):
    """The one entry of a dictionary that isn't the archive's list of its own keys."""
    return next(v for k, v in of.items() if k != "tml_elements")


def phase(x, tag):
    x = x[0] if isinstance(x, list) and x else x
    return (x or {}).get(tag) or ""


def conditions(data):
    """For each row of a data set, what is held or varied and what was measured, as (name, phase, component, value)."""
    varied = {}
    for v in data.get("Variable", []):
        kind = v["VariableID"]
        varied[v["nVarNumber"]] = (inner(kind["VariableType"]), phase(v.get("VarPhaseID"), "eVarPhase"), (kind.get("RegNum") or {}).get("nOrgNum"))
    held = []
    for v in data.get("Constraint", []):
        kind = v["ConstraintID"]
        held.append((inner(kind["ConstraintType"]), phase(v.get("ConstraintPhaseID"), "eConstraintPhase"), (kind.get("RegNum") or {}).get("nOrgNum"), number(v["nConstraintValue"])))
    measured = {}
    for v in data.get("Property", []):
        kind = v["Property-MethodID"]
        measured[v["nPropNumber"]] = (inner(kind["PropertyGroup"])["ePropName"], phase(v.get("PropPhaseID"), "ePropPhase"), (kind.get("RegNum") or {}).get("nOrgNum"))
    for row in data.get("NumValues", []):
        yield (
            held + [(*varied[v["nVarNumber"]], number(v["nVarValue"])) for v in row.get("VariableValue", [])],
            [(*measured[v["nPropNumber"]], number(v["nPropValue"])) for v in row["PropertyValue"]],
        )


def measurements():
    """What the archive has on pure liquids at up to 2 bar, and on vapour over binary liquids, by standard InChI:
    `{inchi: {property: [(T, value, doi)]}}` and `{(inchi, inchi): [(doi, T, p, x1, y1, gamma1, gamma2)]}`; and the pairs
    that it has two liquids of."""
    kept = CACHE / "thermoml-3.json"
    if not kept.exists():
        pure, binary, split = defaultdict(lambda: defaultdict(list)), defaultdict(list), set()
        with tarfile.open(fetch("archive.tgz")) as archive:
            for member in archive:
                if member.isfile() and member.name.endswith(".json"):
                    read_article(json.load(archive.extractfile(member)), member.name.removesuffix(".json").removeprefix("./"), pure, binary, split)
        text = json.dumps({"pure": pure, "binary": [[*k, v] for k, v in binary.items()], "split": sorted(split)})
        kept.write_text(text)
    read = json.loads(kept.read_text())
    return read["pure"], {(a, b): v for a, b, v in read["binary"]}, {frozenset(pair) for pair in read["split"]}


def read_article(article, doi, pure, binary, split):
    names = {c["RegNum"]["nOrgNum"]: c.get("sStandardInChI") for c in article.get("Compound", [])}
    points, vapors = defaultdict(list), defaultdict(list)
    for data in article.get("PureOrMixtureData", []):
        ids = [c["RegNum"]["nOrgNum"] for c in data["Component"]]
        if len(ids) > 2 or not all(names.get(i) for i in ids):
            continue
        if len(ids) == 1:
            series = pure[names[ids[0]]]
            for given, found in conditions(data):
                t = next((v for n, *_, v in given if n.startswith("Temperature")), None)
                p = next((v for n, *_, v in given if n.startswith("Pressure")), None)
                for name, state, _, value in found:
                    if name not in KEPT or value is None:
                        continue
                    prop, k = KEPT[name]
                    if prop == "boiling_temperature":
                        if p:
                            series["vapor_pressure"].append((value, p * 1e3, doi))
                    elif prop in ("tc", "pc", "tb", "tm"):
                        series[prop].append((0.0, value * k, doi))
                    elif t and state == "Liquid" and (prop == "vapor_pressure" or p is None or p < 200):
                        series[prop].append((t, value * k, doi))
            continue
        for given, found in conditions(data):
            if any(state == "Liquid mixture 2" for _, state, *_ in [*given, *found]):
                split.add(tuple(sorted(names[i] for i in ids)))
            row = {"x": {}, "y": {}, "gamma": {}}
            for name, state, which, value in [*given, *found]:
                if name.startswith("Temperature") or name.startswith("Boiling temperature"):
                    row["t"] = value
                elif name.startswith("Pressure") or name.startswith("Vapor or sublimation pressure"):
                    row["p"] = value and value * 1e3
                elif name == "Mole fraction" and state in ("Liquid", "Gas"):
                    row["x" if state == "Liquid" else "y"][which] = value
                elif name == "Activity coefficient":
                    row["gamma"][which] = value
            one, other = sorted(ids, key=lambda i: names[i])
            first = lambda of: of.get(one, 1 - of[other] if of.get(other) is not None else None)
            if row["x"] and row["y"] and bool(row.get("t")) != bool(row.get("p")):
                vapors[names[one], names[other]].append((row.get("t"), row.get("p"), first(row["x"]), first(row["y"])))
            if not row["x"] or not row.get("t") or not (row.get("p") or row["gamma"]):
                continue
            measured = any(n.startswith(("Vapor or", "Boiling")) for n, *_ in found) or row["gamma"] or row["y"]
            if measured:
                points[names[one], names[other]].append((doi, row["t"], row.get("p"), first(row["x"]), first(row["y"]), row["gamma"].get(one), row["gamma"].get(other)))
    # The vapour's composition is a data set of its own, with the temperature or the pressure but not both: it goes to
    # the boiling point of the same liquid.
    near = lambda a, b: a is not None and b is not None and abs(a - b) <= 1e-4 * max(abs(a), 1)
    for pair, rows in points.items():
        for k, (_, t, p, x, y, g, h) in enumerate(rows):
            if y is None:
                y = next((v for u, q, z, v in vapors[pair] if near(x, z) and (near(t, u) or near(p, q))), None)
                rows[k] = (doi, t, p, x, y, g, h)
        binary[pair] += rows


def ideal_gases(names):
    """Enthalpy of formation (J/mol), entropy at 298.15 K and 1 bar (J/(mol K)) and the low-temperature heat capacity
    over R (seven coefficients from T^-2 up, valid to 1000 K) of NASA's species with these names."""
    lines = fetch("thermo.inp").read_text().splitlines()
    found = {}
    for i, line in enumerate(lines):
        name = line.split(" ")[0]
        if name not in names or name in found or not lines[i + 1][:2].strip().isdigit():
            continue
        numbers = lambda text: [float(text[k : k + 16].replace("D", "E")) if text[k : k + 16].strip() else 0.0 for k in range(0, 80, 16)]
        first, second = numbers(lines[i + 3]), numbers(lines[i + 4])
        a, (_, _, _, _, b2) = [*first, *second[:2]], second
        t = 298.15
        entropy = -a[0] / (2 * t * t) - a[1] / t + a[2] * math.log(t) + a[3] * t + a[4] * t**2 / 2 + a[5] * t**3 / 3 + a[6] * t**4 / 4 + b2
        found[name] = (float(lines[i + 1][65:80]), 8.31451 * entropy, a)
    return found
