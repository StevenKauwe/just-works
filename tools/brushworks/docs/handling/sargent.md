# Handling profile: John Singer Sargent

This is the lesson that goes with [`sargent.json`](sargent.json). It says what the data means and why, with the
evidence for it. The method (how to plan, paint, compare and revise) is in [paintings as code](../paintings-as-code.md)
and is the same for every painter; nothing here changes the engine, the program format or the metric.

## What to look for first

Sargent painted form by its values, plane by plane, in as few loaded strokes as would state it. Three habits carry
most of that:

1. **Middle values first, accents last.** "You must classify the values. If you begin with the middle-tone and work
   up from it towards the darks—so that you deal last with your highest lights and darkest darks—you avoid false
   accents. That's what Carolus taught me" (to William James, in Charteris). Carolus-Duran's teaching "was focussed on
   the study of values and half-tones—above all, half-tones". Until late in the sitting a head of his was "a solid
   shape growing out of and into a background with which it was one" (Heyneman); the features came last, and few.
2. **One loaded stroke per plane, painted into its neighbour.** "Keep the planes free and simple," he told Heyneman,
   "drawing a full large brush down the whole contour of a cheek". He wrote to her: "paint all the half tones and
   general passages quite thick—and always paint one thing into another and not side by side until they touch." An
   edge is lost by painting the next tone into it, never by smoothing: when he once drew a brush lightly across a hard
   edge he called it "a disgraceful thing to do, and means slovenly painting".
3. **The marks are big.** On the reference, *Egyptian Woman* (1890-91, 53 cm wide), a cheek is two or three strokes,
   the forehead three or four, the background a dozen long sweeps round the head. There is no stipple and no
   hatching, and no broken colour of Monet's kind.

## Grounds

Two kinds of ground are on record. *Madame X* (1883-84) has a lead white ground: the Met found "lead fatty acid soaps
that have developed in the ground layer". It was "started on a working stretcher. This practice, consistent with
other works by the artist, frequently results in passages along the edges that are not fully painted out." For his
portraits and studies of the 1890s, Heyneman watched him begin "on a perfectly clean greyish coloured canvas (which he
preferred)", after he had wiped the charcoal placing off with a rag. *Egyptian Woman* shows that canvas bare at the
lower left and along the edges. In the Met's photograph it measures `#aca08c`, which is the profile's `greyish`
ground.

The ground is not the middle tone: nothing in these sources supports a mid-grey toned ground. The middle value comes
from the first thin rub-in of the background, laid on a light canvas. The sources opened here
don't report the grounds of the plein-air pictures, so the off-white given for that period is an assumption.

## Palette and mixing

What analysis found:

- **Madame X.** X-ray fluorescence mapping found cerulean, viridian, "iron-rich pigments such as brown, red, and
  yellow earths", bone black and vermilion. There were "copious amounts of dark and translucent viridian green found
  in the deep black dress" and a "sparing use of vermilion to color the flesh", with "a subtler transparent red lake
  pigment" in the pale flesh (Met 2020). The ear is "a pure unmixed application of genuine rose madder", and the final
  background is "a loosely brushed mixture of yellow ochre, white, and black" (Met 2005). Henry James remembered the
  palette as "blue, green, white, black."
- **Carnation, Lily, Lily, Rose (Tate).** "Whilst there is liberal use of bone black in much of Sargent's oeuvre, in
  this painting little was identified". The strong cobalt and the emerald green "are mixed in and used (in place of
  blacks) to create darker passages", and "vermilion was used to make the opaque oranges and pinks". There are madders
  and a red lake too. His paint box also held cadmium red, Mars red and orange, Indian yellow, "pale lemon chrome",
  cadmium yellows, viridian, cerulean and ultramarines.
- **His palettes.** On the palettes Rayner examined, "the paint was arranged fairly consistently: white, yellow, red,
  brown, green/blue, and on one occasion, black" (Harvard).

`palettes` gives one list per period. `brown earth` and `red earth` stand for the iron-oxide browns and reds the Met
found; the exact kinds aren't identified. `bone black` is set darker than monet.json's ivory black (`#161515`), for
two reasons: his blacks are the deepest note in the picture, and the engine can't mix darker than its darkest
pigment. *Egyptian Woman*'s hood measures `#15171d` in the Met's photograph. For dark greens and blues use the
masstones, `viridian (masstone)` and `French ultramarine (masstone)`: the plain swatches are lighter than a
full-strength oil drawdown (`pigments_note`). Where a black must go below bone black's L* 7, use
`lamp black (masstone)` (L* 2.8), an assumed carbon black for the very deepest note.

Mix plenty. "You do not want dabs of colour," he said, "you want plenty of paint to paint with" (Heyneman). Haley's
note says the same: "Do not starve your palette." He painted with no medium beyond the first rub-in: "The thicker you
paint, the more your colour flows". Mix a passage's middle tone first and its lights and darks from it. Write each
colour as two or three pigments, usually with white, named for what it paints. A little black goes a long way in
Kubelka-Munk mixing.

These mixtures, resolved by the engine (`brushworks expand`), come close to the reference. Treat them as
starting points: render and look.

| colour | mixture | resolves to | reference |
|---|---|---|---|
| background rub | brown earth 2, red earth 1 | `#4a2b1b` | `#4a2717` |
| forehead light | lead white 7, yellow ochre 1.5, red earth 0.25, bone black 0.03 | `#bc9e70` | `#c0996a` |
| flesh middle | yellow ochre 3, lead white 1, vermilion 0.5, brown earth 0.3 | `#9e663c` | `#a56e41` |
| lips | red earth 2, vermilion 1, brown earth 0.5 | `#773823` | `#7a3b1e` |
| hood | bone black 4, French ultramarine 1 | `#181818` | `#15171d` |
| high light | lead white 4, yellow ochre 1, vermilion 0.15 | `#e6b074` | lighter than its surround |

## Brushes and marks

"You want good thick brushes that will hold the paint and that will resist in a sense the stroke on the canvas"
(Heyneman). "Use yourself to a large brush" (Haley). Carolus-Duran's pupils laid "the main planes of the face ...
directly on the unprepared canvas with a broad brush" (Stevenson). The sources opened here don't report the shapes of
his brushes. The strokes on *Egyptian Woman* end square, so they read as flats, and most of the profile's brushes are
flats. The filbert for plein-air dabs is the engine's nearest short touch; it is not a documented brush.

Marks measured on *Egyptian Woman* (53.3 cm wide; the Met's image is 3120 px):

- background sweeps: 1.5-3 cm wide and 8-13 cm long, curving round the head;
- drapery and face planes: 0.6-2 cm;
- the nose's high light, the lip line, the nostril: 3-6 mm;
- eyelid lines and catchlights: 1-3 mm.

`marks` gives these sizes as a share of the canvas width; multiply by your canvas width.

| brush | for | the paint |
|---|---|---|
| rub-in | background, hair and dress tones, the head's shadow outline | thin, low load, some pickup and wet; long sweeps |
| middle tone | one tone over the whole flesh space, painted into the background | opaque, medium load, fairly wet |
| plane | each plane of the head as one stroke | loaded, opaque |
| contour | one pull down a whole contour (cheek, jaw) | loaded, wet, takes some of the paint under it |
| fuse | the edge where two close values meet | loaded, very wet, strong pickup: one tone painted into the next |
| accent | the few darks of the features | small round, loaded, a little wet |
| high light | the last lights | short, thick, nearly dry |
| scumble | a veil over dried colour (Madame X's background) | semi-opaque (opacity 0.55), dry pass only |
| dab | plein-air touches in the minutes the light lasts | loaded short filbert, wet |
| impasto touch | flowers and lanterns built up over dried paint | heavy load |

How to use them:

- **Planes and edges.** Stevenson describes Carolus-Duran's exercise: planes of even tone, "three or four in the
  forehead, as many in the nose", that "stood side by side like pieces of a mosaic, without fusion of their adjacent
  edges". He calls the system one that "served merely as the gymnastic of art". Sargent's own heads go one step
  further. State each plane as one stroke of one value (the mosaic). Then, where two values are close, lay the
  neighbouring tone into the wet edge with `fuse`. Keep the edge only where the form turns sharply or the picture
  needs it: "Draw the things seen with the keenest point and let the things unseen fuse themselves into the adjoining
  tones" (Haley).
- **`carry`.** Give a stroke `carry` when it should take its neighbour along: "He showed me how the light flowed over
  the surface of the cheek into the background itself" (Heyneman).
- **`nib`.** Use a `nib` for a flat turned on its chisel edge, such as a high light along a ridge.
- **Curves.** Curve a contour stroke by its path; `bend` stays 0 in this profile.
- **Little `tooth`.** A dry brush breaks on the canvas's irregular grain into ragged flecks. At this profile's light
  weave (0.03) the grain stands lower, so a little tooth already skips much of bare canvas: calibrate on a test strip.
  None of his work examined here needs a dry drag, so no brush carries `tooth`. His scrubbed edges, where the rub-in
  breaks into bare canvas, come from ending `rub-in` strokes in the canvas: the engine leaves their ends ragged.
- **Fills at any opacity.** A `fill` sweep has three points, so two pieces; they cover each pixel once, so a
  semi-opaque fill shows no seam where they overlap. A path that crosses itself lays one coat where it crosses:
  two coats take two strokes.

## Sessions

**The head in one process (1886-1907).** Haley's notes from the Royal Academy Schools (1897-1900) give the order:

1. charcoal for the masses;
2. "Then lay in the back ground" about half an inch over the border of the adjoining tones;
3. the mass of hair;
4. "a middle flesh tone, light on the left side and dark on the shadow side", painted "flesh into background and
   background into flesh ... the whole resembling a wig maker's block";
5. the most marked accents of the features;
6. the subtler retiring planes, then the mouth and eyes;
7. "till finally with deliberate touch the high lights are laid in".

Haley adds that "this occupies the first sitting". Heyneman saw the same order. She notes that he laid in the head
"slightly larger than he intended to leave it, so that he could model the edges with and into the background", and
that "He painted a head always in one process, but that could be carried over several sittings." A pupil's note in
Downes describes the next sitting: "after this painting was dry, it was oiled out and the ground was gone over again
much in the same way, the values of the underpainting being retained by thin rework over it." The `1886-1907` passes
follow this, with an optional `second sitting` (`"dry": true`).

**Madame X (1877-1886).** The Paris portrait was worked over many sittings and changed after the Salon. A new
background went on over an intermediate varnish ("a varnish layer between the rosy-tone layer and the surface"): "a
loosely brushed mixture of yellow ochre, white, and black". "Where the semiopaque yellow ochre scumble was more thinly
applied, the optical mixing of the yellow ochre and rose tone beneath created a cool mauve hue." The `repainting`
pass is a dry pass of `scumble` over a stronger colour.

**Broadway (1885-1889).** At Broadway the light lasted minutes. "For just twenty-five minutes, while the effect
lasted, Sargent would paint away like mad ... In the morning when after breakfast we went into the studio we always
found the canvas scraped down to the quick" (Blashfield, quoted by Tate). Gosse saw him "planting at the same time
rapid dabs of paint on the picture". The paint was "often much thinned (with turpentine)" at first, and "the surface
is full of thicker-textured paint applied wet-in-wet". Later work went over dried paint: a lily "adhered poorly to the
already dried green paint below". The carnations are "a deep red fluorescent madder mixed with Megilp medium ...
applied thickly on top of an opaque pink".

**Starting again.** "With every portrait there would be several false starts and much rubbing out" (Downes). When a
head went wrong, "he ruthlessly scraped and repainted the head from the beginning" (Heyneman); he told her he had
painted Mrs. Hammersley's head sixteen times. A program cannot scrape. The equivalent is the method's "keep the better
version": go back to the parent program, or rewrite the passes from the rub-in. Never patch a wrong head with
accents.

## Judging it

No account says how far he stepped back. Charteris has him "stepping backwards after almost every stroke of the brush
on the canvas", and Haley: "stand back—get well away—and you will realize the great danger there is of overstating a
tone". The profile assumes about 2.5 m from a head study the size of the reference: a view about 12 degrees wide.
Judge there (`--view-deg 12`), then look close (about 25 degrees), where each plane must still read as one stroke.

Judge value first: his whole method is values. Squint at the thumbnail. Before the features exist, does the head read
as a block with a light side and a shadow side, joined to its background? If not, no accent will save it ("a head
would be an amazing likeness long before he had so much as indicated the features themselves", Heyneman).

Then colour, then handling. His handling is big flat planes and long sweeps, so a fine texture is the wrong answer.
If the handling score falls, check the direction and size of the marks; don't add small strokes. Count the accents:
each must be one of "the nails upon which the whole structure depended for solidity" (Heyneman), or it goes.

## What to leave undone

*Egyptian Woman* leaves the canvas bare at the lower left and along the edges, the drapery as a few rubbed sweeps and
the background thin. A study stops where its interest stops. Inside the head the rule is the reverse: "Never leave
"empty spaces," every stroke of pencil or brush should have significance and not merely fill in" (his advice to
Heyneman).

Leave out:

- outlines, and features drawn as lines;
- edges softened by dragging a brush across them;
- detail in a dark hood or dress that the eye can't read at the viewing distance;
- "slapping about of purposeless paint" (Heyneman).

## Where the engine falls short

- **Scraping, rubbing out and fogging.** The engine only adds paint. The profile uses reverting and repainting instead
  (see Sessions).
- **Transparent glazes.** The engine has none over dry paint: not the madder over pink in the carnations, nor the
  transparent red lake in Madame X's flesh. Kubelka-Munk mixing gets the colour, and the semi-opaque `scumble` in a dry
  pass is the nearest thing to a veil. Its optical mixing is weaker than his.
- **Thick paint that stays transparent.** Heyneman saw that "although the shadow was painted as heavily as the light,
  it retained its transparency", and he scorned getting it "by a thin stain showing the canvas through". The engine's
  thick paint is opaque, so shadows get their depth from colour only. Use full-load opaque strokes, not low-opacity
  thin ones.
- **Wet pickup.** When a stroke drags its neighbour along, the colour comes from `carry`, chosen by you, not taken up
  from the wet paint. `wet` and `pickup` approximate the mixing at the join.
- **Mediums and varnish.** There is no Megilp, no gloss difference and no varnish layer between sessions: one
  `canvas.varnish` covers the picture. He "didn't like a glossy varnish" (Tate), so the profile uses a low 1.1.
- **Dry-brush on bare canvas.** The profile uses ragged stroke ends rather than `tooth` for his scrubbed edges.
- **Relief.** `body` is one value for the whole canvas. Thin background against a thick head comes from each brush's
  `load`. Keep `body` low (0.3 for the portraits): at 0.6 broad flats print regular corduroy ridges through even flesh
  (Egyptian Woman, session 2).
- **The charcoal placing.** It isn't painted; the rub-in's shadow outline does its job.

## Sources

Listed in `sargent.json` (`sources`), each with its URL; exact quotations above are from those documents. The Met's
2020 essay was read through the Internet Archive's copy. The 2005 Met study was read from the Met's PDF (a scan). The
reference's data come from the Met's collection API, because the object page refused automated reading. Colours
called "measured" are means of patches of the Met's photograph of *Egyptian Woman*, and the stroke sizes were measured
on the same image.
