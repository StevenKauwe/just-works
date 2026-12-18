# The Source of the Loue, after Courbet (1864)

![The painting](painting.png)

**Reference:** Gustave Courbet, *The Source of the Loue*, 1864. The Metropolitan Museum of Art 29.100.122, H. O. Havemeyer Collection, Bequest of Mrs. H. O. Havemeyer, 1929, Open Access (CC0).
- Source: [the museum's page](https://www.metmuseum.org/art/collection/search/436023).
- `reference.jpg` is the museum's photograph (3811 × 2671) cropped of its frame liner (about x 35–3763, y 40–2640) and resized to 1200 × 837. It is the file the painter scored against, byte for byte.

`program.json` is the painting: 14,570 brushstrokes in five passes (dark lay-in, middle tones, knife lights, scraped back, lace and accents), under the Courbet handling profile (`docs/handling/courbet.json`, period "1864-1866 Franche-Comte and the coast"). It renders in about 4 s on one CPU.

Every stroke was laid by code:
- shapes were placed by eye from a labelled grid over the reference;
- colours are mixtures of the profile's pigments, matched to measured areas;
- no pixels are copied.

## Replay and score

```sh
cargo build --locked --release -p brushworks-cli -p impression
../../target/release/brushworks render docs/paintings/source-of-the-loue/program.json out.png
../../target/release/impression compare docs/paintings/source-of-the-loue/reference.jpg out.png --profile docs/handling/courbet.json
```

`replay.json` holds the render's RGB SHA-256 on `aarch64-apple-darwin`. `crates/brushworks-program/tests/paintings.rs` checks it there. On other targets it checks the stroke count, the size, and that two renders agree.

Against `reference.jpg` at the profile's 20°:

| colour | value | handling | overall |
|---|---|---|---|
| .242 | .351 | .741 | .440 |

`impression sample` puts the whole canvas at ΔE 2.7 from the reference's mean.

## How it was made

An agent painter wrote a generator that emits this program, following `docs/paintings-as-code.md`. A critic looked at each session's best at 1:1 beside the reference and sent notes. The program is the 13th revision, from three sessions.

The painting was also a test of one question: can Brushwork do Courbet's palette knife, including the scraping and wiping he did with it? The answer is yes, though nothing in the engine removes paint.
- **Knife-laid paint** works as it is. Slabs at `tooth` 0.1–0.3 make covering sheets with broken edges, and 0.6 makes lace.
- **A scrape is painted as what it revealed.** The Met's full-resolution photograph (2.6 px/mm) shows two kinds of scraped passage, and paint reaches both:
  - thin veils with the dark through them: a semi-opaque knife film (`scraped film`: load 0.5, opacity 0.65, tooth 0), laid over a dried, brushed middle tone;
  - smooth-sided parallel streaks: a flat veil carrying the dark on a quarter of its bristles (`scraped streak`, `alt`).
- **Don't scrape wet, and don't streak with tooth.** Laid wet into open paint, a scrape makes mud. Every break that `tooth` makes is a crumbly speckle.
- **A knife slab's ends always print round.** A `clip` polygon on each stroke, the plane of rock it paints, gives straight and oblique ends.

The levers that moved it most:
- **His big lit planes placed by hand.** Hand-tracing his main lit planes from the grid took value from .218 to .356, the largest move of the series. Generators gave the grain, never the value plan.
- **Masses that turn: brush first, knife last.** Each mass is laid in five steps:
  1. a half-tone base;
  2. lit bands that follow its outline;
  3. shadow bands laid wet (0.6) into the half-tone;
  4. a scraped film over the light;
  5. a dark crack along its shadow edge.

  Parallel knife pulls read as wooden boards, and a grid of blocks reads as masonry.
- **Measured colour.**
  - His rock is warm (b\* 14–16).
  - His foam is a cool green-grey, mixed with a trace of black, not umber.
  - His left foam mound is mostly dark.
  - His moss is gold (b\* 33), not green.

## What still separates it from his

- **The cave** is a dark cloud with a lumpy top, not his soft arch.
- **The masses' bands** still show as bands.
- **The bush** is a gold-grey speckle, less bright and massed than his.
- **The race** is a little evenly cream.
- **Small square pocks** break up the knife slabs. That is the engine's per-bristle noise, which is being fixed separately.
