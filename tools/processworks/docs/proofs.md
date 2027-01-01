# What is proved

ProcessWorks' core formulas and the checks of its answers are proved, rounding included, in AnTT, the proof assistant of
Anthropic's [Rattle](https://github.com/anthropics/rattle). The proofs are in [`proofs/`](../proofs), and the code that
they are about in [`crates/processworks/src/proved/`](../crates/processworks/src/proved).

A proof says that an answer is what the equations say, to within a stated error. It doesn't say that the equations or
their constants describe your mixture, and it is no promise of performance: see [DISCLAIMER.md](../DISCLAIMER.md).

## What you get

Every solved flowsheet has a `certificate` (`run --json`, `Solution::certificate`), and `run` prints its last line. Each
number in it is a bound that the true one doesn't pass, rounding included, whatever the solver did to get there:

| Of | Number | Certain |
| --- | --- | --- |
| each unit and the plant | `material` | no compound is lost or appears by more, mol/s |
| | `atoms` | no element is, mol/s (`null` where a compound has no formula, as a cut of oil) |
| | `energy` | no heat or work is unaccounted for by more, W |
| each unit without heat or reaction | `entropy` | no more entropy than this goes missing, W/K: the second law says none |
| each stream | `fractions` | mole fractions add up to one, and the phases to the whole, to within this |
| each stream of several fluid phases | `ln_fugacity` | the fugacities that the model gives each compound in the phases differ by no larger factor than `exp` of this |

`null` means that there is no bound to give, not that something is wrong. In the examples, the whole
plant's material is certain to 1 part in 10⁹ of what flows or better.

## How

A solver is long, and how it gets to an answer doesn't matter. So the answer is checked instead, by short functions whose
guarantees are proved. They reckon with [`Near`](../crates/processworks/src/proved/near.rs), a double that carries a bound
on its error: that a sum, product, quotient, root, power, exponential or logarithm of `Near`s is as near as it says is
proved down to the rounding of each operation. Exponentials and logarithms are worked out from multiplication alone,
so nothing of the platform's mathematics library is trusted.

## The theorems

In [`proofs/src/Theorems`](../proofs/src/Theorems), over the real numbers. "Passes" means that the Rust function of that
name returned `true`.

| Theorem | Says |
| --- | --- |
| **Balances** | |
| `Balance.plant_balances` | Where every unit's balance passes, and each stream that leaves one enters another or is a product, the plant as a whole loses no more than its units' limits together |
| `Balance.no_atoms_made`, `atoms_balance` | Where the reactions make no atoms, and every compound balances, no atoms are lost |
| `Balance.plant_entropy` | Where no unit loses entropy, the products carry at least that of the feeds and of the heat that came in, but for the limits |
| **Equilibrium** | |
| `Split.one_split` | Where `traps` passes, there is a split into vapour and liquid with `y = K x` between the two bounds, and no other one from all liquid to all vapour |
| `Phases.same_fugacity` | Where `equal` passes, every compound has the same fugacity in both phases, but for the limit |
| `Phases.nothing_lost`, `fractions_add_up` | The phases hold what the feed has, and fractions add up to one |
| `Reactions.at_equilibrium` | Where `settled` passes, the activities' quotient is `exp(−ΔG°/(R T))`, but for the limit |
| **Formulas**, each as near as the answer says | |
| `Curves.*` | All ten forms of property curve: DIPPR 101, 102, 105, 106, 107 and 116, Antoine, Wagner and two more |
| `Reactions.mass_action` | Arrhenius' law and the law of mass action |
| `Cubic.code_pressure`, `volume_fits`, `code_fugacity` | Pressure, volume and fugacities of Peng–Robinson's and Soave's equations, with Soave's `α` |
| `Activity.code_activity` | NRTL's activity coefficients |
| **Consistency** | |
| `Cubic.pressure_is_slope`, `fugacity_is_slope` | A cubic equation's pressure and fugacities are slopes of one Helmholtz energy, so they can't contradict each other |
| `Activity.activity_is_slope` | NRTL's activity coefficients are slopes of one excess Gibbs energy |
| `Dual.*` | The first and second derivatives that the code carries along with its numbers are the derivatives |
| **Methods** | |
| `Bracket.root_found`, `root_near` | Where the root finder stops, the function changes sign within what it was asked for, and a continuous function has a root that near |
| `Linear.true_solution` | How far a solution of a linear system can be from the true one |
| `Rule.gauss_passes`, `integrates` | The rule that adds up curves is right for every polynomial up to the 15th power, but for a part in 10¹² |
| `Rule.step_passes`, `stages_pass`, `order_conditions`, `error_passes` | The constants of the method that steps through time meet the conditions for its fourth order, and those of its error estimate |
| `Rule.counts` | No step of such a method loses anything that the rates conserve |
| `Rule.plain_passes`, `plain_is_steady` | The plainer method for steps that fail has its order, and lets nothing that decays or swings grow, however stiff |
| `Classical.classical` | There are functions `x / y` and `ln` as the theorems suppose, so they are about something |

`Rule.integrates` and `counts` and the theorems of consistency are about the formulas in real numbers, without rounding.

## How the proofs hold on to the code

- **The model is written from the code.** `just processworks prove` reads the Rust and writes the model that the proofs are
  about (`proofs/src/Code`), and for each function the real formula that it stands for with the proof that it is that near
  (`proofs/src/Meaning`). Sixteen short functions are modelled by hand; the proofs quote their Rust, and the quote has to be the code.
- **A change fails the check.** `just processworks check` writes the model again and compares it with the committed one.
  It also compares each file of the proofs with the digest in [`proofs/proved.json`](../proofs/proved.json), which only a
  pass of the proof checker writes. So after any change of `src/proved/` the tests fail until `just processworks prove` passes.
  This part needs no proof checker, and takes seconds.
- **The same bits.** 490 examples are worked out by the Rust and, while proving, by the model: the results have to be the
  same to the last bit.
- **Nothing slips through.** `just processworks prove --strength` changes the code in 373 places, one at a time, and has the
  proofs checked against each. Every one of these changes breaks a proof. It leaves out where the next step of the root
  finder goes and the first guess of a logarithm, where a change does no harm and the proofs don't mind, and the
  functions modelled by hand.
- **What the rest of the code gives is held against it.** `tests/proved.rs` compares the library's own numbers with the
  proved ones: 32,000 values of every compound's curves (all within 1 part in 10¹²), volumes and fugacities of two cubic
  equations, NRTL, a rate law, a reactor at equilibrium, and a linear system.

After a change: run `just processworks prove`. Where a proof no longer holds, either the code is wrong or the theorem has to
say something else; mend that one. The first run fetches and builds the proof checker (about a quarter of an hour and
2 GB; `RATTLE=folder` uses one that is there), and after that it takes half a minute.

## What is taken on trust

- The inputs: compound constants, interaction parameters, kinetics, K values, and the choice of a model.
- AnTT: its two kernels, which check every proof separately, its arithmetic with whole numbers, and one axiom, that every
  statement is true or false. Two of the 50 theorems rest on that axiom: `proved.json` says which. Rattle's authors call it
  a research preview.
- The Rust compiler and the processor, that they do what IEEE 754 says for `+ − × ÷ √`.
- The program that writes the model from the Rust. The examples bit for bit are the check on it.
- The few lines that fill in the checks from a solution (`flowsheet/certificate.rs`): that each stream's flow, fractions,
  enthalpy and entropy are put where they belong.

## What isn't proved, and why

- **That the models are right.** No proof can say that toluene follows an equation. The comparisons with measurements
  are in the other pages here.
- **That an answer is always found.** Solvers may fail, and then say so. What is proved is about the answers they do give.
- **That phases are the most stable ones.** Equal fugacities are necessary, not enough: a third phase, or another pair,
  could be lower in energy. The search for one starts from many points and isn't exhaustive. For NRTL and cubic equations
  a proof would need a search of all compositions with bounds, which grows too fast with the number of compounds.
- **That there is only one steady state.** Recycles and reactors can have several, and do in reality.
- **The library's own faster formulas.** The models, the flashes and the columns reckon with plain doubles. They are tested
  against the proved ones and against published values, not proved line by line.
- **The other property models:** GERG-2008, IAPWS steam, PC-SAFT, CPA, UNIQUAC, UNIFAC, Wilson and Pitzer. They are tested
  only. GERG and steam are hundreds of fitted terms: a proof would repeat the table.
- **The error of a whole simulation over time.** It depends on the equations of each plant. The steps' constants, their
  order conditions and what they conserve are proved; that these conditions give fourth order is Butcher's theorem, and
  that the method is stable for every stiff equation is from its authors. Neither is proved again here.
- **Work, pressure drops, heat transfer and the correlations for pipes, valves and hydrates.** They are fitted to
  measurements.
