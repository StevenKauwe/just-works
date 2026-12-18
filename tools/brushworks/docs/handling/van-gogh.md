# Handling profile: Vincent van Gogh

This is the lesson that goes with [`van-gogh.json`](van-gogh.json). It says what the data means and why, with the
evidence for it. The method (how to plan, paint, compare and revise) is in [paintings as code](../paintings-as-code.md)
and is the same for every painter; nothing here changes the engine, the program format or the metric. Letters are quoted
from the English translation of the edition at vangoghletters.org, by letter number.

## What to look for first

Van Gogh drew with the loaded brush. Three habits carry most of that:

1. **The strokes follow the forms.** "What a funny thing the touch is, the brushstroke. Out of doors, exposed to the
   wind, the sun, people's curiosity, one works as one can, one fills one's canvas regardless. Yet then one catches the
   true and the essential – that's the most difficult thing. But when one returns to this study again after a time, and
   orders one's brushstrokes in the direction of the objects – certainly it's more harmonious and agreeable to see"
   (letter 801, September 1889). In the reference, *Wheat Field with Cypresses*, each area has its own stroke: crescents
   and arcs in the sky, flames up the cypresses, diagonals through the wheat, waves along the hills, curls in the olive
   bushes and the grass. The Met's study of *Mountains at Saint-Rémy*, painted in July 1889 on a canvas of about the
   same size, finds "stylized swirling forms, thin and thick strokes, and systematic parallel lines adjacent to long
   undulating veins", and "crescent markings that define the bright blue sky" (Pozzi et al. 2021).
2. **The paint stands up.** "The present studies actually consist of a single flow of impasto" (letter 689, Arles,
   1888). Of the cypress picture he painted beside the reference: "This one, which is impasted like the Monticellis"
   (letter 784; the edition identifies it as *Cypresses*, F 620). In September 1889 he wrote of "other studies of mine
   that were painted very quickly and with a thick impasto" (letter 800). The strokes are left as they are, ridges and
   all, and the ground shows between them: "I hit the canvas with irregular strokes which I leave as they are, impastos,
   uncovered spots of canvas" (letter 596); in *Mountains at Saint-Rémy*, "intermittent skips reveal the ground layer,
   particularly in the sky and foreground" (Pozzi et al.).
3. **Colour is pure and set against its complement; there is no black.** He chose his colours knowing it: "all the
   colours that Impressionism has made fashionable are unstable, all the more reason boldly to use them too raw" (letter
   595). Pozzi et al. speak of "Van Gogh's signature use of complementary colors, such as pink next to green and yellow
   adjacent to purple". The darks are Prussian blue: in the Bedroom pictures, "It seems that dark Prussian blue was used
   in the 'black' mirror frame" (Hendriks et al.); in *Mountains at Saint-Rémy* the dark contours are "most likely
   Prussian blue", some with eosin red, "intended to be purple" (Pozzi et al.).

No source gives a viewing distance for his pictures. The profile takes `view_deg` 20: about 2.6 m from a no. 30 canvas
such as the reference (93.4 cm wide), a gallery distance at which a 5 mm stroke still subtends about 6 arcminutes and
reads as a stroke, while neighbouring hues start to mix, as he counted on: "from a distance it softens the tones by
breaking them up" (letter 827). Judge there (`--view-deg 20`), then look close up, where every stroke must stand up as a
stroke. That is a closer view than Monet's 15 degrees, because the marks are the subject.

## Grounds

Ready-primed canvas, mostly the "'ordinary' quality that Van Gogh normally ordered in rolls of 10 or occasionally 5 m
from the Paris firm Tasset et L'Hôte", which he cut and stretched himself (Hendriks et al., on the Bedroom series). The
grounds are white, lead white and chalk, and vary from roll to roll: of the three Bedroom pictures, "each canvas support
was prepared with a different commercial ground". At Arles, one layer of lead white and calcium carbonate, probably with
a little zinc white (the Amsterdam Bedroom); from Saint-Rémy on, also "the particular type of two-layered ground with
lithopone" (Hendriks et al.). *Mountains at Saint-Rémy* (July 1889) is on "a coarse plain weave linen, with a thin and
warm-toned lead white-based oil ground", which shows in the skips "rendered rosy beige by the adjacent blue and green
tonalities". In Paris he also painted on carton whose lead-white ground "appears to have been applied with a roller,
which introduced a grainy texture" (Pozzi et al., *Roadway with Underpass*). The thread counts in these studies average
about 10 to 18 threads to the cm, so the profile raises `weave` a little above Monet's, to 0.04: it shows in the gaps
and under thin paint.

The ground is not a toned middle value to work up from: it is white or warm white, mostly covered, and left open in
skips between strokes and at a few unfinished corners. In the Met's image of the reference it shows at the edges of the
field, in the sky above the hills and in the lower right. Set `canvas.ground` from `grounds` for the period. `varnish`
1.1 is a rendering choice, not a historical claim: judge it against the reference.

## Palette and mixing

His orders name the tubes. From Arles, April 1888: silver white and zinc white, Veronese green, lemon chrome yellow,
chrome yellow no. 2 and no. 3, vermilion, geranium lake, ordinary lake, carmine, Prussian blue (letter 593); in
September 1888 cobalt, ultramarine, emerald green, orange lead and yellow ochre as well (letter 674). He knew what he
was choosing: "the 3 chromes (the orange, the yellow, the lemon), the Prussian blue, the emerald, the madder lakes, the
Veronese green, the orange lead, all of that is hardly found in the Dutch palette" (letter 595). Around the reference:
zinc white, emerald, cobalt, ultramarine, vermilion, Veronese green, chrome I and II and geranium lake (letter 758,
April 1889); emerald green, cobalt, ultramarine, orange lead and zinc white (letter 776, May 1889); zinc white, emerald
green, cobalt, carmine, vermilion and crimson lake (letter 800, September 1889). Analysis agrees. The Bedroom pictures
have emerald green and viridian, red lead, vermilion, two chrome yellows "including a lemon-yellow variety", zinc white,
cobalt blue, Prussian blue, ultramarine, and cochineal and geranium lakes (Hendriks et al.); *Mountains at Saint-Rémy*
has lead white, zinc white, iron-containing earths, eosin red lake, chrome yellow, viridian, emerald green, cobalt blue
and likely Prussian blue (Pozzi et al.). His order names ("Veronese green", "emerald") are trade names; the profile uses
the analysts' names, emerald green and viridian.

The mixtures are simple and partly made on the canvas. "For the 'very pale lemon green' or 'very bright lemon green'
pillows and sheet, Van Gogh added zinc white to lighten the chrome yellow, and a little emerald green or cobalt blue to
provide a greenish tint" (Hendriks et al.). In *Mountains at Saint-Rémy* "Van Gogh applied abundant, pure colors that
were mixed together on the canvas", and the sky is "cobalt blue, emerald green, and zinc white" (Pozzi et al.). A broken
tone is a third pigment in small measure, not complements greyed together: "a colour that appears as matt, dirty white
on the palette, which one obtains by mixing white, green and a little carmine" (letter 827). So, in a program: put the
period's pigments from `pigments` in the palette and write each colour as one or two of them with white (`{"mix":
[["cobalt blue", 1], ["zinc white", 3]]}`), named for what it paints ('cypress dark', 'cloud cream'). The engine mixes
the parts as pigment (Kubelka-Munk), so chrome yellow and Prussian blue make a green. Do the rest on the canvas: `wet`
mixes a stroke into the paint below while it is open, `alt` streaks a second, unmixed colour through the stroke.
The photographed blues and greys sit lower in chroma than one pigment with white gives: break a blue with a little
carmine or red earth, as letter 827 breaks a white (the first painter found the sky needed it).

His red lakes have faded. In the Bedroom pictures the walls he called 'violet' or 'lilac' "are now light blue in all
three Bedroom paintings", a "suspected shift from violet to blue"; in the first Bedroom's red floor geranium lake was
found, and "The observed colour change is attributed to fading of the highly fugitive geranium lake in particular"
(Hendriks et al.); in *Mountains at Saint-Rémy* eosin red faded and "caused a shift of bright pinks to pale pink and
white, of purple and violets to blue, and of mauve to gray" (Pozzi et al.). The measure compares with the reference as
it is photographed now, so paint the colours it shows; don't restore pinks and violets that are gone, and don't push a
faded blue towards violet.

## Brushes and marks

He asked for "a few ordinary brushes as soon as possible, of more or less these sizes" and drew three, one broad and two
narrow (letter 777, about 31 May to 6 June 1889, a few weeks before the reference was begun); in September, six fitch
brushes of black hair, a fitch being, in the edition's note, "a thin, fine brush" (letter 800). The marks on the
reference, measured on the Met's image (about 41 px to the cm): contour lines and dark dashes 2-4 mm wide, wheat and
cypress strokes 4-9 mm, poppy and cornflower dabs 5-10 mm, sky and foreground sweeps 7-12 mm. Dashes run three to five
times their width; sweeps five to ten times, up to a tenth of the canvas width. `marks` gives these widths as a share of
the canvas width; multiply by your canvas width. The `brushes` are named bundles for the program's `brushes`:

| brush | for | the paint |
|---|---|---|
| line | the drawing: blue at Saint-Rémy, red lake in Paris | a thin round, dilute paint |
| thin lay-in | the underpainting; the winter washes | thin, wet, a little pickup |
| white-lead base | a foreground to be built up, before colour (letter 783) | a flat's thick slab, unmixed |
| impasto sweep | sky arcs and crescents, hill waves | a loaded filbert worked into wet paint, dragging it, streaked |
| impasto dash | wheat, straight parallel strokes | a loaded flat, a little wet |
| flame | the cypress | a loaded filbert touch bowed upward |
| curl | olive bushes, grass | a loaded filbert touch, strongly bowed |
| contour | dark borders on ridges and edges, dashes in the grass | a round, Prussian blue |
| impasto dot | poppies, cornflowers, flower heads | the heaviest load, a small round |
| hatching | winter 1889-90, studio repetitions | a narrow flat, little load |

Lay fields (the wheat, a stretch of grass, the cypress's body) with `fill` or `scatter` along a `flow` whose anchors
point the way the form runs; the flow is the drawing. Give the long strokes (a crescent in the sky, the wave along a
hill, a spiral in the foreground) explicit paths: a few placed strokes carry this picture. `bend` bows each piece of a
sweep, so it is for two-point touches (the flame, the curl); a longer curve gets its shape from its path, with `bend` 0.
`carry` turns a stroke's colour along its length, as the sky arcs turn from blue to cream. The impasto sweep, dash,
flame and curl carry a second colour on some bristles (`alt_share`): give the stroke or the generator an `alt` (white in
a blue, a light green in a dark one), and the stroke is streaked as his are.

The loads are starting points for the engine, not measurements: calibrate them on the reference's lit ridges. Leave
`tooth` at 0. His skips are gaps between loaded strokes, not a dry brush catching the weave; make them with spacing and
`density` below 1, and let the ground show.

## Sessions

At Arles a study was often one sitting: "all the essential work was done in a single long session", then "I have to
retouch everything to adjust the workmanship a little, to harmonize the brushstrokes" (letter 635). He drew first and
filled after: "While always working directly on the spot, I try to capture the essence in the drawing — then I fill the
spaces demarcated by the outlines (expressed or not) but felt in every case, likewise with simplified tints" (letter
596); the first Bedroom is "In flat tints, but coarsely brushed in full impasto" (letter 706).

The summer of 1889 is the reference's. He wrote on 25 June of "12 no. 30 canvases on the stocks", the reference among
them (letter 783 and its note 2), and of two cypress studies: "I've worked their foregrounds with thick impastos of
white lead which gives firmness to the ground. I believe that Monticellis were very often prepared in this way. One then
places other colours on top." *Mountains at Saint-Rémy*, painted in July, shows the order of work: "an underdrawing in
dilute blue paint, applied with a brush"; "This rough sketch was subsequently filled in with thicker and more deliberate
strokes"; "Working over a thin underpainting"; "The underlying colors suggest a later reworking of the composition after
the paint had partially dried"; "The sky was painted before inscribing the outlines of the mountains. Wide borders of
dark blue demarcate the mountain ridges"; and "dots of impasto, applied over dry paint, form a charming cluster of
sunflowers, hollyhocks, and gladioli" (Pozzi et al.). The reference is the study from nature; the National Gallery's
version is its studio repetition: "there will be almost the same ones twice, the study and the final painting" (letter
800, whose note gives the order: F 717, the reference, then F 615).

That winter the handling changed: "You'll see that there are no more impastos in the large studies. I prepare the thing
with sorts of washes with spirits, and then proceed with touches or hatchings of colour with spaces between them. This
imparts atmosphere and uses less paint" (letter 824); "I think it likely that I'll do hardly any more things in impasto"
(letter 829). The Bedroom copies of September 1889 show the repetitions' "more structured, hatched application of
narrower brushstrokes", "as opposed to the improvised character of a live study" (Hendriks et al.). "In both the Paris
and Chicago versions of the Bedroom, hatched shading was added as a last touch to the floor" (Hendriks et al.).

In a program, a pass with `"dry": true` starts a new session: the paint below has set and new strokes lie over it.
`passes` gives a pass order for each period, each pass with one job. For the reference, use "Saint-Rémy summer 1889":
ground, blue drawing, thin underpainting, the body of directional strokes wet into wet, a reworking on set paint, then
the contours and the dots. For the still life *Roses* (May 1890), use "Saint-Rémy spring 1890" (next section).

## Saint-Rémy spring 1890: still life

In his last days at the asylum he painted flowers. "I'm working here with calm, unremitting ardour to give a last
stroke of the brush. I'm working on a canvas of roses on bright green background and two canvases of large bouquets of
violet Irises" (letter 870, 11 May 1890; the edition's note identifies these roses as F 681). Two days later: "I've also
just finished a canvas of pink roses against yellow-green background in a green vase", and "as regards work, my mind
feels absolutely serene and the brushstrokes come to me and follow each other very logically" (letter 872, 13 May; the
edition's note identifies the roses as F 682 / JH 1979, which the profile takes to be the Met's vertical *Roses*, the
reference: the Met's own page could not be read from this session). To his sister, from Auvers: "in the last few days
at St-Rémy I worked like a man in a frenzy, especially on bouquets of flowers. Roses and violet Irises" (letter 879).
The four still lifes were "painted as a series in May 1890, shortly before the artist's departure from the asylum of
Saint Paul de Mausole in Saint-Rémy, Provence" (Centeno et al. 2017). The paint was thick and left wet: "These canvases
will take a good month to dry, but the man who works here will take care of sending them after my departure" (letter
870). The profile sets `body` 0.9 for the period: the blooms stand up in the Met's image, the wall and the table less.

**Colours.** His last order from Saint-Rémy, on 29 April 1890, was for large tubes of zinc white, cobalt, Veronese
green, ordinary lake, emerald green, chrome 1 and 2, orange lead and ultramarine, "Then (but from Tasset's) 2 geranium
lake, medium-sized tubes" (letter 863); on 11 May he thanked Theo for "canvases and colours from Tasset & Lhote"
(letter 870). The Met's analysis of *Roses* (Centeno et al. 2017) finds "the white ground preparation containing lead
white and CaCO3" (the profile's "white" ground); blooms of eosin red, which he bought as geranium lake, with zinc
white ("The white pigment for the other flowers is likely zinc white"; lead white mapped in one flower and part of
another in the detail they imaged); a brazilwood lake in the table and the stems: "Van Gogh used brazilwood,
and that no cochineal or any other organic colorant is present"; and a "Prussian blue paint layer on top of the stratigraphy" where "the pink paint is
protected by the blue horizon line". The profile has no brazilwood swatch: `carmine`, another red lake, stands in for
it. The yellow-green wall and the green vase were not analysed; emerald green or viridian with chrome yellow and zinc
white is the profile's choice, keyed to the photograph (`palette_notes`).

**Faded colour.** The roses were pink. "Fading of the red lakes has resulted in pink paints that now look white and in
purple paints that now look blue"; "Burnstock et al. have reported that the most severe fading tends to occurs where
the lakes are mixed with lead white or zinc white [11], as observed in the blooms." The table's top layer "must have
been colored by a brazilwood lake similar to the one in the darker pink layer beneath and that this colorant has now
faded", while in "the dark red paint used for some of the stems ... the lake—used without the admixture of white—does
not appear to have faded to the extent observed in the flowers" (Centeno et al.). As everywhere in this profile, paint
what the photograph shows: blooms of cream and white with a trace of pink only where pink survives (the upper left
roses), a pale grey-white table, and the dark red of stems and buds in `carmine`. Don't restore the pink.

**The parts**, as the Met's image shows them (about 1200 px wide; measured with `impression sample`):
- **The background** is flat: one yellow-green value (about L* 61, a* -19, b* +22) in short strokes that cross in
  shifting directions, running up to the bouquet's edge rather than under it. Keep it one value and vary only its hue
  and the direction of its strokes.
- **The vase** is a mid green (about L* 50) in strokes that follow its swell, lighter at the shoulder, with a dark
  blue outline.
- **The table** is pale and nearly neutral (about L* 68), in level strokes, with the blue horizon line laid over it,
  and a few fallen petals and leaf-tips on it, each a few loose curls.
- **The blooms** are the lightest mass and the thickest paint: their light cluster is about L* 71, but the bouquet as a
  whole measures L* 53-64 per cell, so key the roses' body to that and keep L* 71 for the lit curls. Each rose is a cluster of short, thick,
  curling strokes round its centre, cream and white streaked with faded pink, a little yellow and a pale blue-green;
  blue lines curl through some of them. The bouquet reads by value and relief against the wall, not by a big contrast:
  the darks are the leaves and the lines. Inside the bouquet those darks are near-neutral blue-black lines and grey
  shadows (about L* 21 and 44, a* -3 to -8), not saturated green leaves.
- **The leaves** are flat, pointed shapes in two or three greens, the darkest near L* 36, a few strokes each, laid
  between and over the edges of the blooms.
- **The dark contours** run along the table's edge, round the vase, along the leaves and stems, and in broken lines in
  and round the blooms.

`passes` gives the order: ground, background, table, vase, the blooms, the leaves, the contours (the table goes before
the vase, or its strokes paint over the vase's foot; the Roses painter found this). The horizon line over
the table's pink is the one order the analysis fixes; the rest is the profile's reading of the picture. He finished
within days a canvas that needed a month to dry, so every pass after the ground is laid into open paint: none of them
is `"dry": true`. Lay the blooms with `curl` touches and explicit curling paths (a rose's spiral is a path, with `bend`
0), streaked with `alt`; the leaves as a few `impasto dash` strokes or explicit strokes each; the contours last with
the `contour` brush at its low `wet`, so a line keeps its edge in the wet paint.

## Judging it

Judge at `--view-deg 20` on the three components, never the total. Value: do the masses hold when you squint (the dark
cypresses against the pale sky, the light field under the dark bushes)? Colour: does it mix, from 2.6 m, into his
colour, and is each area's colour broken into as many hues as his? Handling: does each area run the way his strokes run,
at his size of mark? A smooth or posterised copy of a Van Gogh can match colour and value and still be no Van Gogh; the
handling score and your eyes are what catch it. Then look close up: the strokes should stand up, streaked, with ground
between them in places, and every direction should belong to the form it describes.

## What to leave undone

Uncovered spots of canvas, and "corners here and there left inevitably unfinished" (letter 596). No smoothing of a
stroke once laid, no blending between strokes, no stippling ("I'm making a great effort to find a way of using the brush
without stippling or anything else, nothing but a varied brushstroke", letter 668). No black. No outline where he put
none: the dark contours run along the hill ridges, the cypress edges and a few places in the grass, not round every
form. No detail below the stroke: a poppy is one dab. No colour the reference has lost.

## Where the engine falls short

- **Relief.** His impasto stands in crests pushed up at the edges and ends of a stroke, ploughed by the bristles; the
  Met's detail photographs of the reference show it. The engine has one way to make paint stand up, `load`, lit by the
  canvas's `body`. The profile sets heavy loads and `body` 1; whether the ridges read like his is for a close look
  against those photographs, because the measure sees only their light, not their height.
- **Curved strokes.** `scatter` lays two-point touches, each bowed by one `bend`; `fill` lays straight sweeps along an
  angle or a `flow`, with at most a `wobble` in the middle. His spirals, S-curves and long crescents are neither. The
  profile lays the fields along a `flow` and gives the long curves explicit paths, which costs placed strokes where he
  spent one gesture.
- **Paint mixed in the stroke.** A loaded brush of his drags two or three colours through each other. The cross-sections
  of the 1890 still lifes show the layers it leaves. In *Roses*, "The pink in the blooms were achieved mainly by
  applying eosin red and zinc white paints wet on wet and also by mixing these two paints", and a sample from a rose
  has "eosin red and zinc white-containing paints, applied wet on wet"; the red lies over what was there before: "Two
  of the red paint endmembers are on a white paint layer and one ... is on a green paint layer of the bud". In the
  Met's *Irises*, "the blue and red lake-containing paints were applied wet on wet", and its background shows "the wet
  on wet application of eosin red and lead white paints" (Centeno et al. 2017). In the Met's image of *Roses* one bloom
  stroke often carries cream, a faded pink and a pale blue-green side by side along its length, unblended. The
  engine's nearest means: `alt` with `alt_share` (a second, unmixed colour on some bristles: about 0.22 for faint
  streaks, about 0.5 for two colours side by side; either way the bands are ruler-straight and the same from end to
  end), `wet` (mixing as pigment into the open paint below, his "wet on wet": it mixes in place and drags nothing
  along; measured on Roses), `pickup` (only matters together with `carry`) and `carry` (the colour turning along the
  stroke, across its whole width). What reaches his streaks on Roses is a composite: the body stroke, then one to
  three narrow streak strokes laid into it at `wet` 0.25, each 0.3-0.5 of the body's width, tapering, wandering and
  stopping at 45-80% of its length. **Lay every streak at the body's own `load`, and give it the body's `clip`** (an unclipped streak's hairs cross the outline the body keeps; Roses, session 3). Measured on Roses (session 2,
  relief renders with every colour set to one grey): a streak at the body's load rides inside the body's crest (relief
  no stronger than the body alone), and its colour still shows; a streak thinner than the body cuts its own groove with
  lit lips (the thinner, the stronger: load 0.05 adds half again as much relief). The colour shows at any load, down
  to 0.05: load sets thickness, not how much colour shows. Streak `wet` matters little (0.25-0.8). This composite is the
  method for his loaded stroke; it costs two to four sweeps per gesture. What his relief has beyond it (dense bristle
  striations and sharp edge ridges along the stroke, where the engine lays broad smooth crests) is the fine surface the
  engine does not give at all.
- **Half-dry paint.** He reworked "after the paint had partially dried". The engine knows paint as open or set; the
  profile treats the reworking as set (`"dry": true`).
- **The darkest darks.** Mix greens and blues for the darks from the masstones, `viridian (masstone)` and
  `French ultramarine (masstone)`: the plain swatches are lighter than a full-strength oil drawdown. With them,
  viridian 3 + Prussian blue 1 + chrome yellow 0.3 mixes to about L* 26 with his green hue (a* -14), and Prussian
  blue + viridian to about L* 22. Thick paint renders 2-3 L* above its mixture because its relief catches light. The
  photographed cypress's darkest tenth (L* 12) is below any oil masstone and comes from the photograph's relief
  shadows and varnish: key the darks as low as the paint goes and keep the values above them in step (ledger
  paintings-C9, resolved as data; the remainder is the photograph).
- **Deep golds and dark yellows.** Use `yellow ochre deep (masstone)` where the wheat goes dark and stays yellow. It
  is a modern full-strength ochre drawdown standing in for the natural yellow ochre his palette documents, not his
  tube. With chrome yellow and a little `viridian (masstone)` it holds b* +36 at about L* 50, where the light-end
  ochre with Prussian blue falls to b* +32.
  His deepest orange in the wheat (about L* 42 at b* +40) stays out of reach: at his hue the palette's darkest is
  about L* 45 at b* +26. Documented paints don't explain the rest; the photograph's aged varnish and lighting are the
  likely causes, unverified without measured physical mixtures (ledger van-gogh-C2, closed as data).
- **The weave.** Above about 0.02 the canvas lights as a regular diagonal hatch (ledger paintings-C8, being fixed).
- **Faded colour.** The engine paints a colour as it is mixed; the reference shows his lakes faded. The profile paints
  the faded state, because that is what is measured.

## Sources

Listed in `van-gogh.json` (`sources`), each with its URL. Exact quotations above are from those documents: the letters
in the edition's English translation; Hendriks, Jansen, Salvant et al., "A comparative study of Vincent van Gogh's
Bedroom series"; Pozzi, Basso, Centeno et al., "Altered identity: fleeting colors and obscured surfaces in Van Gogh's
Landscapes in Paris, Arles, and Saint-Rémy" (Heritage Science, 2021); Centeno, Hale, Carò et al., "Van Gogh's Irises
and Roses: the contribution of chemical analyses and imaging to the assessment of color changes in the red lake
pigments" (Heritage Science, 2017). Mark sizes were measured on the Met's image of the
reference.
