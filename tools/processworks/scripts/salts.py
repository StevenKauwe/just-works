#!/usr/bin/env -S uv run --script --locked
# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["chemicals==1.5.2", "numpy==2.6.0"]
# ///
"""Make crates/processworks/src/data/salts.txt: salts in water by Pitzer's equation, and the solids they leave.

    uv run tools/processworks/scripts/salts.py pitzer.dat

`pitzer.dat` comes with PHREEQC version 3 (https://github.com/usgs-coupled/phreeqc3, `database/`), a work of the
U.S. Geological Survey, in the public domain. Taken from it as they are: the coefficients of Pitzer's equation over
temperature and the solubility products that were fitted along with them (Appelo, Applied Geochemistry 55, 62, 2015), and
the volumes of the solids. The volumes of the dissolved salts are worked out from its volumes of the ions at the middle of
the range of concentration.

The heat capacity of a salt at infinite dilution is the sum of its ions', at 25 C, by the equation of Helgeson, Kirkham
and Flowers, `c1 + c2/(T - 228)^2 + w T X`: the ions' constants are those of SUPCRT98 as the open package Reaktoro keeps
them (embedded/databases/reaktoro/supcrt98.yaml), and X, from the permittivity of water, is worked out here. That of a solid
at 25 C is the anhydrous salt's, from its equation in U.S. Geological Survey Bulletin 2131 (1995, public domain), and
41 J/(mol K) for each water in it: between the solids of calcium chloride and its hydrates it is 38 to 50
(https://en.wikipedia.org/wiki/Calcium_chloride).

The temperatures and molalities are where the tests hold the result against measurements, no wider.
"""

import sys
from pathlib import Path

import numpy as np
from chemicals import MW, iapws95_rho
from chemicals.permittivity import permittivity_IAPWS

OUT = Path(__file__).resolve().parent.parent / "crates/processworks/src/data/salts.txt"

# Name, CAS number, formula, ions (how many, charge), temperatures (K) and the highest molality it is used for.
SALTS = [
    ("sodium chloride", "7647-14-5", "NaCl", ("Na+", 1, 1), ("Cl-", 1, 1), 250, 383.15, 7.0),
    ("potassium chloride", "7447-40-7", "KCl", ("K+", 1, 1), ("Cl-", 1, 1), 260, 373.65, 8.0),
    ("calcium chloride", "10043-52-4", "CaCl2", ("Ca+2", 1, 2), ("Cl-", 2, 1), 254, 387.15, 5.5),
    ("magnesium chloride", "7786-30-3", "MgCl2", ("Mg+2", 1, 2), ("Cl-", 2, 1), 256, 376.75, 7.8),
    ("sodium sulfate", "7757-82-6", "Na2SO4", ("Na+", 2, 1), ("SO4-2", 1, 2), 273.15, 376.75, 3.8),
    ("potassium sulfate", "7778-80-5", "K2SO4", ("K+", 2, 1), ("SO4-2", 1, 2), 273.15, 373.65, 1.7),
    ("magnesium sulfate", "7487-88-9", "MgSO4", ("Mg+2", 1, 2), ("SO4-2", 1, 2), 269, 373.65, 5.2),
]
# Name, mineral, salt, water in it, and the temperatures (K) where it is the solid that comes out, with some to spare.
SOLIDS = [
    ("sodium chloride", "Halite", "NaCl", 0, 273.25, 423.15),
    ("potassium chloride", "Sylvite", "KCl", 0, 260, 423.15),
    ("magnesium chloride hexahydrate", "Bischofite", "MgCl2", 6, 270, 373.15),
    ("sodium sulfate decahydrate", "Mirabilite", "Na2SO4", 10, 265, 312),
    ("sodium sulfate", "Thenardite", "Na2SO4", 0, 290, 423.15),
    ("potassium sulfate", "Arcanite", "K2SO4", 0, 265, 423.15),
    ("magnesium sulfate heptahydrate", "Epsomite", "MgSO4", 7, 275, 330),
    ("magnesium sulfate hexahydrate", "Hexahydrite", "MgSO4", 6, 300, 350),
    ("magnesium sulfate monohydrate", "Kieserite", "MgSO4", 1, 333, 373.15),
]
# At 25 C, J/(mol K).
HEAT_SOLID = {"NaCl": 50.5, "KCl": 51.3, "MgCl2": 71.0, "Na2SO4": 127.3, "K2SO4": 130.0, "MgSO4": 95.7}
# c1 (J/(mol K)), c2 (J K/mol) and w (J/mol).
HEAT = {
    "Na+": (76.06512, -124725.04, 138323.04),
    "K+": (30.9616, -74935.44, 80625.68),
    "Ca+2": (37.656, -105520.48, 517393.44),
    "Mg+2": (87.0272, -246521.28, 643164.48),
    "Cl-": (-18.4096, -239073.76, 609190.4),
    "SO4-2": (6.86176, -753036.32, 1316411.9),
}


def floats(words):
    out = []
    for word in words:
        try:
            out.append(float(word))
        except ValueError:
            break
    return out


def six(values):
    return " ".join(f"{v:.10g}" for v in [*values, *[0.0] * (6 - len(values))])


def read(path):
    lines = [line.split("#")[0] for line in Path(path).read_text(errors="replace").splitlines()]
    pairs, block = {}, None
    start = lines.index("PITZER") if "PITZER" in lines else next(i for i, x in enumerate(lines) if x.startswith("PITZER"))
    for line in lines[start + 1 :]:
        words = line.split()
        if not words:
            continue
        if words[0].startswith("-"):
            block = words[0]
        elif block in ("-B0", "-B1", "-B2", "-C0"):
            pairs[block, frozenset(words[:2])] = floats(words[2:])
    solids, volumes = {}, {}
    for i, line in enumerate(lines):
        word = line.strip()
        rows = []
        for after in lines[i + 1 : i + 9]:
            if after.strip() and not after[0].isspace():
                break
            rows.append(after.split())
        if word in {s[1] for s in SOLIDS}:
            get = {r[0].lstrip("-"): floats(r[1:]) for r in rows if r and r[0].lstrip("-") in ("Vm", "analytical_expression")}
            solids[word] = (get["analytical_expression"], get["Vm"][0])
        elif word in {f"{ion} = {ion}" for ion in HEAT}:
            volumes[word.split()[0]] = next(floats(r[1:]) for r in rows if r and r[0] == "-Vm")
    return pairs, solids, volumes


def water(t):
    """Of water at `t` and 1 atm: Born's function (1/bar), the slope of volumes (cm3 (kg/mol)^0.5/mol), Debye's length."""
    p, dp = 101325.0, 1e6
    rho = [iapws95_rho(t, p + d) for d in (0.0, dp)]
    eps = [permittivity_IAPWS(t, r) for r in rho]
    by_p = np.log(eps[1] / eps[0]) / dp
    squeeze = np.log(rho[1] / rho[0]) / dp
    et = eps[0] * t
    a = 1.824829e6 * np.sqrt(rho[0] / 1e3) / et**1.5 * np.log(10) / 3
    slope = 2 * 8.314462618 * t * a * (3 * by_p - squeeze) * 1e6
    return by_p / eps[0] * 1e5, slope, 50.29 * np.sqrt(rho[0] / 1e3 / et)


def heat_capacity(ion):
    """Of an ion at infinite dilution, 25 C and 1 bar, J/(mol K)."""
    t, step = 298.15, 1.0
    born = [-1 / permittivity_IAPWS(x, iapws95_rho(x, 1e5)) for x in (t - step, t, t + step)]
    x = (born[0] - 2 * born[1] + born[2]) / step**2
    c1, c2, w = HEAT[ion]
    return c1 + c2 / (t - 228) ** 2 + w * t * x


def volume(ion, z, strength, t, volumes):
    a1, a2, a3, a4, w, size, i1, i2, i3, i4 = volumes[ion]
    born, slope, length = water(t)
    pb = 1.01325
    v = 41.84 * (a1 * 0.1 + a2 * 100 / (2600 + pb) + a3 / (t - 228) + a4 * 1e4 / (2600 + pb) / (t - 228) - w * 1e5 * born)
    root = np.sqrt(strength)
    return v + z * z / 2 * slope * root / (1 + size * length * root) + (i1 + i2 / (t - 228) + i3 * (t - 228)) * strength**i4


def main():
    pairs, solids, volumes = read(sys.argv[1])
    out = [
        "# Made by scripts/salts.py from the pitzer.dat of PHREEQC 3 (U.S. Geological Survey, public domain).",
        "# salt: name, CAS number, formula, g/mol, ions, charges, T from and to (K), highest molality, b0, b1, b2, c_phi (six",
        "# numbers each), heat capacity at infinite dilution (J/(mol K)), volume in solution (cm3/mol: a cubic in T)",
        "# solid: name, CAS number of the salt, waters in it, T from and to (K), log10 K (six numbers), volume (cm3/mol),",
        "# heat capacity (J/(mol K))",
    ]
    cas = {}
    for name, number, formula, plus, minus, low, high, most in SALTS:
        cas[formula] = number
        ions = frozenset((plus[0], minus[0]))
        blocks = [six(pairs.get((b, ions), [])) for b in ("-B0", "-B1", "-B2", "-C0")]
        heat = sum(n * heat_capacity(ion) for ion, n, _ in (plus, minus))
        strength = 0.25 * most * sum(n * z * z for _, n, z in (plus, minus))
        ts = np.linspace(278.15, min(high, 368.15), 19)
        vs = [sum(n * volume(ion, z, strength, t, volumes) for ion, n, z in (plus, minus)) for t in ts]
        c = np.polyfit(ts, vs, 3)[::-1]
        assert np.abs(np.polyval(c[::-1], ts) - vs).max() < 0.5, (name, np.polyval(c[::-1], ts) - vs)
        print(f"{name}: {vs[4]:.1f} cm3/mol at 25 C")
        row = ["salt", name, number, formula, f"{MW(number):.7g}", f"{plus[1]} {minus[1]}", f"{plus[2]} {minus[2]}"]
        out.append("; ".join([*row, f"{low} {high}", f"{most}", *blocks, f"{heat:.4g}", " ".join(f"{x:.6g}" for x in c)]))
    for name, mineral, formula, waters, low, high in SOLIDS:
        k, v = solids[mineral]
        out.append("; ".join(["solid", name, cas[formula], str(waters), f"{low} {high}", six(k), f"{v:g}", f"{HEAT_SOLID[formula] + 41 * waters:g}"]))
    OUT.write_text("\n".join(out) + "\n")


main()
