"""Parameters of pairs of compounds fitted to measured vapour-liquid equilibria, and CPA's constants fitted to vapour
pressures and densities: for compounds.py.

The measurements are those of the ThermoML/Data Archive (see sources.py). For the equations of state, CoolProp's mixture
models (MIT) stand in where there are none. A fit is kept only when it reproduces most of its data."""

import math
from concurrent.futures import ProcessPoolExecutor

import CoolProp.CoolProp as CP
import numpy as np
from scipy.optimize import least_squares, minimize_scalar

R = 8.31446261815324
KINDS = {"pr": (1 + math.sqrt(2), 1 - math.sqrt(2), 0.4572355289213822, 0.07779607390388846), "srk": (1.0, 0.0, 0.42748023354034137, 0.08664034996495773)}

# --- Cubic equations of state, over arrays ------------------------------------------------------------------------


def slope(kind, w):
    if kind == "srk":
        return 0.48 + w * (1.574 - 0.176 * w)
    return 0.37464 + w * (1.54226 - 0.26992 * w)


def largest_and_smallest(c2, c1, c0):
    """The largest and the smallest real root of z^3 + c2 z^2 + c1 z + c0, for arrays."""
    q, r = (c2 * c2 - 3 * c1) / 9, (2 * c2**3 - 9 * c2 * c1 + 27 * c0) / 54
    three = r * r < q**3
    angle = np.arccos(np.clip(r / np.sqrt(np.where(three, q, 1.0)) ** 3, -1, 1))
    high = -2 * np.sqrt(np.where(three, q, 0)) * np.cos((angle + 2 * np.pi) / 3) - c2 / 3
    low = -2 * np.sqrt(np.where(three, q, 0)) * np.cos(angle / 3) - c2 / 3
    s = -np.sign(r) * np.cbrt(np.abs(r) + np.sqrt(np.maximum(r * r - q**3, 0)))
    one = s + np.where(s == 0, 0, q / np.where(s == 0, 1, s)) - c2 / 3
    return np.where(three, high, one), np.where(three, low, one)


def ln_phi(kind, t, p, x, a, b, k, liquid):
    """Of two compounds: `x`, `a` and `b` are pairs of arrays."""
    u, v = KINDS[kind][:2]
    cross = np.sqrt(a[0] * a[1]) * (1 - k)
    each = (x[0] * a[0] + x[1] * cross, x[0] * cross + x[1] * a[1])
    am, bm = x[0] * each[0] + x[1] * each[1], x[0] * b[0] + x[1] * b[1]
    A, B = am * p / (R * t) ** 2, bm * p / (R * t)
    top, bottom = largest_and_smallest((u + v - 1) * B - 1, A + u * v * B * B - (u + v) * B * (B + 1), -(A * B + u * v * B * B * (B + 1)))
    z = np.where(liquid, bottom, top)
    z = np.maximum(z, B * (1 + 1e-9))
    log = np.log((z + u * B) / (z + v * B)) / (u - v)
    return [b[i] / bm * (z - 1) - np.log(z - B) - A / B * (2 * each[i] / am - b[i] / bm) * log for i in (0, 1)]


def bubble(kind, t, x1, guess, one, two, k):
    """The pressure at which liquids of `x1` start to boil; not a number where that isn't found."""
    omega_a, omega_b = KINDS[kind][2:]
    a, b, wilson = [], [], []
    for r in (one, two):
        a.append(omega_a * (R * r["tc"]) ** 2 / r["pc"] * (1 + slope(kind, r["omega"]) * (1 - np.sqrt(t / r["tc"]))) ** 2)
        b.append(omega_b * R * r["tc"] / r["pc"])
        wilson.append(r["pc"] * np.exp(5.373 * (1 + r["omega"]) * (1 - r["tc"] / t)))
    x, p = (x1, 1 - x1), guess.copy()
    ratio = [w / p for w in wilson]
    for _ in range(120):
        s = x[0] * ratio[0] + x[1] * ratio[1]
        y = [x[i] * ratio[i] / s for i in (0, 1)]
        liquid, vapor = ln_phi(kind, t, p, x, a, b, k, True), ln_phi(kind, t, p, y, a, b, k, False)
        ratio = [np.exp(np.clip(liquid[i] - vapor[i], -30, 30)) for i in (0, 1)]
        s = x[0] * ratio[0] + x[1] * ratio[1]
        p = p * np.clip(s, 0.5, 2)
        if np.nanmax(np.abs(s - 1)) < 1e-6:
            break
    same = np.abs(ratio[0] - 1) + np.abs(ratio[1] - 1) < 1e-3
    return np.where((np.abs(s - 1) < 1e-3) & ~same, p, np.nan)


def misses(kind, rows, one, two, k):
    t, p, x = rows.T
    with np.errstate(all="ignore"):
        found = bubble(kind, t, x, p, one, two, k)
    # A state that it has no equilibrium for counts as a large miss.
    return np.where(np.isfinite(found), np.abs(np.log(np.where(np.isfinite(found), found, 1) / p)), 0.5)


def fit_interaction(kind, rows, one, two):
    """`(k, typical miss, miss of nine in ten, the same without k)`."""
    cost = lambda k: float(np.mean(np.minimum(misses(kind, rows, one, two, k), 0.3)))
    grid = np.arange(-0.2, 0.61, 0.05)
    at = grid[int(np.argmin([cost(k) for k in grid]))]
    k = minimize_scalar(cost, bounds=(at - 0.05, at + 0.05), method="bounded", options={"xatol": 1e-4}).x
    off = misses(kind, rows, one, two, k)
    return round(float(k), 4), float(np.median(off)), float(np.percentile(off, 90)), float(np.median(misses(kind, rows, one, two, 0.0)))


# --- Activity coefficients ------------------------------------------------------------------------------------------


def nrtl(v, t, x1, _):
    x2, g, h = 1 - x1, v[0] / (R * t), v[1] / (R * t)
    G, H = np.exp(-v[2] * g), np.exp(-v[2] * h)
    one = x2**2 * (h * (H / (x1 + x2 * H)) ** 2 + g * G / (x2 + x1 * G) ** 2)
    two = x1**2 * (g * (G / (x2 + x1 * G)) ** 2 + h * H / (x1 + x2 * H) ** 2)
    return one, two


def wilson(v, t, x1, _):
    x2 = 1 - x1
    L, M = np.exp(v[0] + v[2] / (R * t)), np.exp(v[1] + v[3] / (R * t))
    s, u = x1 + L * x2, x2 + M * x1
    d = L / s - M / u
    return -np.log(s) + x2 * d, -np.log(u) - x1 * d


def uniquac(v, t, x1, pair):
    x = np.array([x1, 1 - x1])
    r, q = (np.array([[p[k]] for p in pair]) for k in "rq")
    volume, surface = r / (r * x).sum(0), q / (q * x).sum(0)
    theta = x * surface
    tau_12, tau_21 = np.exp(v[0] / (R * t)), np.exp(v[1] / (R * t))
    s1, s2 = theta[0] + theta[1] * tau_21, theta[0] * tau_12 + theta[1]
    combined = 1 - volume + np.log(volume) - 5 * q * (1 - volume / surface + np.log(volume / surface))
    one = q[0] * (1 - np.log(s1) - theta[0] / s1 - theta[1] * tau_12 / s2)
    two = q[1] * (1 - np.log(s2) - theta[0] * tau_21 / s1 - theta[1] / s2)
    return combined[0] + one, combined[1] + two


# ln gamma of both compounds, from the constants as they are in pairs.txt.
ACTIVITY = {"nrtl": nrtl, "wilson": wilson, "uniquac": uniquac}


def in_full(name, v, pair, mixes=False):
    """The constants as they are in pairs.txt, from the two that are fitted. With an alpha of 0.47, which its authors gave
    to alcohols with hydrocarbons, NRTL has one liquid where 0.3 has two, and fits alcohols and water no worse."""
    ratio = math.log(pair[1]["molar"] / pair[0]["molar"]) if name == "wilson" else 0
    return {"nrtl": [*v, 0.47 if mixes else 0.3], "uniquac": [*v], "wilson": [ratio, -ratio, *v]}[name]


ENDS = np.array([0.0, 1.0])


def at_dilution(name, values, pair, t=330.0):
    """ln gamma of a trace of each of two compounds in the other."""
    one, two = ACTIVITY[name](values, t, ENDS, pair)
    return float(one[0]), float(two[1])


def stability(gammas):
    """How far a liquid of two compounds is from splitting at its worst composition: 1 if it is ideal, below 0 if it
    splits. `gammas` gives both ln gamma at an array of mole fractions."""
    x = np.linspace(0.002, 0.998, 250)
    one, two = gammas(x)
    g = x * (np.log(x) + one) + (1 - x) * (np.log(1 - x) + two)
    return float(np.min((x * (1 - x))[1:-1] * np.diff(g, 2)) / (x[1] - x[0]) ** 2)


def residuals(name, values, pressures, traces, pair):
    """ln of the calculated over the measured pressure; and the misses of ln gamma."""
    out = []
    if len(pressures):
        t, p, x = pressures.T
        one, two = ACTIVITY[name](values, t, x, pair)
        # A trace needs its exponent bounded for the search only.
        g, h = np.exp(np.clip(one, -20, 20)), np.exp(np.clip(two, -20, 20))
        out.append(np.log((x * g * pair[0]["curves"]["vapor_pressure"](t) + (1 - x) * h * pair[1]["curves"]["vapor_pressure"](t)) / p))
    if len(traces):
        t, x, which, ln = traces.T
        gammas = ACTIVITY[name](values, t, x, pair)
        out.append((np.where(which == 0, gammas[0], gammas[1]) - ln) * 0.3)
    return np.concatenate(out)


def fit_activity(name, pressures, traces, pair, mixes=False):
    """Two constants, their typical miss and that of nine in ten. Boiling points between, say, 0.2 and 0.8 leave open what
    a trace of either compound does, and the best fit then may have any ln gamma there, 7 or -20; so a large one costs a
    little, much less than the points do where they can tell. With `mixes`, a second liquid costs a lot."""

    def cost(v):
        values = in_full(name, v, pair, mixes)
        off = np.append(residuals(name, values, pressures, traces, pair), 0.01 * np.array(at_dilution(name, values, pair)))
        if mixes:
            off = np.append(off, [2 * max(0, 0.05 - stability(lambda x: ACTIVITY[name](values, t, x, pair))) for t in (298.15, 330.0)])
        return np.clip(np.nan_to_num(off, nan=5), -5, 5)

    best = None
    starts = [(0, 0), (3000, 3000), (6000, 0), (0, 6000), (-2000, 3000), (3000, -2000), (9000, 4000)]
    for start in starts:
        v0 = np.array(start) * (1 if name == "nrtl" else -0.5)
        found = least_squares(cost, v0, x_scale=1000, loss="soft_l1", f_scale=0.05, max_nfev=200)
        if best is None or found.cost < best.cost:
            best = found
    values = in_full(name, best.x, pair, mixes)
    off = np.abs(residuals(name, values, pressures, traces, pair))
    return values, float(np.median(off)), float(np.percentile(off, 90))


def vapor_misses(name, values, rows, pair):
    """How far the mole fraction in the vapour is from the measured one, which no fit was given."""
    known = [(t, x, y) for _, t, p, x, y, _, _ in rows if y is not None and x and 0.01 < x < 0.99 and p and p < 2.5e5]
    if len(known) < 4:
        return None
    t, x, y = np.array(known).T
    one, two = ACTIVITY[name](values, t, x, pair)
    a = x * np.exp(one) * pair[0]["curves"]["vapor_pressure"](t)
    b = (1 - x) * np.exp(two) * pair[1]["curves"]["vapor_pressure"](t)
    return np.abs(a / (a + b) - y)


def follows(name, values, typical, most, rows, pair):
    """Whether a fit is good enough to keep. The vapour's composition, which it wasn't given, may confirm one to
    measurements that scatter: 1-butanol with water is off by 15 % in a tenth of the pressures, and by 0.009 in the vapour.
    The vapour of an acid is far from ideal, which the fitted constants make up for in the pressure; so that needs it."""
    if np.max(np.abs(values)) > 25000:
        return False
    vapor = vapor_misses(name, values, rows, pair)
    if vapor is not None and np.median(vapor) < 0.02:
        return typical < 0.05 and most < 0.2
    return (vapor is None or np.median(vapor) < 0.04) and typical < 0.03 and most < 0.1 and not any(map(bonds_in_vapor, pair))


# --- All pairs ----------------------------------------------------------------------------------------------------


def thinned(rows, most=250):
    return rows[:: len(rows) // most + 1]


def sort(rows, pair):
    """The rows of one pair as those for activity coefficients at low pressure, traces, and those for equations of state."""
    low, traces, high = [], [], []
    one, two = pair
    for doi, t, p, x, y, g1, g2 in rows:
        if x is None or not 0 <= x <= 1:
            continue
        cold = t < 0.97 * min(one["tc"], two["tc"])
        for which, g in ((0, g1), (1, g2)):
            if g and g > 0 and cold:
                traces.append((t, x, which, math.log(g)))
        if not p or not 0.005 < x < 0.995:
            continue
        high.append((t, p, x))
        if cold and 500 < p < 2.5e5:
            low.append((t, p, x))
    array = lambda rows, n: np.array(thinned(sorted(set(rows)))) if rows else np.empty((0, n))
    return array(low, 3), array(traces, 4), array(high, 3)


def bonds_in_vapor(record):
    """Whether its vapour is far from ideal at any pressure: acids pair up."""
    return any(k == 42 for k, _ in record["groups"]) or record["cas"] in ("7664-39-3", "64-18-6", "50-00-0", "10102-44-0", "10544-72-6", "7647-01-0")


def modelled(cas):
    """The pairs of these compounds that CoolProp has a mixture model for, with its names for the two. One it has from
    REFPROP, by permission: that isn't ours to pass on."""
    names = {CP.get_fluid_param_string(f, "CAS"): f for f in CP.FluidsList()}
    pairs = [tuple(p.split("&")) for p in CP.get_global_param_string("mixture_binary_pairs_list").split(",")]
    given = lambda p: CP.get_mixture_binary_pair_data(*p, "BibTeX")
    return {p: (names[p[0]], names[p[1]]) for p in pairs if set(p) <= cas & names.keys() and "REFPROP" not in given(p)}


def only_averaged(one, two):
    """Whether CoolProp's mixture model has nothing measured for a pair: then its constants are all 1, or give the plain
    mean of the critical temperatures, and what comes out isn't a mixture (0.09 for isobutane and octane)."""
    given = lambda k: float(CP.get_mixture_binary_pair_data(one["cas"], two["cas"], k))
    try:
        beta, gamma, own = given("betaT"), given("gammaT"), given("F")
    except ValueError:
        return True  # A model of another kind, which `reference` can't use.
    mean = (one["tc"] + two["tc"]) / 2 / math.sqrt(one["tc"] * two["tc"])
    return beta == 1 and own == 0 and (gamma == 1 or abs(gamma - mean) < 1e-3)


def reference(a, b, one, two):
    """Bubble points by CoolProp's mixture model, at temperatures where the heavier compound is in use and no solid: further
    down, two liquids of nitrogen and an alkane were taken for one."""
    rows = []
    if only_averaged(one, two):
        return np.empty((0, 3))
    state = CP.AbstractState("HEOS", f"{a}&{b}")
    light, heavy = sorted((one, two), key=lambda r: r["tc"])
    low, high = light["tc"], heavy["tc"]
    for t in np.linspace(max(0.75 * low, 0.5 * high, heavy["tm"] or 0), max(0.9 * low, 0.8 * high), 4):
        for x in (0.01, 0.03, 0.1, 0.25, 0.5, 0.75):
            x = x if light is one else 1 - x  # The lighter compound: hydrogen boils liquids with little of it.
            try:
                state.set_mole_fractions([x, 1 - x])
                state.update(CP.QT_INPUTS, 0, t)
                if 1e3 < state.p() < 1.2e7:
                    rows.append((t, state.p(), x))
            except ValueError:
                continue
    return np.array(rows) if rows else np.empty((0, 3))


def fit_model(job):
    """Interactions of the two cubic equations from CoolProp's mixture model, where they can follow it, and are 10 % off
    without one. A smaller one makes up for the equation's own error near the critical point and does harm when cold: held
    against measurements below 3 bar it was as often worse as better, a larger one worse for 1 pair of 31. Water's, from
    above 480 K, made hydrogen sulfide's hydrates worse."""
    names, pair = job
    if "Water" in names:
        return {}
    rows = reference(*names, *pair)
    out = {}
    for kind in ("pr", "srk") if len(rows) >= 5 else ():
        k, typical, _, without = fit_interaction(kind, rows, *pair)
        if without > 0.1 and typical < min(0.08, without / 2):
            out[kind] = k
    return out


def under_pressure(high):
    """What the equations of state are held against: with one constant they can't follow polar liquids near 1 bar."""
    return high[high[:, 1] > 3e5] if len(high) else high


def contradicted(kind, k, pair, rows):
    """Whether measurements are far from an interaction that a mixture model gave: methane with hydrogen was 25 % off. A
    state that the equation has no equilibrium for says nothing here."""
    pressed = under_pressure(sort(rows, pair)[2])
    if len(pressed) < 6:
        return False
    off = misses(kind, thinned(pressed, 120), *pair, k)
    off = off[off != 0.5]
    return len(off) >= 6 and np.median(off) > 0.11


def fit_pair(job):
    """All fits for one pair that are good: `{model: values}`."""
    pair, rows = job
    out = {}
    low, traces, high = sort(rows, pair)
    spread = len(np.unique(np.round(low[:, 2], 2))) if len(low) else 0
    both = len(traces) and len(set(traces[:, 2])) == 2
    if spread >= 5 and len(low) >= 8 or both and len(traces) >= 6:
        for name in ACTIVITY:
            if name == "uniquac" and not all(p["r"] and p["q"] for p in pair) or name == "wilson" and not all(p["molar"] for p in pair):
                continue
            values, typical, most = fit_activity(name, low, traces, pair)
            if follows(name, values, typical, most, rows, pair):
                out[name] = [float(f"{x:.5g}") for x in values]
    pressed = under_pressure(high)
    if len(pressed) >= 6 and len(np.unique(np.round(pressed[:, 2], 3))) >= 3:
        for kind in ("pr", "srk"):
            k, typical, most, without = fit_interaction(kind, thinned(pressed, 120), *pair)
            # Nitrogen's with a long alkane is followed worse, but better than with none.
            good = typical < 0.05 and most < 0.2 or typical < 0.7 * without and typical < 0.11 and most < 0.3
            if good and -0.15 < k < 0.55:
                out[kind] = [k]
    return out


def fit_mixing(name, pair, rows):
    """A fit to the measurements `rows` that has one liquid; None if that doesn't reproduce them."""
    low, traces, _ = sort(rows, pair)
    values, typical, most = fit_activity(name, low, traces, pair, mixes=True)
    splits = any(stability(lambda x: ACTIVITY[name](values, t, x, pair)) < 0 for t in (298.15, 330.0))
    if splits or not follows(name, values, typical, most, rows, pair):
        return None
    return [float(f"{x:.5g}") for x in values]


NEEDED = ("name", "cas", "tc", "pc", "omega", "tm", "r", "q", "molar", "groups")


def in_order(i, j):
    """Whether a pair is as in the file: the lower CAS number first."""
    return tuple(map(int, i.split("-"))) < tuple(map(int, j.split("-")))


def fitted(records, vapors, note):
    """`{model: {(cas, cas): values}}` in the units and the order of pairs.txt, the papers with the measurements, and these
    by pair: `{(cas, cas): (compounds, rows)}`."""
    trim = lambda r: {k: r[k] for k in NEEDED} | {"curves": {"vapor_pressure": r["curves"]["vapor_pressure"]}}
    by_cas = {r["cas"]: trim(r) for r in records}
    at = {r["inchi"]: by_cas[r["cas"]] for r in records if r.get("inchi")}
    out, papers = {name: {} for name in ("pr", "srk", *ACTIVITY)}, set()
    jobs = {}
    for (i, j), rows in vapors.items():
        if i in at and j in at and at[i]["cas"] != at[j]["cas"] and len(rows) >= 6:
            pair = at[i], at[j]
            if not in_order(pair[0]["cas"], pair[1]["cas"]):
                pair = pair[::-1]
                rows = [(d, t, p, None if x is None else 1 - x, None if y is None else 1 - y, h, g) for d, t, p, x, y, g, h in rows]
            jobs[pair[0]["cas"], pair[1]["cas"]] = pair, rows
    with ProcessPoolExecutor(4) as pool:
        for (key, (pair, rows)), found in zip(jobs.items(), pool.map(fit_pair, jobs.values(), chunksize=8)):
            # The two cubic equations need nearly the same interaction, but for hydrogen's of 0.3; one that differs is the
            # scatter of few measurements.
            if "pr" in found and "srk" in found and abs(found["srk"][0] - found["pr"][0]) > 0.015 + 0.1 * abs(found["srk"][0]):
                note("interactions of PR and SRK disagree, both left out", f"{pair[0]['name']} + {pair[1]['name']}: {found['srk'][0]:.3f} against {found['pr'][0]:.3f}")
                del found["pr"], found["srk"]
            for name, values in found.items():
                out[name][key] = values
            if found:
                papers |= {r[0] for r in rows}
        models = {p if in_order(*p) else p[::-1]: (names, (by_cas[p[0]], by_cas[p[1]])) for p, names in modelled(by_cas.keys()).items()}
        for key, found in zip(models, pool.map(fit_model, models.values(), chunksize=8)):
            for kind, k in found.items():
                if key in out[kind]:
                    continue
                what = f"{kind} {by_cas[key[0]]['name']} + {by_cas[key[1]]['name']}: {k:.3f}"
                if key in jobs and contradicted(kind, k, *jobs[key]):
                    note("interactions from CoolProp's mixture models contradicted by measurements, left out", what)
                else:
                    note("interactions from CoolProp's mixture models", what)
                    out[kind][key] = [k]
    return out, papers, jobs


# --- CPA ----------------------------------------------------------------------------------------------------------


def plain_cpa(record):
    """`a` (Pa m6/mol2), `b` (m3/mol) and `c` of the equation for a compound that doesn't bond with itself, fitted to its
    vapour pressure and liquid density from half to nine tenths of the critical temperature; and how far it is off."""
    pressure, density = record["curves"]["vapor_pressure"], record["curves"].get("liquid_density")
    tc, pc = record["tc"], record["pc"]
    if density is None:
        return None
    t = np.linspace(max(0.5 * tc, min(pressure.lo, 0.6 * tc)), 0.9 * tc, 18)
    p, rho = pressure(t), density(t)
    keep = p > 50
    t, p, rho = t[keep], p[keep], rho[keep]
    if len(t) < 8:
        return None

    def solve(v):
        a = v[0] * (1 + v[2] * (1 - np.sqrt(t / tc))) ** 2
        b, found = np.full_like(t, v[1]), p.copy()
        ones = np.ones_like(t), np.zeros_like(t)
        for _ in range(60):
            liquid = ln_phi("srk", t, found, ones, (a, a), (b, b), 0, True)[0]
            vapor = ln_phi("srk", t, found, ones, (a, a), (b, b), 0, False)[0]
            step = np.clip(liquid - vapor, -0.7, 0.7)
            found = found * np.exp(step)
            if np.max(np.abs(step)) < 1e-9:
                break
        A, B = a * found / (R * t) ** 2, b * found / (R * t)
        z = largest_and_smallest(-np.ones_like(t), A - B - B * B, -A * B)[1]
        return found, found / (z * R * t)

    size = np.array([0.42748 * (R * tc) ** 2 / pc, 0.08664 * R * tc / pc, slope("srk", record["omega"])])

    def miss(s):
        with np.errstate(all="ignore"):
            x, y = solve(s * size)
        return np.nan_to_num(np.concatenate([np.log(x / p), np.log(y / rho)]), nan=1.0, posinf=1.0, neginf=-1.0)

    best = least_squares(miss, [0.98, 0.93, 1.05], x_scale=[0.01, 0.01, 0.05], max_nfev=100)
    off = np.abs(best.fun)
    n = len(t)
    return (*(best.x * size), float(off[:n].mean()), float(off[n:].mean()))
