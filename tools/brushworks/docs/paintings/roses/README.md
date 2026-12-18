# Roses, after Van Gogh (1890)

![The painting](painting.png)

**Reference:** Vincent van Gogh, *Roses*, 1890. The Metropolitan Museum of Art 1993.400.5, Gift of Walter H. and Leonore Annenberg, 1993, Bequest of Walter H. Annenberg, 2002, Open Access (CC0).
- Source: [the museum's page](https://www.metmuseum.org/art/collection/search/436534).
- `reference.jpg` is the museum's photograph at 1200 × 1515. It is the file the painter scored against, byte for byte. The roses were pink: their red lake has faded to near white, and the painting follows the photograph.

`program.json` is the painting: 23,280 brushstrokes in six passes (background, table, vase, blooms, leaves, contours), under the Van Gogh handling profile (`docs/handling/van-gogh.json`, period "Saint-Rémy spring 1890"). It renders in about 7.4 s on one CPU.

Every stroke was laid by code:
- shapes were placed by eye from a labelled grid over the reference;
- colours are mixtures of the profile's pigments, matched to measured areas;
- no pixels are copied.

## Replay and score

```sh
cargo build --locked --release -p brushworks-cli -p impression
../../target/release/brushworks render docs/paintings/roses/program.json out.png
../../target/release/impression compare docs/paintings/roses/reference.jpg out.png --profile docs/handling/van-gogh.json
```

`replay.json` holds the render's RGB SHA-256 on `aarch64-apple-darwin`. `crates/brushworks-program/tests/paintings.rs` checks it there. On other targets it checks the stroke count, the size, and that two renders agree.

Against `reference.jpg` at the profile's 20°:

| colour | value | handling | overall |
|---|---|---|---|
| .341 | .416 | .773 | .518 |

`impression sample` puts the whole canvas at ΔE 1.7 from the reference's mean.

## How it was made

An agent painter wrote a generator that emits this program, following `docs/paintings-as-code.md`. A critic looked at each session's best at 1:1 beside the reference and sent notes. The program is the 17th revision, from four sessions.

The painting was also a test of one question: can a stroke carry two or three colours through itself, as his loaded brush does? No single stroke can: `alt` lays ruler-straight bands that never change, `carry` grades the whole width, and `wet` mixes in place without dragging anything. A composite can, and the profile now teaches it:
- lay the body stroke;
- then lay one to three narrow, tapering, wandering streak strokes into it, at `wet` 0.25, with the body's own `load` and `clip`.

Relief renders with every colour set to one grey settled the `load` question:
- a streak thinner than the body cuts its own groove with lit lips;
- a streak at the body's load rides inside the body's crest, and its colour still shows.

The levers that moved it most:
- **Values by bands, measured.** The blooms look white, but they measure L\* 53–64. Only the lit curls reach 75–82. The painter keyed each band to a mixture on a swatch strip of the program's own palette, and laid the lit commas only on the tops of the heads that face the light.
- **His silhouette and his dark core.** The bouquet spills up and out to the left, with a core of blue-black lines, teal and dark green shapes and grey shadow. This raised value more than anything else.
- **Roses as clusters of thick curled commas.**
  - Each comma has its own small centre. Arcs round one centre printed targets.
  - The heads vary by a stable per-head draw.
  - In the core, the heads are held apart by greens, teal and thick blue-black edge lines laid after them.
- **Darks drawn, not dropped.**
  - Twigs are thin strokes between the heads.
  - Leaf shadows go under the roses' edges.
  - Each big leaf is two pointed strokes with a blue-black edge.
- **The vase in crescents.** Each crescent turns round its own centre near the vase's upper middle. Level hatching read as a pot, and crescents round one centre as a target.

## What still separates it from his

- **The roses** are too uniformly round and alike, and **his leaves** are larger and more angular.
- **The vase** is lighter and more teal than his deep emerald.
- **The core's green gaps** sit too much in the dark middle tones. His darks are fewer and deeper.
- **The relief at 1:1.** His strokes carry dense bristle striations and sharp edge ridges, where the engine's relief is broad smooth crests. That is the engine's fine surface, not this painting's handling.
