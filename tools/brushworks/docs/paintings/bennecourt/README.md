# On the Bank of the Seine, Bennecourt, after Monet (1868)

![The painting](painting.png)

**Reference:** Claude Monet, *On the Bank of the Seine, Bennecourt*, 1868, Art Institute of Chicago 1922.427. It is public domain (CC0).
- Source: [Wikimedia Commons](https://upload.wikimedia.org/wikipedia/commons/f/f8/Claude_Monet_-_On_the_Bank_of_the_Seine%2C_Bennecourt_-_1922.427_-_Art_Institute_of_Chicago.jpg).
- `reference.jpg` is that image at 1200 × 970.

`program.json` is the painting: 25,698 brushstrokes in seven passes, under the Monet handling profile (`docs/handling/monet.json`):
1. ground
2. lay-in
3. sky and the far bank
4. water
5. trees
6. the near bank, boat and figure
7. accents

It renders in about 2.6 s on one CPU. Every stroke was laid by code:
- shapes were placed by eye from a labelled grid over the reference;
- colours are mixtures of the profile's pigments, matched to measured areas;
- no pixels are copied.

## Replay and score

```sh
cargo build --locked --release -p brushworks-cli -p impression
../../target/release/brushworks render docs/paintings/bennecourt/program.json out.png
../../target/release/impression compare docs/paintings/bennecourt/reference.jpg out.png --profile docs/handling/monet.json
```

`replay.json` holds the render's RGB SHA-256 on `aarch64-apple-darwin`. `crates/brushworks-program/tests/paintings.rs` checks it there; on other targets it checks the stroke count, the size, and that two renders agree.

Against `reference.jpg` at the profile's 15°:

| colour | value | handling | overall |
|---|---|---|---|
| .289 | .420 | .801 | .502 |

Handling fell from .809 to .803 with the lift-off melt (U14): impression counts the comb of hard bristle-end steps the melt removed as mark texture (ledger paintings-B14).

`impression sample` puts the whole canvas at ΔE 1.6 from the reference's mean.

## How it was made

An agent painter wrote a generator that emits this program. It followed `docs/paintings-as-code.md`:
- read the reference: its first read, value plan, colour families and handling (in the program's `notes`);
- block in the value masses;
- build the passages;
- judge each revision on `impression`'s three components and on 1:1 crops by eye.

A critic marked up each session's best. The program is the 32nd revision, after eight critique rounds. The levers that moved it most:
- **Pigment mixtures, not sampled colours.** Each palette entry is named from the profile's pigments. The greys come from complements in the mix.
- **Splitting averaged passages.** `impression sample --clusters` showed where the master set a light and a dark side by side and the painting had averaged them into one middle colour. Session 8's gains came from this: the bank's cream path beside its olive, and the reflected walls beside their windows.
- **Generators over hand placement:** fills and clumped scatters along direction fields, with lost edges and wet blending.

## What still separates it from his

- At 1:1 the bank reads as level bands. His path rises, and his figures and boats are painted, not stood in by dots and bars.
- A fill doesn't guarantee coverage. The sky needed a hand-laid underlayer to close flecks of ground.
- A wet touch's lift-off end stays a stepped comb. The water's touches end where the next band is close in value, as a workaround.
