#!/usr/bin/env -S uv run --script --locked
# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["chemicals==1.5.2", "numpy==2.6.0"]
# ///
"""Make crates/processworks/src/data/melting.txt: how the compounds of compounds.txt melt.

    uv run tools/processworks/scripts/melting.py [--report]

Every number is from ChemSep 8.32 (Artistic License 2.0), as `chemicals` carries it: melting point, heat of fusion, heat
capacities of solid and liquid where they meet, density of the solid there. Handbook values that `chemicals` also has are
never copied: they vote. A melting point more than 2 K, or a heat of fusion more than 8 %, from the nearest of them leaves the
compound out; so does having no handbook to ask.
"""

import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import chemicals
import numpy as np
from chemicals import phase_change

DATA = Path(__file__).resolve().parent.parent / "crates/processworks/src/data"


def value(element, tag, scale=1.0):
    found = element.find(tag)
    return None if found is None else float(found.get("value")) * scale


def curve(element, tag, t):
    """The property at `t`, or `None` where its correlation doesn't reach within 5 K of it."""
    e = element.find(tag)
    if e is None:
        return None
    a, b, c, d, f = (float(x.get("value")) if (x := e.find(k)) is not None else 0.0 for k in "ABCDE")
    lo, hi = (float(e.find(k).get("value")) for k in ("Tmin", "Tmax"))
    if not lo - 5 <= t <= hi + 5:
        return None
    n = e.find("eqno").get("value")
    if n == "16":
        return a + float(np.exp(b / t + c + d * t + f * t * t))
    if n in ("1", "2", "3", "4", "5", "100"):
        return a + t * (b + t * (c + t * (d + t * f)))
    return None


def votes(ask, cas, methods):
    found = [ask(cas, method=m) for m in methods(cas) if not m.startswith("JOBACK")]
    return [x for x in found if x]


def main():
    report = []
    known = {}
    for line in (DATA / "compounds.txt").read_text().splitlines():
        if line and not line.startswith("#"):
            name, cas = line.split("\t")[:2]
            known[cas] = name
    rows = []
    library = Path(chemicals.__file__).parent / "Misc/ChemSep8.32.xml"
    for e in ET.parse(library).getroot().iter("compound"):
        cas = e.find("CAS").get("value")
        if cas not in known:
            continue
        name = known.pop(cas)
        tm, heat = value(e, "NormalMeltingPointTemperature"), value(e, "HeatOfFusionAtMeltingPoint", 1e-3)
        if not tm or not heat:
            report.append(f"{name}: not given")
            continue
        points = votes(chemicals.Tm, cas, chemicals.Tm_methods)
        heats = votes(chemicals.Hfus, cas, phase_change.Hfus_methods)
        if not points or min(abs(tm - x) for x in points) > 2:
            report.append(f"{name}: melts at {tm} K against {points}")
            continue
        if not heats or min(abs(heat / x - 1) for x in heats) > 0.08:
            report.append(f"{name}: {heat:.0f} J/mol against {heats}")
            continue
        solid, liquid = curve(e, "SolidHeatCapacityCp", tm), curve(e, "LiquidHeatCapacityCp", tm)
        step = None
        if solid and liquid:
            step = (liquid - solid) * 1e-3
            # A liquid holds more heat than its solid, by half as much again at most.
            if not 0 <= step <= 0.6 * liquid * 1e-3:
                report.append(f"{name}: heat capacity step {step:.1f} left out")
                step = None
        # A solid's heat capacity at its melting point is some 5 kJ/(kg K) at the most.
        if solid and not 0.4e3 < solid / value(e, "MolecularWeight") < 5e3:
            report.append(f"{name}: solid heat capacity {solid * 1e-3:.1f} left out")
            solid = None
        density = curve(e, "SolidDensity", tm)
        rows.append((f"CAS {cas}", f"{tm:g}", f"{heat:.6g}", "" if step is None else f"{step:.3g}", "" if density is None else f"{density * 1e3:.4g}", "" if solid is None else f"{solid * 1e-3:.4g}"))
    report += [f"{name}: not in ChemSep" for name in known.values()]
    head = "# Made by scripts/melting.py: CAS number, melting point (K), heat of fusion (J/mol), how much more heat the\n# liquid holds there (J/(mol K)), density of the solid there (mol/m3), heat capacity\n# of the solid there (J/(mol K)).\n"
    (DATA / "melting.txt").write_text(head + "".join("\t".join(r) + "\n" for r in sorted(rows)))
    print(len(rows), "compounds")
    if "--report" in sys.argv:
        print("\n".join(report))


main()
