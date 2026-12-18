# Handling profile: Claude Monet

This is the lesson that goes with [`monet.json`](monet.json). It says what the data means and why, with the evidence
for it. The method (how to plan, paint, compare and revise) is in [paintings as code](../paintings-as-code.md) and is
the same for every painter; nothing here changes the engine, the program format or the metric.

## What to look for first

Monet painted the light on things more than the things. Three habits carry most of that:

1. **Colour is broken, not blended, and close in value.** Separate touches of different hues sit side by side and mix
   in the eye from a step back: an orange touch in a blue field, a cool rim on a warm stack. The touches share a value:
   it is the hue that varies. Touches that jump in value read as Seurat's dots, not his haze. Washington's catalogue says the dabs of
   *The Bridge at Argenteuil* cohere at about ten feet; for its 80 cm width that is a view about 15 degrees wide, so
   judge his impression at `--view-deg 15`, and also look close up, where each touch must stay legible.
2. **Every area gets its own mark.** "In the water, quick, fluid skips of the brush mimic the lapping surface. In the
   trees, thicker paint is applied with denser, stubbier strokes" (NGA). Strokes follow the plane: level on still
   water, upright for reflections of trees, along the cone of a stack, sickle-shaped (Cologne's word for the Étretat
   marks) in foliage.
3. **Shadows are colour.** After the early 1870s there is almost no black: darks are deep mixtures of cobalt,
   ultramarine, madder and viridian, cool against warm light.

## Grounds

Commercially primed canvases, mostly lead white, in several tints: off-white (Bennecourt, 1868, with traces of iron
oxide), pale greyish-pink (Dublin's *Argenteuil Basin*, 1874), light buff (London's *Gare St-Lazare*, 1877), and a
cream layer over off-white (Étretat; the Clark's Rouen). Early on he left the priming open "at the junctures of forms"
(Art Institute of Chicago's examination of Bennecourt). In the late pond pictures the ground is "entirely covered", and
a gap in a broken stroke shows an earlier colour instead (Roy 2007). Set `canvas.ground` from `grounds` and decide,
area by area, whether paint not laid is the ground or a colour underneath.

## Palette and mixing

In 1905 he listed it himself: "Bref, je me sers de blanc d'argent, jaune cadmium, vermillon, garance foncée, bleu de
cobalt, vert émeraude, et c'est tout" (to Georges Durand-Ruel; *vert émeraude* is viridian). Analysis finds more: cobalt
violet, ultramarine, cerulean, chrome yellow; and in the 1860s ivory black, yellow ochre and earths too (Bennecourt).
Roy found him using "single pigments, or perhaps just two pigments together", often with lead white. So, in a program:
put the period's pigments from `pigments` in the palette and write every colour as a mixture of one or two of them with
white, and a touch of the complement where the reference is grey (the engine mixes as pigment, so cobalt and white
alone make a strong blue; a little vermilion or madder greys it toward his violet-grey; rose madder or cobalt violet
greys viridian). Most of his colours are greyer than a first mixture (`{"mix": [["cobalt blue", 1], ["lead white", 3]]}`), named for what it paints. The engine mixes the parts as
pigment (Kubelka-Munk), so blue and yellow make green, not grey.

For dark greens and blues (shadowed foliage, reflections under the banks) use the masstones, `viridian (masstone)`
and `French ultramarine (masstone)`; for warm darks (trunks, earth in shadow) `burnt sienna (masstone)`, with a
little ivory black to go lower (`lamp black (masstone)`, L* 2.8, in the early palette for the very deepest note). The plain swatches are lighter than a full-strength oil drawdown (`pigments_note`). Thick paint renders 2-3 L* above its mixture because its relief catches light.

## Brushes and marks

Flat hog-hair brushes ("long thin hog-hair brushes", as Rashdall reported in 1888), 1-2 cm wide at Bennecourt (about
1-2 % of the canvas width); at Étretat, on a 100 cm canvas, about 3 mm on the roofs, 5 mm on the waves and boats, 10 mm
on the foreground beach. `marks` gives those sizes as a share of the canvas width; multiply by your canvas width. The
`brushes` are named bundles for the program's `brushes`:

| brush | for | the paint |
|---|---|---|
| lay-in flat | the masses, first | wet, a little pickup; covers when the `fill` is tight (spacing about 0.45 x width) |
| plane | a sky, a wall, a field | a flat's broad plane |
| tache | broken colour | a short loaded filbert touch, some bristles carrying a second colour |
| comma | foliage, flowers | a bent touch |
| wet blend | reflections, skies | works into paint still wet (`wet` 0.75) |
| dry drag | the light skimming dried ridges | catches only the tops (`tooth`) |
| scumble | broken light over a textured surface | a little wet, a little tooth, partly opaque |
| veil | the late veils: pale colour over stronger | low opacity, almost no tooth |
| crust touch | the series pictures' crust, thick flowers | heavy load, two colours unmixed |
| loaded stripe | a striped dress, a sunlit edge | one loaded pull |
| accent | the few darkest and lightest notes | a small round |

The tache, crust touch and loaded stripe carry a second colour on some of their bristles (`alt_share`): give the
stroke, or the `scatter` that lays the touches, an `alt` (a neighbouring hue, or white for a sunlit edge), and each
touch is broken within itself as well as against its neighbours.

Calibrate `tooth` against what is under it: it is the height the brush skims at, in paint thickness, and the
canvas's grain (irregular, so the skips are ragged flecks, not a pattern) stands up to it as well as the paint.
Measured at this weave with a flat at load 0.35, the share of the drag that lays paint:

| tooth | bare canvas | thin coat | |
|---|---|---|---|
| 0.05 | 0.8 | 1.0 | almost solid: a veil, not a drag |
| 0.15 | 0.7 | 1.0 | broken only at its edges |
| 0.30 | 0.25 | 0.7 | the scumble: broken light over what is there |
| 0.45 | 0 | 0 | the dry drag: only the ridges of thick dried paint |

So the dry drag (0.45) reads as his only over crust touches laid earlier and dried (`"dry": true`), where it catches
the ridges and skips the hollows; on anything thinner it lays nothing. The scumble (0.3) breaks over thin paint and
bare canvas alike.

A light laid wet into wet paint mixes with it, as his did. To keep a light clean over a passage that is still wet
(lights on water, a sunlit wall over its shadow), lay it with `wet` 0, or after a pass with `"dry": true`. The same holds for any passage over a different colour still
wet: a skirt laid at `wet` 0.5 over wet grass comes out green.

`bend` bows each piece of a sweep, so it is for two-point touches (a comma in the foliage). A longer curved stroke gets
its curve from its path, with `bend` 0; a three-point path with bend makes a gull-wing.

## Sessions

Bennecourt is mostly one campaign, wet into wet (the woman's shoulder "worked into still-wet blue-gray water"), with
revisions. The stacks were worked "for protracted periods, allowing the paint to dry between one session and another"
(Brettell). The Rouen façades built "a stubborn encrustation of colours" (Monet, April 1893), "at least four or five
layers deep in many places" (the Clark). The late ponds were revised again and again (Chicago: "many significant changes
made to the painting in progress"; Cleveland's X-ray). In a program, a pass with `"dry": true` starts a new session:
the paint below has set, new strokes lie over it instead of into it, and a dry drag catches its ridges. `passes`
gives a pass order for each period.

## Judging it

Judge at `--view-deg 15` on the three components, never the total: colour (does it mix, from ten feet, into his
colour?), value (do the masses hold when you squint?), handling (does each area carry his kind of mark, broken into
as many hues as his?). A smooth or posterised copy of a Monet can match colour and value and still be no Monet; the
handling score and your eyes are what catch it. Then look close up: every touch should read as a touch.

## What to leave undone

No outlines. No smooth gradient where a touch can carry it. No detail the eye cannot read from the viewing distance;
the figure at Bennecourt has no face. Let edges go where two areas are close in value; keep them only where the
picture needs them.

## Sources

Listed in `monet.json` (`sources`), each with its URL. Exact quotations above are from those documents.
