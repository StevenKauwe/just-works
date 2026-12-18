# Paintings as code: the method

A painting here is a program: a list of brushstrokes, laid in passes, that Brushwork renders the same way every time
on the same build. This page is the method for making one from a reference, for any painter. What is particular to a
painter (ground, palette, brushes, the order of passes, what to leave undone) lives in a **handling profile**
(`docs/handling/<painter>.json`) and its lesson (`docs/handling/<painter>.md`), never here and never in the engine.
The critical techniques themselves (the value and thickness plans, edges, mixing, layering, strokes, judging) are
on one page, [principles.md](principles.md), with their values and evidence; `brushworks lint` warns where a
program breaks them.

The two tools:

```sh
cargo build --locked --release -p brushworks-cli -p impression
P=../../target/release/brushworks; I=../../target/release/impression
$P render docs/paintings/<slug>/program.json r01.png      # prints strokes, render_ms, size, sha256
$I compare docs/paintings/<slug>/reference.jpg r01.png --profile docs/handling/<painter>.json --json r01.json --diag r01-diag.png
$P lint docs/paintings/<slug>/program.json --focus <region>   # advice: where the program breaks a principle
$P figure program.json --drawn drawn.json --sheet s.png --under r01.png   # a head: the drawing check
```

A first study, step by step: [quick-start.md](quick-start.md). What the engine can't do yet: [limits.md](limits.md).

`render` also takes `--passes <dir>` (the canvas after each pass) and `--reveal <dir> --frames N` (the painting being
painted). `impression` compares at a viewing distance: colour as the eye mixes it from there, the value pattern, and
the kind of marks per area (direction, mark size, fine texture, how many hues). It never rewards matching pixels for
their own sake.

**Judge on the three components and your own eyes, never on the total.** `impression` reports `colour` (the colour
as the eye mixes it from the viewing distance), `value` (the value plan) and `handling` (the marks), and an `overall`
that is only a convenience. A blurred or posterised copy of the reference can score well on colour and value; it
scores badly on handling because it has no marks. A revision that raises colour while handling falls is usually a
step toward a soft copy: look before you keep it.

## 0 · Read the reference before touching a brush

Write down, in the program's `notes` or your decision record:
1. **The first read**: what the picture is about, in one line, and where the eye goes first.
2. **The value plan**: squint (look at `impression`'s thumbnail): three to five value masses and their shapes. Most
   failures are here.
3. **The colour families**: the few colour families and their temperature contrasts. Sample a colour from the
   reference only to start a mixture; then name it after the pigments the profile allows. Most references are far
   greyer than a first mixture. In the impressionist profiles greys come from a complement in the mix (a little red
   in a green, orange in a blue), not from black; the Dutch and Courbet profiles use black on purpose
   ([principles.md § Colour mixing](principles.md#colour-mixing)).
4. **The handling**: from the profile and the reference itself, which marks each area wants (long level pulls, dabs,
   dry drags, wet blends), their size relative to the canvas, and where the ground shows.
5. **The thickness plan**: where the paint stands up (the lights, the focus) and where it stays thin (darks,
   background), as `load` per brush ([principles.md § Thickness plan](principles.md#thickness-plan), and its limits).

## 1 · Plan in passes

Take the pass order from the profile. A pass has one job and is judged on it. A common order:
1. **Ground**: the toned ground and the canvas (`canvas.ground`, `weave`).
2. **Lay-in**: the value masses in their middle colours, broad and thin (`fill` over regions; low `load`). Stop when
   the thumbnail reads.
3. **Body passes**: the profile's working marks (broken colour `scatter`, wet blends, level pulls), area by area,
   largest areas first. Set `dry: true` on a pass that starts a new session (wet-on-dry, as on another day).
4. **Accents**: the few decisive touches the profile allows. Fewest strokes, biggest effect.

**Broken colour is close in value and varied in hue.** Touches side by side that differ in value read as a busy
pattern, dots of pure hue on a ground; touches that share a value and differ in hue mix in the eye into a vibrating
colour. Key each area's touches to that area's value first, then vary their hue.

**Vary the touch by area.** A field of one touch, one size and one spacing everywhere reads as confetti. Cover the
big areas first with broad wet strokes (the lay-in, worked wet into each other where the profile says so), then lay
smaller touches only where the eye goes. Sky, water and distance usually want fewer, longer, softer marks than the
centre of interest.

**Edges are lost and found.** Where two neighbouring areas are close in value, let their strokes cross the boundary
and the edge go; keep a crisp edge only where the picture needs one. A region's polygon is a scaffold: clipped
strokes take its edge, and a straight polygon side reads as a ruled line. Feather regions, and lay contours with
strokes that follow the form and end ragged. Three tools do this:
- A touch laid with `wet` into open paint melts at its sides, up to 0.35 x `wet` x `width` outward. The same touch on
  dried paint keeps its edge, so wet-into-wet is a lost edge and wet-on-dry is a found one.
- A fill with `edge: "lost"` thins out across its region's `feather` instead of being cut there.
- A generator with a `field` and `follow` runs its strokes round, out from, or along a form.
- A stroke's `softness` fades its sides over that many pixels, on wet or set paint. The fade is inside the width, so
  keep the width more than twice the softness for a full-value core; the side measures about 0.6 x `softness` from
  10 % to 90 %. A soft-sided light on set paint is one stroke: a flat 110 px wide at `softness` 34 fades over about
  20 px and keeps its value in the middle.

**A form turns in value with `carry`, not with rings.** A wet light either keeps its value and keeps a near-crisp
side, or melts and loses about 40% of its contrast, so neither turns a cheek over the 20-70 px a portrait's planes
take. Rings or bands of value round the form print steps. Lay strokes across the turn instead, each one's pigment
grading from the light into the shadow along its path (`carry`, with `pickup` above 0). What a head taught:
- Run the strokes square to the edge of the form, so neighbouring strokes' ramps coincide.
- Space the path's points 1-3 px apart. `carry` steps at each piece, so a path sampled every 4 px prints rungs; check
  the spacing in the program's JSON, not the generator's intent.
- Lay them at `wet` 0.6-0.8 so the seams between strokes melt.
- No contour bands across them: their edges cross the strokes and print a woven hatch.
- Vary their length and direction, and let the shadow planes cut across them: one family of evenly spaced curves
  reads as combed.

**Planes, lights on darks and soft sides**: see [principles.md § Edges](principles.md#edges). A plane that must
hold its value goes in at `wet` 0.3 or less; a light laid wet into open darker paint dissolves; a soft side on set
paint takes three strokes.

**A small feature is pulls clipped to its traced shape, not separate leaves.** A leaf tapers to points at both ends
and keeps a crisp side at low wet, so small neighbouring planes (a nostril's wedge, two lips) part into blobs,
lozenges or a bow tie, with ground between them. Trace the feature's shape on the grid, as you would an eye's
opening, and lay each plane as one or two pulls clipped to it: the planes abut, their ends are the shape's, and the
clip's feather sets the edge.

Regions (`regions`) are scaffolds: name each mass once and reuse it to clip strokes and feed generators. Generators
(`fill`, `scatter`) take a seed; each touch's seed comes from its place, so you can grow a region without the other
strokes moving. A generator's `colors` are weighted, so one `scatter` can lay a field of broken colour; its `alt`
loads a second colour on some bristles of every touch (how many: the brush's `alt_share`). A `scatter` with `clump`
gathers its touches into patches of a given size, and `size_bias` above 1 makes most touches small with a few large:
use both for foliage, blooms, broken sky and colour patches, which read as confetti when evenly spread. A `field`
(`around` or `radial` a centre, or `along` or `across` the region's outline) with `follow` curves each stroke along a
form: a dome, a cheek, a fold, a band of sky round a cloud.

Generators are for fields. Where the drawing is the point (an edge that turns a form, a figure, a boat, the line of a
bank), lay explicit `stroke`s with their own paths and widths: a few placed strokes carry a picture that thousands of
scattered ones cannot.

**Construct a head before painting it.** No lint can see drawing, and a face traced as a flat shape with lights laid
on it reads as a mask. Place a `figures` entry ([program-format.md § Figures](program-format.md#figures)): fit the
`loomis-head` canon to five to eight landmarks placed on the reference (eyes, brow, nose tip and mouth at weight 2;
mouth corners; the chin at weight 0.5, since the bottom of a chin is a silhouette point that slides with the turn), and
check the fit with `brushworks figure --sheet ... --under reference.jpg` at 2x: the face midline must run
through the nose tip and the mouth. The fit checks the reference, not your painting: draw the same construction
over your painting (`--under painting.png`) and give `--drawn` the points where your painting puts the eyes, nose,
mouth and chin; their error in px is the drawing, which no other check sees. Give the light's direction and a `key` of the shadow, half-tone and light
mixtures; the plan then keys every plane, with the half-tones between the light and the shadow in luminance, not in
L*, so they come out lighter than a mixture halfway in L*. Paint with one family of strokes across the form, each
taking its plane's colour (`maid.head.cheek-r`) at its start and `carry`ing the next plane's colour at its end. Strokes
laid plane by plane along each plane print a faceted planes-model with hatched seams. `--painted` puts each plane's
painted L* beside its planned value.

## Paint facts that are easy to miss

- `width` is a stroke's body: its ends taper and its sides are soft, so strokes laid side by side at their nominal
  width leave seams; overlap them by about half to make a solid passage. A stroke lands over about half a width and
  lifts in a comb of bristles about one width long, whatever its load, so its ends are never square; a dab is only as
  long as its path, so a broad round on a 3 px path prints a slit. Marks read narrower than their nominal width: to
  match a mark measured on the reference, give it about 1.3 x that width.
- A `fill` keeps a cell only if the cell's centre is inside its region, and its cells jitter. Run a region past the
  canvas edge where the paint should reach it. For a lay-in that covers, use `spacing` about 0.45 x `width` and a
  load about 0.6, or two coats with different seeds.
- **Paint stays open until a `dry` pass.** Everything laid earlier in the same pass (and in earlier passes since the
  last `dry: true`) is open, so a later item with `wet` mixes into it: a light laid wet over the item before it in the
  same pass turns to mud. Put a base or toning layer in its own pass and start the next with `dry: true`.
- **A fraction of a part of a strong dark moves a pale mixture a long way.** Kubelka-Munk is not RGB: 0.1 part of
  bone black in 3 white to 1 yellow ochre takes it from L* 76 to 50, and 0.6 viridian with 0.8 vermilion in 20 white turns a pink
  green. Start darks and complements at 0.1-0.3 parts and check each mixture's hex before painting.
- **Small dabs**: a short flat or filbert dab prints a rounded square ([limits.md](limits.md), C11c); use a `round`
  (with `softness`) for small soft touches.
- Paint laid with `wet` above 0 over paint that is still open mixes into it ([principles.md § Edges](principles.md#edges)).
  Wet touches also spread wider than their width (the melt), so a small wet mark swells a little: check small marks
  at 1:1.
- A knife slab ends round, landing and lifting on a slanted curve. For a plane cut off straight, as a knife leaves a
  rock face, give it `end`: 0 cuts both ends square, an angle up to 60 degrees cuts them obliquely and parallel. No
  clip polygon per slab is needed. The cut takes about `tan(end) x width` of the slab's length, so keep slabs longer
  than that.
- The darkest a mixture paints is about its darkest pigment's swatch: bone black stops near L* 7. Profiles with a
  black carry `lamp black (masstone)` (L* 2.8) for the very deepest notes, such as a black tablecloth at L* 2-3.
- Judge softness at 1:1 by eye. The handling score can rise as passages blur, and his touches stay distinct with soft
  sides, not mush.
- There is no "this region minus that one": lay a field's touches before the things that stand on it, or shape the
  field's region round them (a polygon can wind round a hole through a slit). Crop each hole to the outer ring:
  regions are even-odd, so the part of a hole outside the outer ring is filled, not cut, and its touches hide under
  whatever is laid later.
- A region traced with few points prints its corners: an 8-point ellipse fills as an octagon, and even 28 points show
  as facets. For a round form (a jug, a bowl, a head, a boulder) give the region `"smooth": true`: it then covers the
  smooth closed curve through its points, so 8 points on an ellipse are enough (within about 1 % of its radius). Keep
  straight-sided regions, and any region that winds round a hole through a slit, unsmoothed.
- A `fill` lays its rows on a straight lattice at its flow's average angle, and axis-aligned under a `field`. On a
  strongly curving flow (round a head) its rows can leave bare stripes even with `follow`: overlap two fills with
  different seeds, or split the area into patches of one angle each.
- The canvas weave is lit on an irregular grain in program paintings, so `weave` up to about 0.12 reads as canvas,
  not hatching. Use it where the photograph's surface shows the canvas through thin paint.
- A `field` `around` a centre with `follow`, over a whole round region, prints concentric rings: a bullseye on a
  head of hair, a whorl in a stack. Use `around` for rims and bands round a form, and lay the mass itself on a flow
  or in a few curved explicit strokes.
- A feathered region that feeds a `scatter` without `clip` lets touches hang past its edge, and abutting zones get
  hairy halos. Clip scatters that tile a form, or overlap the zones and lose the seam with a pass across it.
- A `scatter`'s `density` stops at 1. For more touches inside each clump, lower `spacing`; for fewer clumps, set
  `clump.coverage` rather than thinning `density`, which thins the clumps too.
- To measure a passage, use `impression sample <image> <box or poly:...> --against <reference> --clusters 4`. A mean
  can be right while the passage is wrong: the clusters show whether his light, dark and middle are there, or
  averaged into one colour (three clusters can hide a small dark). Steer a passage by its L* spread and its
  clusters, not its mean. Where the reference sets a light beside a dark, lay them as patches that touch, each in its
  own mixture; touches of both laid wet, or one mixture at the mean, give the middle colour he never painted.
- Plan a passage's spread as smooth value bands first, then carry its hues in passages of one value: each hue in its
  own patches (about 20 px), within 1.5 L* of its band. Hues pushed apart touch by touch average to grey at the
  viewing distance, even when the clusters at 1:1 are right.
- Before choosing a passage's colour families, measure it at `--clusters 7`. At four, the means hide which axis the
  variety runs along (a stack's drum varies in redness and value, not in blueness: violet touches beside its reds
  print as camouflage).
- Know each named mixture's own L* before planning bands with it: render a strip of swatches, one per mixture, and
  `impression sample` each. A mixture's name says little about its value.
- Under a broken layer the lay-in shows. Long level sweeps of several colours print through the touches as rows:
  lay a field's lay-in in short crossing sweeps, in the passage's middle values.
- Complements in one mixture grey each other. That is how to make a grey, and how to lose a vibrating field: keep a
  field's pinks and greens as separate touches, close in value, rather than one mixed colour.
- To quiet a family of touches that reads as camouflage without losing its hues, make each member a palette mixture
  of itself and the family's own mixture (palette entries can mix named mixtures). Quiet only where the reference is
  quiet; elsewhere it kills the colour variety his has. Judge "quiet" at the viewing distance, not by the report's
  colour variety: a cell of his can score high variety from fine hue shifts and the photographed relief and still
  read as one smooth passage. Quieting such a passage costs handling and is still right.
- `tooth` decides how much a stroke skips the canvas's raised grain, so it depends on the weave. On a fine weave
  (`weave` about 0.03), tooth 0.5 lays nothing on bare canvas, 0.3 leaves sparse specks, and 0.15-0.2 gives a broken
  dry pull.
- Scratch files go in your own work folder, never a shared temporary path.
- Try brushes and mixtures on small test programs (a 300 px canvas renders in milliseconds); `expand` prints every
  colour resolved to hex. Tests are not revisions.

## Reading the report

`impression compare` prints and writes JSON:
- `colour` = exp(-mean ΔE / 10), where ΔE (CIEDE2000) is taken per pixel after both images are blurred as the eye
  sees them from the viewing distance (S-CIELAB). Mean ΔE 5 gives .61, 10 gives .37. Touches that don't sit where the
  reference's touches sit cost colour even when an area's mean is right, so above about .5 it mostly measures that;
  use it, and the cells' hue hints, to find drift.
- `value` = SSIM of lightness on a thumbnail 64 px on its long side: local mean, local contrast and structure. Right
  average values with the wrong local contrast (too flat, or too contrasty) score low. `lightness_offset` is the
  painting's mean L* minus the reference's (positive: too light).
- `handling` = per cell, 1 - (0.25 direction + 0.15 mark scale + 0.30 fine texture + 0.30 colour variety), averaged.
  `scale_ref`/`scale_paint`: which of five octave bands holds most of the mark energy (0 is the finest), so "marks
  coarser" means the painting's marks there are bigger than the reference's. `variety_ref`/`variety_paint`: the
  effective number of colours in the cell. `texture_ratio`: fine lightness detail, painting over reference.
- `cells` (a 6-column grid; `impression grid` draws it) with each cell's hints; `worst` names the five worst.
- Angles in the report use the program's convention (y down; 150 degrees rises to the right). A cell's direction is
  the dominant one of all marks in it, so a short wave inside a long stroke can turn it.
- `variety` counts colours in the photograph, including the light and shadow on its relief, so "fewer hues" shows on
  nearly every cell. Answer it with hue shifts close in value, not with confetti.
- To see what `value` sees, shrink both images to 64 px on the long side and compare them as lightness: the
  placement of lights and darks at that scale is the score.
- `overall` is a geometric mean of the three, a convenience only.
- The scores have noise: moving only a program's seeds moves `value` by about 0.01. Differences smaller than that
  are not differences; choose between such revisions by eye, and keep each pass's seeds fixed while you change
  another pass, so one edit doesn't reshuffle everything. Derive each generator's seed from a stable name (its section and passage), not
  a running counter: a passage inserted mid-list then leaves every other passage's touches where they were. Do this
  from the first render: keying seeds late re-deals every passage once, and that one re-deal moves the scores by as
  much as most revisions.

## 2 · The loop

```
plan → write the program → render → impression → lint (+ figure --drawn for a head) → look → one revision → repeat
```

New here? [quick-start.md](quick-start.md) walks once through this loop on a small study.

- **One aim per revision** (it may take several edits), aimed at the weakest component or the worst cells in the
  report, in this order of priority: value structure, then colour, then handling. A painting whose values are wrong is not rescued by
  brushwork. Never trade handling away for colour: fix colour with the colour of strokes, not by making them
  smaller, softer or more numerous.
- **Lint is advice.** `brushworks lint` (with `--focus` on the centre of interest) warns where the program
  breaks a rule in [principles.md](principles.md). Its suggested fixes are not a recipe: judge each against your plan
  and at 1:1, and decline the ones that don't fit (a light sky the plan keeps thin is not an inverted thickness).
- **Look as well as measure.** Open the diagnostics image (reference | painting | heat map) every revision and the full
  painting every few. The metric points at where; you decide what. Look at 1:1 and at the score's working size
  (768 px wide, 0.64× for a 1200 px canvas), his beside yours: spots, rows and greyed hues that 1:1 hides show there.
- **Check the drawing.** For a head, `brushworks figure --drawn points.json --sheet ... --under painting.png`
  measures how far your painting's features sit from the construction (see *Construct a head* above). No other check
  sees drawing; do it at the first render and after any revision that moves a feature.
- **Better is judged by eye.** Look at 1:1 before calling a revision better. Record it with any component that
  fell first, before the ones that rose.
- **Keep the better version.** Copy the program before a risky change (`program.r07.json`); if the change made the
  thing it was aimed at worse, go back.
- **Split a disappointing combination.** When a revision that changed several things together disappoints, try each
  change alone on the same crops before keeping or dropping any of them: one part may be good and another bad.
- **Check the engine's limits first.** If a look will not come, see [limits.md](limits.md) before spending revisions
  on it.
- **Record each revision** in the decision record: intent, evidence (component scores and the cells), keep or revert.
- **Stop** at the stroke and time budget the profile or the brief gives, or when three revisions in a row move no
  component by more than 0.005 and the look agrees.

## 3 · Efficiency

Fewer, better strokes. A generator that covers an area in 300 touches beats 300 hand-placed ones unless placement
is the point. Report the final stroke count and render time from `render`. Leave the ground showing where the
profile says it shows: paint not laid is the cheapest stroke.

## 4 · Replay and animation

The program is the painting. `render` twice gives the same bytes on the same build; record the sha256 it prints.
`expand` writes every stroke explicitly (the canonical form, with each stroke's seed): edit that to animate (reveal a
prefix, move points, change colours). Strokes that work into wet paint (`wet`) or catch the paint below (`tooth`)
depend on what is under them; that is paint behaving as paint.

## 5 · A new painter

Write `docs/handling/<painter>.json` (grounds, palette, brushes, pass orders, rules, viewing distance) and its lesson
with sources. Nothing else changes: the engine, the program format, the metric and this loop are the same for
everyone. If the painter needs a way of laying paint the engine does not have (a transparent glaze, say), that is an
engine capability for everyone, built and tested on its own, not a painter-specific switch.
