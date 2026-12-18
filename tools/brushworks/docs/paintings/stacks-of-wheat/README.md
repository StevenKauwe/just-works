# Stacks of Wheat (End of Day, Autumn), after Monet (1890/91)

![The painting](painting.png)

**Reference:** Claude Monet, *Stacks of Wheat (End of Day, Autumn)*, 1890/91. Art Institute of Chicago 1933.444, public domain (CC0).
- Source: [Wikimedia Commons](https://upload.wikimedia.org/wikipedia/commons/b/ba/Claude_Monet_-_Stacks_of_Wheat_%28End_of_Day%2C_Autumn%29_-_1933.444_-_Art_Institute_of_Chicago.jpg).
- `reference.jpg` is that image at 1200 × 772, the file the painter scored against, byte for byte.

`program.json` is the painting: 37,970 brushstrokes in five passes (lay-in, first session, the stacks, second session, studio), under the Monet handling profile (`docs/handling/monet.json`). It renders in about 4.0 s on one CPU.

Every stroke was laid by code:
- shapes were placed by eye from a labelled grid over the reference;
- colours are mixtures of the profile's pigments, matched to measured areas;
- no pixels are copied.

## Replay and score

```sh
cargo build --locked --release -p brushworks-cli -p impression
../../target/release/brushworks render docs/paintings/stacks-of-wheat/program.json out.png
../../target/release/impression compare docs/paintings/stacks-of-wheat/reference.jpg out.png --profile docs/handling/monet.json
```

`replay.json` holds the render's RGB SHA-256 on `aarch64-apple-darwin`. `crates/brushworks-program/tests/paintings.rs` checks it there. On other targets it checks the stroke count, the size, and that two renders agree.

Scores against `reference.jpg` at the profile's 15°:

| colour | value | handling | overall |
|---|---|---|---|
| .584 | .849 | .811 | .743 |

Handling fell from .816 to .812 with the lift-off melt (U14): impression counts the comb of hard bristle-end steps the melt removed as mark texture (ledger paintings-B14).

`impression sample` puts the whole canvas at ΔE 0.6 from the reference's mean.

## How it was made

An agent painter wrote a generator that emits this program, following `docs/paintings-as-code.md`. A critic marked up each session's best. The program is the 33rd revision, after eight critique rounds.

The levers that moved it most:
- **Broken colour close to each area's measured clusters, not one matched mixture.** One mixture matched to an area's mean is mud. Its clusters, laid dry side by side, stay clean and mix in the eye. This took colour from .26 to .49 in the first session.
- **The stacks as forms.** Touches run down the meridians and round the parallels (`field` + `follow`), and they make the stacks' outlines themselves, lost at the foot and on the shadow side. No rim line is drawn.
- **Value planned as smooth bands, hue carried in passages of one value.** The near field reads pink-mauve, as his does, only once each hue lies in its own passages within 1.5 L\* of its band. The same hues alternated touch by touch average to grey at the viewing distance.
- **Measuring at seven clusters before choosing colour families.** At four clusters the means hid which axis the variety runs along. His drum varies in redness and value, not in blueness.
- **Stable seeds.** Each passage takes seeds keyed by its own name, so a change to one leaves the others' touches where they were.

## What still separates it from his

- **The surface.** At 1:1 a soft sheen of white relief flecks lies over every stroke. His surface is fine hue shifts on a flat canvas grain. The engine has no fine tooth independent of the paint's body.
- **The drum.** It is red in broad horizontal bands where his is rose and orange in broken upright touches. The big stack stands on a thin light seam where his base sinks into a cool violet shadow.
- **The field and the foot.** They are khaki-olive blotches, 2.3 L\* light and with half his spread. His are mauve, with green and violet streaks.
- **The trees.** The two tall crowns are a little too round and brown. His are olive-gold with rust, softer at the edge.
