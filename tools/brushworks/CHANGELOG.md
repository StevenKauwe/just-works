# Changelog

Versions before 0.6.0 are described in their `brushwork 0.X.Y:` commits.

## Unreleased

- The film ground keeps 120 KiB of exact noise-lattice interpolation bands instead of a 23.73 MiB RGB cache per
  medium. The original float bits and rendered frames are unchanged. In seven paired Node/CPU WASM Pulse runs on
  Apple silicon (96 x 54 output, 1920 x 1080 internal), linear-memory high water fell from 137.125 to 113.625 MiB;
  warmed median frame time changed from 273.37 to 277.72 ms (1.6% slower), cold from 362.39 to 356.95 ms. Five paired
  native runs on CPU and Metal had unchanged output and lower measured peak RSS.

- The film canvas's toned ground is worked out once, not for every frame, with the same pixels: CueWorks' `pulse`
  at 1080p on the GPU with one frame at a time goes from 37 to 29 ms a frame on an M2 Max, for about 24 MB kept.

- `brushworks studio start | apply | branch` keeps a painting as revisions in the just-works store
  (`brushworks.studio`), one pass at a time, each with its whole program ([docs/studio.md](docs/studio.md)).
  `brushworks render` paints a revision like any program and takes `--thumbnail` (fit in 320 px) or
  `--crop x0,y0,x1,y1` (as `figure --sheet` does).

- A frame painted on the GPU is lit there too (in the same submission; only the lit pixels come back), within the
  GPU tolerance, and the GPU reuses each canvas size's buffers from frame to frame: CueWorks' `pulse` at 1080p went
  from 136 to 35 ms a frame on an M2 Max. The CPU lights on every core, with the same pixels (165 to 95 ms).
  Watercolour is still lit on the CPU.
- The CPU light works out the relief it reads once per pixel (lighting on every core had made it work each one
  out four times): with the same pixels, pulse takes 80 ms a frame, and about half the CPU time it took with every
  core (155 core-ms a frame with one frame at a time, 172 with twelve).
- `a_new_canvas_paints_as_it_always_has` holds macOS (Apple silicon) fingerprints beside the Linux ones, so it runs
  on the Mac too.

- **Breaking** (BrushWorks B1). `use_device` and `device` replace `Backend`, `set_backend`, `open_gpu` and
  `OIL_BACKEND`. The `gpu` feature is gone. `run` and `run_clip` take a `Choice`, and `paint_frame_revealed`
  returns a `Result`. The binding exposes `use_device`, and `paint_shapes` and `paint_photo` report `device`.
  The CLI takes `--device`. Programs keep their paint wet and require the CPU. `animate` paints frames on every core.

- `Stroke::ridges`, `Sweep::ridges` and brushwork-program's brush field `ridges` control how much relief the paint
  keeps (paintings-C13). At 1 (the default) the brush leaves its bristle ridges and side lips. At 0 it lays a smooth
  raised body, 0.56 × load at any width. On a canvas that keeps its paint wet, a stroke never lays below the paint that has set (the
  thickness at the last `keep_wet` or `dry`), so thin paint and glazes leave dried impasto standing. **Intentional
  look change** for programs with dry passes (five of the eight checked-in paintings repaint; three are byte-identical).
  The GPU lays `ridges` and refuses a canvas that uses `keep_wet`, so both backends paint every canvas the GPU takes alike. **Breaking for literals without `..`**: add `ridges: 1.0` to a
  `Stroke` or `Sweep` and `ridges: None` to a `brushwork_program::Brush`.

- brushwork-program: `lint <program.json> [--focus <region> | --focus x0,y0,x1,y1] [--json]` warns where a program
  breaks a principle in the new docs/principles.md (the critical techniques, each with its values and evidence):
  lights laid wet into open darker paint that still show dissolved, lights or the focus no thicker than the darks or
  the rest, and broad `carry` strokes whose points are far enough apart to print rungs. It lays the program as
  `render` does and reads the engine's paint state; each warning names a suggested fix and that fix's risk, and it
  always exits 0. Additive: **no pixel changes** (the seven standard hash frames and the eight paintings render
  byte-identically). `brushwork_program::lint`, `Focus`, `Report`, `Finding` and `Thickness` are new public items.
- A stroke's colour lanes fade into each other instead of meeting in hard steps (paintings-C11b). Each bristle's own
  colour (its share of the second colour, its pick-up, its tone and its wet mix) changed in one step at the bristle's
  side, so on a stroke laid at a shallow angle the lanes met the pixel grid as bristle-wide stairs along the stroke's
  sides and inside it. Now each bristle's colour fades into its neighbour's over the bristle's last 2 px. Hard colour
  steps inside a Flat 27 at 8 degrees fall from 123 to 0.4 per 1000 px; the lanes stay distinct (lane contrast .082 ->
  .080). This is an **intentional look change of every bristle brush stroke** (the knife has one bristle and is
  unchanged); the GPU lays the same (strokes.wgsl). The checked-in paintings are re-rendered.
- `Stroke::end`, `Sweep::end` and brushwork-program's knife field `end` (`Brush::end`, degrees): cut a stroke's ends
  straight, square or at an angle, both ends parallel and as soft as its sides, instead of the brush's own rounded,
  slanted landing and lift-off (paintings-B15). None (the default) keeps today's ends, so there are **no pixel
  changes** for strokes that do not set it; strokes.wgsl mirrors the cut. The program format takes it on the knife
  only. **Breaking for `Stroke`, `Sweep` and `brushwork_program::Brush` literals without `..`**: add `end: None`.
- Handling profiles: `lamp black (masstone)` (`#0a0a0b`, renders L* 2.8) in the Vermeer, Sargent, Courbet and Monet
  profiles, beside their bone or ivory black in each palette that has one (paintings-C9). With ultramarine masstone it
  mixes to L* 3-5 at C* under 2, where bone black's mixtures stopped at L* 8. Data only: existing pigments keep their
  hexes and programs carry their own palettes, so nothing already painted changes.
- brushwork-program: a region takes `smooth` (paintings-B21): it then covers the smooth closed curve (centripetal
  Catmull-Rom) through its points instead of their polygon, so an 8-point ellipse fills as an ellipse, not an octagon.
  Absent or false keeps the polygon, so existing programs expand and render byte for byte as before.
  **Breaking for `brushwork_program::Region` literals**: add `smooth: false`.
- `Stroke::softness`, `Sweep::softness` and brushwork-program's brush field `softness` (`Brush::softness`): the width in pixels over
  which a stroke's sides fade in (paintings-B22). None (the default) keeps the tool's own margin, so there are **no
  pixel changes** for strokes that do not set it; the GPU lays it too. **Breaking for `Stroke`, `Sweep` and
  `brushwork_program::Brush` literals without `..`**: add `softness: None`.
- Broken paint breaks up continuously across the brush instead of into bristle-wide squares (paintings-C11). Each
  bristle used to read its own row of noise, so a dry-brush skip stopped dead at the bristle's side, and each
  bristle's tip ended at its own step: over set paint, at lift-off ends, in a knife's flecks and in a loaded brush's
  ragged end, the paint broke into squares about 5 px wide with stair-stepped edges. Now one noise field runs across
  the whole brush and is drawn out along the stroke (skip 10 px, knife 14 px, tooth jitter 6 px); every bristle's
  lift-off and landing points blend into the next bristle's, for every stroke (U14 did this only in open paint); and
  the skip and knife thresholds fade over at least 1.5 px where the noise is steep. Paint still breaks up as much:
  mean coverage at each test stroke moves by less than 0.01 and its spread by less than 2 %. This is an
  **intentional look change of every stroke that breaks up** (dry-brush skips, lift-off and landing ends, knife
  flecks); the GPU lays the same (strokes.wgsl). The checked-in paintings are re-rendered.
- `wet`: a touch laid into open paint melts where it lifts off, as it already melted at its sides. Each bristle's
  lift fade widens by `END_MELT` (3) times the side melt, mostly forward and at most a third of the stroke's length;
  its dry-brush gaps fill toward their measured mean; and neighbouring bristles' ends blend, so the end is a soft
  lifted edge instead of a comb of hard bristle-end steps. This **changes the look of wet strokes laid into open
  paint (`keep_wet`), program paintings only**; the canvas page, films, photos and the seven standard hash frames are
  byte-identical, and no tag through v0.6.2 exposes `keep_wet`. The five checked-in paintings are re-rendered.
- brushwork-program: `colors_by` on fill and scatter: each touch picks from the weighted colour lists of nearby
  places, so one generator can follow a colour plan across a form.
- impression: `compare --profile <handling.json>` uses the profile's `view_deg` unless `--view-deg` overrides it.
- brushwork-program: `clump.coverage` sets the share of the canvas inside clumps (0.05-0.95; absent keeps
  today's half), so a scatter can gather into a few sparse patches.
- impression: `sample` measures an area's mean colour, L* spread, colour clusters and a grid of cell means,
  optionally against the same area of a second image as `compare` maps it.
- brushwork-program: `scatter` takes `clump` (touches gather in groups of a given size, the same at any region) and
  `size_bias` (more small touches than large).
- brushwork-program: generators take a `field` (around, radial, or along or across the region's outline) and
  `follow` (strokes curve along it); `fill` takes `width_jitter` and `edge: "lost"` (strokes thin out across a
  feathered outline instead of being cut). Existing programs expand byte for byte as before.
- `Style::ground` primes a frame's canvas with a colour of the film's own. `None` (the default) keeps the toned
  ground, so there are **no oil pixel changes** for films that do not set it.
- `Style::stroke_scale` sets the brush size a film's frames are painted with (`Dynamics::stroke_scale`; 1, the default,
  keeps the painter's own size, so there are **no oil pixel changes** for films that do not set it). **Breaking for
  `Style { .. }` literals without `..Style::DEFAULT`**, as `ground` was: add `stroke_scale: 1.0` or `..Style::DEFAULT`.
- New stroke capabilities, off by default (no pixel changes): `wet` mixes open paint into a fresh stroke as
  pigment. `Painting::keep_wet()` tracks which paint is open, and `dry()` sets it. `tooth` lets dry brush and
  scumble catch ridges and canvas threads. `alt_share` sets how many bristles carry the second colour.
  `Painting::body` sets how far paint stands up and how strongly its relief is lit, with the same default of 0.4.
  A wet sweep mixes every piece with the paint that was there before it began, so its overlapping pieces lay the
  same mixture and its joints do not show.
- `wet`: a touch laid into open paint melts at its sides (they feather outward, up to 0.35 brush widths at wet 1), instead of keeping a crisp edge (pixel changes only for wet strokes on canvases that keep wet paint).
- `tooth`: a dry brush meets an irregular canvas grain (fine tooth, coarser slubs, rougher and smoother patches)
  instead of the lit weave's regular grid, so it breaks into ragged flecks rather than a dotted halftone (pixel changes
  only for strokes with tooth).
- `Painting::weave_grain` lights the canvas on an irregular grain instead of the thread lattice; brushwork-program
  turns it on (pixel changes only for program canvases; films and photos keep the lattice).
- With `keep_wet`, a sweep's overlapping pieces cover a pixel once, so a sweep below full opacity shows no joints;
  brushwork-program always keeps it (pixel changes only for canvases that keep wet paint).
- `brushwork-kit::marks`: dependency-free, renderer-neutral plans for lightweight bristle strokes, progressive
  dabs, curved dab/flick stamps and rimmed spatter. Callers provide paths, packed RGB colours and light/dark mixing
  targets; no product palettes, events, timing, animation physics or renderer dependencies are included.
- Explicit per-plan seeds use a documented Mulberry32 stream. Monotone `StrokePlan::advance` emits only newly
  reached segments; drawing in chunks is identical to drawing all at once. Round-capped lines and filled/outlined
  ellipses are `f64` primitive commands. Static stamps include dimensions that bound every painted primitive.
- Public arc-length `resample` and lift/flick pressure profiles. Empty and degenerate paths are safe no-ops;
  duplicate endpoint samples are omitted. Nonfinite/invalid inputs return errors, and work/geometry limits keep
  browser input bounded. Tiny stamps expand padding rather than clip minimum-width bristles or rims.
- **No oil pixel changes:** this is an opt-in planner, separate from the existing CPU/GPU engines. The existing
  example frame's PNG hashes identically before and after; no engine, shader or painter formulas changed.
- **Oil pixel changes (films):** A frame's shapes are blocked in first with a lean, broad layer of their own
  colour. Their body strokes turn along the shape only near its edge, and the cut-in band round each shape is
  gone. The photo painters (`paint_body`, `run_photo` and the fast photo painter) are byte-identical.
- **Oil pixel changes (films):** Cast subjects no longer throw an automatic shadow. A film that wants one draws
  a shadow shape (`Po::shadow_of`). The photo painters are byte-identical.
- **Oil pixel changes (films):** In a frame, a plane turns in the light (lighter, and warmer in the key light's own
  colour, towards it; its value and warmth wander at the plane's own scale; a sky lightens towards its horizon).
  A cast form has a light edge where it faces the light and reflected light round its shadow side. A light's strokes
  (a moon) keep one calm direction. A big plane's edge is lost in stretches where it meets paint close to it in
  value. The photo painters are byte-identical.
- **Oil pixel changes (films):** A frame's colour follows its light. Cast shadows are glazed in the ambient light's
  hue (cool under a blue sky, violet at sunset) even with a neutral grey shadow pigment. A cast form turns in
  temperature: its lit side towards the key light's hue, its shadow side towards the ambient's, at the paint's own
  value, while darks and small, distant forms keep their colour. A frame's strokes break their colour from stroke to stroke more boldly. The
  photo painters are byte-identical.
- **Canvas page:** A stroke laid with the Stroke tool takes the light of the shape it is laid on, as the frame lit that shape: a swatch stroke in a form's shadow is darkened and turned towards the ambient light's hue instead of glowing in its raw colour. With Glow on, a stroke is a stroke of light, laid in its own colour. The engine hands an observer each shape's light (`FormLight`, `PaintObserver::after_lit`), and a program stroke can be laid with a light (`Brushstroke::lay_lit`); `lay`, the program format and every painting without page strokes are unchanged.
- **Canvas page:** Shadows chooses the ambient light (blue sky, violet, warm bounce, green or grey, at the light's own value), and Brushes the size of the brushes the shapes are painted with (0.7 to 1.4 times). Pick takes a colour from the drawing (or Alt-click), Lighter and Darker step it, and Inside keeps a stroke within the shape it starts on. At their defaults every painting is unchanged.
- `Painting::lit_in`, `paint_frame_in` and `paint_frame_async_in` light only a rectangle of a frame (exactly those
  pixels of the whole frame). The canvas page paints through them, and a primed canvas skips the toned ground.
  **No pixel changes.**
- `paint_frame_revealed` / `paint_frame_async_revealed` show a frame as it is painted, in even steps through its
  shapes. The canvas page shows its painting being painted. **No pixel changes** to finished frames.
- The canvas page's Stroke tool lays one brushstroke per drag (small, medium or large filbert), in its place among
  the shapes. The page keeps the program format's `Brushstroke` and paints it with the new public
  `Brushstroke::lay`, on the CPU and the GPU. `paint_frame_revealed` and `paint_frame_async_revealed` take an
  optional inner `PaintObserver`, whose paint shows in the step it is laid in. `brushwork-program`'s PNG, hashing
  and CLI dependencies sit behind its default `cli` feature; the page builds without them. **No pixel changes** to
  anything painted without strokes.

## Known, for 0.7

Kept for a breaking release, or until something needs them:

- `Stroke::part`'s lands and lifts flags are read by nothing (neither `Painting::stroke` nor the GPU): where a stroke
  lands and lifts comes from its `span`. Removing them changes `Stroke`, so it waits for 0.7.
- Watercolour's paper grain (the `water` look) is the canvas's own, not the larger canvas's a window shows
  (`with_origin`): a window onto a watercolour lights its grain differently from the whole. Only oil paint has been
  painted in windows so far.

## 0.6.2

The light's varnish and canvas weave are a painting's own, a canvas of any size no longer keeps the plain picture its
strokes never use, and two fixes to the tests and docs. **No pixel changes:** unless they are set, every stroke,
light, layer and frame is byte for byte what 0.6.1 painted (`a_new_canvas_paints_as_it_always_has` holds; the example
frame and the photo painters' outputs hash the same before and after).

- `Painting::varnish` (1.2 unless set): how much richer paint looks lit than its own colour, as varnished paint does.
  Its chroma is multiplied by this when it is lit; 1 lights it in its own colour. `lit`, `layer_rgba` and the photo
  painters' light all use it.
- `Painting::weave` (0.02 unless set): how much the canvas weave shows in the light, the height of its threads as
  paint thickness; 0 lights no weave at all.
- `Painting::with_size` makes only the paint (16 bytes a pixel, down from 44): the plain picture the scene painters
  keep beside it (`flat`, `wet`, and what is behind each shape) is made the first time one of them (`paint_body`,
  `brush_fill`, `brush_wash`, `brush_stroke`) paints on the canvas, as it was. Strokes alone read it as the ground,
  as they did. Until then `flat` and `wet` are empty on such a canvas.
- `Stroke::along` is where the piece's middle is along its whole stroke (as `sweep_path` and the painters set it, and
  as `stroke` reads it); its doc said where the piece starts.
- Tests: each test starts on the CPU backend (a test that switched to the GPU left it on for the tests after it, so
  `OIL_TEST_BACKEND=gpu` runs failed `a_new_canvas_paints_as_it_always_has`, whose frame is the CPU's). A full GPU run
  is green.

## 0.6.1

One sweep along a path as a public API, and a long strip painted and lifted only where it shows. **No pixel changes:** every
existing stroke, light, layer and frame is byte for byte what 0.6.0 painted (`a_new_canvas_paints_as_it_always_has`
holds; the example frame and the photo painters' outputs hash the same before and after).

- `sweep_path(path, &Sweep) -> Vec<Stroke>`: one sweep of the brush along a path, as the strokes to lay in order. A
  piece from each point to the next, all sharing the sweep's bristles (`ident`), each knowing its stretch of the
  whole stroke (`span`) and how far along it is (`along`), so the brush lands once, thins and dries as it goes, and
  lifts once. `Sweep::new(tool, width, col, ident)` and struct update for the rest (`alt`, `picked`, `opacity`,
  `pickup`, `load`, `bend`, `span`, `along`).
- `Width`: `Even`, `Points` (one per point; a piece is the mean of its ends), `Nib`, or `By` (any closure of the
  piece and its direction). `Nib { width, angle, edge }` is a broad nib: `mark(dir)` is
  `width * |sin(dir - angle)|`, never under `width * edge`.
- `Picked`: `Under` (each piece picks up what is under it, as a lone stroke does), `Same(colour)`, or `Along` (a
  colour by how far along the whole stroke each piece is).
- A stroke laid as several paths: give each its stretch (`span`) and `along`; it lands only at the start of the first
  and lifts only at the end of the last.
- `Painting::layer_rgba_in(origin, size)`: exactly that rectangle of `layer_rgba()`, lighting only it (and the relief a
  pixel round it), for showing a painting as it is being painted.
- `Painting::with_origin([x, y])`: a canvas as a window onto a larger one, so its light shows the larger canvas's
  weave there: a window lights exactly as the whole does (but for its outermost two pixels), given the strokes that
  reach it, moved by -origin. With `with_size`, only the part of a long strip that shows need be painted. A canvas's
  origin is [0, 0] unless set, and nothing else changes.
- The painters' own sweeps (outlines, the photo painters' strokes) walk their paths with the same code as
  `sweep_path`; what they lay is unchanged.

## 0.6.0

A canvas of any size, and the paint lifted off it as a layer. **No pixel changes:** `Painting::new()` is still the
film's 1920 x 1080 canvas, and its strokes, light and frames are byte for byte what 0.5.0 painted
(`a_new_canvas_paints_as_it_always_has` holds fingerprints taken on 0.5.0; the example frame and the photo painters'
outputs hash the same before and after).

- `Painting::with_size(width, height, ground)`: a blank canvas of any size, all one ground colour, for laying strokes
  directly. `Painting::size()` says how big a canvas is.
- `Painting::lit()` lights the canvas at its own size (it assumed 1920 x 1080).
- `Painting::keep_coverage()` (opt in) keeps a coverage channel: how much of each pixel the strokes laid since cover,
  composited as their paint is. `Painting::coverage()` reads it. Off, nothing is kept and nothing changes.
- `Painting::layer_rgba()`: the paint laid since `keep_coverage` as straight-alpha RGBA, its colour unmixed from the
  canvas it was laid on, its alpha the coverage, its relief lit as `lit()` lights it with the canvas weave only under
  paint (bare canvas is 0, 0, 0, 0). Where the paint covers the canvas completely its colour is exactly `lit()`'s.
- The scene painters (`paint_frame`, `paint_body`, `brush_fill` and the rest, the photo painters) still frame their
  shapes on 1920 x 1080 and want `Painting::new()`.
- Coverage is kept by the CPU's strokes only; the GPU recorder does not keep it, and `strokes.wgsl` is unchanged.
