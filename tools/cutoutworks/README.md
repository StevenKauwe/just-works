# CutoutWorks

The subject of a photo, cut out of its background on the device. Give CutoutWorks a JPEG, PNG or WebP and get back a
transparent PNG or WebP at the photo's full size, and the mask it was cut with, in Rust natively and in a browser as
WebAssembly: what remove.bg sells, with no server, no service and no upload.

Where the subject is comes from a neural network, [BiRefNet_lite](https://github.com/ZhengPeng7/BiRefNet) (MIT), on
[rten](https://github.com/robertknight/rten) (MIT OR Apache-2.0, pure Rust). CutoutWorks adds pinned and checked
weights, safe decoding, photos turned upright, a mask sharpened against the full-size photo, the old background's
colour taken out of the edges, and a plain answer when there is no subject.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea. The
network's weights are MIT; [what they were trained on](#licences) is worth knowing before you sell with them.

## In a browser

```js
import init, { Engine } from './pkg/cutoutworks_wasm.js';
await init();

const weights = await (await fetch('weights/birefnet-lite-512.onnx')).arrayBuffer();
const engine = new Engine(new Uint8Array(weights));

const cutout = engine.cut(new Uint8Array(await file.arrayBuffer())); // throws an Error saying why it can't
img.src = URL.createObjectURL(new Blob([cutout.image], { type: cutout.mime }));
const mask = cutout.mask; // a grey PNG, white where the subject is
cutout.free();
```

`cut(bytes, format, quality, background, device)`: `format` is `"png"` (the default), `"webp-lossless"`, `"webp"`
(lossy colours, exact transparency) or, with a background, `"jpeg"`; `background` is a colour such as `"ffffff"` to put
the subject on. Cutting takes seconds, so run it in a Web Worker, as [site/worker.js](site/worker.js) does.

`just cutoutworks wasm` builds `pkg/web/` (4.6 MB of WebAssembly, 1.4 MB gzipped; it needs 128-bit SIMD, which every
browser has had since 2023). Serve the weights yourself, beside the page: `just cutoutworks cli weights` downloads
them pinned and prints where they are, and `new Engine` refuses any other bytes. **They are 98 MB**, so load them when
someone asks for a cutout, not with the page, and let the browser cache them. `just cutoutworks web` builds a demo page
with everything in `dist/`.

### On every core

`just cutoutworks threads` builds `pkg-threaded/`, the same engine on several threads and about four times as fast, for
pages that are cross-origin isolated (served with `Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp`). Start its threads once, in a Worker, before making an `Engine`:

```js
const threads = Math.min(navigator.hardwareConcurrency ?? 1, 16);
const threaded = globalThis.crossOriginIsolated && threads > 1;
const { default: init, Engine, initThreadPool } =
  await import(threaded ? './pkg-threaded/cutoutworks_wasm.js' : './pkg/cutoutworks_wasm.js');
await init();
if (threaded) await initThreadPool(threads);
```

Serve all of `pkg-threaded/`, its `snippets/` folder included: that is the script its threads start from.

## On the command line

```sh
just cutoutworks cli cut photo.jpg --out cutout.png                      # the subject on nothing
just cutoutworks cli cut photo.jpg --mask --out mask.png                 # the mask alone
just cutoutworks cli cut photo.jpg --format jpeg --background ffffff --out white.jpg
just cutoutworks cli weights                                             # fetch the network (once), print its path
```

The input can be a path, store id or `@name`; without `--out` the result goes to the
[just-works store](../../docs/store.md), and the network is downloaded once into its cache.

## In Rust

```rust
use cutoutworks::{Engine, Format, Picture, Quality};

let engine = Engine::new(std::fs::read("birefnet-lite-512.onnx")?)?;
let photo = Picture::decode(&std::fs::read("photo.jpg")?)?;
let cutout = engine.cut(&photo, None)?;
std::fs::write("cutout.png", cutout.picture.encode(Format::Png, Quality::Fixed(90))?)?;
```

## What it does

1. Refuse a picture over 50 megapixels or one that can't be read, decode it and turn it upright by its EXIF
   orientation, with [ImageWorks](../imageworks). A JPEG that was cut short is not refused: like a browser, it is read
   as far as it goes, and the missing part is blank. An RGB colour profile is kept in the result (a WebP or PNG in
   Display P3 stays in Display P3). A profile that isn't RGB is dropped, and `profile` in the result says so.
2. Ask the network, which sees the photo squeezed to 512 × 512, how much of each pixel is subject. If less than one
   part in 2,000 is, stop: "no clear subject found".
3. Near the mask's edges, look at the full-size photo again. Where the subject's and the background's colours near by
   are plain and clearly apart, how far a pixel lies from one to the other is how much of it is subject; where they are
   not, the network's mask stands.
4. Work out the subject's own colour in the pixels it shares with the background
   (the blur fusion of Forte and Pitié, "Approximate Fast Foreground Colour Estimation", 2021), so there is no halo on a new one.
5. Write the file. What was transparent in the input stays so, and pixels with no subject in them are cleared: the old
   background is not left hiding under the transparency. A background colour is a colour in the photo's own profile.

On three drawn heads of hair, whose true mask is known, steps 3 and 4 take the error on a new background, at the edges,
from 18.3 to 14.1 of 100. Most of that gain is on dark hair in front of a plain wall (15.7 to 7.5); fair hair in front
of a busy one barely gains (20.3 to 18.1).

## What it can't do well

- **Thin things in a small part of the picture.** The network sees 512 × 512, so spokes, cables and loose hairs that
  vanish at that size are lost, or keep the background between them. A bicycle loses most of its spokes. Crop closer.
- **Fair hair on a busy background** keeps some of it between the strands.
- **Choosing.** It cuts out what stands out. There is no way to point at the thing you mean, and a cluttered desk or a
  landscape gives part of it, or "no clear subject".
- **Glass, smoke and shadows.** Untested; expect the background to show through and shadows to go.
- **Small devices.** It takes 0.8 to 1.1 GB of memory in a browser and has not been tried on a phone.

## How it compares

The networks a free tool can use, on 14 freely licensed photos (people, animals, products, a bicycle, a cluttered desk)
and one drawing. There is no true mask for the photos, so this is how far each network's own mask, without any
refinement, is on average from two much larger networks' (of 100, lower is closer):

| network | from BiRefNet-general | from BEN2 | to download | weights' licence |
|---|---|---|---|---|
| **BiRefNet_lite at 512, used here** | **6.1** | **4.8** | 98 MB | MIT |
| BiRefNet_lite at 1024 | 5.6 | 4.8 | over 4 s and 8 GB natively | MIT |
| IS-Net general use, 8-bit | 7.7 | 6.5 | 44 MB | not stated by its authors |
| U²-Net (rembg's default) | 12.0 | 10.7 | 176 MB | the repository's, "check the data's" |
| U²-Net small | 13.0 | 11.7 | 5 MB | the same |
| MODNet (portraits only) | 13.4 | 12.4 | 13 MB | Apache-2.0 |

Closeness to a larger network is not truth, and BiRefNet_lite is BiRefNet-general's little sibling; BEN2 is not. IS-Net
did better on the bicycle and the desk, and lost a dark mug.

- **[@imgly/background-removal](https://github.com/imgly/background-removal-js)**, the usual choice in a browser, is
  AGPL-3.0, which reaches the page that ships it. Not run side by side with this.
- **[rembg](https://pypi.org/project/rembg/)** (MIT) is Python, with a choice of networks, the full BiRefNet among
  them: take it for batches on a server where a gigabyte of network is fine.
- **remove.bg** and its like take your photos to their servers. Not measured here; expect better hair.

## Speed

rten runs on the CPU only, so there is no GPU path; `--device gpu` says so. Natively it uses every physical core (on a
Mac, the performance cores). On an Apple M2 Max with other work running (load average 5 to 8), best of 3, WebAssembly
under Node:

| | natively | 1 thread | 4 | 8 | 12 |
|---|---|---|---|---|---|
| 1024 × 683 photo | 0.60 s | 5.1 s | 1.6 s | 1.1 s | 1.1 s |
| 4000 × 3000 picture | 0.65 s | 5.8 s | 1.7 s | 1.1 s | 1.2 s |
| loading the network | 0.15 s | 1.5 s | 1.5 s | 1.5 s | 1.5 s |
| most memory, 4000 × 3000 | 1.16 GB | 0.97 GB | 0.98 GB | 1.00 GB | 1.02 GB |

In Chrome 159 a 900 × 600 picture takes 5.3 s on one thread and 1.2 s on 12. A 48-megapixel one fits: 4.7 s and 1.08 GB
on 4 threads. The WebAssembly builds' masks are the native one's (`scripts/test-wasm.mjs`).

The network's file spells out its 20 deformable convolutions as some 70 steps each. CutoutWorks computes them directly
([network.rs](crates/cutoutworks/src/network.rs)), which took the whole network from 0.95 to 0.59 s and from 2.2 to
1.0 GB natively, and from 2.1 to 0.8 GB in WebAssembly. A test holds the result to the file's own steps.

## Tests

`just cutoutworks check` runs the library and command line on drawn pictures whose true mask is known, damaged and
hostile files, one-pixel and 16,384 × 3 pictures, and both WebAssembly builds under Node. `just cutoutworks browser`
runs the page in a real Chrome or Chromium.

## Licences

CutoutWorks, rten and ImageWorks are MIT OR Apache-2.0. The network is not in this repository:
[LICENSE-weights](LICENSE-weights) goes with any copy of it you serve or ship (`just cutoutworks web` puts it beside).

The weights are BiRefNet_lite's, MIT, by the authors of BiRefNet, whose README allows commercial use of them and also
says that some of the picture sets they trained on are for research only. Whether a data set's terms reach a network
trained on it is not settled; if that matters to you, ask a lawyer. The ONNX file is a third party's export
([studioludens/birefnet-lite-512](https://huggingface.co/studioludens/birefnet-lite-512), MIT). 335 of its tensors were
compared with the author's own file and are the same at 16 bits; so are the 23 convolutions the export had merged with
their normalisation, up to the scale that merging gives. Their biases, and tensors of fewer than 64 numbers, were not
compared.
