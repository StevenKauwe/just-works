# Columns

## What it needs

```json
"tower": {"kind": "column", "in": ["feed"], "out": ["top", "bottom", "side"], "stages": 20, "feeds": [10],
  "pressure": "1 atm", "draws": [{"stage": 6, "phase": "liquid", "flow": "5 mol/s"}],
  "specs": [{"reflux-ratio": 3}, {"purity": {"compound": "toluene", "in": "bottoms", "value": 0.99}}]}
```

Stages count from the top, 1 being the condenser and the last one the reboiler. `feeds` has the stage of each stream in
`in`; `out` is the distillate, the bottoms and then the side draws. It takes one specification for the condenser and one
for the reboiler:

| Specification | |
|---|---|
| `reflux-ratio`, `boilup-ratio` | what goes back over what is taken, mol/mol |
| `distillate`, `bottoms` | mol/s |
| `distillate-share` | the distillate as a share of all feeds |
| `condenser-duty`, `reboiler-duty` | W; the condenser's is negative |
| `purity`, `recovery` | `{"compound": ..., "in": ..., "value": ...}`: mole fraction, or share of what is fed; `in` is `distillate`, `bottoms` or `{"draw": 1}` |
| `temperature` | `{"stage": 5, "value": "90 C"}` |

Optional, besides what the sections below describe:

- `condenser`: `total` (as it is without), `partial` or `none`. `reboiler`: `false` for none.
- `bottom-pressure`: at the last stage; it rises in even steps.
- `subcooling`: K below the bubble point in a total condenser.
- `efficiency`: Murphree's, by the vapour, on every stage but condenser and reboiler.
- `split-feeds`: `true` lets the vapour in a feed go up to the stage above.
- `heaters`: `[{"stage": 8, "duty": "-50 kW"}]`.

## Two liquids on a stage

Where a stage's liquid parts in two, the column has two liquids there, both in equilibrium with one vapour. Nothing has
to be asked for: every solution is checked stage by stage, and solved again with two liquids if one parts. It needs a
model that can part liquids: `nrtl`, `uniquac`, `unifac` or an equation of state, not `wilson`.

The result then has `stage_second_liquid_share` (mole share of the stage's liquid, 0 where there is one) and
`stage_second_liquid_x`. The second liquid is the same kind all the way down: the one with more of the compound in which
the two differ most. The two go down the column, and out in a side draw, in the proportion they are in. Three liquids on a
stage are an error.

## A decanter

`decanter` puts one under a total condenser. It takes the place of the condenser's specification.

```json
{"stages": 12, "feeds": [2], "pressure": "1 atm", "subcooling": 30, "decanter": {"takes": "water"},
 "specs": [{"purity": {"compound": "1-butanol", "in": "bottoms", "value": 0.999}}]}
```

- `takes`: the distillate is the liquid with the higher mole fraction of this compound; the other one is the reflux.
- `share`: how much of that liquid is taken, 1 without it. The rest goes back too.

If the condensed liquid doesn't part, that is an error. With an entrainer that goes round, such as cyclohexane for
drying ethanol, what is fed has to match what the decanter lets out: the entrainer has no other way out than the two
products. High purities then exist only in a narrow range of entrainer fed. Such a column can take several seconds.

## Reactions on stages

```json
"reactive": {"stages": [4, 11], "equilibria": [
  {"stoichiometry": {"isobutene": -1, "methanol": -1, "methyl tert-butyl ether": 1}}]}
```

- `stages`: the first and the last of them.
- `equilibria`: reactions that reach equilibrium on each of these stages, written as for the equilibrium reactor. A
  `ln-k` of your own is by fugacities over 1 bar, not by activities.
- `kinetics` with `volume-per-stage`: rates, written as for the other reactors, times the liquid (or the catalyst) on each
  stage. `"basis": "activity"` writes a rate in activities of the liquid, against the pure liquids.

Reactions are in the liquid only. Rates on a stage whose liquid parts are an error; reactions at equilibrium are not.
The result has `stage_made_mol_s` and `stage_released_w`.

Checked against a published column for methyl tert-butyl ether (17 stages, 10 atm; [thesis, chapter
4](https://discovery.ucl.ac.uk/1317706)), which uses other activity models:

| | published | here |
|---|---|---|
| Reflux ratio 7: bottoms, mol/s | 194.2 | 195.8 |
| Reboiler, MW | 45.3 | 44.2 |
| Top and bottom, K | 344.0, 411.0 | 347.5, 418.0 |
| Butane in the distillate | 0.934 | 0.925 |
| Reflux ratio 3: reboiler, MW | 14.7 | 15.3 |
| Butane in the distillate | 0.926 | 0.911 |
| Middle steady state at 52.9 MW: isobutene converted | 88 % | 87.9 % |

## Several answers

Some specifications are met by more than one column. A condenser's duty can be much distillate at little reflux or the
other way round, and columns with reactions or two liquids can have several steady states at one reflux and distillate.

- The same column with the same feeds always gives the same answer, to the last digit. It doesn't depend on what was
  solved before.
- A reflux ratio with a distillate (or bottoms) is looked for from an ordinary estimate. For other specifications it is
  the answer that this estimate leads to, and failing that the first one found from the nearest of a fixed set of refluxes
  and distillates. That is a rule about how it is looked for: it is not always the cheapest column, or the purest.
- `reflux_ratio` and the distillate in the result tell which one it is.
- `near` chooses: `"near": {"reflux-ratio": 3, "distillate": 40}` gives the answer that the column with that reflux and
  that distillate leads to. A column with only a condenser or only a reboiler takes just the `distillate`. It doesn't go
  with a decanter.
- Steady states that share both reflux and distillate, as reactive columns have, `near` can't tell apart. Specify
  something in which they differ, such as the reboiler's duty.

## What can't be

A column that can't be solved is an error that says how near it came. How sure it is, the words tell:

- "out of reach": a reflux ratio and a product's flow were asked for, and on the way there from another reflux a stage runs
  out of vapour or liquid, or its vapour and liquid become the same. The error names the stage.
- "most likely out of reach": the nearest column found is at such an end, but there may be another way.
- "out of reach, or the solver did not find its way there": it can't tell.
- "couldn't be pinned down": a column that does what is asked was found, but most likely many do, which differ only in
  where inside the mixture changes. The temperature of a stage in that part settles it.

Finding that out can take a few seconds of all cores, for all the columns it tries.

A column without condenser and reboiler that has too little liquid says how many times as much it takes. A pressure at
which vapour and liquid become the same is named as such.

