# Handling profile: Gustave Courbet

This is the lesson that goes with [`courbet.json`](courbet.json). It says what the data means and why, with the
evidence for it. The method (how to plan, paint, compare and revise) is in [paintings as code](../paintings-as-code.md)
and is the same for every painter; nothing here changes the engine, the program format or the metric. French sources
are quoted in French with a translation.

## What to look for first

Courbet painted his landscapes from the dark up, and laid the rock and the water with the palette knife. Three habits
carry most of that:

1. **A dark ground, and the dark kept showing.** Herding, examining a Jura landscape begun in 1864, writes: "La toile
   fut d'habitude, comme dans le présent tableau, préparé par Courbet par une couche noire. Ce noir sous-jacent apparaît
   à la surface pour pénétrer à travers les tons verts, gris et blancs superposés" (the canvas was usually prepared by
   Courbet with a black layer; this underlying black comes up through the greens, greys and whites laid over it; in
   Güdel 2017). The same report says that painting is "peint sur un fond sombre, comme presque tous les paysages du
   maître" (painted on a dark ground, like nearly all the master's landscapes). In *The Black Rocks at Trouville* the
   sky is painted "on top of a dark ground that breaks through to the surface" (NGA). In the reference, *The Source of
   the Loue*, the foam's gaps, the cracks in the rock and the cave are all that dark.
2. **The knife for rock and water.** Of *La Grotte de la Loue*, the same site in the same year, the National Gallery of
   Art writes that Courbet used "the unorthodox palette knife technique" "to apply irregular layers of pigments, creating
   a roughly worked surface imitating the textures of the setting". The Buffalo version: "Courbet mimicked the textures
   of rock and flowing water by thickly applying paint to the canvas with a palette knife." On the reference the knife
   shows as flat slabs of greyed white in the foam, as planes of pale grey-buff on the rock, and as broken edges with
   the dark between them.
3. **Laid on and taken off.** The knife did not only lay paint. In *The Diligence in the Snow* (1860), "White paint for
   the rocks and snow is heaped on, smoothed or scraped back with a palette knife" (National Gallery, London). Of the
   *Grotto of Sarrazine* (about 1864), another grotto on the Loue, Eyerman writes: "In some areas, he laid it on,
   scraped it off, laying and scraping over and over again" "to achieve a kind of a marbleized effect in the craggy
   rocks". The Getty's teaching text says the same: "Courbet used palette knives and brushes to apply and scrape off
   paint, mimicking the cavern's colorful, textured surfaces."

## Grounds

Three kinds of ground are on record, and they agree that he painted on a dark:

- **Black.** Herding: "préparé par Courbet par une couche noire" (Güdel 2017, above).
- **Reddish brown.** *Landscape with Stag* (1873, AGNSW) shows "the traditional reddish brown ground".
- **Warm grey under a dark layer.** In the National Gallery's *Still Life with Apples and a Pomegranate* (1871-2) the
  canvas has "a relatively thick layer of warm grey ground" of "lead white and ivory black with some yellow earth and
  vermilion added", and over it "a very thin dark reddish‐brown underlayer". Herring adds: "As was typical for
  Courbet, he probably painted this thin paint layer across the entire picture surface", to give a darker base to work
  up from (Herring 2019).

What the reference shows between its knife slabs is a warm dark brown: measured on the Met's photograph, the dark
cluster in the foam's gaps is `#3c2e1e` (L* 20) and the darkest is `#1c1812`. The profile's `dark brown` ground is
the first, `black` the second. No source opened here reports the ground of *The Source of the Loue* itself. For the
1871-2 kind, lay the dark reddish-brown as the first pass over the `warm grey`; the grey's own colour is an assumption.

The ground is not left bare as a colour of its own, as Sargent's greyish canvas is. It is the shadow: the dark lay-in
goes over it, and the lights go over both.

## Palette and mixing

No pigment analysis of the reference was found. Two sources give the range:

- **The still life (1871-2).** The National Gallery found vermilion, red earth, red lake, cadmium yellow, ivory black,
  viridian, French ultramarine, lead white and yellow earth, and a carbon black (probably charcoal) in the dark
  underlayer (Herring 2019).
- **Herding's list.** He gives Courbet's fourteen preferred tones as "noir, brun foncé, brun clair, rouge, orange,
  beige, jaune, bleu ultramarin, bleu de cobalt, gris foncé, gris clair, noir, vert turquoise, vert épinard" and calls
  them "couleurs de terre" (earth colours). He sees in the Jura picture "les couches de brun-clair alternant avec le
  vert à maints endroits du tableau" (layers of light brown alternating with green in many places), "témoignant d'une
  transparence qui caractérise bien Courbet" (showing a transparency very characteristic of Courbet).

`palettes` gives one list per period, built from those. The umbers and siennas are Golden's full-strength oil
drawdowns (`pigments_note`). `ivory black` is set darker than Golden's (`#141312`, about L* 6, against their 18.9): the
reference's cave measures L* 3 in the Met's photograph, and the engine can't mix darker than its darkest pigment.
For the cave's very deepest note use `lamp black (masstone)` (L* 2.8), the same assumption one step further.

The picture is dark and greyed. Its lights are not white: the brightest foam is L* 89, slightly yellow, and most of it
L* 70-80. Grey and warm the white with a little yellow ochre and raw umber. Raw umber and black are strong under
Kubelka-Munk: in the table below, 0.15 parts of raw umber in 12 of white already greys the light to L* 77; start with
less than looks right. The greens are olive and low: ochre or raw sienna with
cadmium yellow, a little black and a little viridian. The NGA sees the Loue's limestone "tinted soft pink, blue, and
gray": keep cool and pink notes as a whisper inside the greys.

These mixtures, resolved by the engine (`brushworks expand`), come near the reference. Treat them as starting
points: render and look. The reference column is a cluster of the Met's photograph (the working copy at 1200 px).

| colour | mixture | resolves to | reference |
|---|---|---|---|
| foam top | lead white 16, yellow ochre 0.6, ivory black 0.02 | L* 82 | `#e5e0c9` |
| foam light | lead white 12, yellow ochre 0.6, ivory black 0.05 | L* 73 | `#cfc7a9` |
| foam grey | lead white 8, yellow ochre 0.6, ivory black 0.14 | | (the thin greys of the foam) |
| foam shadow | lead white 5, raw umber 0.6, yellow ochre 0.6 | `#847b64` | `#90866c` |
| rock light | lead white 7, raw umber 0.55, yellow ochre 0.7, red earth 0.1 | `#92866b` | `#958972` |
| rock middle | lead white 2.5, raw umber 0.8, yellow ochre 0.6, red earth 0.1 | `#695e4a` | `#756855` |
| rock dark | raw umber 2, yellow ochre 1.2, lead white 0.6, burnt sienna 0.2 | `#483f30` | `#534734` |
| red-brown dark | burnt sienna 2, raw umber 1, ivory black 0.3 | `#38281c` | `#3c2e1e` (foam gaps) |
| wall | yellow ochre 3, raw umber 1, red earth 0.4 | `#635236` | `#644f2f` |
| wall dark | yellow ochre 2, raw umber 1.5, burnt sienna 0.5 | `#50412d` | `#543e20` |
| moss | raw sienna 2, cadmium yellow 1, ivory black 0.2, viridian 0.1 | `#50492a` | `#3f3d15` |
| moss dark | raw sienna 2, ivory black 0.5, viridian (masstone) 0.2, cadmium yellow 0.3 | `#343124` | `#272812` |
| cave | ivory black | `#141312` | `#0b0c0c` |
| rock warm | lead white 2.5, raw umber 0.8, yellow ochre 0.8, red earth 0.15 | | `#6d5e48` (rock, middle) |
| rock warm light | lead white 5, raw umber 0.6, yellow ochre 0.8, red earth 0.12 | | `#90826a` (rock, lit) |
| rock warm pale | lead white 8, raw umber 0.6, yellow ochre 0.8, red earth 0.1 | | the palest planes |
| rock warm dark | raw umber 2, yellow ochre 1.8, lead white 0.3, burnt sienna 0.5 | | `#4a3c28` (rock, shadow) |
| rock warm deep | raw umber 2, burnt sienna 0.7, ivory black 0.5, yellow ochre 0.7 | | `#261f14` (cracks, under ledges) |

His rock is warmer than the cooler `rock` rows above (b* 14-16): the `rock warm` rows were swatched on the Loue (session
2) to within 1-2 L* of the clusters measured on his overhang and cliff. Prefer them for the rock.

His foam is a cool, slightly green grey-white (a* -2 to -3, b* 10-15), not cream. With raw umber the foam mixtures come
out cream; a trace of ivory black in its place gives his green-grey (measured on the Loue, session 1). Check what each
light resolves to on a swatch strip: "foam light" resolves darker than its name suggests, so key the foam's values by
measurement, not by name.

The Loue's greens are gold, not green (his bush has a cluster at b* 33): `moss gold` = yellow ochre 3, raw sienna 1,
cadmium yellow 0.5, raw umber 1 (L* 47, b* 34); `moss fleck` = cadmium yellow 1, yellow ochre 2, raw sienna 0.5, lead
white 0.4, viridian 0.03 (L* 62, sparingly). Lay moss as clumped small dabs (3-9 px) and flecks (2-5 px); larger
filbert dabs print leaf shapes.

The greens come out lighter and greyer than his (b* 9-20 against 14-24): push them with less black and more cadmium
yellow, and darken them with raw umber rather than black.

## Brushes and marks

**The knife.** Every source on his landscapes names the palette knife first. What it did, in their words:

- It laid paint: in *The Wave*, "thick layers of knifed-on paint present what appears to be a wall of pigment" (White,
  NGV).
- It smoothed and scraped: "heaped on, smoothed or scraped back with a palette knife" (National Gallery, London).
- It drew lights: on the Jura landscape, infrared reflectography found the knife on most of the rocks; "l'usage du
  couteau s'identifie aux petits traits clairs qui apparaissent çà et là de manière gestuelle et aux aplats" (the knife
  shows as small light strokes here and there, gestural, and as flat areas; Güdel 2017).
- It smeared: on *The Black Rocks at Trouville* he "suggested wet sand with horizontal smears of the knife" (NGA).
- It pressed paint into glazes: on the *Grotto of Sarrazine*, the conservator Elisabeth Mention found that "He
  superimposes smooth, opaque passages with glassy transparent glazes upon which he presses" "plaster-like smears and
  coarse, dry nugget-like particles" (her condition report, quoted by Eyerman).

**Where he used brushes instead.** The National Gallery says he used the knife "in preference to, but not entirely
replacing, brushes". The sources show the brush for:

- figures: the knife was used everywhere "Except in the diminutive figure" of *La Grotte de la Loue* (NGA);
- drawn, calligraphic things: on the *Grotto of Sarrazine*, "In describing the scaffolding he drags fluid,
  calligraphic strokes that contain dry, coarse particles" (Mention);
- dry-brush drags: in *The Diligence in the Snow*, "the forest is depicted with a dry brush drawn through a layer of
  black paint on white" (National Gallery, London);
- skies and the sea's surface: in *The Black Rocks*, "a variety of brushes as well as the artist's famous palette
  knife"; in *The Wave* "the surface of the ocean, in which the palette knife is far less evident" (White);
- foliage: in *The Stream* (Puits-Noir), the foliage is "painted with dabs and strokes" (NGA).

On the reference, the brush shows in the mill (thin, rubbed ochre with the weave showing through; windows and timbers
drawn), the moss and foliage (dabs), and the dark water and cave (flat, thin). The knife shows in the foam, the left
foreground rock and the rock face.

**Rags, sponges and fingers.** The evidence is thin. *Landscape with Stag* (1873, painted when assistants worked with
him) shows "the application of paint with a sponge" (AGNSW). A newspaper account of the 2006 exhibition says he used
the knife "more freely than anyone before him, also rags and even his fingers" (Baltimore Sun). Neither is a technical
finding on the reference. `sponge` is in the profile for a passage that needs it; don't build the picture on it.

Marks measured on the Met's photograph of *The Source of the Loue* (142.2 cm wide; 26.2 px/cm after cropping the frame
liner):

- the foam's lace and the light flecks on the rock: 2-6 mm;
- mill timbers, window bars, narrow knife drags in the water, moss dabs: 4-15 mm;
- knife slabs in the foam: 1.5-4.5 cm long, 0.6-1.5 cm wide; rock planes 2-6 cm;
- the big sheets of foam, the rock face's large planes, the wall's rubbed passages: 6-12 cm.

`marks` gives these as a share of the canvas width; multiply by your canvas width.

| brush | for | the paint |
|---|---|---|
| underlayer | the dark lay-in over the ground | thin flat, some wet and pickup |
| thin rub | the wall, the cave's edges: thin colour over the dark | low load, semi-opaque, wet |
| brush plane | the rock's middle planes, the wall's ochre | loaded flat, opaque |
| knife slab | the light planes of the rock, the sheets of foam | knife, heavy load, tooth 0.1 |
| knife drag | broken lights in the water, the rock's grain | knife, medium load, tooth 0.5, over dried paint |
| knife lace | the foam's lace, the light flecks on rock | knife, tooth 0.9, sparse |
| scraped thin | a light scraped to a film, the dark through it | knife, load 0.4, opacity about 0.4, tooth 0, over dried dark |
| scraped film | the scraped and veiled rock planes (the overhang, the cliff) | knife, load 0.5, opacity 0.65, tooth 0, over a dried brushed middle |
| scraped streak | the dark showing through a light in parallel lines | flat, load 0.4, opacity 0.6-0.85, alt = the dark at share 0.18-0.35, over dried dark |
| scraped through | the dark back on the ridges of a thin light | knife, the dark, tooth about 0.5, over a dried thin light (load 0.4) |
| dry brush | the Diligence's forest; lit edges of timbers | dry flat, tooth 0.4 |
| scumble | light over darker underpaint (milky water) | filbert, semi-opaque, tooth 0.3, over dried paint |
| veil | the nearest thing to his glazes | thin, opacity 0.4, over dried paint |
| sponge | only if a passage needs it (see above) | filbert, broken |
| drawing | timbers, windows, branches, the signature | small round |
| dab | moss and foliage | loaded filbert |

How to use them:

- **Slabs over a dried, textured dark.** A knife slab breaks only over relief, so give it some: lay the `underlayer` in
  brush strokes, then start the knife in a `"dry": true` pass. Calibration strips made for this profile (300 px,
  `dark brown` ground, brush underlayer, then knife strokes 26 px wide) showed: tooth 0 at load 1.5 already leaves small
  holes over the dried relief; 0.3 breaks the slab through; 0.6 leaves about half; load 1.0 at tooth 1.0 leaves a
  scatter of flecks, close to the foam's lace.
- **Lay planes, not boards.** At 1:1 his overhang and cliff are mostly scraped and veiled, not slabbed. Lay a plane as a
  brushed warm middle, dried, then a `scraped film` or `scraped thin` over it, and only one or two pulls of the knife,
  at varied angle and width. Parallel knife pulls side by side print a ridge along each pull and read as wooden boards;
  a field of equal slabs reads as masonry. A `knife slab` at tooth 0.1 over a brushed underlayer pocks into small
  holes; use tooth 0 where the plane should hold. Place his big lit planes by hand from the grid: random facets miss
  where his lights are. The foam's slabs lie level in the falls and along the current in the race.
- **Cover first, then break.** At 1:1 his foam is not broken everywhere. It is large covering sheets (`knife slab`) with
  broken edges, drags and lace where it thins. A field of slabs all at one tooth reads as an even camouflage.
- **No wet smear, no wet scrape.** A light laid `wet` into open dark paint mixes into it: white at wet 0.6 into open
  brown turns mid-brown along its whole length, and the under-colour laid wet with pickup into an open light (wet 1,
  pickup 2) turns to a mid brown-grey mud in which the dark never comes through (measured on the Loue). Lay the knife
  on dried paint; a smear that should stay light needs wet 0.3 or less.
- **Scraping is laid as paint.** Nothing removes paint, so lay what the scrape revealed. Scraped thin: a semi-opaque
  `scraped thin` film of the greyed light over the dried dark. Scraped in streaks: a `scraped streak` veil, whose `alt`
  bristles carry the dark in straight, smooth-sided parallel lines, as his scrapes are at full resolution; or narrow
  round strokes of the dark over a film. Vary their length and angle. Do not make streaks with `tooth`: every tooth
  break is a crumbly speckle, and a field of them reads as even tally marks. Scraped through (light left in the hollows,
  the dark on the ridges): a thin light (load 0.4), dried, then the dark by knife at tooth about 0.5 (`scraped through`).
- **The knife levels relief.** A knife slab flattens what it crosses and leaves its own thickness: over a dried thick
  slab, a later `tooth` stroke (a knife drag or a dry brush) follows the slab's own surface, not the relief under it,
  and covers almost solid. Break a light over relief laid by the brush, or over a thin light, not over a thick slab.
- **Tooth depends on the relief under it.** How much a toothed stroke lays depends on how high the dried paint stands,
  not on `tooth` alone: on bare canvas the knife lays almost nothing from tooth 0.5, but over a brushed underlayer it
  lays something up to tooth 1.0. Calibrate a tooth on a strip with the same underlayer.
- **Slab ends.** A knife slab's ends always print rounded and slanted; no setting changes that. His planes end in
  straight, oblique or torn edges. Give a slab a straight end with a `clip` polygon on the stroke (the plane's own
  polygon), or hide the end under the next plane or a dark crack laid over it. A clip squares an end only where the
  polygon is narrower than the stroke: a wide knife on a short path prints an oval inside its clip.
- **Masses that turn: brush first, knife last.** His rock bulges: lit on top, turning through a warm half-tone into
  soft shadow underneath. Lay a mass as (1) a half-tone base (`rock warm`, flat, wet 0.3, clipped to the mass); (2) lit
  bands near its top that follow its outline (filbert, load 1.1, wet 0.3, `rock warm light` or `rock warm pale`);
  (3) shadow bands underneath, laid at wet 0.6 with pickup 0.5 into the half-tone so the mass turns; (4) a `scraped
  film` over the lit part; (5) a dark crack along its shadow edge. A mass under about 70 px thick takes one lit and one
  shadow band; more print stripes. Tall lit faces of the cliff stay best as traced planes with a sparse scatter of small
  scraped-film facets close in value and thin dark fissures (all measured on the Loue, session 3).
- **Not all foam is white.** His left foam mound is mostly dark: its light reaches only L* 55, over about an eighth of
  its area, in small grey dabs and drags. Measure each foam passage before keying it; only the falls and the race carry
  the L* 75-89 whites.
- **`alt` on a knife.** The knife has one "bristle", so `alt` on it is all or nothing: a knife slab can't carry two
  unmixed colours side by side. Where his slab is streaked white and grey, lay the grey and then a narrower white over it.
- **Brushes where the sources put them.** Draw the timbers and windows with `drawing`; dab moss; rub the wall thin.

## Sessions

No account of how *The Source of the Loue* was painted was found. What the sources show of his order:

**Dark first.** "Courbet employed an unusual technique that involved underpainting his canvases with black or other
dark pigments" that "showed through the lighter tones on top when he scraped them away with his palette knife" (the
Baltimore Sun's account of the Walters exhibition). The National Gallery's still life had its dark layer laid across
the whole canvas first (Herring 2019). The profile's `1864-1866` passes begin with the ground and a dark lay-in in
which the cave, the shadowed water and the rock's shadows are already done.

**Lights laid over it, by knife.** Then the middle planes, and, on a dried surface, the knife's lights. The `knife
lights` pass is `"dry": true` because a slab breaks over dried relief, and because a light laid wet into the dark
dissolves.

**Scraped back and laid again.** "In some areas, he laid it on, scraped it off, laying and scraping over and over again"
(Eyerman, of the *Grotto of Sarrazine*). The engine can't take paint off. The `scraped and worked` pass, laid while the
lights have dried (`"dry": true`), does the nearest thing: it lays what the scrape revealed back as paint (`scraped
thin`, `scraped streak`, `scraped through`; see *Brushes and marks*). Laid wet into open light it only makes mud.

**Wet over semi-dry, and glazes.** On the same picture, "In other sections, he works the paint, wet on semi-dry, to
create a rough, chalky texture", "In some places (the pellucid blue stream at left) Courbet delicately applies
glazes", and the water is "heavy, vigorous scumbling over a deep blue underpaint" (Eyerman and Mention). A conservator
who examined his works of 1860-1877 reports knife work, loaded and partly dried flat brushwork, scumbles, wet-in-wet
and wet-over-dry, and perhaps an oiling-out or varnish layer between stages (Ormond 2005). The last pass, `lace and
accents`, is dry: the lace, the moss, the drawn timbers and any scumble go on last.

**Speed.** White quotes a letter of 1866 in which he says he spent no more than two hours on each seascape. The
reference is a large studio-scale picture; nothing here says how long it took.

## Judging it

The profile assumes a view about 20 degrees wide (`--view-deg 20`, about 4 m from a canvas 142 cm wide); no source
says how far he meant them to be seen from. Then look close, about 35 degrees, where the slabs and the dark between
them must read as knife paint.

Judge value first. This is a dark picture: the cave is L* 3, the rock face mostly L* 20-45, and only the foam rises to
L* 70-89. Squint at the thumbnail: the foam is the one light mass, the cave its dark hole, the mill a dull ochre on the
left. If the rocks come out lighter than L* 50 overall, the picture has lost its dark.

Then colour: greyed earths, with the greens low and olive. Then handling. Look at 1:1 at three things, his crop beside
yours: the edge of a slab (hard and broken, not soft and not a round blob); the dark in the gaps (warm dark brown, not
the canvas and not a grey); the lace (sparse flecks at the edges of the sheets, not an even speckle). If the handling
score falls while the foam looks right at 1:1, trust the 1:1.

## What to leave undone

The cave is one dark, with no detail in it. The shadowed water under the mill and the dark between the timbers are a
few flat strokes. The rock is not drawn stone by stone: it is planes, cracks and stains. The dark ground stays in the
gaps of the foam, in the cracks of the rock and along the edges of the knife marks.

Leave out:

- outlines round the rocks and the cascade;
- small brush modelling in the rock where one knife slab states the plane;
- pure white anywhere;
- an even speckle over the whole foam.

## Where the engine may fall short

These are questions for the painting to test, not verdicts.

- **Scraping and wiping out.** He scraped paint off and laid it again. The engine only adds paint: no stroke lowers
  the paint under it, so every scrape is said by laying the revealed paint back (the three `scraped` brushes). Tested on
  the Loue against the Met's full-resolution image: his scraped passages read as thin veils with the dark through them
  and as smooth-sided streaks, and the paint reaches both. Whether his light lies in the hollows cannot be seen in the
  photograph.
- **The dry brush drawn through wet black on white** (*The Diligence in the Snow*) takes paint away as it goes. The
  nearest means are a dry brush of the white over dried black, or a wet brush with pickup of the black dragged over
  open white. Does either read as his?
- **Rags, sponges and fingers.** Nothing lifts or blots. `sponge` is a broken dab. Probably not needed on the reference.
- **Glazes and the transparency Herding sees.** A stroke below opacity 1 blends linearly toward its colour and
  lightens a dark it passes over; a wet stroke mixes into open paint as pigment. Neither is a transparent film over
  dried paint. Does a `veil` or a `scumble` over a dried deep blue get the milky water?
- **The knife's edges.** The engine's slab has hard sides and ends that always print rounded; a `clip` per slab
  squares them (tested on the Loue). The breaks inside a slab come out in small square cells.
- **Two colours on one knife.** `alt` on a knife is all or nothing. Where a slab is streaked, it takes two strokes.
- **Relief.** `body` is one value for the whole canvas; his impasto stands up in the foam and lies flat in the cave
  and the wall. Thin and thick come from each brush's `load`.
- **The darkest note.** The cave measures L* 3; the profile's ivory black resolves to about L* 6.
- **Oiling out and varnish between stages.** There is no layer between sessions; one `canvas.varnish` covers it all.

## Sources

Listed in `courbet.json` (`sources`), each with its URL; exact quotations above are from those documents. The Met's
object page for the reference refused automated reading (HTTP 429), so its catalogue text is not quoted: the
reference's data come from the Met's collection API. The NGA's public pages refused automated reading; their text was
read on the NGA's own prerelease site. The Güdel report was read from its PDF; Herding's expertise is its annex. The
Mention condition report was not opened: it is quoted as Eyerman quotes it in the Getty catalogue, read in the copy on
the FM Forward site. The Baltimore Sun and the Conservation DistList are a newspaper and a conservator's mailing-list
post: they carry less weight than the museum texts and the technical report. Colours called "measured" are clusters
of the Met's photograph (the 1200 px working copy); stroke sizes were measured on the Met's full image.
