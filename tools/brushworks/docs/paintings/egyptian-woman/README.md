# Egyptian Woman, after Sargent (1890–91)

![The painting](painting.png)

**Reference:** John Singer Sargent, *Egyptian Woman*, 1890–91. The Metropolitan Museum of Art 50.130.21, Gift of Mrs. Francis Ormond, 1950, Open Access (CC0).
- Source: [the museum's page](https://www.metmuseum.org/art/collection/search/12072).
- `reference.jpg` is the museum's photograph cropped of its margins, at 1200 × 1431. It is the file the painter scored against, byte for byte.

`program.json` is the painting: 2,043 brushstrokes in six passes (ground, rub-in, middle tones, planes, accents, high lights), under the Sargent handling profile (`docs/handling/sargent.json`). It renders in about 6.5 s on one CPU.

Every stroke was laid by code:
- shapes were placed by eye from a labelled grid over the reference;
- colours are mixtures of the profile's pigments, matched to measured areas;
- no pixels are copied.

## Replay and score

```sh
cargo build --locked --release -p brushworks-cli -p impression
../../target/release/brushworks render docs/paintings/egyptian-woman/program.json out.png
../../target/release/impression compare docs/paintings/egyptian-woman/reference.jpg out.png --profile docs/handling/sargent.json
```

`replay.json` holds the render's RGB SHA-256 on `aarch64-apple-darwin`. `crates/brushworks-program/tests/paintings.rs` checks it there. On other targets it checks the stroke count, the size, and that two renders agree.

Scores against `reference.jpg` at the profile's 12°:

| colour | value | handling | overall |
|---|---|---|---|
| .597 | .706 | .677 | .659 |

Handling fell from .703 to .681 with the lift-off melt (U14): impression counts the comb of hard bristle-end steps the melt removed as mark texture (ledger paintings-B14).

Handling fell from .681 to .677 with the continuous breakup (paintings-C11): impression's mark-texture reading dropped a little (mean texture ratio .553 to .545) as broken paint no longer breaks into bristle-wide squares.

`impression sample` puts the whole canvas at ΔE 1.2 from the reference's mean.

## How it was made

An agent painter wrote a generator that emits this program, following `docs/paintings-as-code.md`. A critic marked up each session's best. The program is the 34th revision, after eight critique rounds.

The levers that moved it most:
- **Values first, mass by mass, then the head's planes.** The brow, cheeks and nose are within 1–2 L\* of his means, and the sockets are warm dark masses.
- **A swatch strip of the palette's own mixtures.** A mixture's name says little about its value. One named for the eye's white measured dark, which explained whites that never showed. A four-band value map of the face beside his found the shadow-share fault in one revision.
- **A form turns with `carry`.** Strokes run square to the edge, with points 1–3 px apart at wet 0.6–0.8 and no contour bands. They vary in length and direction, and planes cut across them.
- **Planes that must hold their value go in at wet ≤ 0.3.** A nine-cell probe showed that each further 0.1 of wet costs about 2 L\* for a softer edge.
- **A small feature as pulls clipped to its traced shape.** The wedge under the nose and the lips are laid this way. Separate leaves parted into blobs and lozenges.
- **Stable seeds.** The last revision keys each passage's seeds by its name, so a change to one leaves the others' touches where they were.

## What still separates it from his

This is the weakest of the series' five paintings. From across the room it is his: the head in its black hood over
a dark drapery, on a rubbed brown ground. At 1:1 the face still reads as a mask.

Each gap is marked with the series' limits ledger bucket: **A** is taste or approach (the painter's choices), **B**
is method or tools (a known way that wasn't used, or that the tools make awkward), and **C** is the engine. None of
the face's gaps is the engine.

- **The cheeks: flat light with curved streaks (A, with a B method).**
  - His cheeks turn into warm shadow at both sides, under the hood's edge. These cheeks stay one light value nearly
    to the hood. That is approach (A): the head's planes were not taken far enough into shadow.
  - The curved streaks are `carry` strokes laid too alike. The method for a turning form (B, sargent-C4, now in
    `docs/paintings-as-code.md`) is to vary their length and direction and to cut planes across them.
- **The brows: heavy drawn arcs (A).** His are thin broken lines, and the sockets' shadow does the work. Here each
  brow is one dark arc, closer to his by ΔE and further by eye.
- **The lips: a salmon lozenge with a hard top (A, with a B method).**
  - Each lip is now a plane, laid as pulls clipped to its traced shape (sargent-B4).
  - His upper lip melts into the shadow above it. Here the top edge stays crisp, and the lower lip's colour is too
    salmon.
  - The method for the soft edge is known: planes that must hold their value go in at wet ≤ 0.3, and the edge is
    lost with a wet half-tone laid after. That is B, sargent-C5, settled by a probe, and wet paint mixes as it
    should.
- **The drapery: a dapple (B, open).** The rub-in's coats are short, round-ended pulls of one size and direction.
  His drapery is one dark mass, scrubbed with long falling drags. Any merge laid over the dapple cost handling. The
  next try is to re-lay the rub itself as long drags of mixed length.
- **The canvas (C).** His thin rub-in shows the linen weave everywhere, and thin paint here shows none. The engine
  lights the weave only as an irregular grain, with a gain tied to the paint's body. This is the one engine gap
  (sargent-C3), and it is part of a proposed surface-relief unit.
