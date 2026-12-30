# MeshWorks

Will this 3D model print, and where won't it? Give MeshWorks an STL or a 3MF and it says whether the surface is closed,
then cuts the part into layers and compares each with the one below: what starts in mid-air, what hangs out too far,
which gaps are too long to bridge, and which walls are narrower than the nozzle can lay. It also says whether the part
fits the printer, whether each piece holds on to the bed, and which separate pieces come so close that they may fuse.
Every finding has a place (a box, a height, an area), a size and a severity. It runs in Rust natively and in a browser
as WebAssembly, so a model never has to leave its owner's machine.

It reports and does not repair: the file is never changed.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea.

## In a browser

```js
import init, { Model } from './pkg/meshworks_wasm.js';
await init();

const model = new Model(new Uint8Array(await file.arrayBuffer())); // throws an Error saying why it can't be read
const report = model.check({ layer_height: 0.2, bridge: 15 });     // what you leave out has its default
console.log(report.verdict);                                       // "good", "warnings" or "errors"
for (const f of report.findings) console.log(f.severity, f.kind, f.message, f.box);
model.free();
```

`just meshworks wasm` builds it into `pkg/web/` (956 KB, 352 KB gzipped) and `pkg/node/` for Node. Run it in a Web
Worker, as a big model takes seconds: [site/worker.js](site/worker.js) is one to copy. `model.positions()` gives the
triangles to draw, and [site/viewer.js](site/viewer.js) draws them with the findings marked, in plain WebGL 2.
`just meshworks threads` builds `pkg-threaded/`, which uses several cores on a cross-origin-isolated page: call
`await initThreadPool(4)` once after `init()`.

`just meshworks web` puts the demo page into `dist/`, for any static host.

## On the command line

```sh
just meshworks cli check bracket.stl # prints lines like these
just meshworks cli check bracket.3mf --layer-height 0.28 --bridge 15 --json
```

```text
64.0 × 30.0 × 22.0 mm, 96 triangles, watertight, 110 layers
error    island        Starts in mid-air 12.0 mm up, and meets the rest only at 18.0 mm: needs support [x 36.0 to 40.0, y 5.0 to 25.0]
warning  bridge        Spans a gap of 18.0 mm, 18.0 mm up: longer than the longest bridge [x 9.0 to 27.0, y 4.9 to 25.1]
will not print well as it stands
```

This summary goes to standard error; standard output has only the report's id, or with `--json` the whole report, for a
pipe. Notes of one kind share a line here, and are each in the JSON.

The exit code is 0 when nothing is an error, 3 when something is (with `--strict`, a warning too), 1 when the file can't
be checked and 2 for a mistake in the command. The report goes into the [store](../../docs/store.md) as
`meshworks.report`; `--out report.json` writes it to a file, too.

## In Rust

```rust
let mesh = meshworks::Mesh::read(&std::fs::read("bracket.stl")?)?;
let report = mesh.check(&meshworks::Options::default())?;
```

## The settings

| | Default | |
|---|---|---|
| `layer_height`, `first_layer` | 0.2 mm | |
| `line_width` | 0.4 mm | how wide one line of plastic is: about the nozzle |
| `overhang` | 45° | the steepest that prints unsupported, from vertical: 0° is a wall, 90° a ceiling |
| `bridge` | 10 mm | the longest gap to span |
| `gap` | 0.3 mm | the closest separate pieces may come: soft plastics such as TPU want more, 0.5 mm or so |
| `bed_width`, `bed_depth`, `max_height` | 256 mm | the room on the printer: set them to yours |

They suit a 0.4 mm nozzle and an ordinary printer. A part is judged the way up it is, resting on its lowest point.

## What it finds

| `kind` | What | Severity |
|---|---|---|
| `island` | a piece that starts on nothing, and the height at which it meets the rest (`joins_at`), if it does | error |
| `overhang` | hangs out beyond the angle; `reach` is how far from what holds it | error beyond two line widths in one layer, or in a few layers over all where it is steeper than 76°; else warning |
| `bridge` | held at both ends; `span` is the gap | note up to `bridge`, then warning, error beyond twice that |
| `thin` | narrower than a line; `width` is across it at its narrowest | error under half a line, else warning; note for a ridge or a tip |
| `fit` | too big for the printer; `turn` is by how many degrees to turn it on the bed, if it fits then | error where one piece is too big; warning where only all of them together are; note where a turn is enough |
| `bed` | a piece that stands tall on a small or narrow foot, and may be knocked off the bed; `area` is what touches | warning, or error where it all but surely comes loose |
| `gap` | two separate pieces closer than `gap`, which may fuse; `gap` is how close they come | warning |
| `hole` | the surface is open, so what is inside is a guess | error |
| `flipped` | triangles that face the wrong way, or a whole shell that is inside out (taken as solid) | warning |
| `non-manifold` | more than two triangles on an edge | warning, or note where the surface only touches itself |

What goes on from layer to layer is one finding. At most 1,000 are listed, the worst first; `omitted` counts the rest.
`report.mesh` has the facts: size, volume, area, shells, shells inside shells, and the counts of open and crowded edges,
turned and degenerate triangles.

## How it works

1. **Read.** Binary and text STL (a binary one may begin with "solid"), and 3MF with its units, components, build items
   and their transforms. An STL has no units: they are taken as millimetres. Corners within 0.00005 mm
   of each other are joined, and slits up to 0.004 mm between parts that touch are closed.
2. **Cut.** One plane halfway up each layer, so a face that lies exactly between two layers makes no ghost of
   itself. The outlines are filled by the nonzero rule: shells that overlap are one solid, not a fault. An outline with
   a gap is closed to the nearest end, and `guessed_layers` counts the layers where that happened.
3. **Compare** each layer with the one below, as polygons on a grid of 0.0001 mm ([i_overlay](https://github.com/iShape-Rust/iOverlay)).
   A shape that shares nothing with the layer below is an island. What lies further out than the angle allows is
   looked at place by place, about a line width apart: if one of twelve to twenty lines through it, each another way, is
   held at both ends, it is a bridge, and the shortest such line counts. So gaps that cross or turn are each as wide as
   they are. Where they cross, the span is no more than the widest circle that fits there. What no line holds is an
   overhang, measured from the nearest edge below or the bridge beside it.
4. **Thin** is what disappears when a layer is shrunk by half a line and grown back, measured straight across from side
   to side. Sharp corners are left out: two sides that meet at 8° or more only end a little blunter.

5. **Pieces.** Shells that touch, overlap or lie one inside the other are one piece; `pieces` counts them. How close two
   pieces come is measured between their triangles, in every direction, so that a gap less than a layer high is seen
   though the layers run over it.
6. **Foot.** The first layer of each piece is taken as a beam's end stuck to the bed, and the nozzle as pushing sideways
   with 1 N at the piece's top. Where that pulls at the edge of the foot with more than 1 N/mm², it is a warning, and
   with more than 10 an error. A square post 5 mm wide may stand 20 mm tall, and one 10 mm wide 166 mm.

Files are treated as hostile: sizes are checked before memory is taken, a 3MF may unpack to 2 GB at most, and
components may nest 64 deep. The limits are 10 million triangles, 10 m a side, 100,000 layers, and two million places
where the outlines of one layer cross one another (some 700 bars by 700 through each other).

## What it can't know

- **Cooling, material, speed and the printer.** A bridge that is fine in PLA with a fan may sag in PETG. The defaults
  are rules of thumb: set them to what your printer does.
- **Supports.** It says where the part as drawn has nothing under it, not whether your slicer's supports will do.
- **The bed.** The rule for a small foot is a rule of thumb, not measured: how well plastic sticks depends on the bed,
  the material and the heat, and a brim helps. Warping and the first layer's squash (elephant foot) are not judged.
- **Gaps within one piece.** Only separate pieces are compared: scales or fingers that hang together somewhere may fuse
  to each other, and nothing is said.
- **What is meant to move.** Two pieces that are close may be meant to be one: it says so either way. With more than
  5,000 shells, or too many triangles side by side, pieces are not told apart: `pieces` is null, and there is no `bed`
  or `gap`.
- **Slender pieces.** A tall, thin finger or post may wobble under the nozzle or snap off, though every layer of it
  rests on the one below. Height against width is not judged.
- **What your slicer does.** Seams, thin-wall modes and automatic bridging differ. Some slicers print a wall narrower
  than a line by laying a narrower line.
- **Holes and turned triangles.** What is inside an open mesh is a guess; mend it first.
- **3MF beyond the core.** Colours are passed over. A file that says it requires an extension is refused. Of slicers'
  own settings only the kind of each part is read (Bambu Studio, OrcaSlicer, PrusaSlicer): modifiers and support
  blockers and enforcers are left out, as they are not plastic, and a file with negative parts is refused.
- **Width across layers.** Walls are measured in each layer: a thin flat plate is judged only by the layers it has.

## Next to other tools

From their own pages in December 2026, or for the slicers from general knowledge; none was run side by side with MeshWorks.

| | Layer by layer | Islands, bridges, thin walls | In a browser, on the device | Repairs | Licence |
|---|---|---|---|---|---|
| **MeshWorks** | yes | all three | yes | no | MIT OR Apache-2.0 |
| [printlint](https://pypi.org/project/printlint/) | yes, for mid-air pieces | all three | no: Python | no | MIT |
| [MeshLib](https://meshlib.io) | no print check that we found | | yes, a far larger download | yes | its own |
| A slicer (PrusaSlicer, Bambu Studio, Cura) | yes | shown in the preview; some warn of floating parts | no | some | open source |

A slicer knows your printer, makes the supports and has the last word. MeshWorks is for before that: a web page that
takes models, a script over a folder of them, or a design tool that wants an answer while you draw. printlint is the
closest.

## Speed

A made-up bumpy ball of a million triangles in 450 layers with about 500 findings, on an Apple M2 Max, reading and
checking:

| | 1 thread | 4 | 12 | Memory |
|---|---|---|---|---|
| Native (best of 5, load average 3 to 6) | 4.1 s | 1.1 s | 0.54 s | 0.5 to 0.7 GB |
| WebAssembly in Chromium (one run, load average 3) | 5.7 s | 2.2 s | | 0.2 GB |

A small part takes milliseconds. Many small features take longer and more memory: a plate with 6,400 round pits (1.2
million triangles) takes 3.3 s and 1.2 GB natively. Small parts gain less from threads in WebAssembly.

There is no GPU path (`--device gpu` says so): a profile has nearly all of the time in sweeping along outlines, one
crossing after another, which a GPU is no faster at. Every CPU core is used instead. The WebAssembly gives the same
report as the native build, to a millionth (`scripts/test-wasm.mjs`).

## Tests

`just meshworks check` runs parts whose answers were worked out by hand (tables, bridges, grids of pillars, mushrooms,
cones, walls, a hollow box, open meshes), each also turned and shifted; damaged and hostile files; and the WebAssembly in Node. `just
meshworks browser` runs the page and both engines in Chromium. No findings have been checked against a real print yet.

## Licences

MeshWorks is MIT OR Apache-2.0. What it builds in is under MIT, Apache-2.0, Zlib or similar licences (`just deps`
checks them).
