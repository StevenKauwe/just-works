# Handling profile: Johannes Vermeer

This is the lesson that goes with [`vermeer.json`](vermeer.json). It says what the data means and why, with the
evidence for it. The method (how to plan, paint, compare and revise) is in [paintings as code](../paintings-as-code.md)
and is the same for every painter; nothing here changes the engine, the program format or the metric. The reference
is *The Milkmaid* (c. 1660, Rijksmuseum SK-A-2344, 45.5 x 41 cm).

## What to look for first

Vermeer built a picture in a few layers, each with one job, and let each dry before the next. Three habits carry most
of it:

1. **Light and shadow first, over the whole picture.** The Rijksmuseum's 2022 scans of *The Milkmaid* found "what is
   clearly an underpainting": "This sketch shows clearly that Vermeer first quickly painted the scene in light and
   dark tones before developing the detail." On *Girl with a Pearl Earring*, "from an early stage of painting,
   Vermeer had a clear idea of how he wanted to depict the fall of light and shade on the face, and built each area
   up systematically using underlayers with different colours" (van Loon et al. 2019). Before any colour, the
   program's value plan must already be right.
2. **Thick in the light, thin in the shadow.** In the lit flesh of the *Girl* the paint is "at least three thick
   layers ... with a total thickness of almost 100 µm"; in the shadow, "three very thin applications of paint ...
   only 20 to 25 µm", so that "the underlayers played a role in the final appearance" (van Loon et al. 2019). In *The
   Milkmaid* the lights stand up: the "densely painted forehead" (Wheelock 1995), the cap's lit folds (on the full
   image), the still life's "thick impasto". The wall between them is smooth.
3. **Colour from layers, glitter from dots.** The apron is "natural ultramarine mixed with lead white and overglazed
   with ultramarine" over "black undermodelling" (ColourLex). Light on rough things is clusters of dots: "the
   pointillist pattern of bright dots on the bread and basket, Vermeer's most effusive use of the scheme, suggests
   scintillating daylight and rough textures at the same time" (Liedtke, Met essay 2009).

He is a "slow" painter only in this sense: "not in his brushwork, but in his patient and deliberate application of
each stage in the painting process" (Vandivere et al. 2020). Wadum: "brushstrokes applied wet-in-wet indicate that
some parts at least were rapidly executed, although it appears that the artist may have worked on a painting at
intervals."

## Grounds

Grounds on record (technical descriptions compiled by Nicola Costaras, in Wheelock 1995, and van Loon et al. 2019):

- *Christ in the House of Martha and Mary* (c. 1655): "a layer of white chalk bound with a protein medium followed by
  a red earth layer. In the background and in the shadowed flesh tones of Christ and Martha the red ground is only
  partially covered by very thin brown glazes."
- *The Milkmaid*: "The ground is a pale brown/gray, containing chalk, lead white, and umber" (p. 108).
- *The Girl with the Wineglass* (c. 1659-60): a white layer "followed by a reddish brown layer. The ground was left
  uncovered along several outlines of the figures and the wine jug."
- The mature pictures: *Woman Holding a Balance* "a warm buff color"; *Girl with a Pearl Earring* a "warm grey ground"
  of "chalk, lead white, earth pigments and fine carbon black", up to 75 µm thick; *A Lady Seated at the Virginal* "a
  warm, gray buff over a pale gray layer".

No ground's colour is reported, and *The Milkmaid*'s ground does not show in the photograph. The profile's grounds are
the described pigments mixed by the engine (the notes in `grounds` give the recipes), so treat them as assumptions.
The *Milkmaid* ground (`pale brown-grey`, `#bfaf92`) is a light middle value: the dark background and the light wall
both come from the dead-colouring and the wall layers, not from the ground. Evidence from weave analysis suggests he
"might have purchased a pre-primed canvas" (van Loon et al. 2019).

## Palette and mixing

What analysis found in *The Milkmaid* (ColourLex, summarising Kühn 1968 and Costaras 1998; Wheelock 1995):

- **Apron and blue cloth** (ColourLex calls the apron her "tunic"): "natural ultramarine mixed with lead white and overglazed with ultramarine". "Vermeer
  first painted the black undermodelling which extends beyond the blue skirt. Then comes the white underpainting
  which is painted over the black undermodelling layer. Finally, the blue layer of the tunic itself is painted over
  the white background." Wheelock: "The bright blue edge to the maid's skirt is created by the luminosity of the
  underlying white layer." Vanmeert (MA-XRPD, Antwerp): "He even used ultramarine to create shadow zones."
- **Bodice and sleeves:** the bodice "is painted in lead-tin-yellow"; "The lighter parts of the sleeve are painted in
  lead-tin-yellow mixed with natural ultramarine, while the darker parts contain ultramarine mixed with lead white and
  are overglazed with ultramarine"; for the blue-grey sleeve "Vermeer painted first a ground layer of ochre which he
  then overpainted by a mixture of ultramarine and lead white."
- **Wall:** "a mixture of umber, black, and lead white". The dark corner "contains umber and charcoal black and a
  little lead white".
- **Skirt and floor:** "The red skirt is painted in madder lake and lead white over charcoal black." "The brown floor
  in the lower right was painted in red ochre, charcoal black and lead white."
- **Tablecloth:** "a mixture of natural ultramarine and lead white but with different content of ultramarine compared
  to the blue skirt."
- **Flesh (the right hand):** "A red lake glaze is used as an underpaint in the flesh color of the maid's right hand.
  It is followed by an ocher layer in the shadows, and a white layer followed by a pink layer in the highlights"
  (Wheelock 1995). The pigments of the pink are not given; the *Girl*'s pink surface paint "consists of lead white,
  vermilion, and a few particles of red lake, and yellow earth" (van Loon et al. 2019), which the profile follows.
- **Lead white of two kinds:** "The ratio between the two components determines whether you get a bright, reflective
  white or a more transparent white. Vermeer usually used the latter type of lead white in the shadow zones"
  (Vanmeert, in Bracke 2023).

The palettes change. The early history pictures use smalt and indigo (Christ's robe "was painted with indigo, smalt,
and lead white"). From *The Milkmaid* on, ultramarine is everywhere, even under other colours: "The precious natural
ultramarine that Vermeer used even in the underpainting of a number of pictures" (Wadum). Green earth comes in the
second half of his career: "the use of green earth in skin tones, observed in the second half of his career" (van
Loon, reported by Icon); "green earth is applied over pink and other flesh colours to produce his very distinctive
cool shadows" (Howard, on the late London pictures). No source opened here reports green earth in *The Milkmaid*, so
it is not in that period's palette; its greens (the sleeves, the tablecloth) are ultramarine with yellows, earths and
black.

The swatches are this profile's choices, not measured pigments (`pigments_note`). Two matter:

- `natural ultramarine` is set less violet than a pigment drawdown, because the apron in the photograph is
  (a* 1-5). Use `natural ultramarine (masstone)` for glazes and deep folds.
- The photograph's deepest darks (tablecloth, apron folds) reach L* 2-9. Mixtures of charcoal black stop near L* 16, so
  `bone black` is in the *Milkmaid* palette for those darks only, although no source reports it in this picture.
  Bone black's mixtures stop at L* 7-8; for the darkest notes (the tablecloth's darkest half, L* 2-3) use
  `lamp black (masstone)`, a carbon black set at L* 2.8: with `natural ultramarine (masstone)` it reaches L* 3-5 at
  C* under 2. Use it only there.

Lead white is weak in Kubelka-Munk mixing against umber and ultramarine: the lit wall needs about 40 parts of white to
one of umber and black. Write each mixture from the pigments the analysis names, as two to four pigments, and name it
for what it paints.

These mixtures, resolved by the engine (`brushworks expand`), come close to the reference (means and clusters
from `impression sample` on the Rijksmuseum image, 1200 px wide). Treat them as starting points: render and look.

| colour | mixture | resolves to | reference |
|---|---|---|---|
| wall light | lead white 40, raw umber 0.5, yellow ochre 0.4, charcoal black 0.1 | `#cfc9b4` | `#cecbb7` (lit wall right of the figure) |
| wall half | lead white 6, raw umber 1, charcoal black 0.2, yellow ochre 0.2 | `#877f68` | `#828370` / `#696151` (wall left of the head) |
| wall shadow | raw umber 2, charcoal black 0.4, lead white 0.8, yellow ochre 0.4 | `#534b3a` | `#4c4532` (corner by the window) |
| dead colour dark | raw umber 2, charcoal black 1 | `#3a3830` | under the dark passages |
| apron | natural ultramarine 4, lead white 0.3 | `#1c4c8f` | `#124377` / `#103159` (apron below the waist) |
| apron light | natural ultramarine 1, lead white 1.2 | `#2c67a8` | `#4879a4` (lit fold of the blue cloth) |
| ultramarine glaze | natural ultramarine (masstone) | `#152a5c` | over the apron's body colour |
| apron deep | natural ultramarine (masstone) 1, bone black 1.5 | `#171a1d` | `#0b1728` (deep fold) |
| bodice light | lead-tin yellow 2, yellow ochre 1.5, lead white 0.6, raw umber 0.3 | `#b79a54` | `#b4a06d` |
| bodice mid | lead-tin yellow 1, yellow ochre 2, raw umber 0.6 | `#9c7f45` | `#9a865a` |
| bodice dark | yellow ochre 1, raw umber 2, red ochre 0.2 | `#6e5636` | `#63482a` |
| sleeve green | lead-tin yellow 2, natural ultramarine 0.5, raw umber 1.4 | `#53654c` | `#5a6252` |
| sleeve light | lead-tin yellow 3, natural ultramarine 0.2, raw umber 1, lead white 0.5 | `#747d58` | `#878564` |
| flesh light | lead white 10, yellow ochre 0.6, vermilion 0.2, raw umber 0.15 | `#ddb992` | `#d7b79a` (forehead) |
| flesh shadow | lead white 3, yellow ochre 0.8, raw umber 0.3, vermilion 0.25, madder lake 0.1 | `#bd8060` | `#bc9575` |
| skirt red | madder lake 2, red ochre 0.5, bone black 1.5 | `#291f22` | `#371518` (skirt below the apron) |
| tablecloth light | natural ultramarine 1, lead white 2.5, charcoal black 0.8, yellow ochre 0.4 | `#395057` | `#50676c` |
| tablecloth dark | bone black 3, natural ultramarine (masstone) 1, raw umber 0.3 | `#18191a` | `#122026` |
| tablecloth deepest | lamp black (masstone) 3, natural ultramarine (masstone) 1 | `#0c0d0e` | `#050811` (darkest half, L* 2-3) |
| floor | red ochre 2, raw umber 1.2, charcoal black 0.3 | `#5d4430` | `#593421` |
| bread crust | yellow ochre 2, raw umber 0.8, red ochre 0.4, lead white 0.6 | `#926d3f` | `#916d48` |
| bread dot | lead white 8, yellow ochre 0.5, red ochre 0.1, raw umber 0.1 | `#dbc396` | `#d5bd99` (light cluster on the bread) |
| cap light | lead white 20, lead-tin yellow 0.4, raw umber 0.1 | `#e7e0cb` | `#e4dcc5` |
| cap shade | lead white 10, raw umber 0.7, yellow ochre 0.3, charcoal black 0.1 | `#a99f84` | `#aba18a` |
| cap half | cap light 1, cap shade 1 | | L* 76, b* 14 (the cap's half-tone) |
| cap fold | cap shade 2, cap dark 1 | | L* 55, b* 14 (the cap's folds: warm, b* 13-15; a neutral grey fold reads blue beside them) |
| flesh shade | red ochre 0.5, vermilion 0.1, bone black 0.054, madder lake 0.065 | | L* 24, a* 13, b* 15 (most of the face) |
| flesh half | lead white 1.5, raw umber 1.2, vermilion 0.25, red ochre 0.1 | | L* 44, a* 11, b* 20 |
| flesh glow | lead white 7.5, vermilion 0.25, raw umber 0.6 | | L* 67, a* 9, b* 21 (the lit forehead and cheek) |
| basket warm | raw umber 2, red ochre 0.6, bone black 0.4 | | L* 18, a* 9, b* 8 (the basket's and loaf's warm darks; Milkmaid s2) |
| cool scumble | lead white 6, charcoal black 0.08, natural ultramarine 0.02 | `#aab3b6` | for half-tones over dark |

The apron's mixtures are more saturated than the photograph and the skirt's darker; tune them on the canvas.

## Brushes and marks

"His brushstrokes reveal that he used a number of larger square-tipped and smaller round-tipped brushes. Many brush
hairs became embedded in the paint, particularly in scumbles" (Wadum); the fine hairs in the *Girl*'s half-tones "could
be squirrel or otter hair". On Christ's robe "the brushstrokes are about 1 cm wide and indicate a square-tipped
brush". For the *Girl* "he applied underlayers in her clothing with broad, rapid brushstrokes", and "In the final
stages, Vermeer used a fine brush loaded with paint to apply details, including the aforementioned dots and
highlights" (Vandivere et al. 2020). The profile's flats are the square-tipped brushes, its rounds the small
round-tipped ones; the filberts (`wet blend`, `scumble`, `impasto`) are the engine's nearest soft-edged touch, not a
documented brush.

Marks measured on the Rijksmuseum's full image of *The Milkmaid* (4649 px across 41 cm, 113 px to the cm):

- the pointillé dots on the bread: 0.5-1.2 mm, in clusters, some overlapping;
- the white contour line along the figure's right side: 0.5-1 mm;
- nail heads, eyelids, the stream of milk: 1-3 mm;
- apron folds and bodice planes: 5-10 mm;
- the wall: no strokes visible. The lit far wall has an L* spread under 2 over 5 x 7 cm; its incidents are specks,
  nail holes with white crumbs round them, stains. The `mass` size (2-4 cm) is the profile's choice for the
  dead-colouring and the wall layers.

`marks` gives these sizes as a share of the canvas width. On a 1200 px canvas a dot is 1.4-3.6 px wide: check dots at
1:1.

| brush | for | the paint |
|---|---|---|
| sketch | the black placing of figure and shadows | small round, thin, dry |
| dead colour | the underpainting in light and dark tones | flat, low load, a little wet and pickup |
| dead colour thick | the light underlayer under lit flesh and the apron's bright edge | flat, heavy load: the lights stand up |
| wall | the whitewash layers | round, load 1.2, opaque, wet 0.9 so strokes melt into each other (canvas body 0.3) |
| body | each passage's opaque colour | flat, medium load, wet-in-wet |
| wet blend | flesh drawn from light into shadow | soft filbert, low load, very wet, strong pickup |
| glaze into wet | ultramarine or madder worked into open body colour | thin, opacity 0.6, very wet (Kubelka-Munk mixing) |
| veil | a darker colour over dried paint | thin, opacity 0.4, dry pass only |
| scumble | light paint over a dark underlayer | thin, opacity 0.45, dry pass only |
| impasto | the lights: cap, forehead, bread | filbert, heavy load, nearly dry |
| pointille | dots of light on bread, wicker, fold ridges | small round, loaded, dry; dots on a path no longer than their width |
| accent | nails, eyelids, the milk, the white contour line | small round, loaded |

How to use them:

- **Lights into open dark.** A light laid `wet` into open darker paint dissolves into it: a flesh light (L* 71) laid at
  wet 0.25 into an open shadow (L* 33) lands at L* 55; at wet 0 it holds 71. "Wet 0.3 or less holds the value" is true
  only of a dark laid into a middle tone. Lay lights at `wet` 0, or on a dry pass. The face's planes are lights over a
  shadow base: lay them so, or the face turns into a flat mask.
- **Flesh, measured on The Milkmaid (session 3).** Most of his face is shadow (21 % L* 15, 44 % L* 24, 19 % L* 44,
  16 % L* 67). Key three mixtures to those clusters (`flesh shade`, `flesh half`, `flesh glow`); lay the shadow base and
  dry it; then the half-tones broad at `wet` 0.5; then the lights smaller inside them at `wet` 0.35 (a light into an open
  half-tone softens and holds); the lids, nostril and mouth at wet 0. Lights at wet 0 print bars.
- **The apron's folds.** Draw them before the veil: four long fold strokes (40-64 px, wet 0.3), troughs at wet 0.5, and
  the lit ridges as fills inside each fold's outline (the path thickened to a polygon, feather a third of its width) at
  wet 0: ridges laid as strokes are hard lines, and laid wet into the fold they dissolve. A white underlayer where the
  lit folds and gathers will be keeps them lit through the veil.
- **Soft turns.** No single stroke softens its own side on dried paint: every tool keeps a 2-3 px side. Where a form
  turns softly (a cheek, an arm), use three strokes: a half-tone laid open over the set dark, the light laid into it at
  `wet` about 0.35, then a narrow crest of the light at wet 0. Measured: a 22 px soft side with the light at full value
  (L* 69 against 67), where the light at wet 0.35 alone lands 7 L* low. Halos of wider semi-opaque strokes soften in
  visible steps.
- **The wall.** The profile's `wall` brush is a round at load 1.2, `wet` 0.9, with the canvas `body` at 0.3: so laid,
  the lit wall reads as plaster at 1:1. A flat at load 0.7 and body 0.45 print bristle streaks and ridges he never
  painted. The handling score will fall (the photographed wall has craquelure the measure reads as texture): judge it
  by eye. Lay it as `fill`s with the `wall` brush in two or three layers of close values, wet into each other,
  graded from `wall shadow` at the window corner through `wall half` to `wall light` behind the figure's shadow side.
  "The artist ensures that the background is darker on the side where the most light falls on the maid, while her
  shadow side on the right stands out against the pristine white part of the wall" (Bracke 2023). Then, on a dry
  pass, its incidents: "Two nails stick out from the surface, one just above the hanging basket and another (casting a
  triangular shadow) at top center ... At least two nail holes, other specks and indentations, and stains and
  discolored whitewash mark the plaster" (Liedtke 2009). Use `accent` for the nails and their shadows and a few
  `pointille` crumbs at the holes; nothing else.
- **Edges.** No outlines. "The edges of forms are rarely hard, but overlap only slightly or do not quite touch,
  allowing the ground to show through" (*Woman Holding a Balance*). In the *Girl*, "the paint layers of the background
  and the pink flesh of the face do not touch each other": a "1 mm-wide gap" where a brown underlayer shows. Let the
  passages overlap by a stroke's soft side, or leave a 1-3 px gap over a darker dead-colouring. The one drawn line is
  the light one: "To emphasize the figure's strong silhouette Vermeer painted a white contour line along the woman's
  arm and shoulder" (Wheelock 1995).
- **Dots.** A `scatter` with the `pointille` brush, `size` at the `dot` marks, `aspect` near 1, `clump` (`size`,
  `amount`, `coverage`) and `size_bias` above 1, clipped to the bread, the basket or the fold ridges. "Vermeer created
  the illusion of light falling on textured fabrics by applying clusters of small round dots. ... some dots overlap
  with each other: these double dots further enhance the three-dimensional effect" (Vandivere et al. 2020): a second
  scatter with a different seed and fewer, smaller dots, laid after the first. Keep the dots' value close to the
  lightest light of the surface they sit on.
- **Curves.** The apron's folds are long pulls along the cloth with their path curved, not by `bend` (0 here).
- **No `tooth`.** His surfaces are smooth or loaded; none of the sources describes a dry-brush drag. The weave is fine
  (0.02).

## Sessions

This is how he built colour in *The Milkmaid*, layer by layer, with what the later pictures add. The
`1657-1660 illusionistic interiors` passes follow it.

1. **Ground.** Pale brown-grey, nothing laid.
2. **The black sketch.** "A hastily applied thick line of black paint can be seen beneath the milkmaid's left arm."
   "A similar preliminary sketch in black paint can be seen on the wall behind the young woman's head": "Vermeer used
   black paint to sketch a jug holder and several jugs, but didn't develop them any further" (Rijksmuseum 2022). Lay a
   few `sketch` strokes in charcoal black where the shadows and the figure's dark side will be.
3. **Dead-colouring.** The scene "quickly painted ... in light and dark tones" (Rijksmuseum 2022). "Apart from a strip
   above the milkmaid's head along the upper edge of the painting, there is a dark underpainting in the background.
   Infrared reflectography shows broad black undermodeling in the shadows of the blue apron" (Wheelock 1995); "the
   dark underpainting hinted at Vermeer's early mastery of shadows" (Gabrieli, reported by Icon). Under the apron, the
   black undermodelling "extends beyond the blue skirt", then "the white underpainting which is painted over the black
   undermodelling layer" (ColourLex); under the skirt, charcoal black; under the blue-grey sleeve, "a ground layer of
   ochre"; under the hand's flesh, "a red lake glaze" (Wheelock 1995). The abandoned jug holder and shelf "were blocked
   in with darker tones containing iron-rich earth pigments" (Essential Vermeer, after the 2023 catalogue). Use
   `dead colour` fills in `dead colour dark` and in ochre and white mixtures; `dead colour thick` for the light
   underlayers (the apron's bright edge, the lit flesh), so the lights stand up. In the mature pictures this layer is
   finer: "a thick, cream-colored underpaint" under the *Girl*'s lights, "a greyish or brown underlayer" under the cool
   midtones, "a reddish brown" under the deeper shadows; in *Woman Holding a Balance* "a dark, reddish-brown
   undermodeling" in the folds and "A gray-green underpaint ... in many shadowed areas".
4. **Let it dry.** "He would have waited until the underlayers were completely dry" (Vandivere et al. 2020); the
   *Girl*'s interface between layers "is a distinct line". The `wall` pass starts with `"dry": true`.
5. **The wall.** Opaque layers of lead white, umber and black over the dead colour. Where something was dropped, it was
   covered, not removed: "Rather than scraping them away, he painted them out by applying successive layers of lead
   white-rich paint, gradually neutralizing their forms and merging them into the softly modulated wall surface we see
   today" (Essential Vermeer, after the 2023 catalogue). X-radiography also shows he "eliminated a wall hanging,
   possibly a map" (Wheelock 1995). In a later picture the lit wall is "a thin gray layer, slightly paler than the
   ground, containing some ultramarine. Yellow ocher was added to this layer in the shadows and half-shadows" (*Young
   Woman with a Water Pitcher*).
6. **Body colour.** Each passage's opaque middle layer, laid in the same session as the wall: the apron "natural
   ultramarine mixed with lead white"; the bodice lead-tin yellow; the skirt "madder lake and lead white"; the flesh,
   "an ocher layer in the shadows, and a white layer followed by a pink layer in the highlights". "Several areas were
   painted wet-in-wet: the glazing bars, the maid's white cap and the details of her yellow bodice" (Wheelock 1995).
   Where a glaze will go over it, lay the body colour lighter than it will end.
7. **Glazes.** The apron and the dark parts of the sleeves "overglazed with ultramarine"; the stoneware jug's raised
   decoration "marbled wet-in-wet with a blue ultramarine glaze"; the still life "richly textured with a combination of
   glazing, scumbling and thick impasto" (ColourLex; Wheelock 1995). Neither source gives a glaze's thickness for *The
   Milkmaid*. In later pictures: a blue glaze over the *Girl*'s turban "except in the highlights" and over the *Love
   Letter*'s apron ("a blue-gray underpaint followed by a mixture of blue and white with a final blue glaze"); "a
   thinly applied blue layer over a reddish brown layer, thereby infusing the ordinarily cool blue tones with an inner
   warmth" (*Woman Holding a Balance*); in the *Girl*'s background "a green glaze on top of a black underlayer to
   create a very dark green colour" (Vandivere et al. 2020). The rule they share: a transparent darker colour over a
   lighter opaque one, kept off the lights. **The method (measured on The Milkmaid, session 1):** black undermodelling
   in the folds; the opaque blue-and-white lights laid at `wet` 0 (see *Lights into open dark*, below); a `"dry": true`
   pass; then one `veil` of `natural ultramarine (masstone)` at opacity about 0.2 (flat, low load) over the whole
   apron. On his deep folds (L* 6.7, C* 11) it gives L* 10, C* 11, where `glaze into wet` gives L* 9, C* 3 and opaque
   mixtures L* 10, C* 4; over the whole painting the veil scored best on colour, value and handling. It also beats a
   physical Kubelka-Munk film of ultramarine over black (L* 13-16) against this photograph. Keep `glaze into wet` for
   the jug's marbling, where he worked wet-in-wet.
   **The sleeves are not a blue glaze in this photograph.** Their darks are olive-black (L* 10, C* 5, b* +2); ultramarine
   over the yellow-green turns bright blue in every mode, the physical film included. Lay the sleeve darks as an opaque
   olive-black, or as a green-black `veil` over the set yellow-green.
8. **Lights and texture.** On the dried picture: impasto on the cap, the forehead and the lit bread; the white contour
   line; the nails and stains; the milk. The *Girl*'s highlights were laid twice: "Later, presumably when these layers
   were dry, Vermeer returned to the eye to add two dots of impasto" (van Loon et al. 2019).
9. **Pointillé.** Last. "Vermeer, however, saw that this pointillé pattern could also suggest the grainy surface of
   bread and the roughness of wicker baskets at the same time that it emulated dazzling daylight" (Liedtke 2009). On
   the full image, pale blue dots also run along the ridges of the apron's gathered folds at the waist.

**The mature flesh (1662-1675).** Light, midtone and shadow are separate areas from the underlayer up. On top, "In the
lit part of the face, the upper layer is relatively thick. In contrast, the midtones and shadows reveal very thin
applications of final paint applied as a scumble, so that the underlayer was left partially exposed". The cool
half-tones are an optical effect: "Vermeer exploited the 'turbid medium effect' (blue-hued scattering) to create cool
midtones. Applying a thin light paint layer on top of a warm dark underpaint, so that the underlayer remains somewhat
visible, makes the upper layers appear cooler in tone". The transitions: "Presumably Vermeer softly dragged the
(slightly) wet paint from one area to another with a dry brush" (all van Loon et al. 2019). Later still, green earth
goes over the pink: "The flesh color was painted with green earth over a pink layer; the shadows with two additional
layers, a mixture containing green earth followed by a deep red shadow" (*A Lady Standing at the Virginal*). Use
`dead colour thick` and `dead colour`, then on a dry pass `body` and `wet blend` thick in the light, `scumble` thin in
the half-tones.

**How long.** Liedtke allows "the two or three months such a painting would have been on his easel", with "applying
layers of paint, allowing them to dry between working sessions (which might have been separated by days)" (Liedtke
2009). In a program each `"dry": true` is one of those intervals.

## Judging it

No source says how far his pictures were meant to be seen from. They are small, made for a connoisseur who would look
both at arm's length and across a room. The profile assumes about 1.45 m from a picture 41 cm wide, a view about 16
degrees wide (`--view-deg 16`), where the dots merge into glitter. Then look close (about 40 degrees): the dots, the
white contour line, the nails and specks must be there as marks.

Judge value first, on the dead-colouring alone (`render --passes`): the dark corner and window wall on the left, the
lit wall on the right, the figure dark against light on her right side and light against dark on her left. If the
dead-colouring's thumbnail does not read, the colour layers will not save it. Then colour, passage by passage, with
`impression sample --clusters 4`: the apron must keep its near-black folds and its light ridges, not a single middle
blue. Then handling: the wall must stay quiet. A handling score that rises because the wall has gained strokes is the
wrong answer; his wall's variety is specks and stains, not touches.

## What to leave undone

- The objects he painted out: the jug holder and jugs, the fire basket (which he "covered over ... with the foot
  stove, Delftware tiles, and the floor", Rijksmuseum 2022), the wall hanging, the basket of clothes the infrared
  shows in the right corner (Wheelock 1995).
- Strokes in the lit wall.
- Outlines, and edges hardened all round: keep the overlap or the gap.
- Dots spread evenly: only where light catches a rough or raised surface.
- The craquelure and the losses in the photograph: they are age, not painting.

## Where the engine may fall short

Each of these is a question for the series to test, not a verdict.

- **Transparent glazes over dried paint.** His apron, sleeves and (later) the *Girl*'s background are a transparent
  dark layer over a lighter opaque one, on dry paint. The engine has two near means: `glaze into wet` (Kubelka-Munk
  mixing into paint that is still open, which is not his order of work), and `veil` (a linear blend on dry paint,
  which lightens anything darker than the veil). Tested on The Milkmaid: a `veil` at opacity 0.2 over set, modelled
  paint reaches the apron (see *Glazes*); no C. On the photograph the apron's deep folds are L* 5-9, b* -9 to -14
  (C* 11-12); L* 13-20 is its middle (b* -16 to -22); b* -25 to -29 only at L* 19-29 (the lit gathers, the pocket
  edge, the lit band under the arm).
- **Cool half-tones from scattering.** A thin light scumble over a warm dark reads cooler than either paint ("blue-hued
  scattering"). The engine's partial-opacity stroke is a neutral linear blend. Does a cool-tinted `scumble` give the
  same half-tone, or does it read as grey paint?
- **Thick lights, thin shadows.** Relief comes from each stroke's `load`, but `body` is one value for the canvas. Can
  the cap and forehead stand up while the wall stays flat at one `body`?
- **Dots at this scale.** On a 1200 px canvas his dots are 1.4-3.6 px. Do loaded round touches that small still lay
  a raised, lit dot, and does a doubled dot read as two?
- **Two lead whites.** He chose a more transparent white for the shadows. The engine's `opacity` per stroke is the only
  handle; whether a thin, low-opacity light reads like a transparent white over dark is part of the scumble question.
- **The deepest darks.** The photograph's darks reach L* 2-9 (the tablecloth's front: half of it L* 3). No mixture goes
  below the darkest swatch, `bone black` (renders L* 7.0; any mixture with it L* 8-10), and that pigment is not
  documented in this picture. Tested: the engine itself paints black to L* 0, so this is the swatch table, not the
  paint. Until a darker black masstone is added, key the darkest darks to bone black and judge them by eye.
- **Mediums and gloss.** The *Girl*'s background oil was "slightly heat-bodied, presumably to influence its
  rheological properties and make it settle into a smooth, glossy paint film". The engine has one `varnish` for the
  whole canvas and no gloss difference between passages.
- **Painting out.** He covered rejected objects with more paint; the engine can do that (it only adds paint), so this
  is not a gap. Nothing in the sources opened here says he scraped or wiped.

## Sources

Listed in `vermeer.json` (`sources`), each with its URL; exact quotations above are from those documents. Wheelock 1995
was read from the National Gallery of Art's PDF; the technical descriptions in it were "compiled" by Nicola Costaras.
Liedtke 2009 (the Met's catalogue) is a scan, read by OCR; his 2009 web essay was read through the Internet Archive's
copy because the Met's site refused automated reading. ColourLex and Essential Vermeer are secondary: ColourLex
summarises Kühn's and Costaras's analyses, and Essential Vermeer summarises the Rijksmuseum team's essay in the 2023
exhibition catalogue (Krekeler, Gabrieli, van Loon and Verslype, "Composition in the Making"), which was not available
to read. The Rijksmuseum's later technical publications on *The Milkmaid* (the 2023 catalogue and *Closer to Vermeer*,
2025) are not open, so the 2022 press release is the only first-hand account of the new scans used here. The Icon
review and The Low Countries article report what the Rijksmuseum and Antwerp researchers said; they are not the
researchers' own texts. Colours called reference are means or clusters of the Rijksmuseum's image of *The Milkmaid*
at 1200 px wide; the mark sizes were measured on its full image (4649 px) through the museum's IIIF service.
