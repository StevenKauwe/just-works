# Where ProcessWorks' data comes from

The code is MIT OR Apache-2.0, like the rest of just-works. The tables in `crates/processworks/src/data` are made by
`scripts/compounds.py` from the sources below, and travel inside every build of the crate. Two of these ask for more than
the code's licence does, so whoever passes on the crate or a program with it passes on their terms too: the Artistic
License 2.0 (ChemSep) and CC BY 4.0 (UNIFAC 2.0, PCP-SAFT's interactions, the hydrate constants, one of them CC BY 3.0).

**ChemSep** 8.32 pure-component library, copyright Harry Kooijman and Ross Taylor
(<http://www.chemsep.org>), under the Artistic License 2.0: see [LICENSE-chemsep](LICENSE-chemsep). Taken from the Python
packages `chemicals` 1.5.2 and `thermo` 0.6.1. What is here is a changed version: compounds were selected and checked,
some curves refitted, units turned into SI, and records merged with the sources below. It is not the ChemSep library;
get that from its authors.

ChemSep's interaction parameters are not used: others regressed and printed them.

**melting.txt** is made by `scripts/melting.py` from ChemSep 8.32 (Artistic License 2.0, as above), changed: selected, checked
against handbooks, and turned into SI.

**salts.txt** is made by `scripts/salts.py`. Pitzer coefficients, solubility products and volumes: `pitzer.dat` of PHREEQC 3,
U.S. Geological Survey, public domain. Heat capacities of anhydrous salts: U.S. Geological Survey Bulletin 2131 (1995), public
domain. Heat capacities of the ions: worked out from the SUPCRT98 constants in the database of Reaktoro, values only.

**Hydrates**, values only: constants of the gases from Chem. Eng. Sci. 43, 2661 (1988) as printed in table 2 of Braz. J. Chem. Eng. 38
(2021) (CC BY 4.0); hydrogen sulfide's from table 2 of PMC9133728 (CC BY 3.0); carbon dioxide's fitted here to
measurements in PMC9142623 (CC BY-NC-ND 4.0), of which only these facts were used: no text, table or figure is here.

**CoolProp** 8.2.0, copyright (c) 2012-2018 Ian H. Bell and other CoolProp developers, MIT: critical points, and curves
and interactions fitted to its reference equations of state and mixture models. Its model for ethanol and water, which it
has from REFPROP by permission, is not used.

**UNIFAC 2.0**: N. Hayer, T. Wendel, S. Mandt, H. Hasse, F. Jirasek, "Advancing thermodynamic group-contribution methods
by machine learning: UNIFAC 2.0", Chemical Engineering Journal 504 (2025) 158667, <https://doi.org/10.1016/j.cej.2024.158667>,
under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The numbers are unchanged, the layout is not.

**FeOs**, copyright (c) 2021-2026 feos-org and contributors, MIT OR Apache-2.0, used under MIT: constants of PCP-SAFT
(T. Esper, G. Bauer, P. Rehner, J. Gross, Industrial & Engineering Chemistry Research, 2023), its interactions and
cross-association constants (P. Rehner, A. Bardow, J. Gross, International Journal of Thermophysics 44 (2023) 179,
<https://doi.org/10.1007/s10765-023-03290-3>, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)) and ideal-gas
heat capacities (Burkhardt et al., 2025), as the repository carries them. The constants are unchanged; vapour pressures,
densities and heats of vaporisation were computed from them and fitted, with their critical temperatures corrected.

**ThermoML/Data Archive** of the NIST Thermodynamics Research Center, version of 2020-09-30,
<https://doi.org/10.18434/mds2-2422>, free to use, copy, change and distribute with this acknowledgment
(<https://www.nist.gov/open/license>). NIST made the archive; it doesn't endorse this and warrants nothing. Changed on
2026-12-31: what is here are not its measurements but parameters and curves fitted to a selection of them.
`scripts/compounds.py` writes the DOIs of the papers behind the fitted pairs to `target/papers.json`.

**NASA CEA** (<https://github.com/nasa/cea>), Apache License 2.0, see [LICENSE-APACHE](../../LICENSE-APACHE): enthalpies and entropies of formation and heat
capacities of gases, from its `thermo.inp`, turned into this crate's units and curves.

**chemicals** and **thermo**, copyright (C) 2016-2021 Caleb Bell, MIT: names, formulas, molar masses, the patterns
that find UNIFAC groups in a structure, and Joback's groups for critical points and heat capacities.

The MIT licence of the last two, of CoolProp and of FeOs:

> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
> documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
> rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
> persons to whom the Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
> Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
> WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
> COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
> OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

Handbook values (CRC, Perry, VDI, NIST, IUPAC and others) were only compared with, to find wrong records. The scripts copy
none. Where a correlation in a closed handbook that `chemicals` carries has the constants of one of ChemSep's curves, within
0.1 %, `compounds.txt` has the next source's curve or a marked estimate instead, or none.

**Proofs**: the files under `proofs/src/Base` (and nothing that is built into the tool) are adapted from the example proofs of
Rattle, <https://github.com/anthropics/rattle>, Copyright 2026 Anthropic PBC, under the Apache License 2.0; changed: cut
down to what is used here and renamed. Rattle's proof checker and libraries are fetched when the proofs are checked, and are
not part of this repository.
