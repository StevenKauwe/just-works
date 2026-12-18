# Quick start: one small study, start to finish

A worked pass through [the method](paintings-as-code.md) on a small canvas: read the reference, plan, write a tiny
program, render, compare, lint, look, revise once. Every command and number below was run on this repo. The finished
program is [`quick-start/program.json`](quick-start/program.json) (1,966 strokes, about 0.2 s). Before your own
first program, skim [Paint facts that are easy to miss](paintings-as-code.md#paint-facts-that-are-easy-to-miss) and
[limits.md](limits.md): they are the mistakes earlier painters made.

## 0 · Build the tools and pick a profile

```sh
cargo build --locked --release -p brushworks-cli -p impression
P=../../target/release/brushworks; I=../../target/release/impression
REF=docs/paintings/stacks-of-wheat/reference.jpg      # Monet, 1200 x 772
```

The reference is Monet's *Stacks of Wheat (End of Summer)*, so the profile is
[`handling/monet.json`](handling/monet.json), period `1880s-1890s`: its `grounds`, `pigments`, `palettes`, `brushes`
and `passes` are what the program copies from, and its lesson [`handling/monet.md`](handling/monet.md) says why. The
With no profile for your painter, take the nearest by period and handling (an 1860s plein-air
sketch: Monet `1860s-1870s`) and say so in the notes; without `--profile`, `compare` judges at 30 degrees, or give
`--view-deg`. The canvas is 600 x 386, the reference's aspect at half size: `impression` compares at the reference's aspect, so keep
it (or crop the reference to the canvas's).

## 1 · Read the reference and measure it

Measure the masses before choosing any colour. `sample` takes boxes `x0,y0,x1,y1` (or `poly:x,y,x,y,...`) in the
image's own pixels:

```sh
$I sample $REF 0,0,1200,220 0,250,700,420 680,300,1080,600 0,560,1200,772 --clusters 3
```

Sky L* 75, chroma 11; hills L* 48, chroma 2; big stack L* 51, chroma 19; field L* 55, chroma 8. Every mass is greyer
than it looks. To read coordinates off the reference, `$I grid $REF grid.png --width 600 --step 20` draws it at the
canvas's width with a dashed line every 20 canvas px (every 100th doubled). The lines have no labels: count from the
top left. The plan, written into the program's `notes`:
- **First read**: two warm stacks against a cool band of hills at sunset; the eye goes to the big stack.
- **Values**: light sky, middle field, darker hills and stacks.
- **Colour families**: green-pink sky, violet-blue hills, rose-orange stacks, pink-grey field with green.
- **Handling**: a thin lay-in, then touches close in value; the stacks thick, the sky and field thin.

## 2 · Write the program

Copy the profile's ground and pigments into `palette` (names with spaces and brackets, such as
`French ultramarine (masstone)`, are valid palette keys, so copy them as they are), name each mixture for what it paints, take brushes from the
profile, and trace the masses as `regions` (half the reference's coordinates, since the canvas is half size). Two
passes, as the profile orders them:
- **lay-in**: one `fill` per mass with the `lay-in flat` brush. A fill's strokes are `length` long, 4 x `width` by
  default, so a 26 px lay-in lays 104 px sweeps; set `length` for shorter ones. With `edge: "lost"` the strokes thin
  out across the region's `feather`, so a narrow region can be mostly feather: lay its fill `kept`, or two coats;
- **touches** (`"dry": true`, a second session): a clipped `scatter` of `tache` touches on the field, and of
  `crust touch` (load 2.5) on each stack along a `radial` field from its apex.

The [program-format reference](program-format.md) has every field. The first draft (r01) mixed each colour as one
or two pigments and white, as the profile's mixing note starts: `"stack light"` was
`[["lead white", 4], ["vermilion", 1], ["cadmium yellow", 0.6]]`. The checked-in program is the revision below (r02).

## 3 · Render, compare, lint

```sh
$P render docs/quick-start/program.json r02.png
$I compare $REF r02.png --profile docs/handling/monet.json --json r02-report.json --diag r02-diag.png
$I sample r02.png 0,0,600,110 340,190,540,300 0,300,600,386 --against $REF --clusters 3
$P lint docs/quick-start/program.json --focus "big stack"
```

`--profile` sets the viewing angle (15 degrees for Monet). `compare` also prints the whole report on stdout; with
`--json`, add `> /dev/null` and read `colour`, `value`, `handling` and `worst` from the file's top level. `sample --against` scales each box to the other image, so
the boxes are in the painting's pixels. Open the `--diag` image every time: reference, painting and heat map side by
side.

## 4 · One revision

The draft scored colour .16, value .33, handling .70. Its `sample --against` lines said why: the sky's chroma was 28
against his 11 (ΔE 10), the stack's 36 against 22 (ΔE 7.6). The diagnostics image agreed: mint and orange where he
has pearl greys. Colour and value were both weakest, and both from one cause: the mixtures were full-strength tints.

The revision greyed every mixture with a touch of its complement (viridian in the reds, madder in the greens and
blues) and more white, aiming at the measured clusters; `"stack light"` became
`[["lead white", 5], ["vermilion", 1], ["deep madder", 0.3], ["viridian", 0.2]]`. To check a mixture before
rendering the painting, put the palette in a scratch program with one stroke per mixture, each in a pass named
after it, and `expand` it:

```json
{"format": "brushworks-program/1", "canvas": {"width": 120, "height": 40, "ground": "#808080", "varnish": 1.05, "body": 0.8},
 "palette": {"...": "the program's palette"},
 "passes": [
  {"name": "stack light", "items": [{"stroke": {"seed": 1, "tool": "flat", "width": 30, "path": [[20, 5], [20, 35]], "color": "stack light"}}]},
  {"name": "stack shadow", "items": [{"stroke": {"seed": 2, "tool": "flat", "width": 30, "path": [[60, 5], [60, 35]], "color": "stack shadow"}}]}
 ]}
```

Paste the program's palette in, and its canvas's `varnish` and `body` (varnish multiplies chroma). `$P expand swatches.json | grep -E '"name"|"color"'` prints each name over its hex (`stack light` is `#a36f67`);
`render` it and `$I sample swatches.png 10,10,30,30 50,10,70,30` gives each one's L* as painted.

Result: colour .30, value .48, handling .65; sky ΔE 5.8, stack 4.9. Handling fell .05, so the record leads with that
drop. At 1:1 the touches were as legible as before and the field no longer read as candy, so the revision was kept.

## 5 · Judge the lint

`lint --focus "big stack"` warns that the stack's lights are only 1.09x as thick as its darks. That is worth acting
on next: one `scatter` lays the lights and the shadows with the same brush, so split it in two and raise the
lights' load. Without `--focus`, lint warns that the whole picture's lights are thinner than its darks (0.81). Here
the lightest quarter is the sky, which the plan keeps thin, so that warning is declined. Lint's fixes are advice:
judge each against the plan and at 1:1.

## 6 · If there is a head: the drawing check

No score sees drawing. For a face, construct the head and check your painting against it. A scratch program with a
`figures` entry and no passes is enough; the canvas is the reference's size, so landmarks are its pixels:

```json
{"format": "brushworks-program/1",
 "canvas": {"width": 1200, "height": 1336, "ground": "#8a7a62"},
 "palette": {"shadow": "#5b3a2c", "half": "#a77c62", "light": "#e9cfae"},
 "figures": {"maid": {"canon": "loomis-head",
   "fit": {"brow": [687, 324, 2], "eye-r": [659, 338], "eye-l": [714, 351], "nose": [669, 378, 2],
           "mouth": [667, 401, 2], "mouth-r": [652, 398], "mouth-l": [690, 404], "chin": [677, 429, 0.5]},
   "light": {"from": [-0.34, 0.94, 0], "key": ["shadow", "half", "light"]}}},
 "passes": []}
```

```sh
M=docs/paintings/the-milkmaid
$P figure head.json --sheet fit.png --under $M/reference.jpg --crop 600,280,780,460 --zoom 2
$P figure head.json --drawn drawn.json --sheet drawn.png --under $M/painting.png --crop 600,280,780,460
```

The first fits the Loomis head to the landmarks placed on Vermeer's *Milkmaid* (rms 3.7 px, yaw -16, roll 12) and
draws it over his painting: check that the face's midline runs through the nose and mouth. The second draws the same
construction over our painting; `drawn.json` holds where our painting puts each feature,
`{"maid": {"eye-r": [662, 342], "nose": [690, 372], "chin": [688, 432], ...}}`. It reports `drawing rms 16.2 px`: the
nose is 21 px and the chin 23 px from where the head says, which is why our face reads as a flat mask. The fitted
figure's regions (`maid.head.cheek-r`, ...) and planned L* per plane then guide the repaint:
[paintings-as-code.md](paintings-as-code.md#1--plan-in-passes) and
[program-format.md § Figures](program-format.md#figures).

## Next

Loop as in [paintings-as-code § 2](paintings-as-code.md#2--the-loop): the stack's thickness; the lay-in's gaps,
where the ground shows (a covering fill wants `spacing` about 0.45 x `width`); then the field's marks. Copy the
program before each revision (`program.r02.json`) so you can go back.
