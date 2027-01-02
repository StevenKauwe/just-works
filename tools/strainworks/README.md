# StrainWorks

How a printed part bends, warps, shrinks and snaps, before you print it. Give StrainWorks an STL or a 3MF, say where it
is held and where it is pushed, and it says how far that bends it, how stiff it is, whether the plastic springs back or
stays bent, how hard a push breaks it, and which way up to print it so that it holds best. It also says how far its
corners rise once it is off the bed, checks a clip from its sizes, and works out how much larger to draw a part that
shrinks as it cools. It runs in Rust natively and in a browser as WebAssembly, on the GPU or the CPU, so a model never
has to leave its owner's machine.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea.

## On the command line

```sh
just strainworks cli bend hook.stl --hold x=min --push near=14,4,6,3.5 --toward=-y --newtons 20 --material petg --infill 15
just strainworks cli ways hook.stl --hold x=min --push near=14,4,6,3.5 --toward=-y --newtons 20 --material petg
just strainworks cli warp hook.stl --material petg --infill 15                # how far each corner rises off a table
just strainworks cli snap --length 15 --thickness 1.5 --width 6 --catch 1 --material petg
just strainworks cli gauge --out ring.stl                                     # print it, let it cool, measure it
just strainworks cli measure outside=100:99.70 inside=80:79.58 height=40:39.88
just strainworks cli shrink hook.stl --along 0.4 --across 0.3 --out larger.stl
```

`bend`, `ways` and `snap` exit with 0 when the part springs back, 3 when it may not, 1 when it can't be worked out and 2
for a mistake in the command. `bend` keeps `report.json` and the bent shape, `bent.stl`, in the
[store](../../docs/store.md), and `warp` `report.json` and `curled.stl`; `--json` prints the report.

### Where it is held and pushed

| | |
|---|---|
| `x=min`, `z=max` | the lowest or highest end along an axis |
| `x<5`, `y>-2`, `z=3..8` | one side of a plane, or between two |
| `near=10,4,0,2.5` | within 2.5 mm of a point |
| `x=min,z>4` | where all of these are true |

`--hold` can be given several times. `--toward` is `-z`, `+x` or `1,0,-2`. The push is `--newtons`, or `--mm` to move
the place so far and see what force that takes. The model lies the way it is printed: its layers are flat in x and y.

`--infill` (15%), `--pattern` (`grid`, `triangles`, `cubic`, `adaptive-cubic` or `gyroid`, which also stands
for any other), `--walls` (0.85 mm), `--skins` (1 mm, top and bottom), `--layer` (0.2 mm) and `--line` (0.45 mm) say how
it is filled, as in the slicer. What is thinner than its walls is solid, and `--infill 100` is solid all through.

`ways` does the same with x, y and z up from the bed in turn, and says which holds the hardest push. It looks at
strength alone: supports and overhangs are yours to weigh.

## In a browser

```js
import init, { Model, snap, shrinkage } from './pkg/strainworks_wasm.js';
await init();

const model = new Model(new Uint8Array(await file.arrayBuffer())); // throws an Error saying why it can't be read
const bent = await model.bend({ hold: ['x=min'], push: 'z=max', toward: [0, 0, -1], newtons: 20,
  material: 'petg', fill: { infill: 0.15, walls: 0.85, skins: 1 } });
const { verdict, moved, margin } = bent.report();                  // "springs-back", "once" or "too-much"; mm; times
const { positions, share } = bent.shape(1);                        // triangles to draw, and the strain at each corner
bent.free();
await model.ways({ hold: ['x=min'], push: 'z=max', toward: [0, 0, -1], newtons: 20 }); // [{ up: 'y', report }, ...], the strongest first
const curled = await model.warp({ material: 'petg' });              // report() has rises, in mm, and corners; shape(1) as above
curled.free();

snap({ length: 15, thickness: 1.5, width: 6, catch: 1 }, 'petg');
shrinkage([{ what: 'outside', drawn: 100, measured: 99.7 }, { what: 'inside', drawn: 80, measured: 79.58 }]);
```

`just strainworks wasm` builds it into `pkg/web/` (about 1.2 MB, 385 KB gzipped) and `pkg/node/` for Node. Run it in a
Web Worker, as a bend takes seconds: [site/worker.js](site/worker.js) is one to copy, and also asks for fewer boxes
where there is no GPU. [site/viewer.js](site/viewer.js) draws the part bending, in plain WebGL 2. `just strainworks web`
puts the demo page into `dist/`, for any static host.

## In Rust

```rust
use strainworks::{Case, Choice, Fill, Material, Options, Part, Push};
let part = Part::read(&std::fs::read("hook.stl")?)?;
let case = Case {
    hold: vec!["x=min".parse()?],
    push: "z=max".parse()?,
    toward: [0.0, 0.0, -1.0],
    by: Push::Newtons(20.0),
    fill: Fill { infill: 0.15, walls: 0.85, ..Fill::default() },
};
let petg = Material::named("petg").unwrap();
let bent = pollster::block_on(part.bend(&petg, &case, &Options::default(), Choice::Auto))?;
println!("{:.2} mm, {:?}", bent.report.moved, bent.report.verdict);
```

## What a bend reports

| | |
|---|---|
| `force`, `moved`, `stiffness` | newtons, how far the pushed place goes that way in mm, and the one over the other |
| `farthest`, `turned` | how far any of the part moves, and how far any of it turns, in degrees |
| `stretched`, `layers` | the most it is stretched any way, and the most its layers are pulled apart or slid over one another; where; and what the plastic takes |
| `verdict` | `springs-back` every time, `once` (a few times, but it may stay bent), `too-much` |
| `margin` | how many times the push could grow before the plastic starts to give, if it all grew in step |
| `breaks` | the most force it holds, bent for good by then, and how far it has moved; for PLA and PETG, and any plastic with a `strain_break`. Design by `margin`: this can be too hopeful |
| `share` | how much of the push this is under: 1, or less when the plastic gave way so long before that going on would say nothing |
| `doubt` | how much stiffness and strain change with boxes a third larger: how far to trust the numbers |

## The plastics

| | Stiffness along / across the layers | Springs back up to | Takes once |
|---|---|---|---|
| `pla` | 2680 / 2160 MPa | 0.9 / 0.9% | 1.5 / 1.5% |
| `petg` | 1810 / 1540 MPa | 1.1 / 0.9% | 1.9 / 1.5% |
| `abs` | 1880 / 1590 MPa | 1.3 / 1.2% | 2.2 / 2.0% |
| `tpu` (68D, a hard one) | 1190 / 600 MPa | 6 / 3% | 10 / 5% |

Stiffness, and strength for all but TPU, are from the makers' data sheets for one brand (Bambu PLA Basic, PETG HF, ABS
and TPU for AMS; for ABS the stiffness in bending, as the one it gives for pulling is twice any other ABS's), measured
on solid test bars. "Takes once" is strength over stiffness, and "springs back" is 60% of that, the usual rule of
snap-fit design guides. What TPU takes, every shrinkage, friction and Poisson's ratio, and how much PETG curls, are
estimates. `materials` prints it all with its sources. For another plastic, save one entry of `materials --json`, change
its figures, and give the file to `--material`.

### Your own plastic, if you like

None of this is needed: everything below was checked with the figures above. But spools and printers differ, in strength
most of all. Two small bars, a clamp, a ruler and some weights give yours:

```sh
just strainworks cli bars --out bars.stl      # print both solid (100% infill), as they stand, with a brim
just strainworks cli calibrate --material pla --lying 0.5:4.9:3.1 --standing 0.5:6.1:2.4 > my-pla.json
```

Clamp a bar flat to a table with its single ridge at the edge, hang a weight in the groove 80 mm out, and measure how
far the groove sinks: that is `KG:SAG`. Add weight until it breaks for `KG:SAG:BREAKS`. A bent bar breaks under about
twice the stress that a pulled one does (1.9 times, in a data sheet that gives both), and that is taken off. On the page
it is under "Your plastic", which keeps the figures in your browser, shows them and removes them.

For `warp`, lay the lying bar on a flat table, ridges up, before you hang anything on it. How far its ends rise, in mm,
is `--rises` (0.42 for the PLA above). It can be given with the others or alone, and it is the one that differs most
from printer to printer.

## Warping

`warp` says how far each corner of the underside rises off a flat table once the part is off the bed, in mm, and draws
it. A line shrinks as it sets, and the layers above come to pull together more than those that the bed held first.
How much more is one figure, `curl`: 0.00024 for each millimetre up for PLA, 0.00028 for ABS, up to 4.5 mm above the
bed, and alike from there. So long and flat parts curl most, with the square of their length, and thick ones hold
themselves straight.

It does not say whether a corner comes loose while it prints: that is up to the bed, its heat and how clean it is. A
thick part hardly curls once it is off, yet pulls at the bed hardest, so a small number is no promise that it stays
down. The figure for ABS is from a printer with a chamber at 75 °C: expect more without one. TPU has none, and `calibrate --rises` gives you your own.

## Clips

`snap` takes the arm's length, thickness, width and catch, the slopes of its hook (`--lead`, `--back`), how many arms
there are, and `--standing` for an arm printed on end, which bends across its layers. It gives the strain, the force to
push it in and pull it out, and, when it is too much, the thickness, length or catch that would do.

## Shrinkage

One size can't tell a part that shrank from walls that came out too thick: both change it. The test ring has a size
measured outside and one inside, which the two change differently, so `measure` gives both, as the numbers slicers ask
for: shrinkage, and contour and hole compensation. Use either the slicer's settings or `shrink`, not both.

## How it works

1. **Cut into boxes.** The part becomes a block of equal boxes, 150,000 by default, each some share full, measured along
   lines through it. Overlapping shells are one solid.
2. **Balance.** Each box resists as an 8-corner brick that can also curve, so a wall one box thick still bends rightly,
   and is stiffer along the layers than across. Grid, triangles and cubic infill are families of thin walls, each stiff
   only in its own plane; gyroid counts as its density squared of solid plastic, the law of foams. Adaptive cubic is
   cubic whose cubes are twice as large, again and again, the further they are from the surface: they are laid out as
   the slicer does it, and each box is as stiff as the walls it has left. The first layer over
   infill is laid in the air between its lines, so 0.8 of its thickness is left out, and up to a layer more the further
   its lines hang. Conjugate gradients find the movements at
   which every corner is in balance, helped by coarser and coarser copies of the part (smoothed-aggregation multigrid).
3. **Bend far.** Boxes are followed as they turn, and the balance is found again until it no longer changes, in steps
   for a large push. It stops once the plastic is strained three times beyond breaking.
4. **Read the strain** at the real surface, not at the steps the boxes make of it, as the mean over a box and those
   beside it. Infill that gives way is told in a note, and the verdict is for the walls and skins.
5. **Twice.** It is done again with boxes a third larger, for `doubt`.
6. **Until it breaks.** On a coarser copy the pushed place is moved on, step by step. Plastic past what it takes once
   goes on pulling back as hard but hardly harder, so its neighbours take over, until the force stops growing or some of
   it is stretched to where the data sheet says it tears.

For `warp` every box is let shrink by what its height says, with nothing held, and the balance found once.

A clip's arm is a strip that may bend far and taper, solved along its length; the forces on its hook are the
friction formula of the design guides.

## How it was checked

| Against | Off by |
|---|---|
| A bar pulled 1% longer (Hooke's law) | under 0.2% |
| A strip held at one end, 1 to 4 boxes thick (beam theory) | under 1% |
| A strip bent until its end has moved 71% of its length (the published elastica table) | under 0.4% in movement, 2% in force |
| A quarter ring (curved-beam formula) | under 4% |
| How much longer a longer bar with walls, skins and 30% infill gets (the three side by side) | under 1% |
| The GPU against the CPU | under 0.001% |
| How much infill adaptive cubic has next to cubic, in four blocks at 15 and 30%, against what Bambu Studio slices | 1 to 8% less |


### Against real prints

28 PLA prints from four papers of three laboratories, with the slicer settings and infill patterns they give and the
figures of `pla` above (for the beams, the stiffness their filament's maker gives). Nothing was calibrated on them but
the skin over infill, whose two figures are from the beams.

| | Off by |
|---|---|
| Stiffness of 15 bent beams, 0 to 100% infill | -8 to +8%, and 11 of them within 6% |
| Stiffness of 13 pulled bars, 20 to 100% infill, four patterns | -4 to +4% in 10, +7%, +10% and -12% in 3 |
| Where the 6 pulled bars from Newcastle start to give, against where they broke | 11 to 18% under |
| Where they break | 3 to 12% over |
| Where the 7 from Sarajevo start to give, a tough PLA and a strong one | 29 to 44% under |
| Where they break | 14 to 34% under |
| Bending strength of solid bars in the makers' data sheets, PLA and PETG, lying and standing | 4 to 10% under |

No bar broke before StrainWorks says it starts to give, so that is the figure to design by. Where it breaks at last is
nearer to the truth, but not always on the safe side. Beams: Porter, Cain, Fox and Harvey 2019 (most read from a
figure). Bars: Pandžić, Hodžić and Kadrić 2021, Pandžić and Hodžić 2021, Gonabadi, Yadav and Bull 2020.
[tests/prints.rs](crates/strainworks/tests/prints.rs) has every number and prints the whole table.

### Against plates that warped

33 kinds of ABS plate, two of each, 20 to 140 mm long, 20 or 60 wide and 1.5 to 5.5 high (Armillotta, Bellotti and
Cavallaro 2018), and PLA plates 40 mm wide on an open printer (Budinoff, Sun and McMains 2020).

| | Off by |
|---|---|
| ABS, all 33, with the curl and how rough a flat plate is (0.21 mm) fitted to them | 0.07 mm (root mean square), 0.14 mm at worst |
| ABS, the 9 kinds 140 mm long, with both fitted only to the shorter ones | 0.08 mm, where they rose 0.7 to 1.1 mm |
| PLA, thin plates 140 and 170 mm long, whose curl is fitted to them | under 7% |

The rule itself, the same for every layer above 4.5 mm, was found on the ABS plates. PLA plates 15 mm high were measured
to rise much less than thin ones and hardly more when longer; here they rise 0.26 mm where a thin one rises 0.91.
In the paper of 2020 the two formulas from physics it tried were off by 0.78 and 0.51 mm, and "so much for each
millimetre of length" by 0.14 mm, on 24 of these ABS plates and its own PLA ones. Layers of 0.18 mm curl a little less
than ones of 0.25 mm; that is not told. No other shape was checked.
[tests/warp.rs](crates/strainworks/tests/warp.rs) has the numbers.

`just strainworks check` runs all but the longest of these, and the WebAssembly in Node against the command line; `just
strainworks browser` runs the page in Chromium. No part of any other shape, no adaptive cubic and no TPU has
been checked against a print yet, and PETG and breaks across the layers only against the makers' solid bars.

## What it can't know

- **Every line of your infill.** A pattern is spread out evenly here, and its walls are not judged one by one: they may
  buckle or tear apart sooner.
- **Your print.** Layers stick more or less with heat, speed and damp. Expect tens of percent between prints, and leave
  a margin.
- **Plastic past its limit,** but for `breaks`: how far it moves is reckoned as if it sprang back for ever, and past
  `once` a real part is softer.
- **Sharp inside corners.** The strain there has no true value and grows as the boxes shrink. `doubt` shows it; a
  rounded corner cures it.
- **Time, heat and wear.** Plastic creeps under a steady load, softens in a hot car and tires.
- **Parts that touch.** Pieces that only rest on each other are not joined, and nothing stops them passing through.
- **Whether a corner comes off the bed** while it prints. `warp` is about the part once it is off.

## What adaptive cubic costs

The same percentage is less plastic: even at the surface the slicer lays only about 0.74 of what is asked for. A PLA
beam of 200 × 24 × 24 mm, held at one end and pushed at the other, with two lines of wall, reckoned here and weighed by
Bambu Studio:

| | Weighs | Bends under 20 N | Starts to give at |
|---|---|---|---|
| Cubic, 15% | 39.1 g | 2.26 mm | 102 N |
| Adaptive cubic, 15% | 34.2 g | 2.42 mm | 93 N |
| Cubic, 30% | 57.5 g | 1.76 mm | 133 N |
| Adaptive cubic, 30% | 45.9 g | 2.04 mm | 113 N |

It suits parts that bend, whose middle does little. Where a push goes straight through the infill, as on the middle of a
thick block's top, that block gives 1.7 times as far at 15% and 3 times at 30%.

## Next to other tools

What they do is from their own pages in December 2026.

| | Runs in | Walls and infill | Between layers | Bends far | Checked against prints | Licence |
|---|---|---|---|---|---|---|
| **StrainWorks** | browser, command line, Rust | yes | pull and shear, and the best way up | yes | yes, 28 published prints | MIT OR Apache-2.0 |
| [Feather](https://github.com/sphamba/feather) | browser | yes | not stated | yes; also contact and yielding | not found | GPL-3.0 |
| [LAMINAX](https://github.com/nickalma/laminax) | a local server | from the G-code, bead by bead | pull and shear | no | yes, the same prints | MIT |
| [STORMFEA](https://github.com/micahtstoll-ai/STORMFEA) | a local server | yes | pull and shear | not stated | not found | MIT |

LAMINAX publishes its numbers for the same 28 prints, from the G-code of each. Off by, in its own tables and in ours:

| | LAMINAX | StrainWorks |
|---|---|---|
| Stiffness, 15 beams | -5 to +6% | -8 to +8% |
| Stiffness, 13 bars | -5 to +6% in 10, -9 to -19% in 3 | -4 to +4% in 10, +7%, +10% and -12% in 3 |
| Strength, 6 Newcastle bars | -11 to +20% | +3 to +12% |
| Strength, 7 Sarajevo bars | -20 to -43% | -14 to -34% |
| Bars said to be stronger than they were | 3 | 6, but none by where it starts to give |

So LAMINAX is closer on the bent beams, and StrainWorks on the pulled bars and where they break, from the model and
seven settings. LAMINAX knows most about a print that is already sliced. Feather takes more kinds of loading, such as
parts that touch. StrainWorks is for a quick answer while you draw, on a page or in a script, and adds clips and
shrinkage. No code was taken from any of them.

## Where the methods are from

- Bricks that can also curve: Taylor, Beresford and Wilson, 1976. Smoothed-aggregation multigrid: Vaněk, Mandel and
  Brezina, 1996. Mixing of rounds: Anderson, 1965.
- Infill: Gibson and Ashby, *Cellular Solids*, for foams and honeycombs. Published fits for printed gyroids have
  exponents near 2.
- Plastic that gives: von Mises' measure and the deformation theory of plasticity (Hencky, 1924).
- Skin over infill: that it is weaker, and why, is LAMINAX's finding; the figures here were fitted anew.
- Between layers, pull and shear are added as squares; the bond takes 1/√3 in shear of what it takes in tension.
- Warping: that more shrinkage higher up is what curls a print is in Armillotta and others, 2018, whose formula this is not.
- Clips: the cantilever and friction formulas, and the 60% rule for repeated use, of Bayer's snap-fit guide. BASF's also
  allows for a wall that gives under the arm; here the wall is stiff, which overstates the strain.

## Speed

A solid block of 180,000 boxes bent twice, on a Core i7-11700K (16 threads) and an RTX 3090, with the machine busy with
other work (load average about 55, so an idle one is quicker): 8.8 s with the GPU, 19.4 s on the CPU. The page's example
hook, solid, in Chromium on the same busy machine: 127,566 boxes on the GPU in 12 s, or 27,192 on one CPU thread in 13
s. Those are without `breaks`. With everything, the example hook at the default size takes 13 to 14 s with the GPU and
about 70 s on the busy CPU, and 27,192 boxes in the page on one CPU thread 16 s; `--once` leaves out all but the bend
itself (5 to 6 s with the GPU). Under 10,000 boxes the CPU is quicker, and `auto` uses it.

## Licences

StrainWorks is MIT OR Apache-2.0. What it builds in is under MIT, Apache-2.0, Zlib or similar licences (`just deps`
checks them).