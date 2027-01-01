#!/usr/bin/env -S uv run --script --locked
# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["chemicals==1.5.2", "thermo==0.6.1", "CoolProp==8.2.0", "numpy==2.6.0", "scipy==1.18.1", "rdkit==2026.9.3", "feos==0.12.0", "si-units==0.11.5"]
# ///
"""Make the compound database, crates/processworks/src/data/*.txt, from openly licensed sources.

    uv run tools/processworks/scripts/compounds.py [--report]

Sources, in the order they are tried for a property:

  c  CoolProp (MIT): reference equations of state, sampled and fitted to one of the crate's curves.
  s  ChemSep 8.32 (Artistic License 2.0): its own equation; S when refitted to another one. A curve whose constants are
     those that a closed handbook prints is passed over (see `copied`).
  m  Measurements in the ThermoML/Data Archive of the NIST Thermodynamics Research Center (doi 10.18434/mds2-2422,
     free to use and change with a notice), fitted here. They also take the place of a ChemSep curve they contradict.
  f  PCP-SAFT with the constants in FeOs (MIT; Esper, Bauer, Rehner and Gross 2023), evaluated and fitted: vapour
     pressure, density and heat of vaporisation. Its critical temperatures, 2 to 3 % high as in every such equation, are
     corrected by how far off they are for the compounds above. Heat capacities of the ideal gas: Burkhardt et al. 2025.
  n  NASA's CEA (Apache-2.0): enthalpies and entropies of formation, heat capacities of small molecules.
  j  Critical point and heat capacity of the ideal gas from Joback's groups, as `thermo` has them. Estimates.
  e  Estimates: the critical volume from Lee and Kesler's Zc = 0.2905 - 0.085 omega, scaled to the liquid density where
     that is PCP-SAFT's; and where no source has them, the gas's viscosity (Lucas) and conductivity (Eucken), and for
     compounds without hydrogen bonds the surface tension (Brock and Bird) and the liquid's conductivity (Sato and Riedel).
  -  UNIFAC 2.0: Hayer, Wendel, Mandt, Hasse and Jirasek 2025, doi 10.1016/j.cej.2024.158667, CC BY 4.0, as `thermo`
     carries it. The original tables are not used: the databank that publishes them gives no open licence.
  d  Derived from the data chosen above: the acentric factor (by its definition), the boiling point.

Values in handbooks and papers that `chemicals` and `thermo` also carry (CRC, Perry, VDI, NIST, IUPAC, DDBST and others)
have no open licence and are never copied. They only vote on whether a value is wrong; a value that loses is replaced by
the next source's, never edited. What no source gets right is left out, or marked, and reported.

The downloads go to target/compound-sources (190 MB). sources.py reads them, mixtures.py fits pairs to measurements.
"""

import csv
import itertools
import json
import math
import re
import statistics
import sys
import warnings
import xml.etree.ElementTree as ET
from collections import Counter, defaultdict
from pathlib import Path

import chemicals
import CoolProp.CoolProp as CP
import feos
import numpy as np
import si_units as si
import thermo
import thermo.unifac
from chemicals import COSTALD, Brock_Bird, Eucken_modified, Letsou_Stiel, Lucas_gas, Sato_Riedel, heat_capacity, reaction, search_chemical, simple_formula_parser
from CoolProp import AbstractState
from rdkit import Chem
from scipy.optimize import brentq, least_squares, nnls
from thermo import EnthalpyVaporization, SurfaceTension, ThermalConductivityGas, ThermalConductivityLiquid, VaporPressure, ViscosityGas, ViscosityLiquid
from thermo.group_contribution.group_contribution_base import smarts_fragment_priority
from thermo.group_contribution.joback import Joback

import mixtures
import sources

R = 8.31446261815324
OUT = Path(__file__).resolve().parent.parent / "crates/processworks/src/data"
CHEMICALS = Path(chemicals.__file__).parent
CURVES = "vapor_pressure cp_gas liquid_density vaporization liquid_viscosity gas_viscosity liquid_conductivity gas_conductivity surface_tension".split()
problems = defaultdict(list)

# --- The curves, as in compounds.rs: letter, constants, value ------------------------------------------------------

FORMS = {
    "P": lambda c, t: c[0] + t * (c[1] + t * (c[2] + t * (c[3] + t * c[4]))),
    "A": lambda c, t: c[0] + c[1] * (c[2] / t / np.sinh(c[2] / t)) ** 2 + c[3] * (c[4] / t / np.cosh(c[4] / t)) ** 2,
    "E": lambda c, t: np.exp(c[0] + c[1] / t + c[2] * np.log(t) + c[3] * t ** c[4]),
    "T": lambda c, t: np.exp(c[0] - c[1] / (t + c[2])),
    "W": lambda c, t: c[5] * np.exp(sum(a * np.maximum(1 - t / c[4], 0) ** n for a, n in zip(c, (1, 1.5, 2.5, 5))) / (t / c[4])),
    "R": lambda c, t: c[0] / c[1] ** (1 + np.maximum(1 - t / c[2], 0) ** c[3]),
    "H": lambda c, t: c[0] * np.maximum(1 - t / c[5], 1e-300) ** (c[1] + t / c[5] * (c[2] + t / c[5] * (c[3] + t / c[5] * c[4]))),
    "V": lambda c, t: c[0] * t ** c[1] / (1 + c[2] / t + c[3] / t**2),
    "X": lambda c, t: c[0] + np.exp(c[1] / t + c[2] + t * (c[3] + t * c[4])),
    "D": lambda c, t: c[0] + sum(a * np.maximum(1 - t / c[5], 0) ** n for a, n in zip(c[1:5], (0.35, 2 / 3, 1, 4 / 3))),
}


class Curve:
    def __init__(self, source, form, constants, lo, hi, error=0.0):
        self.constants = [float(f"{c:.7g}") for c in constants]
        self.source, self.form, self.lo, self.hi, self.error = source, form, float(f"{lo:.6g}"), float(f"{hi:.6g}"), error

    def __call__(self, t):
        """The value as the crate has it: outside its range along the tangent at the end, straight in ln y over 1/T for
        the exponentials. The form itself may be far from that, and what is checked here must be what is used there."""
        form = lambda t: FORMS[self.form](self.constants, t)
        if self.form == "A":
            return form(t)
        end = {"R": 2, "D": 5, "H": 5}.get(self.form)
        c = np.clip(t, self.lo, self.hi if end is None else self.constants[end])
        y = form(c)
        if np.all(c == t):
            return y
        h = 1e-6 * c
        slope = np.where((c > t) | (end is None), (form(c + h) - form(c - h)) / (2 * h), 0.0)
        with np.errstate(over="ignore"):
            return y * np.exp(-c * c * slope / y * (1 / t - 1 / c)) if self.form in "ETW" else y + slope * (t - c)

    def grid(self, n=60):
        return np.linspace(self.lo, self.hi, n)

    def text(self):
        return " ".join([self.source + self.form, f"{100 * self.error:.1g}", *(number(x) for x in (self.lo, self.hi, *self.constants))])


def number(x):
    text = f"{x:.7g}"
    short = f"{x:.6e}".replace("e+0", "e").replace("e-0", "e-").replace("e+", "e")
    short = re.sub(r"\.?0+e", "e", short)
    return min(text, short, key=len)


def fitted(source, form, constants, t, y):
    curve = Curve(source, form, constants, t[0], t[-1])
    curve.error = float(np.max(np.abs(curve(t) / y - 1)))
    return curve


def linear(columns, target, weight=None):
    a, w = np.column_stack(columns), np.ones(len(target)) if weight is None else weight
    size = np.linalg.norm(a * w[:, None], axis=0)
    return np.linalg.lstsq(a * w[:, None] / size, target * w, rcond=None)[0] / size


def fit_wagner(source, t, y, tc, pc, terms=4):
    tau = 1 - t / tc
    c = linear([tau, tau**1.5, tau**2.5, tau**5][:terms], np.log(y / pc) * t / tc)
    return fitted(source, "W", [*c, *[0] * (4 - terms), tc, pc], t, y)


def fit_watson(source, t, y, tc):
    x, l = t / tc, np.log(1 - t / tc)
    c = linear([np.ones_like(t), l, l * x, l * x**2, l * x**3], np.log(y))
    return fitted(source, "H", [math.exp(c[0]), *c[1:], tc], t, y)


def fit_density(source, t, y, tc):
    tau = 1 - t / tc
    c = linear([np.ones_like(t), tau**0.35, tau ** (2 / 3), tau, tau ** (4 / 3)], y, 1 / y)
    return fitted(source, "D", [*c, tc], t, y)


def fit_exponential(source, t, y):
    tries = [fitted(source, "E", [*linear([np.ones_like(t), 1 / t, np.log(t), t**e], np.log(y)), e], t, y) for e in (2, 6)]
    return min(tries, key=lambda c: c.error)


def fit_polynomial(source, t, y):
    s = t / t[-1]
    return fitted(source, "P", linear([s**k for k in range(5)], y, 1 / y) / t[-1] ** np.arange(5), t, y)


def fit_power(source, t, y):
    start = [np.log(y[-1]) - 0.7 * np.log(t[-1]), 0.7, 1.0, 0.0]
    s = t[-1]
    f = lambda v: v[0] + v[1] * np.log(t) - np.log(np.maximum(1 + v[2] * s / t + v[3] * (s / t) ** 2, 1e-9)) - np.log(y)
    v = least_squares(f, start, x_scale=[1, 0.1, 1, 1], max_nfev=4000).x
    return fitted(source, "V", [math.exp(v[0]), v[1], v[2] * s, v[3] * s * s], t, y)


def coldest(tc):
    """Where ideal-gas heat capacities start: no gas of a compound that boils high is met in the deep cold."""
    return min(max(0.4 * tc, 100.0), 200.0)


def fit_aly_lee(source, t, y, weight=None):
    """Aly and Lee's equation, from several starts. Its terms are held positive and its first above that of a gas of
    atoms, so that it rises, levels off and means something at every temperature."""
    floor = 2.5 * R
    if np.ptp(y) < 1e-6 * y[0]:
        return fitted(source, "P", [y[0], 0, 0, 0, 0], t, y)
    w = np.ones_like(t) if weight is None else weight

    def solve(v):
        # Linear in three of its five constants.
        c, e = 1000 * v[0] / t, 1000 * v[1] / t
        columns = np.column_stack([np.ones_like(t), (c / np.sinh(c)) ** 2, (e / np.cosh(e)) ** 2]) / y[:, None]
        k = nnls(columns * w[:, None], (1 - floor / y) * w)[0]
        return k, (columns @ k + floor / y - 1) * w

    best = None
    for c in (0.4, 0.9, 1.7, 2.6):
        for e in (0.3, 0.7, 1.3):
            found = least_squares(lambda v: solve(v)[1], [c, e], bounds=([0.05, 0.05], [8, 8]))
            if best is None or found.cost < best.cost:
                best = found
    (a, b, d), (c, e) = solve(best.x)[0], best.x
    out = fitted(source, "A", [a + floor, b, c * 1000, d, e * 1000], t, y)
    out.error = float(np.max(np.abs(solve(best.x)[1])[w == 1]))
    # The hydrogens fall before they rise.
    if out.error < 0.02:
        return out
    other = fit_polynomial(source, t, y)
    # The crate goes on along its slope, which must not lead to nothing at 50 K.
    cold = other(t[0]) - (other(t[0] * 1.001) - other(t[0])) * 1000 * (1 - 50 / t[0])
    return other if other.error < out.error and cold > floor else out


# --- Sources ----------------------------------------------------------------------------------------------------


def printed_constants():
    """The constants of every correlation in the handbooks that `chemicals` carries: by property and CAS number, the table
    and its constants in order. For `copied` only."""
    found = defaultdict(list)
    for folder in ("Vapor Pressure", "Heat Capacity", "Density", "Phase Change", "Viscosity", "Thermal Conductivity", "Interface"):
        for path in sorted((CHEMICALS / folder).glob("*.tsv")):
            for row in csv.DictReader(open(path, encoding="utf-8"), delimiter="\t"):
                constants = [float(v or 0) for k, v in row.items() if k and re.fullmatch(r"[A-F]|C[1-5]|a[0-7]|[ab]", k)]
                if sum(map(bool, constants)) > 1 and (cas := row.get("CAS") or row.get("CASRN")):
                    found[folder, cas].append((path.stem, constants))
    return found


PRINTED = printed_constants()


def copied(folder, cas, constants):
    """The handbook's table that has these constants, if one has. The same means: each constant of the table, two at least,
    within 0.1 % (some were rounded, or converted, once more) but for a power of ten and the factors between units: the gas
    constant, calories, and ln 10. One constant alone could be anything, a rounded melting point for one."""
    apart = lambda x, y: min(abs(math.remainder(math.log10(abs(x / y / k)), 1)) for k in (1, R, 4.184, math.log(10)))
    for table, printed in PRINTED.get((folder, cas), []):
        if all(x and apart(x, y) < 1e-3 / math.log(10) for x, y in itertools.zip_longest(constants, printed, fillvalue=0) if y):
            return table
    return None


class ChemSep:
    """One record of ChemSep's library, in SI and moles, but for the curves that a closed handbook has too."""

    # What each property's numbers are times, the equations used as they are, and how to refit the others.
    PROPERTIES = {
        "vapor_pressure": ("VaporPressure", 1, {"101": "E", "10": "T"}),
        "antoine": ("AntoineVaporPressure", 1, {"10": "T"}),
        "cp_gas": ("IdealGasHeatCapacityCp", 1e-3, {}),
        "cp_gas_other": ("RPPHeatCapacityCp", 1e-3, {}),
        "liquid_density": ("LiquidDensity", 1e3, {"105": "R"}),
        "vaporization": ("HeatOfVaporization", 1e-3, {"106": "H"}),
        "liquid_viscosity": ("LiquidViscosity", 1, {"101": "E", "10": "T", "16": "X"}),
        "gas_viscosity": ("VaporViscosity", 1, {"102": "V", "2": "P", "16": "X"}),
        "liquid_conductivity": ("LiquidThermalConductivity", 1, {"16": "X", "3": "P", "100": "P"}),
        "gas_conductivity": ("VaporThermalConductivity", 1, {"102": "V", "3": "P", "16": "X"}),
        "surface_tension": ("SurfaceTension", 1, {"16": "X", "106": "H", "116": "D", "2": "P"}),
    }

    # Where `chemicals` keeps the handbooks' tables of each.
    FOLDERS = {
        "vapor_pressure": "Vapor Pressure", "antoine": "Vapor Pressure", "cp_gas": "Heat Capacity", "cp_gas_other": "Heat Capacity",
        "liquid_density": "Density", "vaporization": "Phase Change", "liquid_viscosity": "Viscosity", "gas_viscosity": "Viscosity",
        "liquid_conductivity": "Thermal Conductivity", "gas_conductivity": "Thermal Conductivity", "surface_tension": "Interface",
    }  # fmt: skip

    def __init__(self, element):
        self.element = element
        value = lambda tag, k=1.0: None if (e := element.find(tag)) is None else float(e.get("value")) * k
        self.name = element.find("CompoundID").get("value").strip()
        self.cas = element.find("CAS").get("value")
        self.mass = value("MolecularWeight", 1e-3)
        self.tc, self.pc, self.vc = value("CriticalTemperature"), value("CriticalPressure"), value("CriticalVolume", 1e-3)
        self.omega, self.tb, self.tm = value("AcentricityFactor"), value("NormalBoilingPointTemperature"), value("NormalMeltingPointTemperature")
        self.hf, self.gf = value("HeatOfFormation", 1e-3), value("GibbsEnergyOfFormation", 1e-3)
        self.volume, self.r, self.q = value("WilsonVolume", 1e-3), value("UniquacR"), value("UniquacQ")
        groups = element.find("UnifacVLE")
        self.groups = [] if groups is None else [(int(g.get("id")), int(g.get("value"))) for g in groups]

        self.copies = {}
        for prop, (tag, _, _) in self.PROPERTIES.items():
            if (e := element.find(tag)) is not None and (table := copied(self.FOLDERS[prop], self.cas, self.letters(e))):
                self.copies[prop] = table

    @staticmethod
    def letters(e):
        return [float(x.get("value")) if (x := e.find(k)) is not None else 0.0 for k in "ABCDE"]

    def equation(self, prop):
        tag, scale, direct = self.PROPERTIES[prop]
        e = self.element.find(tag)
        if e is None or prop in self.copies:
            return None
        n, c = e.find("eqno").get("value"), self.letters(e)
        lo, hi = (float(e.find(k).get("value")) for k in ("Tmin", "Tmax"))
        return n, c, max(lo, 1.0), hi, scale, direct

    def raw(self, prop, t):
        n, (a, b, c, d, e), _, _, k, _ = self.equation(prop)
        tr = t / self.tc
        tau = np.maximum(1 - tr, 0)
        return k * {
            "1": lambda: a + 0 * t,
            "2": lambda: a + b * t,
            "3": lambda: a + b * t + c * t**2,
            "4": lambda: a + b * t + c * t**2 + d * t**3,
            "5": lambda: a + b * t + c * t**2 + d * t**3 + e * t**4,
            "10": lambda: np.exp(a - b / (c + t)),
            "16": lambda: a + np.exp(b / t + c + d * t + e * t**2),
            "100": lambda: a + t * (b + t * (c + t * (d + t * e))),
            "101": lambda: np.exp(a + b / t + c * np.log(t) + d * t**e),
            "102": lambda: a * t**b / (1 + c / t + d / t**2),
            "105": lambda: a / b ** (1 + np.maximum(1 - t / c, 0) ** d),
            "106": lambda: a * np.maximum(tau, 1e-300) ** (b + tr * (c + tr * (d + tr * e))),
            "116": lambda: a + b * tau**0.35 + c * tau ** (2 / 3) + d * tau + e * tau ** (4 / 3),
            "200": lambda: e * np.exp((a * tau + b * tau**1.5 + c * tau**2.5 + d * tau**5) / tr),
        }[n]()

    def curve(self, prop):
        found = self.equation(prop)
        if found is None:
            return None
        n, c, lo, hi, k, direct = found
        a, b, c2, d, e = c
        if prop in ("vaporization", "liquid_density", "surface_tension"):
            hi = min(hi, self.tc)
        if n == "200":
            return Curve("s", "W", [a, b, c2, d, self.tc, e], lo, min(hi, self.tc))
        if n not in direct:
            return None
        form = direct[n]
        constants = {
            "E": c,
            "T": [a, b, c2],
            "R": [a * k, b, c2, d],
            "H": [a * k, b, c2, d, e, self.tc],
            "V": [a, b, c2, d],
            "X": c,
            "P": c,
            "D": [*c, self.tc],
        }[form]
        out = Curve("s", form, constants, lo, hi)
        if prop == "surface_tension" and form not in "HD":
            # These go below zero just before the critical point, where it is zero: refit them to a form that knows.
            t = out.grid(80)
            t = t[t < 0.95 * self.tc]
            return fit_watson("S", t, out(t), self.tc)
        return out


class Fluid:
    """One fluid of CoolProp, sampled."""

    def __init__(self, name):
        self.name = name
        self.state = s = AbstractState("HEOS", name)
        self.tc, self.pc, self.vc = s.T_critical(), s.p_critical(), 1 / s.rhomolar_critical()
        self.mass, self.lo, self.hi = s.molar_mass(), max(s.Tmin(), s.trivial_keyed_output(CP.iT_triple)) * 1.0005, s.Tmax()
        self.aliases = [a for a in CP.get_fluid_param_string(name, "aliases").split(",") if a]
        self.tm = s.trivial_keyed_output(CP.iT_triple)

    def saturation(self, get, hi=0.999, n=80):
        t = self.tc - np.geomspace(self.tc - self.lo, self.tc * (1 - hi), n)
        kept, y = [], []
        for x in t:
            try:
                self.state.update(CP.QT_INPUTS, 0, x)
                v = get(self.state, x)
            except ValueError:
                continue
            if v is not None and math.isfinite(v) and v > 0:
                kept.append(x), y.append(v)
        if len(kept) < n / 2:
            return None
        return np.array(kept), np.array(y)

    def gas(self, get, lo, hi, n=60):
        t, kept, y = np.linspace(lo, hi, n), [], []
        for x in t:
            try:
                self.state.update(CP.DmolarT_INPUTS, 1e-3, x)
                v = get(self.state)
            except ValueError:
                continue
            if math.isfinite(v) and v > 0:
                kept.append(x), y.append(v)
        return (np.array(kept), np.array(y)) if len(kept) > n / 2 else None

    def latent(self, s, t):
        h = s.hmolar()
        s.update(CP.QT_INPUTS, 1, t)
        return s.hmolar() - h

    def to_critical(self, get, hi):
        found = self.saturation(get, hi)
        if found is None:
            return None
        out = fit_watson("c", *found, self.tc)
        out.hi = self.tc
        return out

    def curve(self, prop):
        tc = self.tc
        warm = max(self.lo, min(150.0, tc))
        if prop == "vapor_pressure":
            t, y = self.saturation(lambda s, t: s.p(), 0.9995)
            t, y = t[y > 0.1], y[y > 0.1]
            return fit_wagner("c", t, y, tc, self.pc)
        if prop == "liquid_density":
            t, y = self.saturation(lambda s, t: s.rhomolar(), 0.998)
            return fit_density("c", t, y, tc)
        if prop == "vaporization":
            return self.to_critical(self.latent, 0.98)
        if prop == "surface_tension":
            return self.to_critical(lambda s, t: s.surface_tension(), 0.95)
        if prop in ("liquid_viscosity", "liquid_conductivity"):
            get, fit = {
                "liquid_viscosity": (lambda s, t: s.viscosity(), fit_exponential),
                "liquid_conductivity": (lambda s, t: s.conductivity(), fit_polynomial),
            }[prop]
            found = self.saturation(get, 0.95)
            # Correlations are often carried far below their data: give up the coldest part before the whole.
            for cold, hot in ((0, 1), (0.4, 0.92), (0.45, 0.9), (0.5, 0.9)) if found else ():
                keep = (found[0] >= cold * tc) & (found[0] <= hot * tc)
                if keep.sum() > 15 and (out := fit("c", found[0][keep], found[1][keep])).error < 0.03:
                    return out
            return found and out
        if prop == "gas_viscosity":
            found = self.gas(lambda s: s.viscosity(), warm, self.hi)
            return found and fit_power("c", *found)
        if prop == "gas_conductivity":
            found = self.gas(lambda s: s.conductivity(), warm, self.hi)
            return found and fit_power("c", *found)
        raise KeyError(prop)

    def heat_capacity(self, chemsep):
        """The ideal gas's, up to where the equation of state ends; from there on ChemSep's, as a guide only."""
        t, y = self.gas(lambda s: s.cp0molar(), max(self.lo, coldest(self.tc)), self.hi)
        if chemsep and chemsep.equation("cp_gas"):
            _, _, _, hi, _, _ = chemsep.equation("cp_gas")
            hi = min(hi, 1500.0)
            if hi > self.hi + 200:
                step = t[-1] - t[-2]
                more = np.arange(self.hi + 200, hi + 1, step * 2)
                beyond = chemsep.raw("cp_gas", more) * (y[-1] / chemsep.raw("cp_gas", np.array([t[-1]]))[0])
                weight = np.append(np.ones_like(t), np.full_like(more, 0.1))
                return fit_aly_lee("c", np.append(t, more), np.append(y, beyond), weight)
        return fit_aly_lee("c", t, y)


class Saft:
    """One compound by PCP-SAFT with the constants in FeOs."""

    correction = None

    def __init__(self, record):
        self.record = record
        self.name = record["identifier"]["name"]
        found = feos.PureRecord.from_json_str(json.dumps(record))
        self.equation = feos.EquationOfState.pcsaft(feos.Parameters.new_pure(found))
        self.own_tc = feos.State.critical_point(self.equation).temperature / si.KELVIN
        rows = []
        for t in np.linspace(0.42, 0.85, 44) * self.own_tc:
            try:
                two = feos.PhaseEquilibrium.pure(self.equation, t * si.KELVIN)
            except RuntimeError:
                continue
            heat = [x.molar_enthalpy(feos.Contributions.Residual) / (si.JOULE / si.MOL) for x in (two.vapor, two.liquid)]
            rows.append((t, two.vapor.pressure() / si.PASCAL, two.liquid.density / (si.MOL / si.METER**3), heat[0] - heat[1]))
        self.t, self.p, self.rho, self.latent = np.array(rows).T

    def traits(self):
        x = self.record
        m, sites = x["m"], (x.get("association_sites") or [{}])[0]
        dipole = x.get("mu", 0) ** 2 / (m * x["epsilon_k"] * x["sigma"] ** 3) * 1e4
        donors, acceptors = sites.get("na", 0), sites.get("nb", 0)
        bond = sites.get("epsilon_k_ab", 0) / 3000 if donors else 0
        return [1, 1 / m, m, 1 / m**2, x["epsilon_k"] / 300, dipole, donors / m, acceptors / m, bond, x["sigma"]]

    @classmethod
    def calibrate(cls, known):
        """Find the correction of the critical temperature from `(Saft, Tc)` pairs, outliers counting little."""
        a, y = np.array([s.traits() for s, _ in known]), np.array([tc / s.own_tc for s, tc in known])
        w = np.ones_like(y)
        for _ in range(20):
            cls.correction = np.linalg.lstsq(a * w[:, None], y * w, rcond=None)[0]
            off = a @ cls.correction - y
            w = 1 / np.sqrt(1 + (off / 0.01) ** 2)
        off = np.percentile(np.abs(off), [50, 90]) * 100
        print(f"PCP-SAFT's critical temperature, corrected: half within {off[0]:.1f} %, 90 % within {off[1]:.1f} % of {len(y)}")

    @property
    def tc(self):
        return self.own_tc * float(np.dot(self.traits(), self.correction))

    def pressure_at(self, t):
        """Its vapour pressure, carried on straight in ln p over 1/T."""
        x, y = 1 / self.t[-12:], np.log(self.p[-12:])
        return float(np.exp(np.polyval(np.polyfit(x, y, 1), 1 / t))) if t > self.t[-1] else float(np.exp(np.interp(-1 / t, -1 / self.t, np.log(self.p))))

    @property
    def boils(self):
        return brentq(lambda t: math.log(self.pressure_at(t) / 101325), self.t[0], self.tc) if self.p[0] < 101325 else None

    def curve(self, prop, tc=None, vc=None):
        t = self.t
        if prop == "vapor_pressure":
            keep = self.p > 1
            return fit_exponential("f", t[keep], self.p[keep])
        keep = t < 0.86 * tc
        t = t[keep]
        tau = 1 - t / tc
        if prop == "liquid_density":
            c = linear([tau**0.35, tau ** (2 / 3), tau, tau ** (4 / 3)], self.rho[keep] - 1 / vc, 1 / self.rho[keep])
            out = fitted("f", "D", [1 / vc, *c, tc], t, self.rho[keep])
        elif prop == "vaporization":
            c = linear([np.ones_like(t), np.log(tau), np.log(tau) * t / tc], np.log(self.latent[keep]))
            out = fitted("f", "H", [math.exp(c[0]), c[1], c[2], 0, 0, tc], t, self.latent[keep])
        else:
            return None
        out.hi = tc
        return out


class Measured:
    """What the archive of measurements has on one compound, fitted."""

    def __init__(self, series):
        self.series = series
        middle = lambda prop: statistics.median(v for _, v, _ in series[prop]) if series.get(prop) else None
        self.tc, self.pc, self.tb, self.tm = (middle(k) for k in ("tc", "pc", "tb", "tm"))
        self.used = {}

    def points(self, prop, tc):
        rows = [(t, v) for t, v, _ in self.series.get(prop, []) if v > 0 and 0.25 * tc < t < 0.95 * tc]
        return np.array(sorted(rows)).T if rows else (np.array([]), np.array([]))

    def curve(self, prop, tc=None, vc=None):
        """A fit to what most of them agree on, or nothing if they are few, cover little or disagree."""
        if prop not in ("vapor_pressure", "liquid_viscosity", "liquid_conductivity", "surface_tension"):
            return None
        t, y = self.points(prop, tc)
        limit = {"vapor_pressure": 0.03, "liquid_viscosity": 0.06}.get(prop, 0.04)
        for _ in range(8):
            if len(t) < 5 or np.ptp(t) < 19 or len(np.unique(np.round(t))) < 4:
                return None
            span = np.ptp(t)
            one = np.ones_like(t)
            if prop == "surface_tension":
                l = np.log(1 - t / tc)
                power = 11 / 9 if span < 60 else float(np.clip(linear([one, l], np.log(y))[1], 0.9, 1.6))
                form, c = "H", [math.exp(np.median(np.log(y) - power * l)), power, 0, 0, 0, tc]
            elif prop == "liquid_conductivity":
                form, c = "P", [*linear([one, t], y, 1 / y), 0, 0, 0]
            else:
                columns = [one, 1 / t] + ([np.log(t)] if span > 45 and len(t) > 7 else [])
                c = [*linear(columns, np.log(y)), 0][:3]
                form, c = "E", [*c, 0, 1]
            out = Curve("m", form, c, t[0], t[-1])
            off = np.abs(out(t) / y - 1)
            wide = max(3 * np.median(off), limit / 2)
            if (off <= wide).all():
                break
            t, y = t[off <= wide], y[off <= wide]
        out.error = float(np.percentile(off, 95))
        rows = [(s, v) for s, v, _ in self.series[prop] if 0.25 * tc < s < 0.95 * tc]
        if out.error > limit or len(t) < 0.6 * len(rows):
            return None
        if prop == "surface_tension":
            out.hi = tc
        self.used[prop] = {d for _, _, d in self.series[prop]}
        return out

    def against(self, prop, curve, tc):
        """How far a curve typically is from the measurements within its range; None if they are too few."""
        t, y = self.points(prop, tc)
        keep = (t >= curve.lo - 1) & (t <= curve.hi + 1)
        return float(np.median(np.abs(np.log(curve(t[keep]) / y[keep])))) if keep.sum() >= 4 else None


def peng_robinson_pressure(t, tc, pc, root_alpha):
    """The vapour pressure of the Peng-Robinson equation at `t`, by equal fugacity."""
    a = 0.4572355289213822 * (R * tc) ** 2 / pc * root_alpha**2
    b = 0.07779607390388846 * R * tc / pc
    s = math.sqrt(2)

    def ln_phi(p):
        A, B = a * p / (R * t) ** 2, b * p / (R * t)
        z = np.roots([1, B - 1, A - 3 * B * B - 2 * B, B**3 + B * B - A * B])
        z = sorted(x.real for x in z if abs(x.imag) < 1e-9 and x.real > B)
        f = lambda z: z - 1 - math.log(z - B) - A / (2 * s * B) * math.log((z + (1 + s) * B) / (z + (1 - s) * B))
        return f(z[0]), f(z[-1]), len(z)

    p = pc * math.exp(5.373 * (1 + 0.3) * (1 - tc / t))
    lo, hi = 0.0, pc * 1.5
    for _ in range(300):
        liquid, vapor, n = ln_phi(p)
        if n < 3 or liquid == vapor:
            # Outside the loop: too high a pressure leaves only liquid, too low only vapour.
            z = np.roots([1, b * p / (R * t) - 1, a * p / (R * t) ** 2 - 3 * (b * p / (R * t)) ** 2 - 2 * b * p / (R * t), (b * p / (R * t)) ** 3 + (b * p / (R * t)) ** 2 - a * p / (R * t) ** 2 * b * p / (R * t)])
            z = max(x.real for x in z if abs(x.imag) < 1e-6)
            if z * R * t / p > 3.9 * b:
                lo = p
            else:
                hi = p
            p = 0.5 * (lo + hi)
            continue
        step = math.exp(liquid - vapor)
        p *= step
        if abs(step - 1) < 1e-11:
            return p
    raise ValueError("no vapour pressure")


# --- Checks -----------------------------------------------------------------------------------------------------

# Tables that vote. Predicted ones, and the ones taken from the sources above, don't.
VOTERS = {
    "Tc": ("IUPAC", "CRC", "PSRK", "PD", "PINAMARTINES"),
    "Pc": ("IUPAC", "CRC", "PSRK", "PD", "PINAMARTINES"),
    "Vc": ("IUPAC", "CRC", "PSRK"),
    "Tm": ("OPEN_NTBKM", "CRC_ORG", "CRC_INORG", "WIKIDATA"),
    "Tb": ("CRC_ORG", "CRC_INORG", "WIKIDATA", "YAWS"),
    "omega": ("PSRK", "PD", "YAWS"),
    "Hfg": ("ATCT_G", "CRC", "API_TDB_G", "YAWS"),
}


def ballots(prop, cas):
    methods = getattr(chemicals, prop + "_methods")(cas)
    found = [getattr(chemicals, prop)(cas, method=m) for m in methods if m in VOTERS[prop]]
    return [x for x in found if x is not None and math.isfinite(x)]


def vote(prop, cas):
    found = ballots(prop, cas)
    return (statistics.median(found), len(found)) if found else (None, 0)


def boiling_point(curve):
    """Where the curve reaches one atmosphere, if that is within or near its range. Below it ln p goes on straight
    against 1/T, as the crate has it."""
    lo, hi = curve.lo * 0.9, curve.hi
    if curve(hi) < 101325 or curve(lo) > 101325:
        return None
    if curve(curve.lo) > 101325:
        h = 1e-5 * curve.lo
        steepness = -(curve.lo**2) * math.log(curve(curve.lo + h) / curve(curve.lo - h)) / (2 * h)
        return 1 / (1 / curve.lo + math.log(101325 / curve(curve.lo)) / steepness)
    return brentq(lambda t: math.log(curve(t) / 101325), curve.lo, hi)


HANDBOOK_PRESSURES = {"WAGNER_MCGARRY", "WAGNER_POLING", "DIPPR_PERRY_8E", "VDI_PPDS", "VDI_TABULAR", "LANDOLT",
                      "ANTOINE_POLING", "ANTOINE_WEBBOOK", "ANTOINE_EXTENDED_POLING"}  # fmt: skip


def handbook_pressures(cas, tc, pc):
    """What the handbooks say of the vapour pressure at some temperatures, copies of each other left out."""
    table = VaporPressure(CASRN=cas, Tc=tc, Pc=pc)
    pressures = []
    for t in np.linspace(0.45, 0.97, 27) * tc:
        said = []
        for m in sorted(table.all_methods & HANDBOOK_PRESSURES):
            lo, hi = table.T_limits[m]
            if lo <= t <= hi and (p := table.calculate(t, m)) and p > 300 and all(abs(p / q - 1) > 1e-3 for q in said):
                said.append(p)
        if said:
            pressures.append((t, said))
    return pressures


def agreed_on(said):
    """The mean of at least two that agree within 3 %, if they are the most; else nothing."""
    best = max(([q for q in said if abs(q / p - 1) < 0.03] for p in said), key=len)
    return statistics.mean(best) if len(best) > 1 and 2 * len(best) > len(said) else None


def outvoted(curve, pressures):
    """How far at most `curve` is from what the handbooks agree on."""
    votes = ((t, agreed_on(said)) for t, said in pressures if curve.lo <= t <= curve.hi)
    return max((abs(curve(t) / p - 1) for t, p in votes if p), default=0.0)


def unsupported(curve, pressures, melts):
    """How far at most `curve` is from what the handbooks agree on or, where they don't, from the nearest of them.

    Below the curve's range too: it is used there, for columns under vacuum."""
    off = (min(abs(curve(t) / p - 1) for p in ([agreed_on(said)] if agreed_on(said) else said))
           for t, said in pressures if (melts or curve.lo) <= t <= curve.hi)  # fmt: skip
    return max(off, default=0.0)


# Entropies of the elements at 298.15 K and 1 bar in J/(mol K) for each mole of atoms: Cox, Wagman and Medvedev 1989.
ELEMENTS = {"C": 5.74, "H": 65.34, "O": 102.576, "N": 95.8045, "S": 32.054, "Cl": 111.5405, "F": 101.3955, "Br": 76.105, "I": 58.07}


def misformed(cas, formula, hf, gf):
    """How far the enthalpy or the Gibbs energy of formation is from every handbook, and from Joback's groups, in J/mol."""
    off = 0.0
    if hf is not None:
        said = [reaction.Hfg(cas, m) for m in reaction.Hfg_methods(cas)]
        off = min((abs(hf - h) for h in said), default=0.0)
    atoms = simple_formula_parser(formula)
    if hf is not None and gf is not None and all(a in ELEMENTS for a in atoms):
        entropies = [reaction.S0g(cas, m) for m in reaction.S0g_methods(cas)]
        said = [hf - 298.15 * (s - sum(ELEMENTS[a] * n for a, n in atoms.items())) for s in entropies]
        off = max(off, min((abs(gf - g) for g in said), default=0.0))
    return off


def misjudged(cas, curve, tc, pc, mass):
    """By which factor at most a liquid's viscosity is from the nearest handbook, at 1 atm or its vapour pressure."""
    table = ViscosityLiquid(CASRN=cas, Tc=tc, Pc=pc, MW=mass * 1000)
    most = 1.0
    for t in np.linspace(max(curve.lo, 0.4 * tc), min(curve.hi, 0.9 * tc), 15):
        said = [table.calculate(t, m) for m in table.all_methods & {"DIPPR_PERRY_8E", "VDI_PPDS", "VDI_TABULAR", "VISWANATH_NATARAJAN_2", "VISWANATH_NATARAJAN_3"}
                if table.T_limits[m][0] <= t <= table.T_limits[m][1]]  # fmt: skip
        most = max(most, min((math.exp(abs(math.log(curve(t) / x))) for x in said if x and x > 0), default=1.0))
    return most


HANDBOOKS = {
    "surface_tension": (SurfaceTension, {"JASPER", "VDI_PPDS", "VDI_TABULAR", "SOMAYAJULU", "SOMAYAJULU2"}),
    "liquid_conductivity": (ThermalConductivityLiquid, {"DIPPR_PERRY_8E", "VDI_PPDS", "VDI_TABULAR"}),
    "gas_viscosity": (ViscosityGas, {"DIPPR_PERRY_8E", "VDI_PPDS", "VDI_TABULAR"}),
    "gas_conductivity": (ThermalConductivityGas, {"DIPPR_PERRY_8E", "VDI_PPDS", "VDI_TABULAR"}),
}


def unlike(cas, prop, curve, tc, pc, mass, estimate=None):
    """How far at most a curve is from the nearest handbook, or from `estimate` if that is nearer; None if they have none."""
    kind, methods = HANDBOOKS[prop]
    table = kind(CASRN=cas, Tc=tc, Pc=pc, **({} if prop == "surface_tension" else {"MW": mass * 1000}))
    most = None
    for t in np.linspace(curve.lo, curve.hi if prop.startswith("gas") else min(curve.hi, 0.9 * tc), 15):
        said = [table.calculate(t, m) for m in table.all_methods & methods if table.T_limits[m][0] <= t <= table.T_limits[m][1]]
        said = [x for x in said if x and x > 0]
        if said:
            most = max(most or 0.0, min(abs(math.log(curve(t) / x)) for x in said + ([estimate(t)] if estimate else [])))
    return most


def far(cas, tc, pc):
    """Whether every handbook's critical point, or IUPAC's review, is more than 1.5 % (Tc) or 8 % (Pc) from this one."""
    for what, x, limit in (("Tc", tc, 0.015), ("Pc", pc, 0.08)):
        said = ballots(what, cas)
        if said and min(abs(x / y - 1) for y in said) > limit:
            return True
        if "IUPAC" in getattr(chemicals, what + "_methods")(cas) and abs(x / getattr(chemicals, what)(cas, method="IUPAC") - 1) > limit:
            return True
    return False


def latent_unsure(cas, r):
    """Whether a heat of vaporisation is 10 % from every handbook; without one, from what the slope of the vapour pressure
    asks for. PCP-SAFT doesn't know that the vapour of a carboxylic acid is half dimers, so an acid's is too high. A
    reference equation of CoolProp's is trusted."""
    curve = r["curves"].get("vaporization")
    if not curve or curve.source == "c":
        return False
    if curve.source in "fF" and any(k == 42 for k, _ in r["groups"]):
        return True
    table = EnthalpyVaporization(CASRN=cas, Tb=r["tb"], Tc=r["tc"], Pc=r["pc"], omega=r["omega"])
    cold, tb = 298.15, r["tb"] or 298.15
    at = {t: ["DIPPR_PERRY_8E", "VDI_PPDS"] for t in np.linspace(0.45, 0.85, 9) * r["tc"]}
    at |= {tb: ["CRC_HVAP_TB"], cold: ["CRC_HVAP_298", "GHARAGHEIZI_HVAP_298"]}
    off = []
    for t, methods in at.items():
        inside = lambda m: m.startswith(("CRC", "GHAR")) or table.T_limits[m][0] <= t <= table.T_limits[m][1]
        said = [x for m in methods if m in table.all_methods and inside(m) and (x := table.calculate(t, m))]
        if said and curve.lo - 30 < t < curve.hi:
            off.append(min(abs(curve(t) / x - 1) for x in said))
    if off:
        return max(off) > 0.1
    return abs(clapeyron(r["curves"]["vapor_pressure"], curve, r["tb"], r["pc"]) - 1) > 0.1


def thin_when_hot(r):
    """Whether a liquid's viscosity falls to less than 0.4 of what corresponding states has near the critical point."""
    curve, tc = r["curves"].get("liquid_viscosity"), r["tc"]
    return bool(curve) and curve.source not in "cSM" and any(curve(t) < 0.4 * Letsou_Stiel(t, r["mass"] * 1000, tc, r["pc"], r["omega"]) for t in np.linspace(0.75, 0.9, 7) * tc)


def lucas(tc, pc, vc, mass, dipole):
    """The viscosity of the gas over temperature, by corresponding states."""
    zc = min(max(pc * vc / (R * tc), 0.2), 0.29)
    return lambda t: Lucas_gas(t, tc, pc, zc, mass * 1000, dipole)


def implausible(prop, curve, viscosity, cp, tc, mass, seen):
    """Why a gas's viscosity or conductivity can't be right, if so. Handbooks copy one another, so that they agree is no
    proof. Lucas's `viscosity` is within 0.33 of every reference equation in ln, water's the farthest, and so is Eucken's
    conductivity with it; those of 1,4-dioxane, hydrogen cyanide and the decalins were not, by 60 to 200 %. What no
    handbook has (`seen` is false) must be nearer."""
    warm = np.linspace(max(curve.lo, 300), min(curve.hi, 1000), 8)
    theory = [viscosity(t) if prop == "gas_viscosity" else Eucken_modified(mass * 1000, cp(t) - R, viscosity(t)) for t in warm]
    off = np.abs(np.log(curve(warm) / theory))
    limit = 0.4 if prop == "gas_viscosity" else 0.5
    if np.median(off) > limit or prop == "gas_viscosity" and not seen and np.max(off) > 0.3:
        return f"typically {100 * np.median(off):.0f} %, at most {100 * np.max(off):.0f} % from kinetic theory"
    return None


def led_on(curve, tc, estimate):
    """A liquid's viscosity that goes on to what corresponding states has near the critical point. Alone, an equation
    with a high power of T, or one fitted to some fifty kelvins, ends at a tenth or a billionth of it: then its part
    before that is fitted again together with the estimate. If the two can't be joined it stays, or is None if it is
    a tenth of the estimate already at 0.8 Tc."""
    hot = np.linspace(0.8, 0.95, 8) * tc
    wanted = np.array([estimate(t) for t in hot])
    if np.min(curve(hot) / wanted) > 0.4:
        return curve
    t = np.linspace(curve.lo, min(curve.hi, 0.72 * tc), 80)
    y = curve(t)
    fallen = np.flatnonzero((y < [0.8 * estimate(x) for x in t]) & (y < 1.5 * wanted[0]))
    n = max(fallen[0] if len(fallen) else len(t), 10)
    x, l = np.append(t[:n], hot), np.log(np.append(y[:n], wanted))
    tries = []
    for e, weight in itertools.product((-4, -2, 1, 2, 6), (0.1, 0.3, 1)):
        out = Curve(curve.source.upper(), "E", [*linear([np.ones_like(x), 1 / x, np.log(x), x ** float(e)], l, np.append(np.ones(n), np.full(len(hot), weight))), e], t[0], hot[-1])
        out.error = float(np.max(np.abs(out(t[:n]) / y[:n] - 1)))
        if out.error < 0.25 and np.all(np.diff(out(out.grid(200))) < 0) and np.max(np.abs(np.log(out(hot) / wanted))) < math.log(2):
            tries.append(out)
    if tries:
        return min(tries, key=lambda c: c.error)
    return curve if curve(hot[0]) > 0.1 * wanted[0] else None


def estimated(prop, r):
    """A curve by a general equation for what no source has, from the critical point and the other curves."""
    tc, pc, tb, m = r["tc"], r["pc"], r["tb"], r["mass"] * 1000
    warm, cool = np.linspace(max(0.45 * tc, 150), max(2 * tc, 900), 60), np.linspace(0.45, 0.9, 40) * tc
    if prop == "gas_viscosity":
        theory = lucas(tc, pc, r["vc"], r["mass"], r["dipole"])
        return fit_power("e", warm, np.array([theory(t) for t in warm]))
    if prop == "gas_conductivity":
        return fit_power("e", warm, np.array([Eucken_modified(m, r["curves"]["cp_gas"](t) - R, r["curves"]["gas_viscosity"](t)) for t in warm]))
    if r["bonds"] or not tb:
        return None
    if prop == "surface_tension":
        out = Curve("e", "H", [Brock_Bird(0.6 * tc, tb, tc, pc) / 0.4 ** (11 / 9), 11 / 9, 0, 0, 0, tc], cool[0], tc)
        return out
    if prop == "liquid_conductivity":
        return fit_polynomial("e", cool, np.array([Sato_Riedel(t, m, tb, tc) for t in cool]))
    return None


def bonds(smiles):
    """Whether it has a hydrogen that bonds: on oxygen, nitrogen or sulfur's neighbours."""
    return bool(re.search(r"\[[ON]H\d?[+]?\]|\[nH\]", hydrogens(smiles)))


def tied(curve, tb, tc, pc):
    """The curve if it rises all the way to the critical point; else its trustworthy part, from where it starts
    rising to 0.8 Tc, refitted to Wagner's equation, which ends there by its form."""
    t = np.linspace(curve.lo, min(curve.hi, tc), 400)
    y = curve(t)
    rising = np.concatenate([[True], (np.diff(y) > 0) & (y[1:] > 0)])
    if rising.all() and curve.hi > 0.97 * tc and abs(curve(tc) / pc - 1) < 0.02:
        return curve
    middle = int(np.argmin(np.abs(t - tb)))
    first = max((i for i in range(middle) if not rising[i]), default=0)
    last = min((i for i in range(middle, len(t)) if not rising[i]), default=len(t))
    keep = (np.arange(len(t)) >= first) & (np.arange(len(t)) < last) & (t <= max(0.8 * tc, 1.02 * tb))
    t, y = t[keep], y[keep]
    if len(t) < 20 or t[-1] < tb:
        raise ValueError("falls near its boiling point")
    # ln p over 1/T is nearly straight, so the way from the end of the data to the critical point must go on as it.
    onward = (math.log(pc) - math.log(y[-1])) / (1 / t[-1] - 1 / tc)
    along = math.log(y[-1] / y[-6]) / (1 / t[-6] - 1 / t[-1])
    if not 0.85 < onward / along < 1.2:
        raise ValueError(f"doesn't lead to the critical point ({onward / along:.2f})")
    ends = np.linspace(t[-1], 0.999 * tc, 50)
    straight = np.exp(math.log(y[-1]) + onward * (1 / t[-1] - 1 / ends))
    for terms in (4, 3, 2):
        # All of Wagner's terms, or fewer where they swing between the data and the critical point.
        out = fit_wagner(curve.source.upper(), t, y, tc, pc, terms)
        out.hi = tc
        if out.error <= 0.03 and np.max(np.abs(out(ends) / straight - 1)) <= 0.08 and np.all(np.diff(out(out.grid(300))) > 0):
            break
    else:
        raise ValueError(f"can't be tied to the critical point (off by {100 * out.error:.1f} %)")
    return out


def clapeyron(pressure, latent, tb, pc):
    """The heat of vaporisation over what the slope of the vapour pressure asks for at the boiling point."""
    if not tb or pressure(tb) > 0.2 * pc:
        return 1.0
    h = 1e-3 * tb
    # The vapour is about 3.5 % short of ideal at one atmosphere.
    return latent(tb) / (0.965 * R * tb**2 * math.log(pressure(tb + h) / pressure(tb - h)) / (2 * h))


def sane(prop, curve, tc, rho_c):
    """Whether a curve that isn't the vapour pressure can be used."""
    y = curve(curve.grid())
    if not np.all(np.isfinite(y)) or np.any(y < 0) or np.any(y[:-1] <= 0):
        return "not positive"
    falls = np.max(np.diff(y) / y[:-1])
    if prop == "cp_gas":
        return "falls" if np.min(y / np.maximum.accumulate(y)) < 0.95 or y[0] < 20.7 else None
    if prop == "liquid_density":
        return "below the critical density" if y[0] < 1.8 * rho_c or np.any(y < 0.7 * rho_c) else "rises" if falls > 0.01 else None
    if prop == "vaporization":
        return "rises" if falls > 0.02 else None
    if prop in ("liquid_viscosity", "surface_tension"):
        return "rises" if falls > 0.01 else None
    if prop.startswith("gas"):
        return "falls" if np.min(np.diff(y) / y[:-1]) < -0.01 else None
    return None


# --- Names ------------------------------------------------------------------------------------------------------

SAME = {"tert": "t", "sec": "s", "i": "iso", "ortho": "o", "meta": "m", "para": "p"}


def key(name):
    """As the crate's `key` in compounds/database.rs."""
    words = re.findall(r"[a-z0-9]+", name.lower())
    text = "".join([SAME.get(w, w) for w in words[:-1]] + words[-1:])
    return text.replace("sulph", "sulf").replace("tertbut", "tbut").replace("secbut", "sbut")


# Taken though a value is marked or estimated.
COMMON = set("""64-18-6 872-50-4 124-40-3 7697-37-2 78-84-2 126-33-0 112-27-6 108-05-4 110-63-4 629-19-6 102-71-6 108-18-9
    111-40-0 79-24-3 99-99-0 99-08-1 121-14-2 606-20-2 118-96-7 79-10-7 124-04-9 110-16-7 108-24-7 80-62-6 105-59-9
    110-97-4 872-05-9 112-41-4 1120-36-1 112-88-9 3452-07-1 80-05-7 119-36-8 122-79-2 75-31-0 103-73-1 112-36-7 101-84-8
    140-10-3 122-97-4 100-52-7 100-51-6 105-67-9 95-87-4 95-65-8 108-68-9 576-26-1 599-64-4 7722-84-1 111-96-6 112-49-2
    143-24-8 1191-87-3 107-98-2 123-42-2 1873-88-7 100-47-0 75-72-9 79-09-4 79-41-4 105-60-2 98-00-0 98-86-2 98-83-9
    78-59-1 111-76-2 110-80-5 109-86-4 112-34-5 112-07-2 111-90-0 111-15-9 108-65-6 104-76-7 140-88-5 141-32-2 96-33-3
    97-63-2 97-88-1 103-11-7 107-18-6 107-02-8 106-89-8 107-05-1 78-87-5 79-34-5 79-00-5 71-55-6 75-35-4 156-59-2
    156-60-5 127-18-4 95-50-1 106-46-7 541-73-1 120-82-1 95-57-8 106-48-9 98-88-4 100-44-7 98-01-1 110-86-1 109-06-8
    108-99-6 108-89-4 91-22-5 109-89-7 121-44-8 109-73-9 142-84-7 100-46-9 108-91-8 121-69-7 100-61-8 95-53-4 106-49-0
    822-06-0 26471-62-5 584-84-9 101-68-8 124-09-4 4098-71-9 75-52-5 88-72-2 110-15-6 123-31-9 120-80-9 90-43-7 84-74-2
    117-81-7 131-11-3 84-66-2 120-61-6 106-65-0 1119-40-0 627-93-0 107-31-3 541-41-3 60-35-5 123-39-7 75-12-7 79-05-0
    79-06-1 57-13-6 68-26-8 75-50-3 74-89-5 302-01-2 10035-10-6 7664-39-3 7783-54-2 7803-62-5 10025-78-2 10026-04-7
    7803-51-2 7719-12-2 116-14-3 79-38-9 77-78-1 74-83-9 110-05-4 75-91-2 80-15-9 79-21-0 67-68-5 504-63-2 107-88-0
    513-85-9 126-30-7 111-29-5 629-11-8 25265-71-8 110-98-5 24800-44-0 107-41-5 109-87-5 646-06-0 142-68-7 505-22-6
    57-10-3 57-11-4 112-80-1 143-07-7 334-48-5 124-07-2 142-62-1 109-52-4 503-74-2 65-85-0 87-69-4 50-21-5
    97-64-3 111-55-7 5989-27-5 80-56-8 127-91-3 106-22-9 78-70-6""".split())

# Taken like COMMON's, under these names.
FAMILIAR = {
    "110-89-4": "piperidine", "119-65-3": "isoquinoline", "124-13-0": "octanal", "112-31-2": "decanal",
    "79-16-3": "N-methylacetamide", "96-54-8": "1-methylpyrrole", "1613-51-0": "thiane", "108-70-3": "1,3,5-trichlorobenzene",
    "1127-76-0": "1-ethylnaphthalene", "1078-71-3": "heptylbenzene",
    "110-91-8": "morpholine", "110-71-4": "1,2-dimethoxyethane", "105-37-3": "ethyl propionate",
    "123-92-2": "isoamyl acetate", "79-31-2": "isobutyric acid", "93-58-3": "methyl benzoate",
    "93-89-0": "ethyl benzoate", "540-88-5": "tert-butyl acetate", "105-46-4": "sec-butyl acetate",
    "96-47-9": "2-methyltetrahydrofuran", "109-74-0": "butyronitrile", "78-82-0": "isobutyronitrile",
    "110-59-8": "valeronitrile", "101-81-5": "diphenylmethane", "102-82-9": "tributylamine",
    "110-96-3": "diisobutylamine", "111-26-2": "hexylamine", "110-58-7": "pentylamine",
    "149-57-5": "2-ethylhexanoic acid", "111-14-8": "heptanoic acid", "112-05-0": "nonanoic acid",
    "75-98-9": "pivalic acid", "111-13-7": "2-octanone", "821-55-6": "2-nonanone", "502-56-7": "5-nonanone",
    "123-96-6": "2-octanol", "589-82-2": "3-heptanol", "626-93-7": "2-hexanol", "623-37-0": "3-hexanol",
    "584-02-1": "3-pentanol", "589-35-5": "3-methyl-1-pentanol", "590-36-3": "2-methyl-2-pentanol",
    "105-54-4": "ethyl butyrate", "623-42-7": "methyl butyrate", "106-36-5": "propyl propionate",
    "590-01-2": "butyl propionate", "97-62-1": "ethyl isobutyrate", "97-85-8": "isobutyl isobutyrate",
    "539-82-2": "ethyl valerate", "123-66-0": "ethyl hexanoate", "112-14-1": "octyl acetate",
    "103-09-3": "2-ethylhexyl acetate", "591-87-7": "allyl acetate", "110-49-6": "2-methoxyethyl acetate",
    "111-82-0": "methyl laurate", "106-33-2": "ethyl laurate", "124-06-1": "ethyl myristate",
    "111-11-5": "methyl octanoate", "105-53-3": "diethyl malonate", "108-59-8": "dimethyl malonate",
    "123-25-1": "diethyl succinate", "141-28-6": "diethyl adipate", "105-45-3": "methyl acetoacetate",
    "141-97-9": "ethyl acetoacetate", "138-22-7": "butyl lactate", "624-48-6": "dimethyl maleate",
    "120-51-4": "benzyl benzoate", "96-34-4": "methyl chloroacetate", "79-11-8": "chloroacetic acid",
    "79-43-6": "dichloroacetic acid", "76-03-9": "trichloroacetic acid", "76-05-1": "trifluoroacetic acid",
    "75-89-8": "2,2,2-trifluoroethanol", "78-94-4": "methyl vinyl ketone", "78-85-3": "methacrolein",
    "141-79-7": "mesityl oxide", "93-55-0": "propiophenone", "119-61-9": "benzophenone",
    "583-60-8": "2-methylcyclohexanone", "589-92-4": "4-methylcyclohexanone", "502-42-1": "cycloheptanone",
    "60-12-8": "2-phenylethanol", "98-85-1": "1-phenylethanol", "693-65-2": "dipentyl ether",
    "544-01-4": "diisopentyl ether", "109-92-2": "ethyl vinyl ether", "107-25-5": "methyl vinyl ether",
    "629-14-1": "1,2-diethoxyethane", "105-57-7": "acetal", "534-15-6": "1,1-dimethoxyethane",
    "462-95-3": "diethoxymethane", "111-44-4": "bis(2-chloroethyl) ether", "122-60-1": "phenyl glycidyl ether",
    "123-63-7": "paraldehyde", "470-82-6": "1,8-cineole", "111-77-3": "diethylene glycol monomethyl ether",
    "112-15-2": "diethylene glycol monoethyl ether acetate", "2807-30-9": "2-propoxyethanol",
    "1569-01-3": "1-propoxy-2-propanol", "112-59-4": "diethylene glycol monohexyl ether",
    "2163-42-0": "2-methyl-1,3-propanediol", "144-19-4": "2,2,4-trimethyl-1,3-pentanediol",
    "105-08-8": "1,4-cyclohexanedimethanol", "78-96-6": "isopropanolamine", "929-06-6": "diglycolamine",
    "124-68-5": "2-amino-2-methyl-1-propanol", "107-11-9": "allylamine", "78-90-0": "1,2-propanediamine",
    "110-18-9": "N,N,N',N'-tetramethylethylenediamine", "109-55-7": "3-(dimethylamino)propylamine",
    "111-49-9": "hexamethyleneimine", "109-02-4": "N-methylmorpholine", "109-01-3": "1-methylpiperazine",
    "626-67-5": "N-methylpiperidine", "98-94-2": "N,N-dimethylcyclohexylamine", "101-83-7": "dicyclohexylamine",
    "103-83-3": "N,N-dimethylbenzylamine", "91-66-7": "N,N-diethylaniline", "103-69-5": "N-ethylaniline",
    "60-34-4": "methylhydrazine", "100-63-0": "phenylhydrazine", "90-04-0": "o-anisidine", "1116-76-3": "trioctylamine",
    "758-96-3": "N,N-dimethylpropionamide", "632-22-4": "tetramethylurea", "108-98-5": "thiophenol",
    "540-63-6": "1,2-ethanedithiol", "100-53-8": "benzyl mercaptan", "95-15-8": "benzothiophene",
    "139-66-2": "diphenyl sulfide", "100-68-5": "thioanisole", "108-43-0": "3-chlorophenol", "90-05-1": "guaiacol",
    "150-76-5": "4-methoxyphenol", "90-00-6": "2-ethylphenol", "88-18-6": "2-tert-butylphenol", "128-37-0": "BHT",
    "135-19-3": "2-naphthol", "91-16-7": "1,2-dimethoxybenzene", "92-06-8": "m-terphenyl",
    "827-52-1": "cyclohexylbenzene", "92-51-3": "bicyclohexyl", "138-86-3": "limonene", "123-35-3": "myrcene",
    "586-62-9": "terpinolene", "79-92-5": "camphene", "97-53-0": "eugenol", "104-55-2": "cinnamaldehyde",
    "592-42-7": "1,5-hexadiene", "591-93-5": "1,4-pentadiene", "107-39-1": "2,4,4-trimethyl-1-pentene",
    "107-40-4": "2,4,4-trimethyl-2-pentene", "591-49-1": "1-methylcyclohexene", "693-02-7": "1-hexyne",
    "627-19-0": "1-pentyne", "931-88-4": "cyclooctene", "16219-75-3": "5-ethylidene-2-norbornene",
    "98-51-1": "4-tert-butyltoluene", "4390-04-9": "2,2,4,4,6,8,8-heptamethylnonane", "2825-82-3": "JP-10",
    "142-28-9": "1,3-dichloropropane", "110-56-5": "1,4-dichlorobutane", "544-10-5": "1-chlorohexane",
    "111-85-3": "1-chlorooctane", "111-25-1": "1-bromohexane", "542-18-7": "chlorocyclohexane",
    "75-30-9": "2-iodopropane", "78-75-1": "1,2-dibromopropane", "75-63-8": "R-13B1", "359-35-3": "R-134",
    "430-66-0": "R-143", "76-12-0": "R-112", "79-22-1": "methyl chloroformate", "684-16-2": "hexafluoroacetone",
    "307-34-6": "perfluorooctane", "7637-07-2": "boron trifluoride", "2696-92-6": "nitrosyl chloride",
    "36653-82-4": "1-hexadecanol", "112-92-5": "1-octadecanol", "112-70-9": "1-tridecanol",
    "506-30-9": "arachidic acid", "112-12-9": "2-undecanone", "124-19-6": "nonanal", "502-41-0": "cycloheptanol",
}  # fmt: skip

NAMES = FAMILIAR | {
    "117-81-7": "bis(2-ethylhexyl) phthalate", "1077-16-3": "hexylbenzene", "2189-60-8": "octylbenzene",
    "111-41-1": "N-(2-aminoethyl)ethanolamine", "79-16-3": "N-methylacetamide", "100-61-8": "N-methylaniline",
    "123-39-7": "N-methylformamide", "3822-68-2": "R-E125", "112-36-7": "diethylene glycol diethyl ether",
    "108-90-7": "chlorobenzene", "7440-59-7": "helium", "105-59-9": "methyldiethanolamine", "503-17-3": "2-butyne",
    "107-00-6": "1-butyne", "140-31-8": "N-aminoethylpiperazine", "109-83-1": "N-methylethanolamine",
    "108-01-0": "dimethylethanolamine", "75-56-9": "propylene oxide", "7789-20-0": "heavy water",
    "7782-39-0": "deuterium", "75-19-4": "cyclopropane", "57-55-6": "propylene glycol",
    "112-39-0": "methyl palmitate", "112-61-8": "methyl stearate", "112-62-9": "methyl oleate",
    "112-63-0": "methyl linoleate", "301-00-8": "methyl linolenate", "355-25-9": "perfluorobutane",
    "678-26-2": "perfluoropentane", "355-42-0": "perfluorohexane", "107-46-0": "hexamethyldisiloxane",
    "107-51-7": "octamethyltrisiloxane", "141-62-8": "decamethyltetrasiloxane",
    "141-63-9": "dodecamethylpentasiloxane",
    "107-52-8": "tetradecamethylhexasiloxane",
    "556-67-2": "octamethylcyclotetrasiloxane", "541-02-6": "decamethylcyclopentasiloxane",
    "540-97-6": "dodecamethylcyclohexasiloxane", "756-13-8": "perfluoro(2-methyl-3-pentanone)",
    "76589-16-7": "2-methoxy-2-methylheptane", "421-14-7": "HFE-143m", "872-50-4": "N-methyl-2-pyrrolidone",
    "105-60-2": "caprolactam", "111-55-7": "ethylene glycol diacetate", "122-97-4": "3-phenyl-1-propanol",
    "75-72-9": "R-13", "75-63-8": "R-13B1", "353-59-3": "R-12B1", "75-61-6": "R-12B2", "79-38-9": "R-1113",
    "116-14-3": "tetrafluoroethylene", "359-10-4": "R-1122", "354-04-1": "R-123a", "1649-08-7": "R-132b",
    "359-35-3": "R-134", "1691-17-4": "R-E134", "354-58-5": "R-113a", "7642-09-3": "cis-3-hexene", "101-84-8": "diphenyl ether",
    "74-83-9": "methyl bromide", "79-34-5": "1,1,2,2-tetrachloroethane", "460-19-5": "cyanogen",
    "992-94-9": "methylsilane", "993-00-0": "chloro(methyl)silane", "7803-51-2": "phosphine", "120-80-9": "catechol",
    "96-47-9": "2-methyltetrahydrofuran", "123-73-9": "trans-crotonaldehyde", "616-45-5": "2-pyrrolidone",
    "141-32-2": "n-butyl acrylate", "97-88-1": "n-butyl methacrylate", "109-73-9": "n-butylamine", "107-10-8": "n-propylamine",
    "111-43-3": "di-n-propyl ether", "108-18-9": "diisopropylamine", "929-06-6": "diglycolamine", "106-89-8": "epichlorohydrin",
    "10026-04-7": "silicon tetrachloride", "104-76-7": "2-ethyl-1-hexanol",
    "513-81-5": "2,3-dimethyl-1,3-butadiene", "625-80-9": "diisopropyl sulfide", "1551-21-9": "methyl isopropyl sulfide",
    "107-41-5": "hexylene glycol", "5989-27-5": "d-limonene", "79-10-7": "acrylic acid",
    "98-86-2": "acetophenone", "10025-78-2": "trichlorosilane", "4109-96-0": "dichlorosilane", "10025-87-3": "phosphoryl chloride",
}  # fmt: skip
SYNONYMS = {
    "872-50-4": "NMP|1-methyl-2-pyrrolidone", "126-33-0": "tetramethylene sulfone",
    "106-89-8": "ECH", "111-76-2": "butyl cellosolve|EGBE", "110-80-5": "cellosolve", "109-86-4": "methyl cellosolve",
    "107-98-2": "PGME|PM", "108-65-6": "PGMEA|PMA", "111-96-6": "diethylene glycol dimethyl ether",
    "112-49-2": "triethylene glycol dimethyl ether", "143-24-8": "tetraethylene glycol dimethyl ether|TEGDME",
    "75-09-2": "DCM|methylene chloride", "127-18-4": "PCE|perchloroethylene", "75-35-4": "VDC|1,1-dichloroethylene",
    "71-55-6": "methyl chloroform|TCA", "76-03-9": "TCA", "102-71-6": "TEA|TEOA", "121-44-8": "TEA", "929-06-6": "DGA|2-(2-aminoethoxy)ethanol",
    "110-97-4": "DIPA", "108-18-9": "DIPA", "100-41-4": "EB|phenylethane", "106-46-7": "p-dichlorobenzene", "95-50-1": "o-dichlorobenzene",
    "110-82-7": "hexahydrobenzene", "96-48-0": "GBL|butyrolactone", "101-84-8": "DPE|phenyl ether|diphenyl oxide",
    "110-63-4": "BDO|tetramethylene glycol", "504-63-2": "PDO|trimethylene glycol",
    "107-02-8": "propenal", "107-18-6": "2-propen-1-ol", "79-10-7": "propenoic acid", 
    "64-18-6": "methanoic acid", "7722-84-1": "H2O2", "108-24-7": "ethanoic anhydride",
    "141-32-2": "BA|butyl acrylate", "105-60-2": "epsilon-caprolactam|azepan-2-one",
    "111-40-0": "DETA", "124-40-3": "DMA", "75-50-3": "TMA", "74-89-5": "MeNH2",
    "100-51-6": "phenylmethanol|phenylcarbinol", "100-52-7": "benzenecarbaldehyde", "98-83-9": "AMS|2-phenylpropene",
    "110-86-1": "azine", "142-82-5": "heptane", "110-54-3": "hexane",
    "78-93-3": "MEK|butanone|ethyl methyl ketone", "109-99-9": "THF|oxolane", "68-12-2": "DMF|dimethylformamide",
    "67-68-5": "DMSO", "1634-04-4": "MTBE", "994-05-8": "TAME", "637-92-3": "ETBE",
    "108-10-1": "MIBK|isobutyl methyl ketone", "141-43-5": "MEA|ethanolamine|2-aminoethanol",
    "111-42-2": "DEA|2,2'-iminodiethanol", "105-59-9": "MDEA|N-methyldiethanolamine",
    "107-21-1": "MEG|glycol|1,2-ethanediol", "111-46-6": "DEG|diglycol", "112-27-6": "TEG|triglycol",
    "115-10-6": "DME|methoxymethane", "107-06-2": "EDC|ethylene dichloride",
    "75-01-4": "VCM|chloroethene|chloroethylene", "67-63-0": "IPA|2-propanol|isopropyl alcohol",
    "71-23-8": "n-propanol|propyl alcohol|propanol", "71-36-3": "n-butanol|butyl alcohol|butanol",
    "67-64-1": "propanone|dimethyl ketone", "98-82-8": "isopropylbenzene", "107-46-0": "MM", "107-51-7": "MDM",
    "141-62-8": "MD2M", "141-63-9": "MD3M", "107-52-8": "MD4M", "556-67-2": "D4", "541-02-6": "D5", "540-97-6": "D6",
    "7732-18-5": "steam", "7664-41-7": "NH3", "7647-01-0": "HCl", "10034-85-2": "HI", "616-38-6": "DMC",
    "105-58-8": "DEC", "74-85-1": "ethene", "115-07-1": "propene", "75-69-4": "CFC-11", "75-71-8": "CFC-12",
    "811-97-2": "HFC-134a", "75-45-6": "HCFC-22", "75-10-5": "HFC-32", "354-33-6": "HFC-125",
    "754-12-1": "HFO-1234yf", "74-86-2": "ethyne", "64-17-5": "ethyl alcohol", "67-56-1": "methyl alcohol",
    "64-19-7": "ethanoic acid", "56-81-5": "glycerine|glycerin", "57-55-6": "1,2-propanediol|MPG",
    "108-88-3": "methylbenzene", "540-84-1": "isooctane", "544-76-3": "cetane",
    "78-83-1": "isobutanol|isobutyl alcohol", "75-65-0": "tert-butanol|tert-butyl alcohol|TBA",
    "78-92-2": "sec-butanol|sec-butyl alcohol", "71-41-0": "n-pentanol|amyl alcohol|pentanol",
    "111-27-3": "n-hexanol|hexanol", "111-70-6": "n-heptanol|heptanol", "67-66-3": "trichloromethane",
    "56-23-5": "tetrachloromethane", "79-01-6": "trichloroethene", "74-87-3": "chloromethane",
    "75-00-3": "chloroethane", "75-21-8": "oxirane|EO",
    "75-56-9": "PO|1,2-propylene oxide|1,2-epoxypropane|methyloxirane", "75-07-0": "ethanal", "50-00-0": "methanal",
    "123-38-6": "propionaldehyde", "123-72-8": "butyraldehyde|n-butyraldehyde", "110-62-3": "valeraldehyde",
    "493-01-6": "cis-decalin", "493-02-7": "trans-decalin", "95-63-6": "pseudocumene", "526-73-8": "hemimellitene",
    "95-93-2": "durene", "527-53-7": "isodurene", "108-67-8": "1,3,5-trimethylbenzene", "100-42-5": "vinylbenzene",
    "123-91-1": "dioxane", "79-09-4": "propanoic acid", "107-92-6": "butyric acid|butanoic acid", "74-90-8": "HCN",
    "7446-09-5": "sulphur dioxide|SO2", "7446-11-9": "sulphur trioxide|SO3", "7783-06-4": "hydrogen sulphide",
    "75-15-0": "carbon disulphide|carbon bisulfide", "2551-62-4": "sulphur hexafluoride|SF6",
    "463-58-1": "carbonyl sulphide", "74-93-1": "methanethiol", "75-08-1": "ethanethiol",
    "10544-72-6": "dinitrogen tetroxide", "74-99-7": "propyne", "463-49-0": "allene",
    "78-79-5": "2-methyl-1,3-butadiene", "106-99-0": "butadiene", "115-11-7": "isobutylene|2-methylpropene",
    "78-78-4": "2-methylbutane", "463-82-1": "2,2-dimethylpropane", "75-28-5": "2-methylpropane",
    "106-97-8": "butane", "98-01-1": "2-furaldehyde|furaldehyde", "92-52-4": "diphenyl",
    "108-95-2": "carbolic acid|hydroxybenzene", "62-53-3": "aminobenzene",
    "95-47-6": "ortho-xylene|1,2-dimethylbenzene", "108-38-3": "meta-xylene|1,3-dimethylbenzene",
    "106-42-3": "para-xylene|1,4-dimethylbenzene", "95-48-7": "ortho-cresol|2-methylphenol",
    "108-39-4": "meta-cresol|3-methylphenol", "106-44-5": "para-cresol|4-methylphenol", "77-73-6": "DCPD",
    "108-05-4": "VAM", "80-62-6": "MMA", "107-13-1": "propenenitrile", "75-05-8": "methyl cyanide",
    "141-78-6": "ethyl ethanoate", "79-20-9": "methyl ethanoate", "60-29-7": "ethyl ether|ethoxyethane",
    "108-20-3": "isopropyl ether", "142-96-1": "dibutyl ether|n-butyl ether", "127-19-5": "DMAc|DMA|dimethylacetamide",
    "96-49-1": "1,3-dioxolan-2-one", "7789-20-0": "deuterium oxide|D2O", "756-13-8": "FK-5-1-12",
    "107-15-3": "EDA|1,2-diaminoethane", "108-01-0": "DMEA", "109-83-1": "MMEA|methylethanolamine",
    "140-31-8": "AEP|aminoethylpiperazine", "75-44-5": "carbonyl chloride",
}  # fmt: skip


def plain(name):
    """ChemSep's name in ordinary lower case."""
    name = name.lower()
    name = re.sub(r"^n,n-", "N,N-", name)
    return re.sub(r"\bmethyl ethyl carbonate", "ethyl methyl carbonate", name)


def refrigerant(name):
    m = re.fullmatch(r"R-?(C?\d{2,4}(?:[A-Za-z]\w*)?(?:\([EZ]\))?)", name)
    if not m:
        return None
    number, tail = re.fullmatch(r"(C?\d+)(.*)", m[1]).groups()
    if tail.endswith((")",)) or number in ("1336", "1224"):
        return f"R-{number}{tail.lower().replace('(e)', '(E)').replace('(z)', '(Z)')}"
    return f"R-{number}{tail.lower()}"


def synonyms(meta, name, extra):
    """The names given here, and the usual and the systematic one. PubChem's long lists hold trade names, slips and
    names that fit several compounds, so they are not used."""
    found = [*extra, meta.common_name, meta.iupac_name]
    if name.startswith("n-"):
        found.insert(0, name[2:])
    marked = re.search(r"\b(cis|trans)-|\([EZ]\)", name)
    out, seen = [], {key(name)}
    for s in found:
        vague = marked and s not in extra and not re.search(r"cis|trans|\(\d*[EZRSezrs]", s)
        if s and key(s) not in seen and not vague and not re.search(r"anyl|\[|, |-$", s):
            seen.add(key(s))
            out.append(s)
    return out


# --- One compound -------------------------------------------------------------------------------------------------


def prsv2(curve, tc, pc, omega):
    """Stryjek and Vera's three constants, fitted to the vapour pressure from half the critical temperature up."""
    k0 = 0.378893 + omega * (1.4897153 + omega * (-0.17131848 + omega * 0.0196554))
    lo, hi = max(curve.lo, 0.45 * tc), min(curve.hi, 0.97 * tc)
    if curve(lo) < 20:
        lo = brentq(lambda t: math.log(curve(t) / 20), lo, hi)
    if lo > 0.8 * tc:
        return None
    t = np.linspace(lo, hi, 30)
    y = curve(t)
    need = [brentq(lambda k, x=x, p=p: math.log(peng_robinson_pressure(x, tc, pc, 1 + k * (1 - math.sqrt(x / tc))) / p), k0 - 0.25, k0 + 0.3, xtol=1e-9) for x, p in zip(t, y)]
    tr = t / tc
    r = np.sqrt(tr)
    # kappa - k0 = [k1 + k2 (k3 - Tr)(1 - sqrt Tr)] (1 + sqrt Tr)(0.7 - Tr), linear in k1, k2 k3 and k2.
    f = (1 + r) * (0.7 - tr)
    if lo > 0.65 * tc:
        # Too short a range for three (carbon dioxide is solid below 0.71 Tc): the first alone, as Stryjek and Vera did.
        (k1,), k2, k3 = linear([f], np.array(need) - k0, (1 - r) / tr), 0.0, 0.0
    else:
        k1, k23, k2 = linear([f, f * (1 - r), -f * (1 - r) * tr], np.array(need) - k0, (1 - r) / tr)
        k3 = k23 / k2
    kappa = k0 + (k1 + k2 * (k3 - tr) * (1 - r)) * f
    off = max(abs(peng_robinson_pressure(x, tc, pc, 1 + k * (1 - math.sqrt(x / tc))) / p - 1) for x, k, p in zip(t, kappa, y))
    plain_off = max(abs(peng_robinson_pressure(x, tc, pc, 1 + k0 * (1 - math.sqrt(x / tc))) / p - 1) for x, p in zip(t, y))
    return (k1, k2, k3, off, plain_off)


# Heats of formation that ChemSep and one more table have and that newer handbooks contradict, with no open source for
# the right one.
CONTRADICTED = {"67-68-5": "-209.2 kJ/mol against -151.3 and -150.5 in the two newest handbooks"}

# NASA's names of gases.
NASA = {
    "2551-62-4": "SF6", "75-71-8": "CF2CL2", "75-69-4": "CFCL3", "75-73-0": "CF4", "76-16-4": "C2F6", "75-46-7": "CHF3",
    "75-10-5": "CH2F2", "593-53-3": "CH3F", "75-43-4": "CHFCL2", "75-45-6": "CHF2CL", "75-72-9": "CF3CL", "75-63-8": "CF3Br",
    "463-51-4": "CH2CO,ketene", "7697-37-2": "HNO3", "7722-84-1": "H2O2", "64-18-6": "HCOOH", "7783-54-2": "NF3",
    "116-14-3": "C2F4", "79-38-9": "C2F3CL", "460-19-5": "C2N2", "10035-10-6": "HBr", "75-19-4": "C3H6,cyclo-",
    "302-01-2": "N2H4", "74-83-9": "CH3Br",
}  # fmt: skip


def joback_critical(smiles, tb):
    """The critical temperature and pressure by Joback's groups from the boiling point."""
    try:
        groups = Joback(smiles)
    except Exception:  # rdkit has no common one.
        return None
    if not groups.success or not tb:
        return None
    found = groups.Tc(groups.counts, tb), groups.Pc(groups.counts, groups.atom_count)
    return found if all(found) else None


def open_heat_capacities(cas, smiles, gas, tc):
    """The ideal gas's by each open source but ChemSep and CoolProp, best first."""
    t = np.linspace(coldest(tc), 1000, 60)
    if record := HEAT.get(cas):
        yield fit_aly_lee("f", t, FORMS["A"](record["DIPPR107"], t) / 1000)
    if gas:
        yield fit_aly_lee("n", t, R * sum(a * t ** (k - 2.0) for k, a in enumerate(gas[2])))
    try:
        groups = Joback(smiles)
    except Exception:  # rdkit has no common one.
        return
    if groups.success:
        if not (c := groups.Cpig_coeffs(groups.counts)):
            return
        t = np.linspace(max(coldest(tc), 250), 1000, 60)
        yield fit_aly_lee("j", t, np.polyval(c[::-1], t))


HEAT = {}


def scaled(curve, k):
    """The curve times `k`."""
    out = lambda t: k * curve(t)
    out.lo, out.hi = curve.lo, curve.hi
    return out


def ending_at(curve, tc):
    """A curve that falls to zero at a critical temperature below `tc`, fitted again to end there."""
    if curve.form != "H" or curve.constants[-1] > 0.998 * tc:
        return curve
    t = np.linspace(curve.lo, 0.9 * curve.constants[-1], 40)
    tr, y = t / tc, curve(t)
    fall = np.log(1 - tr)
    a, b, c, d = linear([np.ones(len(t)), fall, fall * tr, fall * tr**2], np.log(y))
    out = Curve(curve.source.upper(), "H", [math.exp(a), b, c, d, 0, tc], curve.lo, 0.98 * tc)
    out.error = float(np.max(np.abs(out(t) / y - 1)))
    return out


def build(cas, chemsep, fluid, evaluated, measured, saft, gas):
    """A record, or the reason there is none."""
    note = lambda kind, text: problems[kind].append(f"{(chemsep or fluid or saft).name} ({cas}): {text}")
    try:
        meta = search_chemical(cas)
    except ValueError:
        return "no formula"
    votes = {p: vote(p, cas) for p in VOTERS}
    mass = meta.MW / 1000
    given = fluid or chemsep
    if given and abs(given.mass / mass - 1) > 2e-4 and cas != "7782-39-0":
        note("molar mass", f"{given.mass * 1000:.4f} given, {mass * 1000:.4f} from {meta.formula}")
        if abs(given.mass / mass - 1) > 5e-3:
            return f"molar mass doesn't fit {meta.formula}"

    # The critical temperature and pressure: each from the first source that the handbooks or another source back, or the
    # next one where no vapour pressure goes with that.
    kept, first = {k: list(v) for k, v in problems.items()}, None
    for critical in critical_points(cas, chemsep, fluid, evaluated, measured, saft, votes, meta, note):
        if isinstance(critical, str):
            first = first or critical
            break
        out = finish(cas, chemsep, fluid, measured, saft, gas, votes, meta, note, *critical)
        if not isinstance(out, str):
            return out
        if first is None:
            first, reported = out, {k: list(v) for k, v in problems.items()}
        problems.clear()
        problems.update(kept)
        kept = {k: list(v) for k, v in kept.items()}
    else:
        if first:
            problems.clear()
            problems.update(reported)
    return first


def melting_point(cas, chemsep, fluid, measured):
    """None if every handbook has another: some of CoolProp's fluids give the end of their equation's range instead, 273 K
    for cyclopropane, which melts at 146 K."""
    tm = chemsep.tm if chemsep else fluid.tm if fluid else measured and measured.tm
    said = ballots("Tm", cas)
    return tm if tm and min((abs(tm - x) for x in said), default=0) < 10 else None


def critical_points(cas, chemsep, fluid, evaluated, measured, saft, votes, meta, note):
    """`(sources, Tc, Pc, doubtful)`, best first, or at last why there is none."""
    given = fluid or chemsep

    def choices(what, limit, values):
        backers = [votes[what][0]] * bool(votes[what][1]) + ([evaluated[what]] if evaluated else [])
        if "IUPAC" in getattr(chemicals, what + "_methods")(cas):
            backers.append(getattr(chemicals, what)(cas, method="IUPAC"))
        if not backers and len(values) < 2 and not given:
            return f"nothing to check its {what} against"
        off = {}
        for k, x in values.items():
            others = backers + [y for o, y in values.items() if o != k]
            if k == "s" and not backers:
                others = [y for o, y in values.items() if o == "m"]  # An estimate alone doesn't outvote it.
            off[k] = min((abs(x / y - 1) for y in others), default=0.0)
        # What several handbooks or IUPAC's review agree on goes before a value that only an estimate bears out: two
        # estimates outvoted all of them for butanal and 1,4-butanediol. Without a better one it is marked; a
        # measurement, which may be newer than they are, is marked and stays.
        firm = votes[what][1] > 1 or len(backers) > 1
        outvoted = {k for k, x in values.items() if k != "c" and firm and min(abs(x / y - 1) for y in backers) > limit}
        # A miss of up to twice the limit is marked, a larger one left out.
        good = [(k, x, k in outvoted) for k, x in values.items() if k == "c" or off[k] <= limit]
        good.sort(key=lambda g: g[0] in outvoted and g[0] != "m")
        good += [(k, x, True) for k, x in values.items() if k != "c" and limit < off[k] <= 2 * limit]
        if not good:
            return f"its {what} is wrong and no other open source has it"
        k, x, doubt = good[0]
        if doubt or k != next(iter(values)):
            note("critical point", f"{what} {next(iter(values.values())):.5g} against {', '.join(f'{x:.5g}' for x in backers)}" + (", marked" if doubt else f" -> {x:.5g} ({k})"))
        return good

    guess = saft or chemsep or measured
    joback = guess and joback_critical(meta.smiles, saft.boils if saft else guess.tb)
    known = [(k, o) for k, o in (("c", fluid), ("s", chemsep), ("m", measured)) if o]
    values = {k: o.tc for k, o in known if o.tc}
    if saft:
        values["f"] = saft.tc
    if joback:
        values["j"] = joback[0]
    hot = choices("Tc", 0.015, values)
    if isinstance(hot, str):
        yield hot
        return
    why = None
    for k, tc, doubt in hot:
        values = {k: o.pc for k, o in known if o.pc}
        if saft:
            values["f"] = saft.pressure_at(tc)
        if joback:
            values["j"] = joback[1]
        high = choices("Pc", 0.08, values)
        if isinstance(high, str):
            why = why or high
            continue
        for l, pc, more in high:
            yield k + l, tc, pc, doubt or more
    if why:
        yield why


def finish(cas, chemsep, fluid, measured, saft, gas, votes, meta, note, source, tc, pc, doubt):
    """The record with this critical point, or why it can't be."""
    given, mass, tm = fluid or chemsep, meta.MW / 1000, melting_point(cas, chemsep, fluid, measured)
    for prop, table in chemsep.copies.items() if chemsep else ():
        note(f"{prop}: ChemSep's constants are a handbook's, passed over", table)

    # The vapour pressure: likewise by its boiling point, then tied to the critical point.
    found = []
    for k, s, prop in (("c", fluid, "vapor_pressure"), ("s", chemsep, "vapor_pressure"), ("Antoine", chemsep, "antoine"), ("m", measured, "vapor_pressure"), ("f", saft, "vapor_pressure")):
        if s and (curve := s.curve(prop, tc) if k == "m" else s.curve(prop)):
            found.append((k, curve, boiling_point(curve)))
    pressure, why, sound = None, [], []
    handbooks = handbook_pressures(cas, tc, pc)
    carried = None
    for k, curve, tb in found:
        others = ballots("Tb", cas) or [s.tb for s in (chemsep, measured) if s and s.tb]
        if not others and not given:
            return "nothing to check its boiling point against"
        if tb is None and k == "c":
            pressure = curve  # It sublimes at one atmosphere.
            break
        if tb is None:
            why.append(f"{k}: no boiling point in its range")
            continue
        if k != "c" and all(abs(tb / t - 1) > 0.01 for t in others):
            why.append(f"{k}: boils at {tb:.1f} against {', '.join(f'{t:.1f}' for t in others)} K")
            continue
        try:
            sound.append(curve if k == "c" else tied(curve, tb, tc, pc))
        except ValueError as e:
            why.append(f"{k}: {e}")
            carried = carried or (curve, tb)
        if k == "c" and sound:
            break
    if carried and not sound and pressure is None and votes["Pc"][1]:
        # Its critical pressure doesn't go with the rest: carry the curve on instead, if that is near the handbooks'.
        curve, tb = carried
        t = np.array([0.9 * tb, min(curve.hi, 0.85 * tc)])
        slope = np.diff(np.log(curve(t)))[0] / np.diff(1 / t)[0]
        carried_pc = float(curve(t[1]) * math.exp(slope * (1 / tc - 1 / t[1])))
        if abs(carried_pc / votes["Pc"][0] - 1) < 0.16:
            try:
                sound.append(tied(curve, tb, tc, carried_pc))
                note("critical point", f"Pc {pc:.4g} doesn't go with its vapour pressure, {carried_pc:.4g} does")
                pc, source = carried_pc, source[0] + "d"
                doubt = doubt or abs(carried_pc / votes["Pc"][0] - 1) > 0.08
            except ValueError as e:
                why.append(f"with its Pc carried on: {e}")
    if pressure is None and sound:
        # The first, unless the handbooks agree that it is wrong and the next one is much better.
        pressure = sound[0]
        off = outvoted(pressure, handbooks)
        first, wild = pressure, unsupported(pressure, handbooks, tm)
        for other in sound[1:]:
            if off > 0.05 and other.lo < boiling_point(pressure) and outvoted(other, handbooks) < 0.6 * off:
                why.append(f"{100 * off:.0f} % from what the handbooks agree on, {100 * outvoted(other, handbooks):.0f} % by the next source")
                pressure, off = other, outvoted(other, handbooks)
        for other in sound[1:]:
            # Below its boiling point it may go wrong though it is right above.
            if pressure is first and wild > 0.15 and unsupported(other, handbooks, tm) < 0.5 * wild and outvoted(other, handbooks) < max(off, 0.03):
                why.append(f"{100 * wild:.0f} % from the nearest handbook under vacuum, {100 * unsupported(other, handbooks, tm):.0f} % by the next source")
                pressure, off = other, outvoted(other, handbooks)
        if off > 0.05:
            note("vapour pressure differs from what the handbooks agree on", f"{100 * off:.1f} % ({pressure.source})")
    if why:
        note("vapour pressure", " | ".join(why) + f" -> {pressure.source if pressure else 'none'}")
    if pressure is None:
        return "no trustworthy vapour pressure"

    at = 0.7 * tc
    omega_source = "d"
    if pressure.lo <= at * 1.001:
        omega = -math.log10(pressure(at) / pc) - 1
        if votes["omega"][1] and abs(omega - votes["omega"][0]) > 0.03 + 0.05 * abs(omega):
            note("acentric factor differs from handbooks", f"{omega:.4f} against {votes['omega'][0]:.4f}")
    else:
        omega, omega_source = chemsep.omega if chemsep else votes["omega"][0], "s"
        if not chemsep:
            return "no acentric factor"
    volumes = [(k, s.vc) for k, s in (("c", fluid), ("s", chemsep)) if s]
    if source[0] in "mfj":
        volumes = []  # Another source's critical volume belongs to another critical temperature.
    guess = (0.2905 - 0.085 * omega) * R * tc / pc
    if saft and not volumes:
        # COSTALD's volumes are proportional to the critical one.
        t = 0.65 * tc
        guess *= min(max(1 / np.interp(t, saft.t, saft.rho) / COSTALD(t, tc, guess, omega), 0.75), 1.3)
    volumes.append(("e", float(guess)))
    others = lambda k: [v for o, v in volumes if o != k] + [votes["Vc"][0]] * bool(votes["Vc"][1])
    vc_source, vc = next((k, v) for k, v in volumes if k in "ce" or any(abs(v / o - 1) < 0.12 for o in others(k)))
    if vc_source != volumes[0][0]:
        note("critical volume", f"{volumes[0][1] * 1e6:.1f} cm3/mol against {', '.join(f'{v * 1e6:.1f}' for v in others('s'))} -> {vc_source}")

    curves, dipole = {"vapor_pressure": pressure}, saft.record.get("mu", 0.0) if saft else 0.0
    rough = [d.at[cas, "Cpg"] for d in (heat_capacity.CRC_standard_data, heat_capacity.Cp_data_Poling) if cas in d.index]
    rough = [x for x in rough if x == x]
    off = lambda c: min(abs(c(298.15) / x - 1) for x in rough)
    if fluid:
        curves["cp_gas"] = fluid.heat_capacity(chemsep)
    elif not chemsep or not chemsep.equation("cp_gas"):
        tries = [c for c in open_heat_capacities(cas, meta.smiles, gas, tc) if not sane("cp_gas", c, tc, 0)]
        tries = [c for c in tries if not rough or off(c) < 0.08]
        if not tries:
            return "no heat capacity"
        curves["cp_gas"] = tries[0]
    else:
        _, _, lo, hi, _, _ = chemsep.equation("cp_gas")
        t = np.linspace(max(lo, coldest(tc)), min(hi, 1500.0), 80)
        curves["cp_gas"] = fit_aly_lee("S", t, chemsep.raw("cp_gas", t))
    if chemsep and not fluid and rough and off(curves["cp_gas"]) > 0.05:
        # ChemSep has a second correlation. Where that is Reid, Prausnitz and Poling's own: an open source, but no estimate.
        others = [c for c in open_heat_capacities(cas, meta.smiles, gas, tc) if c.source != "j"] if "cp_gas_other" in chemsep.copies else []
        if second := chemsep.equation("cp_gas_other"):
            t = np.linspace(max(second[2], coldest(tc)), min(second[3], 1500.0), 80)
            others = [fit_aly_lee("S", t, chemsep.raw("cp_gas_other", t))]
        if other := next((c for c in others if off(c) < 0.03 and not sane("cp_gas", c, tc, 0)), None):
            note("heat capacity by another source", f"{other(298.15):.1f} ({other.source}), not {curves['cp_gas'](298.15):.1f} J/(mol K) at 298 K")
            curves["cp_gas"] = other
    cp = curves["cp_gas"]
    if cp is None:
        return "no heat capacity"
    if bad := sane("cp_gas", cp, tc, 0):
        return f"heat capacity {bad}"
    if chemsep and not fluid and rough and off(cp) > 0.25:
        # Both the handbook and Joback's groups say otherwise, when they do.
        other = [c for c in open_heat_capacities(cas, meta.smiles, gas, tc) if off(c) < 0.15 and not sane("cp_gas", c, tc, 0)]
        if other:
            note("heat capacity replaced", f"{cp(298.15):.1f} by {other[0](298.15):.1f} ({other[0].source}) J/(mol K) at 298 K")
            cp = curves["cp_gas"] = other[0]
    if rough and off(cp) > 0.06:
        note("heat capacity at 298 K differs from handbooks", f"{cp(298.15):.1f} ({cp.source}) against {', '.join(f'{x:.1f}' for x in rough)}")
    if fluid and chemsep and chemsep.equation("cp_gas"):
        t = np.linspace(max(250, cp.lo), min(fluid.hi, 1000), 30)
        most = np.max(np.abs(chemsep.raw("cp_gas", t) / cp(t) - 1))
        if most > 0.03:
            note("ChemSep's heat capacity differs from CoolProp's (used)", f"{100 * most:.1f} %")

    for prop in CURVES[2:]:
        limit = {"liquid_density": 0.02, "vaporization": 0.02}.get(prop, 0.05)
        for k, s in (("c", fluid), ("s", chemsep), ("m", measured), ("f", saft)):
            curve = s and (s.curve(prop, tc, vc) if k in "mf" else s.curve(prop))
            if not curve:
                continue
            curve = ending_at(curve, tc)
            seen = "mass_density" if prop == "liquid_density" else prop
            apart = measured and k in "sf" and measured.against(seen, scaled(curve, mass) if prop == "liquid_density" else curve, tc)
            # One paper that contradicts it and all the handbooks is the one that is wrong.
            backed = prop in HANDBOOKS and (off := unlike(cas, prop, curve, tc, pc, mass)) is not None and off < 0.05
            if apart and not backed and apart > {"liquid_density": 0.03, "liquid_viscosity": 0.25, "surface_tension": 0.08}.get(prop, 0.12):
                note(f"{prop}: {k} contradicted by measurements", f"typically {100 * apart:.0f} %")
                continue
            if curve.error > limit:
                note(f"{prop}: poor fit", f"{100 * curve.error:.1f} %")
                continue
            bad = sane(prop, curve, tc, 1 / vc)
            if prop == "liquid_density" and k == "s" and saft and not bad:
                t = np.linspace(0.55, 0.85, 7) * tc
                t = t[(t >= curve.lo) & (t <= curve.hi)]
                estimates = np.array([1 / COSTALD(x, tc, vc, omega) for x in t]), np.interp(t, saft.t, saft.rho)
                worst = [np.max(np.abs(curve(t) / e - 1), initial=0) for e in estimates]
                if min(worst) > 0.1 and np.max(np.abs(estimates[0] / estimates[1] - 1)) < 0.08:
                    bad = f"{100 * min(worst):.0f} % from both PCP-SAFT and corresponding states"
            if prop == "liquid_conductivity" and curve.form == "P" and not bad and curve.hi < tc:
                # The crate goes on along the slope at its end.
                if curve(curve.hi) + (curve(curve.hi) - curve(curve.hi - 1)) * (tc - curve.hi) < 0.1 * curve(curve.hi):
                    bad = "leads to nothing before the critical point"
            # The vapour of an acid is half dimers: its heat of vaporisation is as low as the measurements say.
            if k == "s" and prop == "vaporization" and not bad and not re.search(r"acid|peroxide", chemsep.name):
                ratio = clapeyron(pressure, curve, boiling_point(pressure), pc)
                bad = f"{ratio:.3f} of Clapeyron's" if abs(ratio - 1) > 0.1 else None
            if bad:
                note(f"{prop}: {k} rejected", bad)
                continue
            if k == "m" and prop in HANDBOOKS and (off := unlike(cas, prop, curve, tc, pc, mass) or 0) > 0.1:
                note(f"{prop}: m far from the nearest handbook, left out", f"{100 * off:.0f} %")
                continue
            if k == "s" and prop in ("gas_viscosity", "gas_conductivity"):
                seen = unlike(cas, prop, curve, tc, pc, mass) is not None
                if bad := implausible(prop, curve, lucas(tc, pc, vc, mass, dipole), curves["cp_gas"], tc, mass, seen):
                    note(f"{prop}: s left out", bad)
                    continue
            if k == "s" and prop in HANDBOOKS:
                eucken = lambda t: Eucken_modified(mass * 1000, curves["cp_gas"](t) - R, curves["gas_viscosity"](t))
                nearest = lambda c: unlike(cas, prop, c, tc, pc, mass, eucken if prop == "gas_conductivity" and "gas_viscosity" in curves else None) or 0
                limit = {"surface_tension": 0.2, "gas_conductivity": 0.6}.get(prop, 0.3)
                if (off := nearest(curve)) > limit:
                    if prop == "surface_tension" and curve.lo < 0.55 * tc:
                        # Its cold end may still be right: carry that to the critical point as Guggenheim does.
                        t = np.linspace(curve.lo, 0.55 * tc, 20)
                        c = np.exp(np.mean(np.log(curve(t)) - 11 / 9 * np.log(1 - t / tc)))
                        curve = Curve("S", "H", [c, 11 / 9, 0, 0, 0, tc], curve.lo, tc)
                    if nearest(curve) > limit:
                        note(f"{prop}: s far from the nearest handbook, left out", f"{100 * off:.0f} %")
                        continue
                    note(f"{prop}: s far from the nearest handbook, its cold end carried on", f"{100 * off:.0f} %")
            if k == "s" and prop == "liquid_viscosity" and curve.hi > 0.78 * tc:
                t = np.linspace(0.77 * tc, min(curve.hi, 0.95 * tc), 8)
                if np.max(np.abs(np.log(curve(t) / [Letsou_Stiel(x, mass * 1000, tc, pc, omega) for x in t]))) > math.log(5):
                    note(f"{prop}: s wild towards the critical point, cut at 0.7 Tc", f"{curve(t[-1]):.2g} Pa s at {t[-1]:.0f} K")
                    curve = Curve(curve.source, curve.form, curve.constants, min(curve.lo, 0.6 * tc), 0.7 * tc, curve.error)
            if k == "s" and prop == "liquid_viscosity" and (off := misjudged(cas, curve, tc, pc, mass)) > 1.5:
                note(f"{prop}: {k} far from the nearest handbook ({'left out' if off > 2.9 else 'kept'})", f"a factor of {off:.1f}")
                if off > 2.9:
                    continue
            if prop == "liquid_viscosity" and k != "c":
                led = led_on(curve, tc, lambda t: Letsou_Stiel(t, mass * 1000, tc, pc, omega))
                if led is None:
                    note(f"{prop}: {k} leads far from the critical point, left out", f"{curve(0.8 * tc):.2g} Pa s at 0.8 Tc")
                    continue
                if led is not curve:
                    note(f"{prop}: led on to the critical point", f"{curve(0.8 * tc):.2g} -> {led(0.8 * tc):.2g} Pa s at 0.8 Tc, off by at most {100 * led.error:.1f} %")
                curve = led
            curves[prop] = curve
            break
        if fluid and chemsep and prop in curves and curves[prop].source == "c" and (other := chemsep.curve(prop)):
            lo, hi = max(other.lo, curves[prop].lo), min(other.hi, curves[prop].hi, 0.95 * tc if not prop.startswith("gas") else 1e9)
            if lo < hi:
                t = np.linspace(lo, hi, 30)
                off = np.max(np.abs(other(t) / curves[prop](t) - 1))
                if off > (0.03 if prop in ("liquid_density", "vaporization") else 0.15):
                    note(f"{prop}: ChemSep differs from CoolProp (used)", f"{100 * off:.0f} %")

    tb = boiling_point(pressure)
    if tb and votes["Tb"][0] and abs(tb / votes["Tb"][0] - 1) > 0.015:
        note("boiling point differs from handbooks", f"{tb:.1f} against {votes['Tb'][0]:.1f} K")
    hf, gf = (chemsep.hf, chemsep.gf) if chemsep else (None, None)
    if cas in CONTRADICTED:
        note("enthalpy of formation dropped", CONTRADICTED[cas])
        hf = gf = None
    if hf is not None and votes["Hfg"][0] is not None and abs(hf - votes["Hfg"][0]) > max(8000, 0.01 * abs(hf)):
        if votes["Hfg"][1] > 1:
            note("heat of formation loses the vote, dropped", f"{hf / 1000:.1f} against {votes['Hfg'][0] / 1000:.1f} kJ/mol")
            hf = gf = None
        else:
            note("heat of formation differs from one handbook (kept)", f"{hf / 1000:.1f} against {votes['Hfg'][0] / 1000:.1f} kJ/mol")

    atoms = simple_formula_parser(meta.formula)
    if gas and (hf is None or misformed(cas, meta.formula, hf, gf) > 8e3) and all(a in ELEMENTS for a in atoms):
        note("enthalpy of formation from NASA", f"{gas[0] / 1000:.1f} kJ/mol, not {'none' if hf is None else f'{hf / 1000:.1f}'}")
        hf = gas[0]
        gf = hf - 298.15 * (gas[1] - sum(ELEMENTS[a] * n for a, n in atoms.items()))

    try:
        polar = prsv2(pressure, tc, pc, omega)
    except ValueError:
        polar = None
    if polar and polar[3] > 0.02:
        note("PRSV2 constants dropped", f"vapour pressure off by {100 * polar[3]:.1f} %")
        polar = None

    traits = {"tc": tc, "pc": pc, "vc": vc, "tb": tb, "mass": mass, "curves": curves, "bonds": bonds(meta.smiles), "dipole": dipole}
    for prop in ("gas_viscosity", "gas_conductivity", "surface_tension", "liquid_conductivity"):
        if prop not in curves and tc > 200 and (curve := estimated(prop, traits)) and not sane(prop, curve, tc, 1 / vc):
            curves[prop] = curve

    number_names = [r for a in ([fluid.name, *fluid.aliases] if fluid else []) if (r := refrigerant(a))]
    if cas in NAMES:
        name = NAMES[cas]
    elif chemsep:
        name = plain(chemsep.name)
    else:
        name = number_names[0] if number_names else plain(meta.common_name or meta.iupac_name)
    extra = list(dict.fromkeys([*SYNONYMS.get(cas, "").split("|"), *(n for n in number_names if n != name)]))
    return {
        "name": name, "cas": cas, "formula": meta.formula, "mass": mass, "tc": tc, "pc": pc, "vc": vc, "omega": omega,
        "tb": tb, "tm": tm, "hf": hf, "gf": gf,
        "sources": source + vc_source + omega_source + "?" * doubt + "!" * bool(unsupported(pressure, handbooks, tm) > 0.15) + "~" * (misformed(cas, meta.formula, hf, gf) > 10e3), "polar": polar,
        "synonyms": synonyms(meta, name, [e for e in extra if e]),
        "volume": chemsep and chemsep.volume, "r": chemsep and chemsep.r, "q": chemsep and chemsep.q,
        "groups": groups(cas, chemsep.groups if chemsep else [], meta, note), "curves": curves, "smiles": meta.smiles,
    }  # fmt: skip


# --- UNIFAC -------------------------------------------------------------------------------------------------------


def subgroup(n):
    """The published number of ChemSep's UNIFAC group `n`: ChemSep has C=C in ninth place, the publications have it as
    70. Above 118 it has groups of its own."""
    return n if n < 9 or 70 < n < 119 else 70 if n == 9 else n - 1 if n <= 70 else None


# What the groups that fit the formula weren't made for: double bonds side by side, acetylene and ethylene themselves,
# rings of three with an oxygen, formamides out of an aldehyde and an amine, disulfides out of two sulfides.
UNLIKE = [Chem.MolFromSmarts(p) for p in ("C=C=C", "[CH1]#[CH1]", "[CH2]=[CH2]", "[OX2]1CC1", "[NX3;H1,H2][CH1]=O", "SS")]


RING_ETHER = Chem.MolFromSmarts("[CH2;R][OX2;R]")


def groups(cas, given, meta, note):
    """UNIFAC groups as (published subgroup, count): ChemSep's where its main groups are the ones DDBST's table has,
    else those the patterns in `thermo` (MIT) find in the structure."""
    molecule = Chem.MolFromSmiles(meta.smiles)
    if any(molecule.HasSubstructMatch(p) for p in UNLIKE):
        return []
    table = {k: g for k, g in thermo.unifac.UFSG.items() if g.main_group_id in thermo.unifac.UF2IP}
    try:
        listed = thermo.unifac.UNIFAC_group_assignment_DDBST(cas, "UNIFAC")
    except KeyError:
        listed = None
    if given:
        numbers = [(subgroup(k), n) for k, n in given]
        if molecule.HasSubstructMatch(RING_ETHER):  # It has its own group, which ChemSep's dioxane lacks.
            numbers = [(27 if k == 25 else k, n) for k, n in numbers]
        if all(k in table for k, _ in numbers):
            if not balanced(numbers, meta.formula):
                note("UNIFAC groups don't add up to the formula, dropped", f"{numbers}, {meta.formula}")
            elif not listed or main_counts(numbers) == main_counts(listed.items()):
                return sorted(numbers)
            else:
                note("UNIFAC groups differ from DDBST's, dropped", f"{numbers} against {listed}")
            return []
        if not listed:
            return []  # ChemSep's groups are of a newer table: what the patterns find instead would be a guess.
    found, _, complete, *_ = smarts_fragment_priority(catalog=list(table.values()), smi=meta.smiles)
    if not complete or not found:
        return []
    numbers = sorted(found.items())
    if not balanced(numbers, meta.formula) or not re.search(r"C(?![a-z])", meta.formula):
        return []
    if listed is not None and listed and main_counts(numbers) != main_counts(listed.items()):
        note("UNIFAC groups differ from DDBST's, dropped", f"{numbers} against {listed}")
        return []
    return numbers


# What the groups whose names aren't their formulas are made of.
GROUP_FORMULAS = {
    "THF": "CH2O", "FURFURAL": "C5H4O2", "DOH": "C2H6O2", "DMSO": "C2H6OS", "ACRY": "C3H3N", "CL-(C=C)": "Cl",
    "CH=-C": "C2H", "C=-C": "C2", "DMF": "C3H7NO", "NMP": "C5H9NO", "MORPH": "C4H9NO", "(CH2)2SU": "C4H8O2S",
    "CH2CHSU": "C4H7O2S", "HCON(CH2)2": "C3H5NO", "AM(CH3)2": "C3H6NO", "AM(CH2)2": "C3H4NO", "BR": "Br",
}  # fmt: skip


def balanced(numbers, formula):
    """Whether the groups add up to the formula. An ether group alone is no molecule, though formaldehyde fits it."""
    if len(numbers) == 1 and thermo.unifac.UFSG[numbers[0][0]].main_group == "CH2O":
        return False
    total = Counter()
    for k, n in numbers:
        name = thermo.unifac.UFSG[k].group
        if name in ("IMIDAZOL", "BTI"):
            return False
        spelled = GROUP_FORMULAS.get(name) or name.replace("AMH", "CONH").replace("AM", "CON").replace("AC", "C").replace("CL", "Cl").replace("SI", "Si").replace("=", "").replace("-", "")
        for element, count in re.findall(r"([A-Z][a-z]?)(\d*)", spelled):
            total[element] += n * int(count or 1)
    return total == Counter({e: int(c or 1) for e, c in re.findall(r"([A-Z][a-z]?)(\d*)", formula)})


def main_counts(numbers):
    out = Counter()
    for k, n in numbers:
        out[thermo.unifac.UFSG[k].main_group_id] += n
    return out


# --- Files --------------------------------------------------------------------------------------------------------

LICENCE = """\
# Made by scripts/compounds.py; don't edit. Holds data from ChemSep 8.32, copyright Harry Kooijman and Ross Taylor,
# under the Artistic License 2.0 (LICENSE-chemsep), changed: selected, checked, refitted and merged with other sources.
# NOTICES.md has the others."""


def optional(x):
    return "" if x is None else number(float(x))


def write_compounds(records):
    # A name leads to one compound: a compound's own name before another's synonym, and shared synonyms to none.
    owners = defaultdict(set)
    for r in records:
        for s in r["synonyms"]:
            owners[key(s)].add(r["cas"])
    for cas, given in SYNONYMS.items():
        for s in given.split("|"):
            owners[key(s)].add(cas)
    names = Counter(key(r["name"]) for r in records)
    assert max(names.values()) == 1, [n for n, k in names.items() if k > 1]
    lines = [
        LICENCE,
        "# name, CAS, formula, molar mass (g/mol), Tc (K), Pc (Pa), Vc (m3/mol), omega, their sources, Tb (K), Tm (K),",
        "# enthalpy and Gibbs energy of formation (J/mol), synonyms, UNIFAC groups, UNIQUAC r and q, Wilson volume (m3/mol),",
        "# PRSV2 constants; then curves: source, form, largest error of a fit in %, range (K), constants, in the order",
        "# " + ", ".join(CURVES),
        "# Sources: c CoolProp, s ChemSep, m measurements, f PCP-SAFT with FeOs's constants, n NASA, j Joback's groups, e other",
        "# estimates, d derived; capital if tied to the critical point or refitted. After them: ? the critical point",
        "# misses the handbooks by more than 1.5 % (Tc) or 8 % (Pc); ! the vapour pressure somewhere by more than 15 %;",
        "# ~ the enthalpy or Gibbs energy of formation by more than 10 kJ/mol; H the heat of vaporisation by more than 10 %,",
        "# or it is an acid's by PCP-SAFT; L the liquid's viscosity falls away near the critical point.",
    ]
    for r in sorted(records, key=lambda r: key(r["name"])):
        synonyms = [s for s in r["synonyms"] if len(owners[key(s)]) == 1 and not names[key(s)]]
        r["synonyms"] = synonyms
        lines.append("\t".join([
            r["name"], r["cas"], r["formula"], number(r["mass"] * 1000), *(number(r[k]) for k in ("tc", "pc", "vc", "omega")), r["sources"],
            *(optional(r[k]) for k in ("tb", "tm", "hf", "gf")), "|".join(synonyms), " ".join(f"{k}:{n}" for k, n in r["groups"]),
            " ".join(number(x) for x in (r["r"], r["q"])) if r["r"] and r["q"] else "", optional(r["volume"]),
            " ".join(number(x) for x in r["polar"][:3]) if r["polar"] else "", *(c.text() if (c := r["curves"].get(p)) else "" for p in CURVES),
        ]))  # fmt: skip
    (OUT / "compounds.txt").write_text("\n".join(lines) + "\n")


def by_groups(a, b, t):
    """Both ln gamma by UNIFAC 2.0, as a function of an array of mole fractions; None without groups."""
    if not a["groups"] or not b["groups"]:
        return None
    try:
        model = thermo.unifac.UNIFAC.from_subgroups(
            T=t, xs=[0.5, 0.5], chemgroups=[dict(a["groups"]), dict(b["groups"])], subgroups=thermo.unifac.UFSG,
            interaction_data=thermo.unifac.UF2IP, version=0)  # fmt: skip
    except (KeyError, ValueError):
        return None
    return lambda x: np.log([model.to_T_xs(t, [v, 1 - v]).gammas() for v in x]).T


def screen(tables, known, divided):
    """Leave out the activity models' fits that nothing else bears out: the data didn't tell. Which those were:
    `[(model, cas, cas)]`."""
    out = []
    for name in mixtures.ACTIVITY:
        for (i, j), values in tables[name].items():
            pair = a, b = known[i], known[j]
            what = f"{name} {a['name']} + {b['name']}"
            others = [mixtures.at_dilution(k, tables[k][i, j], pair) for k in mixtures.ACTIVITY if k != name and (i, j) in tables[k]]
            here, near = mixtures.at_dilution(name, values, pair), others
            if groups := by_groups(a, b, 330.0):
                one, two = groups(np.array([1e-9, 1 - 1e-9]))
                near = [*others, (float(one[0]), float(two[1]))]
            apart = [max(abs(x - y) for x, y in zip(here, o)) for o in near]
            if min(apart, default=0.0) > 2.5 or groups and apart[-1] > 8 or min(here) < -9:
                say = lambda o: "/".join(f"{x:.1f}" for x in o)
                out.append((name, i, j, "pairs far from every other estimate, left out: ln gamma at dilution", f"{what}: {say(here)} against {', '.join(map(say, near)) or 'nothing'}"))
            elif frozenset((a["inchi"], b["inchi"])) not in divided and (t := split_alone(name, values, pair)):
                out.append((name, i, j, "pairs with two liquids that nothing else has, left out", f"{what}: at {t:.0f} K"))
    for name, i, j, kind, text in out:
        problems[kind].append(text)
        del tables[name][i, j]
    return [(name, i, j) for name, i, j, *_ in out]


def split_alone(name, values, pair):
    """At which temperature a model has two liquids where UNIFAC doesn't, if so. Boiling points tell little about that,
    and the other models were fitted to the same. UNIFAC only just splits liquids that mix, too, to -0.35 for water and
    2-methyl-2-propanol; of those that the archive has two liquids for, half are below -0.75."""
    for t in (298.15, 330.0):
        if t > 0.95 * min(p["tc"] for p in pair) or mixtures.stability(lambda x: mixtures.ACTIVITY[name](values, t, x, pair)) >= 0:
            continue
        groups = by_groups(*pair, t)
        if not groups or mixtures.stability(groups) > -0.4:
            return t
    return None


def write_pairs(records, interactions, vapors, divided):
    known = {r["cas"]: r for r in records}
    lines = [
        "# Made by scripts/compounds.py; don't edit. NOTICES.md has the sources and their licences.",
        "# Interactions of pairs of compounds i and j, by CAS number, fitted by scripts/mixtures.py to measurements in the",
        "# ThermoML/Data Archive or, for pr and srk, to CoolProp's mixture models where that has none.",
        "# pr      kij, Peng and Robinson's equation",
        "# srk     kij, Soave's",
        "# nrtl    bij bji alpha        tau = b/(R T), b in J/mol",
        "# uniquac bij bji              ln tau = b/(R T), b in J/mol",
        "# wilson  aij aji bij bji      ln Lambda = a + b/(R T), b in J/mol",
        "# And from FeOs (MIT), PCP-SAFT: of a compound, its spheres, their diameter (A) and energy (K), dipole moment (D),",
        "# donors and acceptors of hydrogen bonds, and the relative volume and energy (K) of a bond; of a pair, its kij, or",
        "# the volume and energy of a bond between them.",
        "# saft    m sigma epsilon mu donors acceptors kappa epsilon_ab",
        "# saft-k  kij",
        "# saft-ab kappa epsilon_ab",
        "# CPA's constants of a compound that doesn't bond with itself, fitted to the curves in compounds.txt.",
        "# cpa     a (Pa m6/mol2) b (dm3/mol) c",
    ]
    # Wilson's equation needs the liquid's molar volume, UNIQUAC the size and surface of a molecule.
    for r in records:
        density = r["curves"].get("liquid_density")
        r["molar"] = 1 / density(min(298.15, 0.7 * r["tc"])) if density else None
        if not (r["r"] and r["q"]) and r["groups"]:
            r["r"], r["q"] = (float(f"{sum(n * getattr(thermo.unifac.UFSG[k], x) for k, n in r['groups']):.6g}") for x in "RQ")
    tables, papers, measured = mixtures.fitted(records, vapors, lambda kind, text: problems[kind].append(text))
    (OUT.parent.parent.parent.parent / "target/papers.json").write_text(json.dumps(sorted(papers)))
    for name, i, j in screen(tables, known, divided):
        if values := mixtures.fit_mixing(name, *measured[i, j]):
            problems["pairs fitted again for one liquid"].append(f"{name} {known[i]['name']} + {known[j]['name']}")
            tables[name][i, j] = values
    screen(tables, known, divided)
    count = {name: len(table) for name, table in tables.items()}
    lines += [" ".join([name, i, j, *map(number, values)]) for name, table in tables.items() for (i, j), values in table.items()]
    count |= write_equations(records, interactions, lines)
    (OUT / "pairs.txt").write_text("\n".join(lines) + "\n")
    return count


def write_equations(records, interactions, lines):
    """Add the constants of PC-SAFT and CPA to `lines`."""
    count, good = Counter(), set()
    for r in records:
        saft = r["saft"]
        if saft is None:
            continue
        # Whether they give this file's vapour pressure and density.
        t = saft.t[(saft.t > 0.5 * r["tc"]) & (saft.t < 0.85 * r["tc"]) & (saft.p > 100)]
        if len(t) < 5:
            continue
        p = np.mean(np.abs(saft.p[np.isin(saft.t, t)] / r["curves"]["vapor_pressure"](t) - 1))
        d = r["curves"].get("liquid_density")
        rho = np.mean(np.abs(saft.rho[np.isin(saft.t, t)] / d(t) - 1)) if d else 0
        if p > 0.08 or rho > 0.05:
            problems["PCP-SAFT constants left out"].append(f"{r['name']}: vapour pressure off by {100 * p:.0f} %, density by {100 * rho:.0f} %")
            continue
        x = saft.record
        site = (x.get("association_sites") or [{}])[0]
        lines.append(" ".join(["saft", r["cas"], *(number(v) for v in (x["m"], x["sigma"], x["epsilon_k"], x.get("mu", 0.0), site.get("na", 0), site.get("nb", 0), site.get("kappa_ab", 0), site.get("epsilon_k_ab", 0)))]))
        good.add(r["cas"])
        count["saft"] += 1
    for pair in interactions:
        i, j = pair["id1"]["cas"], pair["id2"]["cas"]
        if not {i, j} <= good:
            continue
        # A hydrogen bond has some 1000 to 3500 K. One of 12000 K between water and methyldiethanolamine, or of -3900 K
        # between water and guaiacol, is what a fit without enough data ran off to.
        if any(not 0 < site["epsilon_k_ab"] < 4500 for site in pair.get("association_sites", [])):
            problems["PCP-SAFT's interactions with an impossible bond, left out"].append(f"{pair['id1']['name']} + {pair['id2']['name']}: {pair['association_sites'][0]['epsilon_k_ab']:.0f} K")
            continue
        if pair.get("k_ij"):
            lines.append(f"saft-k {i} {j} {number(round(pair['k_ij'], 5))}")
            count["saft-k"] += 1
        for site in pair.get("association_sites", []):
            lines.append(f"saft-ab {i} {j} {number(site['kappa_ab'])} {site['epsilon_k_ab']:.6g}")
            count["saft-ab"] += 1
    for r in records:
        if bonds(r["smiles"]) or set(re.findall("[A-Z][a-z]?", r["formula"])) <= {"H", "O", "F", "Cl", "I", "Br", "N"}:
            continue  # It bonds with itself, or is no such molecule.
        found = mixtures.plain_cpa(r)
        if found is None or found[3] > 0.03 or found[4] > 0.03:
            problems["CPA constants left out"].append(f"{r['name']}: " + (f"vapour pressure off by {100 * found[3]:.1f} %, density by {100 * found[4]:.1f} %" if found else "no density"))
            continue
        lines.append(" ".join(["cpa", r["cas"], *(f"{x:.6g}" for x in (found[0], found[1] * 1000, found[2]))]))
        count["cpa"] += 1
    return dict(count)


def hydrogens(smiles):
    """The structure with the hydrogens of every atom written."""
    from rdkit import Chem

    return Chem.MolToSmiles(Chem.MolFromSmiles(smiles), allHsExplicit=True)


def write_unifac():
    a = thermo.unifac.UF2IP
    table = {k: g for k, g in thermo.unifac.UFSG.items() if g.main_group_id in a}
    lines = [
        "# Made by scripts/compounds.py; don't edit. UNIFAC 2.0: N. Hayer, T. Wendel, S. Mandt, H. Hasse, F. Jirasek,",
        "# Chem. Eng. J. 504 (2025) 158667, doi 10.1016/j.cej.2024.158667, CC BY 4.0; reformatted. From `thermo` (MIT).",
        "# group: subgroup, main group, R, Q, name. a: main groups m and n, a_mn (K).",
    ]
    lines += [f"group {k} {g.main_group_id} {number(g.R)} {number(g.Q)} {g.group}" for k, g in sorted(table.items())]
    lines += [f"a {m} {n} {number(x)}" for m in sorted(a) for n, x in sorted(a[m].items()) if m != n]
    (OUT / "unifac.txt").write_text("\n".join(lines) + "\n")


def independent(records):
    """Compare every curve with an estimate that uses none of its source, and print how many agree and which don't."""
    import chemicals

    def estimates(r):
        tc, pc, vc, w, m, tb = (r[k] for k in ("tc", "pc", "vc", "omega", "mass", "tb"))
        smiles = Joback(r["smiles"]) if r["groups"] else None
        cp = smiles and smiles.success and smiles.Cpig_coeffs(smiles.counts)
        yield "vapor_pressure", 0.55 * tc, lambda t: chemicals.Ambrose_Walton(T=t, Tc=tc, Pc=pc, omega=w), 0.15
        yield "vapor_pressure", 0.9 * tc, lambda t: chemicals.Ambrose_Walton(T=t, Tc=tc, Pc=pc, omega=w), 0.05
        yield "liquid_density", 0.65 * tc, lambda t: 1 / chemicals.COSTALD(t, tc, vc, w), 0.1
        yield "vaporization", 0.65 * tc, lambda t: chemicals.MK(t, tc, w), 0.1
        if cp:
            yield "cp_gas", 400, lambda t: float(np.polyval(cp[::-1], t)), 0.1
        yield "liquid_viscosity", 0.8 * tc, lambda t: chemicals.Letsou_Stiel(T=t, MW=m * 1000, Tc=tc, Pc=pc, omega=w), 0.5
        yield "gas_viscosity", 0.9 * tc, lambda t: chemicals.Stiel_Thodos(T=t, Tc=tc, Pc=pc, MW=m * 1000), 0.2
        if tb:
            yield "surface_tension", 0.65 * tc, lambda t: chemicals.Brock_Bird(t, tb, tc, pc), 0.25
            yield "liquid_conductivity", 0.6 * tc, lambda t: chemicals.Sato_Riedel(t, m * 1000, tb, tc), 0.35
        if mu := r["curves"].get("gas_viscosity"):
            yield "gas_conductivity", 0.9 * tc, lambda t: chemicals.Eucken_modified(m * 1000, r["curves"]["cp_gas"](t) - R, mu(t)), 0.35

    table, far = defaultdict(list), defaultdict(list)
    for r in records:
        for prop, t, estimate, limit in estimates(r):
            curve = r["curves"].get(prop)
            if not curve or curve.source == "e" or prop == "liquid_density" and "e" in r["sources"] or not (prop == "vapor_pressure" or curve.lo * 0.95 <= t <= curve.hi * 1.05):
                continue
            off = float(curve(t)) / estimate(t) - 1
            table[prop, limit].append(abs(off))
            if abs(off) > limit:
                far[prop].append((abs(off), f"{r['name']} ({curve.source}) {100 * off:+.0f} %"))
    print("\nAgainst independent estimates (curve: compounds, half within, 90 % within, beyond the limit)")
    for (prop, limit), offs in table.items():
        print(f"  {prop}: {len(offs)}, {100 * np.median(offs):.1f} %, {100 * np.percentile(offs, 90):.1f} %, {sum(o > limit for o in offs)} beyond {100 * limit:.0f} %")
    checked = {r["cas"] for r in records}
    print(f"  {len(checked)} of {len(records)} compounds checked")
    if "--report" in sys.argv:
        for prop, lines in far.items():
            print(f"  far, {prop}: " + "; ".join(x for _, x in sorted(lines, reverse=True)))


def main():
    warnings.simplefilter("ignore")
    thermo.unifac.load_unifac_ip()
    xml = ET.parse(CHEMICALS / "Misc/ChemSep8.32.xml").getroot()
    chemsep = {c.cas: c for c in map(ChemSep, xml.iter("compound"))}
    # Not compounds: blends, and the spin isomers of hydrogen.
    fluids = {}
    for f in CP.FluidsList():
        cas = CP.get_fluid_param_string(f, "CAS")
        if re.fullmatch(r"\d+-\d\d-\d", cas) and not CP.get_fluid_param_string(f, "pure") == "false":
            fluid = Fluid(f)
            if (error := fluid.curve("vapor_pressure").error) > 0.02:
                problems["CoolProp's fluid not used: no smooth vapour pressure"].append(f"{f}: {100 * error:.0f} %")
            else:
                fluids[cas] = fluid
    rows = list(csv.reader(open(CHEMICALS / "Phase Change/Bell 2018 je7b00967_si_001.tsv"), delimiter="\t"))[1:]
    evaluated = {r[6]: {"Tc": float(r[0]), "Pc": float(r[1])} for r in rows}
    constants, interactions, heat = sources.fluid_constants()
    HEAT.update(heat)
    measurements, vapors, divided = sources.measurements()
    gases = sources.ideal_gases(set(NASA.values()))
    safts = {cas: Saft(x) for cas, x in constants.items() if cas}
    given = {cas: (fluids.get(cas) or chemsep.get(cas)).tc for cas in [*chemsep, *fluids]}
    backed = lambda cas: (v := vote("Tc", cas))[1] and abs(given[cas] / v[0] - 1) < 0.01
    Saft.calibrate([(s, given[cas]) for cas, s in safts.items() if cas in given and backed(cas)])
    records, inchi = [], {}
    for cas in dict.fromkeys([*chemsep, *fluids, *safts]):
        c, f = chemsep.get(cas), fluids.get(cas)
        try:
            meta = search_chemical(cas)
        except ValueError:
            meta = None
        inchi[cas] = "InChI=1S/" + meta.InChI if meta and meta.InChI else None
        found = measurements.get(inchi[cas])
        made = build(cas, c, f, evaluated.get(meta and meta.InChI_key), Measured(found) if found else None, safts.get(cas), gases.get(NASA.get(cas)))
        if not isinstance(made, str) and not c and not f and (made := worth(made) or made) and isinstance(made, str):
            problems["not taken from PCP-SAFT"].append(f"{safts[cas].name} ({cas}): {made}")
        elif isinstance(made, str):
            problems["LEFT OUT" if c or f else "not taken from PCP-SAFT"].append(f"{(c or f or safts[cas]).name} ({cas}): {made}")
        else:
            if any(key(made["name"]) == key(r["name"]) for r in records):
                continue  # A mirror image.
            made["inchi"], made["saft"] = inchi[cas], safts.get(cas)
            # CoolProp's critical points belong to reference equations.
            if "?" not in made["sources"] and made["sources"][0] != "c" and far(cas, made["tc"], made["pc"]):
                made["sources"] += "?"
            made["sources"] += "H" * bool(latent_unsure(cas, made)) + "L" * bool(thin_when_hot(made))
            records.append(made)
    return records, interactions, vapors, divided


def worth(record):
    """Why a compound that only PCP-SAFT describes isn't taken, if it isn't."""
    if record["cas"] in COMMON or record["cas"] in FAMILIAR:
        return None
    if set(record["sources"]) & set("?!"):
        return "doubtful, and not common"
    if record["curves"]["cp_gas"].source == "j":
        return "only an estimated heat capacity, and not common"
    return None


if __name__ == "__main__":
    records, interactions, vapors, divided = main()
    OUT.mkdir(exist_ok=True)
    pairs = write_pairs(records, interactions, vapors, divided)
    write_compounds(records)
    write_unifac()
    print(f"{len(records)} compounds, pairs {pairs}")
    for prop in CURVES:
        curves = [c for r in records if (c := r["curves"].get(prop))]
        errors = sorted(c.error for c in curves if c.error)
        print(f"{prop}: {len(curves)}, sources {dict(Counter(c.source for c in curves))}, largest error of a fit: median {100 * statistics.median(errors or [0]):.2g} %, worst {100 * max(errors or [0]):.2g} %")
    independent(records)
    if "--report" in sys.argv:
        for kind, lines in problems.items():
            print(f"\n== {kind}: {len(lines)}")
            print("\n".join(lines))
