# The compounds

There are 973 compounds. `processworks compounds NAME` finds them by name, synonym, formula or CAS number and shows what
is `doubtful` about each: a value whose sources disagree by more than a little, or an estimate where no open source has
the property. Check those before you rely on them.

| Model | Pairs built in |
| --- | --- |
| `pr`, `pr78`, `prsv2` | 690 interactions |
| `srk` | 680 |
| `nrtl`, `uniquac`, `wilson` | 1,275, 1,189 and 1,270 |
| `unifac` | none needed: groups for 815 compounds |
| `pc-saft` | constants for 877 compounds, 5,898 interactions, bonds between unlike molecules for 749 pairs |
| `cpa` | constants for the published short list and 742 compounds; no interactions |

The first three rows were fitted here to measurements in the ThermoML archive, but for a quarter of the cubic equations'
interactions: where the archive has none good enough and the equation is more than 10 % off without one, these follow
CoolProp's mixture models. The usual published tables are not here, as nobody has said that they may be passed on;
with your own copy of ChemSep you can [use its pairs](../README.md#your-own-chemsep). So
some common pairs are missing from the activity models, because the archive has too few measurements of them: water with
acetone, tetrahydrofuran, ethyl acetate, 1,4-dioxane, pyridine, dimethylformamide, phenol or methyl ethyl ketone;
methanol with toluene, hexane, cyclohexane or methyl tert-butyl ether; ethanol with heptane or isopropanol; acetone with
chloroform; the xylenes with one another. The cubic equations have none for hydrogen with most hydrocarbons, for water
with carbon dioxide or hydrogen sulfide, nor for nitrogen with ammonia.

For a pair an activity model doesn't know, `unifac` or `pc-saft` predicts where both compounds are covered; `"missing":
"ideal"` treats the pair as ideal. Two that attract each other, such as acetone and chloroform, boil highest at a mixture:
`pc-saft` shows it, an activity model or a cubic equation needs its interaction for it.

How far the bubble pressures are from ThermoML's measurements, as the typical miss of a pair (half of the pairs, 90 %):
`unifac` 4 % and 18 %, `pc-saft` with an interaction 2 % and 9 %, without one 19 % and far more, `cpa` 8 % and 36 %. The
activity models have 0.7 % and 2 %, but were fitted to the same measurements. What the fits weren't given is what the
vapour is made of, where a paper has it (a fit more than 0.04 off was dropped): there half of the pairs are within 0.006
mole fraction and 90 % within 0.015, those with an acid 0.013 and 0.042. Of 44 azeotropes at 1 atm `nrtl` has 41 within
0.08 mole fraction and 2.5 K, `unifac` 125 of 194. Under pressure `pr` and `srk` miss the pressures that their
interactions were fitted to by 1.6 % and 6 %. Where those follow a mixture model, both are within 9 % of half of the pairs
measured below 3 bar, against 30 % without. `pc-saft` has no azeotrope for ethanol and water, which its published
constants don't give: use an activity model there. Liquid that splits is less sure than any of this: few pairs were
fitted to it, and an activity model has two liquids only for a pair that the archive or, clearly, UNIFAC has them for.

## Where a value comes from

Every number is from a source that is given out under an open licence, listed in [NOTICES.md](../NOTICES.md). Handbooks
and papers without an open licence only vote on whether a value is wrong. In order:

1. CoolProp's reference equations.
2. ChemSep's library, unless the handbooks or measurements contradict it. Its curves whose constants are those that a
   closed handbook prints are passed over.
3. Curves fitted to measurements in NIST's ThermoML archive.
4. PCP-SAFT with FeOs's constants, for vapour pressure, density and heat of vaporisation.
5. NASA's gas data for enthalpies of formation.
6. General equations and Joback's groups. These are marked.

`scripts/compounds.py --report` downloads the sources (190 MB, checked against fixed hashes), makes the tables
again in six to nine minutes, compares every compound with estimates that don't come from its own source, and prints what
was replaced, marked or left out and why.

## What is not covered

These have no open source for a critical point or vapour pressure that agrees with the handbooks: formic,
maleic, phthalic, terephthalic, succinic, lactic and tartaric acids; hydrogen peroxide, hydrogen fluoride and phosphorus
trichloride; formamide, propionamide, acrylamide and urea; bisphenol A, hydroquinone, 2,6-xylenol and 2-phenylphenol;
methyl salicylate, ethyl lactate and dimethyl phthalate; diacetone alcohol, benzylamine, the diisocyanates HDI, TDI, MDI
and IPDI; the monoethyl and monobutyl ethers of diethylene glycol, neopentyl, dipropylene and tripropylene glycol;
cumene and tert-butyl hydroperoxide, peracetic acid, dimethyl sulfate, 2,4,6-trinitrotoluene and 1-eicosene. Air is a
mixture: give its nitrogen, oxygen and argon.
Give such a compound's constants in the flowsheet.
