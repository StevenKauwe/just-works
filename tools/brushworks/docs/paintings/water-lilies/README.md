# Water Lilies, after Monet (1906)

![The painting](painting.png)

**Reference:** Claude Monet, *Water Lilies*, 1906. Art Institute of Chicago 1933.1157, public domain (CC0).
- Source: [Wikimedia Commons](https://upload.wikimedia.org/wikipedia/commons/6/65/Claude_Monet_-_Water_Lilies_-_1933.1157_-_Art_Institute_of_Chicago.jpg).
- `reference.jpg` is that image at 1200 × 1155.

`program.json` is the painting: 33,414 brushstrokes in three passes (underlayer, veils, surface), under the Monet handling profile (`docs/handling/monet.json`). It renders in about 5.5 s on one CPU. Every stroke was laid by code:
- shapes were placed by eye from a labelled grid over the reference;
- colours are mixtures of the profile's pigments, matched to measured areas;
- no pixels are copied.

## Replay and score

```sh
cargo build --locked --release -p brushworks-cli -p impression
../../target/release/brushworks render docs/paintings/water-lilies/program.json out.png
../../target/release/impression compare docs/paintings/water-lilies/reference.jpg out.png --profile docs/handling/monet.json
```

`replay.json` holds the render's RGB SHA-256 on `aarch64-apple-darwin`. `crates/brushworks-program/tests/paintings.rs` checks it there; on other targets it checks the stroke count, the size, and that two renders agree.

Scores against `reference.jpg` at the profile's 15°:

| colour | value | handling | overall |
|---|---|---|---|
| .438 | .561 | .820 | .618 |

Handling fell from .823 to .821 with the lift-off melt (U14): impression counts the comb of hard bristle-end steps the melt removed as mark texture (ledger paintings-B14).

`impression sample` puts the whole canvas at ΔE 0.8 from the reference's mean.

## How it was made

An agent painter wrote a generator that emits this program, following `docs/paintings-as-code.md`. A critic marked up each session's best. The program is the 32nd revision, after eight critique rounds.

The levers that moved it most:
- **Greys from mixtures.** Viridian with cobalt violet or rose madder and white: the pond is far greyer than a first mixture.
- **The value plan read from the score's own thumbnail.** The light lies across the pond as a diagonal, not a band.
- **A veil over the underlayer, then a fine crossing pass.** The open water reads as mist at 1:1. The reflections are laid wet into wet, so they are soft blotches that are still separate touches.
- **Clusters as targets.** `impression sample --clusters` per passage: the islands split into separate families, and the lily cluster's dark blue and the islands' yellow-green match his shares.
- **Stable seeds.** Each added passage takes seeds keyed by its own name, so changing one passage leaves the others' touches where they were.

## What still separates it from his

- **Islands.** At 1:1 they are chips of one size in level rows, where his are built in curved loaded strokes with heavy whites.
- **Pads.** Each is one pale level oval; his tilt and turn.
- **Water.** Between the far islands it has his hue but is flat in value.
- **Paint.** It has no irregular crust, and a wet touch's lift-off end is blunt.
