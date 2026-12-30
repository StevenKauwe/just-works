# StrainWorks

How a printed part bends, shrinks and snaps, before you print it. Give StrainWorks an STL or a 3MF, say where it is held
and where it is pushed, and it says how far that bends it, how stiff it is, and whether the plastic springs back, stays
bent or breaks. It also checks a clip from its sizes, and works out how much larger to draw a part that shrinks as it
cools. It runs in Rust natively and in a browser as WebAssembly, on the GPU or the CPU, so a model never has to leave its
owner's machine.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea.

## On the command line

```sh
just strainworks cli bend hook.stl --hold x=min --push near=14,4,6,3.5 --toward=-y --newtons 20 --material petg --infill 15
just strainworks cli snap --length 15 --thickness 1.5 --width 6 --catch 1 --material petg
just strainworks cli gauge --out ring.stl                                     # print it, let it cool, measure it
just strainworks cli measure outside=100:99.70 inside=80:79.58 height=40:39.88
just strainworks cli shrink hook.stl --along 0.4 --across 0.3 --out larger.stl
```

`bend` and `snap` exit with 0 when the part springs back, 3 when it may not, 1 when it can't be worked out and 2 for a
mistake in the command. `bend` keeps `report.json` and the bent shape, `bent.stl`, in the [store](../../docs/store.md);
`--json` prints the report.

### Where it is held and pushed

| | |
|---|---|
| `x=min`, `z=max` | the lowest or highest end along an axis |
| `x<5`, `y>-2`, `z=3..8` | one side of a plane, or between two |
| `near=10,4,0,2.5` | within 2.5 mm of a point |
| `x=min,z>4` | where all of these are true |

`--hold` can be given several times. `--toward` is `-z`, `+x` or `1,0,-2`. The push is `--newtons`, or `--mm` to move the
place so far and see what force that takes. The model lies the way it is printed: its layers are flat in x and y.

`--infill` (15%), `--walls` (0.85 mm) and `--skins` (1 mm, top and bottom) say how it is filled, as in the slicer. What is
thinner than its walls is solid, and `--infill 100` is solid all through.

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

snap({ length: 15, thickness: 1.5, width: 6, catch: 1 }, 'petg');
shrinkage([{ what: 'outside', drawn: 100, measured: 99.7 }, { what: 'inside', drawn: 80, measured: 79.58 }]);
```

`just strainworks wasm` builds it into `pkg/web/` (about 1 MB, 340 KB gzipped) and `pkg/node/` for Node. Run it in a Web
Worker, as a bend takes seconds: [site/worker.js](site/worker.js) is one to copy, and also asks for fewer boxes where
there is no GPU. [site/viewer.js](site/viewer.js) draws the part bending, in plain WebGL 2. `just strainworks web` puts
the demo page into `dist/`, for any static host.

## In Rust

```rust
use strainworks::{Case, Choice, Fill, Material, Options, Part, Push};
let part = Part::read(&std::fs::read("hook.stl")?)?;
let case = Case {
    hold: vec!["x=min".parse()?],
    push: "z=max".parse()?,
    toward: [0.0, 0.0, -1.0],
    by: Push::Newtons(20.0),
    fill: Fill { infill: 0.15, walls: 0.85, skins: 1.0 },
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
| `margin` | how many times the push could grow before the plastic gives way, if it all grew in step |
| `share` | how much of the push this is under: 1, or less when the plastic gave way so long before that going on would say nothing |
| `doubt` | how much stiffness and strain change with boxes a third larger: how far to trust the numbers |

## The plastics

| | Stiffness along / across the layers | Springs back up to | Takes once |
|---|---|---|---|
| `pla` | 2680 / 2160 MPa | 0.9 / 0.9% | 1.5 / 1.5% |
| `petg` | 1810 / 1540 MPa | 1.1 / 0.9% | 1.9 / 1.5% |
| `tpu` (68D, a hard one) | 1190 / 600 MPa | 6 / 3% | 10 / 5% |

Stiffness, and strength for PLA and PETG, are from the makers' data sheets for one brand (Bambu PLA Basic, PETG HF and
TPU for AMS), measured on solid test bars. "Takes once" is strength over stiffness, and "springs back" is 60% of that, the
usual rule of snap-fit design guides. What TPU takes, and every shrinkage, friction and Poisson's ratio, are estimates.
`materials` prints it all with its sources. For another plastic, save one entry of `materials --json`, change its
figures, and give the file to `--material`.

## Clips

`snap` takes the arm's length, thickness, width and catch, the slopes of its hook (`--lead`, `--back`), how many arms
there are, and `--standing` for an arm printed on end, which bends across its layers. It gives the strain, the force to push
it in and pull it out, and, when it is too much, the thickness, length or catch that would do.

## Shrinkage

One size can't tell a part that shrank from walls that came out too thick: both change it. The test ring has a size
measured outside and one inside, which the two change differently, so `measure` gives both, as the numbers slicers ask
for: shrinkage, and contour and hole compensation. Use either the slicer's settings or `shrink`, not both.

## How it works

1. **Cut into boxes.** The part becomes a block of equal boxes, 150,000 by default, each some share full, measured along
   lines through it. Overlapping shells are one solid.
2. **Balance.** Each box resists as an 8-corner brick that can also curve, so a wall one box thick still bends rightly,
   and is stiffer along the layers than across. Infill counts as its density squared of solid plastic, the law of foams
   and lattices whose struts bend. Conjugate gradients find the movements at which every corner is in
   balance, helped by coarser and coarser copies of the part (smoothed-aggregation multigrid).
3. **Bend far.** Boxes are followed as they turn, and the balance is found again until it no longer changes, in steps
   for a large push. It stops once the plastic is strained three times beyond breaking.
4. **Twice.** It is done again with boxes a third larger, for `doubt`.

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

`just strainworks check` runs these and the WebAssembly in Node against the command line; `just strainworks browser` runs
the page in Chromium. **Nothing has been checked against a real print yet.**

## What it can't know

- **Your infill's pattern.** Infill is one soft stuff here, the same every way; a real pattern is stiffer one way than
  another. It is judged by how far it is stretched as a whole, not strut by strut.
- **Your print.** Layers stick more or less with heat, speed and damp. Expect tens of percent between prints, and leave
  a margin.
- **Plastic past its limit.** It stays elastic here for ever; past `once` a real part is softer than reckoned.
- **Sharp inside corners.** The strain there has no true value and grows as the boxes shrink. `doubt` shows it; a rounded
  corner cures it.
- **Time, heat and wear.** Plastic creeps under a steady load, softens in a hot car and tires.
- **Parts that touch.** Pieces that only rest on each other are not joined, and nothing stops them passing through.
- **Warping** as a part cools on the bed. It is planned, after layer strength.

## Next to other tools

From their own pages in December 2026; none was run side by side with StrainWorks.

| | Runs in | Walls and infill | Between layers | Bends far | Checked against prints | Licence |
|---|---|---|---|---|---|---|
| **StrainWorks** | browser, command line, Rust | yes | pull and shear | yes | not yet | MIT OR Apache-2.0 |
| [Feather](https://github.com/sphamba/feather) | browser | yes | not stated | yes; also contact and yielding | not found | GPL-3.0 |
| [LAMINAX](https://github.com/nickalma/laminax) | a local server | from the G-code, bead by bead | pull and shear | no | yes, published coupons | MIT |
| [STORMFEA](https://github.com/micahtstoll-ai/STORMFEA) | a local server | yes | pull and shear | not stated | not found | MIT |

LAMINAX knows most about a print that is already sliced: use it when the infill's pattern matters. Feather takes more
kinds of loading. StrainWorks is for a quick answer while you draw, on a page or in a script, and adds clips and
shrinkage. No code was taken from any of them.

## Where the methods are from

- Bricks that can also curve: Taylor, Beresford and Wilson, 1976. Smoothed-aggregation multigrid: Vaněk, Mandel and
  Brezina, 1996. Mixing of rounds: Anderson, 1965.
- Infill: Gibson and Ashby, *Cellular Solids*. Published fits for printed gyroids have exponents near 2.
- Between layers, pull and shear are added as squares; the bond takes 1/√3 in shear of what it takes in tension.
- Clips: the cantilever and friction formulas, and the 60% rule for repeated use, of Bayer's snap-fit guide. BASF's also
  allows for a wall that gives under the arm; here the wall is stiff, which overstates the strain.

## Speed

A solid block of 180,000 boxes bent twice, on a Core i7-11700K (16 threads) and an RTX 3090, with the machine busy with other work (load average
about 55, so an idle one is quicker): 8.8 s with the GPU, 19.4 s on the CPU. The page's example hook, solid, in Chromium on
the same busy machine: 127,566 boxes on the GPU in 12 s, or 27,192 on one CPU thread in 13 s. Under 10,000 boxes the CPU is
quicker, and `auto` uses it.

## Licences

StrainWorks is MIT OR Apache-2.0. What it builds in is under MIT, Apache-2.0, Zlib or similar licences (`just deps` checks
them).
