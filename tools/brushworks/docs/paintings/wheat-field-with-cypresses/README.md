# Wheat Field with Cypresses, after Van Gogh (1889)

![The painting](painting.png)

**Reference:** Vincent van Gogh, *Wheat Field with Cypresses*, 1889. The Metropolitan Museum of Art 1993.132, Open Access (CC0).
- Source: [the museum's page](https://www.metmuseum.org/art/collection/search/436535).
- `reference.png` is the museum's photograph at 1200 px wide, cropped of the photographed tacking edge (x 6–1191, y 4–933). It is the file the painter scored against, byte for byte. It is a PNG because re-encoding the crop as JPEG moves the handling score by about 0.004, and the scores below must replay exactly.

`program.json` is the painting: 21,511 brushstrokes in five passes (drawing, underpainting, body, rework, contours and dots), under the Van Gogh handling profile (`docs/handling/van-gogh.json`). It renders in about 4.4 s on one CPU.

Every stroke was laid by code:
- shapes were placed by eye from a labelled grid over the reference;
- colours are mixtures of the profile's documented pigments, matched to measured areas;
- no pixels are copied.

## Replay and score

```sh
cargo build --locked --release -p brushworks-cli -p impression
../../target/release/brushworks render docs/paintings/wheat-field-with-cypresses/program.json out.png
../../target/release/impression compare docs/paintings/wheat-field-with-cypresses/reference.png out.png --profile docs/handling/van-gogh.json
```

`replay.json` holds the render's RGB SHA-256 on `aarch64-apple-darwin`. `crates/brushworks-program/tests/paintings.rs` checks it there. On other targets it checks the stroke count, the size, and that two renders agree.

Against `reference.png` at the profile's 20°:

| colour | value | handling | overall |
|---|---|---|---|
| .351 | .507 | .801 | .557 |

`impression sample` puts the whole canvas at ΔE 1.3 from the reference's mean.

## How it was made

An agent painter wrote a generator that emits this program, following `docs/paintings-as-code.md`. A critic marked up each session's best. The program is the 33rd revision, after eight critique rounds.

The levers that moved it most:
- **His few big movements, not fields of small ones.** Three open spirals in the clouds, the sky in pale and deep S-curved bands, and five shrub clumps in the lower right. They replaced 17 snail-shell billows, level hatching and an even field.
- **Colour measured by cluster, passage by passage.** For example, a cool blue-grey in the clouds' troughs and shadows took the clouds from ΔE 4.2 to 1.4.
- **Stable seeds.** Each passage takes seeds keyed by its own name, so a change to one leaves the others' touches where they were.

## What still separates it from his

- **The clouds and the wheat at 1:1.** The clouds are neat strokes in relief where his are a thick churned crust; the engine has no irregular crust. The wheat is short dashes in an even field where his sweeps in long curving swaths.
- **The darkest darks and the deep orange stop at the palette.** The profile's documented 1888–89 pigments have no black and no dark yellow earth:
  - the cypress reaches L\* 26.7 against his 17;
  - the wheat's orange middle reaches L\* 47.8 / b\* +32.7 against his 45.2 / +38.7.

  The photograph's aged varnish may account for part of that gap.
