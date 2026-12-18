# Principles

The critical techniques, one or two lines each: the rule, the Brushwork values that realise it, and its evidence.
Each line is marked **(measured: …)** when it is our own finding on this engine, or **(source: …)** when it comes
from literature that was read for it. "Profile" lines quote a handling profile's own sources and were not rechecked
here. The method (tools, the loop, the report) is in [paintings-as-code.md](paintings-as-code.md); what the engine
cannot do yet, with workarounds, is in [limits.md](limits.md).

`brushworks lint <program.json> [--focus <region> | --focus x0,y0,x1,y1] [--json]` lays a program as `render`
does and warns where it breaks a rule below. Its warnings are advice: each names a fix and what that fix risks, and
on The Milkmaid it found the right places while its fixes were not a recipe. Look at 1:1 before and after.

## Value plan

- **Values first, then colour, then handling.** A painting whose values are wrong is not rescued by brushwork:
  revise in that order. (measured: [loop](paintings-as-code.md#2--the-loop))
- **Light and shadow over the whole picture before any colour.** A dead-colouring pass in light and dark tones,
  then body colour. (profile: [Vermeer](handling/vermeer.md), Rijksmuseum 2022 scans of *The Milkmaid*)
- **Middle values first, highest lights and darkest darks last.** (profile: [Sargent](handling/sargent.md),
  quoting Charteris)
- **Steer a passage by its spread and clusters, not its mean.** A mixture at the mean is the middle colour he never
  painted: lay his light and dark as touching patches. `impression sample --clusters 4` (7 before choosing families).
  (measured: ledger stacks-A1, paintings-A3, stacks-A4)
- **Plan spread as value bands, carry hue within a band.** Each hue in its own ~20 px patches within 1.5 L* of the
  band; hue pushed apart touch by touch greys at the viewing distance. (measured: ledger stacks-A3, stacks-A5)

## Thickness plan

- **Thick in the lights, thin in the shadows.** In Vermeer's *Girl with a Pearl Earring* the lit flesh is "almost 100
  µm" of paint, the shadow "20–25 µm: almost four times thicker", and the upper layers "were smoothly blended".
  (source: van Loon et al., Heritage Science 7, 102, 2019)
- **Thick paint at the focus, thin darks and background, placed on purpose to draw the eye.** (owner's observation;
  the literature for it was not read here)
- **The lever is `load`** (thickness only, never colour): lights and focus 2.5–4, half-tones about 1, darks and
  background 0.3–0.5. Ridged thickness scales as load × clamp(width / 40, 0.3, 1.5), so divide those loads by the
  width factor. Level paint (`ridges` 0) stands 0.56 × load at any width. A difference reads at 1:1 at about 3x with
  `canvas.body` 0.6 or more. In open paint a later stroke replaces the thickness under it. On paint that has set (a dry
  pass) it never goes below it, so a glaze or thin stroke over dried impasto leaves it standing.
  (measured: thickness probe, journal 20261211T1508Z-principles, ledger paintings-C13, journal
  20261211T1742Z-c13-smooth-impasto)
- **Smooth, fused lights.** For Vermeer's forehead and collar, use `ridges` 0 to lay thick paint level. Keep the
  bristle ridges and bright lips where the master's thick paint shows them (Van Gogh, Monet's crust, Courbet's
  knife). (measured: ledger paintings-C13, journal 20261211T1742Z-c13-smooth-impasto)
- Our eight paintings are evenly thick (lights 0.77–1.10x the darks) except the Loue (1.75, knife lights).
  `lint` reports the ratio. (measured: thickness probe)

## Edges

- **Lost and found.** Wet into open paint loses an edge (`wet` melts the sides up to 0.35 x wet x width); wet on dry
  paint finds it. A fill with `edge: "lost"` thins out over its `feather`. Keep crisp edges only where the picture
  needs them. (measured: [paintings-as-code](paintings-as-code.md#1--plan-in-passes), ledger paintings-C7)
- **A light into open darker paint dissolves**, even at low wet: L* 71 at wet 0.25 into an open L* 33 landed at 55.
  Lay it at wet 0 or on a dry pass, with `softness` so it doesn't land as a hard slab. `lint`: light-into-open-dark.
  (measured: ledger milkmaid-B2; journal 20261211T1508Z-principles)
- **A soft side on set paint**: one stroke with `softness` (the side fades over about 0.6 x softness; keep the width
  over twice it), or three strokes: a half-tone open over the dark, the light into it at wet about 0.35, a crest at
  wet 0. The half-tone must sit between the two. (measured: journal 20261211T1046Z-soft-edge-probe, ledger
  paintings-B22)
- **A plane that must hold its value goes in at wet 0.3 or less** (a dark into a middle tone); each further 0.1 costs
  about 2 L*. (measured: ledger sargent-C5)

## Colour mixing

- **Key each passage to its measured band**: sample the reference's clusters, then name the mixture after the
  profile's pigments. (measured: [paintings-as-code §0](paintings-as-code.md#0--read-the-reference-before-touching-a-brush))
- **Know each mixture's own L*** before planning bands: render a swatch strip and sample it. A name says little
  about its value. (measured: ledger paintings-B6)
- **The dark floor**: a mixture paints no darker than its darkest pigment's swatch (bone black stops near L* 7).
  Use masstones for the deepest notes. (measured: journal 20261211T1023Z-dark-floor-probe, ledger paintings-C9,
  bennecourt-C1)
- **Greys, per profile.** The impressionist profiles (Monet, Van Gogh) grey a colour with its complement and avoid
  black; the Dutch and Courbet profiles use black on purpose (Vermeer's apron and tablecloth).
  (profile: [Monet](handling/monet.md), [Vermeer](handling/vermeer.md); measured: journal 20261211T0950Z-glaze-probe)
- **Complements in one mixture grey; side by side they vibrate.** Keep a field's pinks and greens as separate touches
  close in value. (measured: [paintings-as-code](paintings-as-code.md#paint-facts-that-are-easy-to-miss))

## Layering

- **Each pass has one job**; a new session starts with `"dry": true`. Thin, lean lay-in first, loaded body after,
  lights last. (profile: [Vermeer](handling/vermeer.md), [Sargent](handling/sargent.md))
- **A glaze is a veil over set paint**: opacity about 0.2–0.4, wet 0, on a dry pass. It tracks the film's lightness
  within about 2 L*; its colour is a flat blend, not a lit window. (measured: journal 20261211T0950Z-glaze-probe,
  ledger paintings-C5)
- **Under a broken layer the lay-in shows**: lay it in short crossing sweeps of the passage's middle values, not
  long level rows. (measured: ledger stacks-A2)
- **No scraping out**: removal is said by laying the revealed paint back (a veil carrying the dark on alternate
  bristles). (measured: journal 20261211T1010Z-scrape-and-knife-ends-probe, ledger paintings-C6b)

## Strokes

- **The composite loaded stroke**: the body stroke, then one to three narrow tapering streaks (0.3–0.5 of its width,
  stopping at 45–80 % of its length) at the body's own load and clip, wet about 0.25. (measured: ledger
  van-gogh-C1; profile: [Van Gogh](handling/van-gogh.md))
- **One centre per comma or crescent**: arcs round one shared centre print targets. (measured:
  [Roses](paintings/roses/README.md))
- **Straight ends with `end`**: a knife slab ends round; give it `end` (0 cuts both ends square, up to 60 degrees
  obliquely and parallel) and keep the slab longer than tan(end) x width. No clip polygon is needed. (measured:
  journal 20261211T1319Z-format-b15-knife-ends, ledger paintings-B15)
- **`carry` needs points 1–3 px apart**: it steps once per piece, and on a broad stroke a step of ΔE 3 or more prints
  rungs. `lint`: carry-rungs. (measured: journal 20261211T1508Z-principles)
- **Overlap strokes by about half a width**, and give a mark about 1.3x the width measured on the reference: marks
  read narrower than nominal. (measured: ledger paintings-B8)
- **A placed stroke where the drawing is the point**, generators for fields. (measured:
  [paintings-as-code](paintings-as-code.md#1--plan-in-passes))

## Judging

- **Judge at 1:1 and at the score's 768 px size, his beside yours**, every revision. (measured:
  [loop](paintings-as-code.md#2--the-loop))
- **Never on the total, and never by a score alone.** A blurred copy scores well on colour and value; the score's
  noise is about 0.01 (moving only seeds). (measured: ledger paintings-B12)
- **Known blind spots**: the value score rewards bullseye rings round a bloom and punishes flat sky windows; handling
  rewards stepped bristle ends as texture. (measured: ledger roses-B2, van-gogh-B2, paintings-B14)
- **A fix the lint suggests is judged the same way.** On The Milkmaid, its round of fixes raised none of the face at
  1:1 and the owner preferred the before. (measured: journal 20261211T1508Z-principles)
