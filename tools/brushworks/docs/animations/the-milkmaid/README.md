# The Milkmaid, animated

![The loop](loop.gif)

`program.json` is [the painting](../../paintings/the-milkmaid) set in motion: 4 s at 12 fps, looping. She breathes
once, glances a little towards us and back, the milk runs, and the window's light swells and ebbs on the wall. The
same 10,020 brushstrokes are in every frame: the face, cap, collar and bodice strokes are expanded once at rest and
carried with the figure's solids (`on`), never painted afresh, so the brushwork moves with the forms and never boils.

What it adds to the painting:
- the construction face from the figure (a pass of strokes keyed by the value plan);
- a `loomis-bust` figure (chest, neck, head) placed where the painting puts her, with the cap as an attached solid;
- an `on` binding on every item that lies on her: the face and cap on `maid.cap` (one rounded mass, so they never
  part at a seam), the bodice and collar on `maid.ribcage`, the sleeves on `maid.shoulders`; the arms, the jug and
  the room hold still;
- the wall continued under the head and shoulders and her neck's shadow under the chin, so what a moving head
  uncovers is paint, never ground;
- two `stream` items sliding down the milk, and two wall veils whose opacity is keyed;
- the `timeline`: the breath on the chest and placement, the glance on the neck and head, the milk's phase, the veils.

Frame 0 is the rest pose: it is byte-identical to rendering the program without `--at`.

```sh
cargo build --locked --release -p brushworks-cli -p flickscan
../../target/release/brushworks animate docs/animations/the-milkmaid/program.json frames   # frames/f00000.png ... f00047.png
../../target/release/flickscan frames 0 47 8
```

`replay.json` holds the RGB SHA-256 of frames 0 and 17 (the extreme of the glance) on `aarch64-apple-darwin`;
`crates/brushworks-program/tests/paintings.rs` checks them there, and everywhere that frame 0 is the static painting.
