# The Milkmaid, after Vermeer (c. 1660)

![The painting](painting.png)

**Reference:** Johannes Vermeer, *The Milkmaid*, c. 1660. Rijksmuseum SK-A-2344, Public Domain.
- Source: [the museum's page](https://www.rijksmuseum.nl/en/collection/SK-A-2344).
- `reference.jpg` is the museum's photograph at 1200 × 1336. It is the file the painter scored against, byte for byte.

`program.json` is the painting: 9,437 brushstrokes in eight passes (sketch, dead-colouring, wall, body colour, glazes, veils, lights and texture, pointillé), under the Vermeer handling profile (`docs/handling/vermeer.json`, period "1657-1660 illusionistic interiors"). It renders in about 5 s on one CPU.

Every stroke was laid by code:
- shapes were placed by eye from a labelled grid over the reference;
- colours are mixtures of the profile's pigments, matched to measured areas;
- no pixels are copied.

## Replay and score

```sh
cargo build --locked --release -p brushworks-cli -p impression
../../target/release/brushworks render docs/paintings/the-milkmaid/program.json out.png
../../target/release/impression compare docs/paintings/the-milkmaid/reference.jpg out.png --profile docs/handling/vermeer.json
```

`replay.json` holds the render's RGB SHA-256 on `aarch64-apple-darwin`. `crates/brushworks-program/tests/paintings.rs` checks it there. On other targets it checks the stroke count, the size, and that two renders agree.

Against `reference.jpg` at the profile's 16°:

| colour | value | handling | overall |
|---|---|---|---|
| .407 | .574 | .661 | .552 |

Handling fell from .666 to .663 with the continuous breakup (paintings-C11), which no longer breaks the veils' and dry strokes' ends into bristle-wide squares.

`impression sample` puts the whole canvas at ΔE 1.5 from the reference's mean.

## How it was made

An agent painter wrote a generator that emits this program, following `docs/paintings-as-code.md`. A critic looked at each session's best at 1:1 beside the reference and sent notes. The program is the 13th revision, from three sessions. From r06 on, every revision moved the scores by less than 0.01, so each was chosen by eye.

The painting was also a test of one question: can Brushwork lay Vermeer's transparent glaze over dried paint? It can, closely enough for this photograph:
- **The apron** is built in layers:
  1. black undermodelling in the folds;
  2. a white underlayer where the lit folds and gathers will be;
  3. opaque ultramarine and white over it;
  4. a dry pass;
  5. one veil of ultramarine masstone at opacity 0.2 over the whole apron.
- **The veil gives the deep folds L\* 10, C\* 11 (his L\* 7, C\* 11).** That is closer than every alternative tried:
  - a glaze worked into wet paint (C\* 3);
  - opaque mixtures (C\* 4);
  - a physical Kubelka–Munk film of ultramarine over black (L\* 13–16).
- **The sleeves are not a blue glaze in this photograph.** Their darks are olive-black, and ultramarine over his yellow-green goes bright blue in every mode. A green-black veil reaches them.
- **The darkest darks stop at the pigment table's black.** Bone black's swatch paints L\* 7; his tablecloth reaches L\* 3. The engine itself paints black to L\* 0, so this limit is in the table, not the paint.

The levers that moved it most:
- **Lights laid on purpose.**
  - A light laid wet into an open dark dissolves. In the first session it lost the face's and the apron's lights and left a mask.
  - Lights go on a dark at `wet` 0, and into an open half-tone at 0.35.
  - A soft turn takes three strokes: a half-tone, the light into it, a crest.
- **Flesh keyed to his clusters.** Most of his face is shadow (L\* 15–24). Three mixtures, keyed to his shadow, half-tone and light, are laid in that order.
- **The apron's folds drawn before the veil.** Four long folds swing right at the hem. The lit ridges are feathered fills inside each fold's outline.
- **The wall as plaster.** It is laid with a round brush (load 1.2, `wet` 0.9) on a canvas `body` of 0.3. A flat brush on a body of 0.45 printed bristle streaks he never painted.

## What still separates it from his

- **The face** reads as a dark mask at working size. Its lights are too small and too few, and there is none on its left edge against the cap.
- **The sleeves** keep a dark trough bar.
- **The still life** (bread, stoneware) is crude, and the jug's ellipses show their corners.
- **The lit wall** is faintly streaked.
- **The tablecloth** stops at L\* 7–10 against his L\* 3.
