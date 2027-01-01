# Oils, salts, solids and hydrates

## Oils

Give a crude, a cut or a heavy end under `oils` and list it among the `compounds`. It is cut into made-up compounds
(`crude-1` is the lightest) that flash, distil and flow like any other, in the cubic models: `pr`, `pr78`, `prsv2`, `srk`.

```json
"compounds": ["methane", "crude"],
"oils": {
  "crude": {"tbp": [[5, "70 C"], [30, "210 C"], [50, "305 C"], [70, "415 C"]], "api": 33.4, "cuts": 12}
}
```

| Known of it | Settings |
| --- | --- |
| a distillation | `tbp` or `d86` (percent of the volume) or `d2887` (percent of the mass), with a density |
| a heavy end, such as C7+ | `molar-mass` and a density; `lightest` and `shape` of its spread |
| one narrow cut | `boiling-point` and a density |

The density is a `specific-gravity`, `api` or a `watson` factor. The cuts have no viscosity, no enthalpy of formation, and no
interaction with gases unless `pairs` gives one.

Against pure hydrocarbons from hexane to octacosane (they boil at 342 to 705 K) the correlations are within 3.5 % for molar
mass, 1.5 % for the critical temperature, and within 7 % for the critical pressure up to hexadecane, 19 % beyond. Rings and
branched molecules are worse: up to 18 %. The vapour pressure is within 2 % at 0.85 of the critical temperature. Where the
cut boils at 1 atm it follows the model: to hexadecane within 4 %, for octacosane 12 % too high with `pr`, 4 % with `pr78`
and 8 % with `srk` (6, 2 and 4 K). Colder it is further off: at 0.8 of the boiling point `pr` gives 4 to 29 % too much from
decane to nonadecane. What boils above 705 K is extrapolated, and the results list it under `doubtful`. Boiling points
outside 250 to 1000 K, Watson factors outside 8 to 14 and specific gravities outside 0.5 to 1.3 are errors.

## Salts

The model `pitzer` takes water and one salt: water activity, boiling point rise, freezing point, density, heat, and which
solid comes out, with its water. Outside these limits it is an error:

| | °C | up to, mol/kg of water |
| --- | --- | --- |
| NaCl | -23 to 110 | 7.0 |
| KCl | -13 to 100 | 8.0 |
| CaCl2 | -19 to 114 | 5.5 |
| MgCl2 | -17 to 103 | 7.8 |
| Na2SO4 | 0 to 103 | 3.8 |
| K2SO4 | 0 to 100 | 1.7 |
| MgSO4 | -4 to 100 | 5.2 |

Held against published measurements, or fits to them:

| | Off by |
| --- | --- |
| osmotic coefficients at 25 °C | 0.5 %; up to 2 % for CaCl2, MgSO4 and K2SO4; 3.5 % for the strongest MgCl2 and Na2SO4 |
| solubility, 0 to 100 °C | 1 to 3 %; MgSO4 4 % at 20 °C; K2SO4 8 to 11 % too low |
| freezing points | 0.15 K for NaCl and KCl; up to 0.75 K for CaCl2 and MgCl2 |
| boiling points at 1 atm, to 15 % by mass | 0.06 K; CaCl2 to 30 %: 0.3 K |
| density at 20 °C | 1 % |
| heat capacity at 25 °C, chlorides to 20 % by mass | 2 % |
| heat of solution at 25 °C | 0.2 to 1.9 kJ/mol, and 5.8 of 79 for Na2SO4·10H2O |

One salt at a time, and no gases or other solvents beside it. No solid of CaCl2 is known here, nor NaCl's below 0 °C: an
answer that would need one is an error.

## Solids

| Unit | Settings |
| --- | --- |
| `crystallizer` | `temperature`, `vapor-fraction` or `duty`; `pressure` or `pressure-drop`; optionally `solids` (what may freeze) and `melting` (`{"name": {"point": "80 C", "heat": "19 kJ/mol"}}`). Outlets: liquor and crystals, or vapour, liquor and crystals |
| `hydrate-check` | lets a wet gas through and reports where hydrates form; optionally `salt`, such as `{"NaCl": 0.035}` of the brine |

Where a mixture was not held against measurements, `freeze` and `crystallizer` say so under `unchecked`. Checked are pure
compounds, water with a built-in salt, m- with p-xylene, and, in the model `cpa`, ice beside ethylene glycol (to 30 % by mass:
0.8 K), diethylene glycol (to 30 %: 0.4 K) and methanol (to 10 %: 0.5 K). Other units don't mark glycols and methanol in `cpa`.

223 compounds have melting data. A crystallizer also melts and dissolves crystals; every other unit refuses them. Each solid is
pure: no solid solutions, no second crystal form, no compounds of two substances. A mixture that freezes through is an
error. Crystals come out dry, at equilibrium: no growth rates or sizes.

```sh
processworks freeze water=rest,NaCl=0.1 --by-mass --model pitzer     # -6.57 °C: water freezes out
processworks hydrate water=0.1,methane=rest --p "70 bar"             # below 9.60 °C
processworks hydrate water=0.1,methane=rest --t "4 C" --salt NaCl=0.05
```

## Hydrates

Structures I and II of methane, ethane, propane, the butanes, nitrogen, carbon dioxide and hydrogen sulfide. The mixture must
have its water in it. n-Butane alone is an error: it needs a smaller gas. Everything outside the ranges below, and other models than
`srk`, `pr` and `cpa`, gives an answer with a list `unchecked` that says why it was not held against measurements.

How far the foretold temperature is off. **Minus is the unsafe side: hydrates form warmer than foretold.**

| Gas over pure water | Checked, K | `srk` | `pr` | `cpa` |
| --- | --- | --- | --- | --- |
| methane | 242 to 288 | -0.4 to +0.1 K | -0.7 K | -0.5 K |
| ethane | 273 to 287 | -0.3 to +0.6 K | -0.5 to +0.5 K | -0.3 to +0.6 K |
| propane | 273 to 278 | -0.1 K | -0.2 K | -0.1 K |
| isobutane | 273 to 275 | +0.4 K | +0.4 K | +0.4 K |
| carbon dioxide¹ | 272 to 283 | -0.2 to +0.6 K | -0.4 to +0.3 K | -0.8 to 0 K |
| hydrogen sulfide | 273 to 303 | -0.3 to +1.0 K | -0.4 to +0.8 K | within 0.5 K |
| nitrogen², 550 bar and up | 286 to 291 | within 0.2 K | -2.7 to -1.9 K | -1.2 to -0.7 K |
| nitrogen², 126 bar | 267 | +3.4 K | +0.6 K | +0.7 K |
| nitrogen², 72 bar | 244 | +6.3 K | +4.7 K | +4.8 K |

¹ Its constants were fitted to one set of measurements (PMC9142623); the row is against two others (PMC9535651, PMC12756754).
² It forms structure II; the model takes structure I, and the result says so. Its temperature was checked, not its hydration.

| Mixed gases, 274 to 293 K, to 115 bar | `srk` | `pr` | `cpa` |
| --- | --- | --- | --- |
| methane, carbon dioxide | -0.1 to +0.7 K | -0.3 to +0.5 K | -0.8 to +0.3 K |
| methane, carbon dioxide, nitrogen | +0.9 to +1.7 K | +0.5 to +1.2 K | +0.2 to +1.1 K |
| sour gas, to 18 % hydrogen sulfide | **-2.2 to +0.9 K** | **-2.3 to +0.5 K** | **-2.5 to +0.1 K** |
| natural gas without butanes | **-1.6 to -0.8 K** | **-2.0 to -1.0 K** | **-1.7 to -0.9 K** |
| natural gas with butanes | **-2.3 to -1.2 K** | **-2.7 to -1.4 K** | **-2.5 to -1.3 K** |

Natural gas forms hydrates up to 2.7 K warmer than foretold, sour gas up to 2.5 K: keep that much more margin. Their
results say so. At higher pressures it can be more: methane with propane near 200 bar formed them 0.7 to 2.3 K warmer than
`srk` says, 1.2 to 2.8 K than `cpa` and 1.6 to 3.2 K than `pr` (scielo.br, Braz. J. Chem. Eng., P876hmKnssVWLM65QcYBqGJ);
such results are marked too. The interactions of the gases are not to blame: beside the reference equation GERG-2008, the
hydrogen sulfide of sour gas has a fugacity within 2 % with `srk` and 4 % with `pr`. What is left is in the hydrate
constants, or in the measurements.

Inhibitors, over methane near 60 bar:

| | 10 % by mass | 20 % | 30 % | 40 % | 50 % |
| --- | --- | --- | --- | --- | --- |
| ethylene glycol, `cpa` | -0.5 K | -0.4 K | -0.4 K | +0.2 K | +0.9 K |
| diethylene glycol, `cpa` | -0.5 K | -0.3 K | +0.1 K | +1.2 K | marked: +3.5 K |
| methanol, `cpa` | -0.1 K | +0.8 K | +2.5 K | marked: +4.2 K | marked: +5.8 K |

NaCl to 9 % and KCl to 11 % by mass are within 0.6 K over methane with `srk`, 0.8 K with `cpa` and 1.0 K with `pr`.
Other salts, other gases with an inhibitor, and two inhibitors at once are marked.
