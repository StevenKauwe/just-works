# CutoutWorks

The subject of a photo, cut out of its background on the device. Give CutoutWorks a JPEG, PNG or WebP and get back a
transparent PNG or WebP at the photo's full size, and the mask it was cut with, in Rust natively and in a browser as
WebAssembly: what remove.bg sells, with no server, no service and no upload.

Where the subject is comes from a neural network, the full [BiRefNet-V2](https://github.com/ZhengPeng7/BiRefNet-V2)
of 312 million weights, on an engine written for it ([crates/birefnet](crates/birefnet), Rust and WGSL): its weights are
4-bit floating-point numbers that multiply as whole ones, on the GPU or on every core. CutoutWorks adds pinned and
checked weights, safe decoding, photos turned upright, a mask sharpened against the full-size photo, the old
background's colour taken out of the edges, and a plain answer when there is no subject.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea. The
network's weights have [licences of their own](#licences), worth reading before you sell with them.

## In a browser

```js
import * as cutoutworks from './pkg/cutoutworks_wasm.js';
import { fetchWeights, kept } from './weights.js';
await cutoutworks.default();

const weights = (await kept(cutoutworks)) ?? (await fetchWeights(cutoutworks, (part) => console.log(part)));
const engine = await cutoutworks.Engine.load(weights); // on the GPU if there is one

const cutout = await engine.cut(new Uint8Array(await file.arrayBuffer())); // throws an Error saying why it can't
img.src = URL.createObjectURL(new Blob([cutout.image], { type: cutout.mime }));
const mask = cutout.mask; // a grey PNG, white where the subject is
cutout.free();
```

`Engine.load(weights, device)`: `device` is `"auto"` (the default), `"cpu"` or `"gpu"`, and `cutout.device` says what
ran. `cut(bytes, format, quality, background, size)`: `format` is `"png"` (the default), `"webp-lossless"`, `"webp"`
(lossy colours, exact transparency) or, with a background, `"jpeg"`; `background` is a colour such as `"ffffff"` to put
the subject on; `size` is how closely the network looks, `1024` (the default on the GPU), `512` (the default on the CPU,
[about five times as fast](#how-it-compares)) or `2048`, for [hair, wires and spokes](#a-closer-look) in a large photo.
Cutting takes seconds, so run it in a Web Worker, as [site/worker.js](site/worker.js) does.

`just cutoutworks wasm` builds `pkg/web/` (2.3 MB of WebAssembly, 0.8 MB gzipped; it needs 128-bit SIMD, which every
browser has had since 2023). `just cutoutworks web` builds a demo page with everything in `dist/`.

**The network is fetched once.** [site/weights.js](site/weights.js) downloads it from its authors (625 MB), packs it to
4 bits a weight as it arrives, checks both against their pinned size and SHA-256, and keeps the result (182 MB) in the
site's cache, so later visits download nothing. Nothing of it is on your server. Ask before you fetch, as the demo page
does, and show [its licences](#licences). A browser may clear the cache when the disk is full, and each site has its
own.

### On every core

Without a GPU the engine runs on the processor and shows the network the photo at 512 × 512 instead of 1024 × 1024,
which keeps it to seconds. `just cutoutworks threads` builds `pkg-threaded/`, the same engine on several threads, for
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
just cutoutworks cli cut photo.jpg --size 512 --out quick.png            # about five times as fast, coarser
just cutoutworks cli cut photo.jpg --size 2048 --out fine.png            # up to ten times as slow, for hair and wires
just cutoutworks cli weights                                             # fetch and pack the network (once), print its path
```

The input can be a path, store id or `@name`; without `--out` the result goes to the [just-works
store](../../docs/store.md). The network is fetched once (625 MB, from its authors), packed to 4 bits in a few seconds
and kept in the store's cache (182 MB); the download is deleted.

## In Rust

```rust
use cutoutworks::{Choice, Engine, Format, Picture, Quality};

let engine = Engine::load(std::fs::read("birefnet-v2-fp4.safetensors")?, Choice::Auto).await?;
let photo = Picture::decode(&std::fs::read("photo.jpg")?)?;
let cutout = engine.cut(&photo, None, None).await?;
std::fs::write("cutout.png", cutout.picture.encode(Format::Png, Quality::Fixed(90))?)?;
```

## What it does

1. Refuse a picture over 50 megapixels or one that can't be read, decode it and turn it upright by its EXIF
   orientation, with [ImageWorks](../imageworks). A JPEG that was cut short is not refused: like a browser, it is read
   as far as it goes, and the missing part is blank. An RGB colour profile is kept in the result (a WebP or PNG in
   Display P3 stays in Display P3). A profile that isn't RGB is dropped, and `profile` in the result says so.
2. Ask the network, which sees the photo squeezed to 1024 × 1024 (or 512 × 512: the default on the CPU in a browser),
   how much of each pixel is subject. If less than one part in 2,000 is, stop: "no clear subject found". With size 2048
   it then looks again, [closer up](#a-closer-look), at the edges.
3. Near the mask's edges, look at the full-size photo again. Where the subject's and the background's colours near by
   are plain and clearly apart, how far a pixel lies from one to the other is how much of it is subject; where they are
   not, the network's mask stands.
4. Work out the subject's own colour in the pixels it shares with the background
   (the blur fusion of Forte and Pitié, "Approximate Fast Foreground Colour Estimation", 2021), so there is no halo on
   a new one.
5. Write the file. What was transparent in the input stays so, and pixels with no subject in them are cleared: the old
   background is not left hiding under the transparency. A background colour is a colour in the photo's own profile.

## What it can't do well

- **Very thin things in a small part of the picture.** The network sees 1024 × 1024 at a time, so what vanishes at that
  size is lost or keeps the background between. On a processor in a browser it sees 512 × 512. Ask for size 2048, or
  crop closer.
- **Fair hair on a busy background** keeps some of it between the strands.
- **Choosing.** It cuts out what stands out, and there is no way to point at the thing you mean. The network was trained
  to find detailed objects: an animal behind a wire fence comes with the fence.
- **Glass, smoke and shadows.** Untested; expect the background to show through and shadows to go.
- **Small devices.** It takes 0.4 to 0.9 GB of memory in a browser without a GPU, about 2 GB on a GPU, and has
  not been tried on a phone.

## How it compares

Against the network at its full 32-bit precision, and against the small network CutoutWorks used before, on 20 public
domain photos (people, animals, plants, objects, wire and fences). "Overlap" is the area two masks share out of the
area either covers, 1 being the same mask:

| | average overlap | median | worst | to download |
|---|---|---|---|---|
| **1024 × 1024: natively, and on the GPU** | 0.983 | 0.993 | 0.875 | 182 MB |
| **512 × 512: on the CPU in a browser, or `--size 512`** | 0.941 | 0.963 | 0.769 | the same |
| BiRefNet_lite, 512 × 512 | 0.732 | 0.911 | 0 | 98 MB |

There is no true mask for these photos. The full network is the measure, so the first two rows say what 4 bits and the
smaller picture cost, not how good it is. The worst photo is a cactus close up and half out of focus, where the full
network itself is unsure; the next worst is 0.959. The first row was measured on the CPU;
the GPU's masks overlap the CPU's by 0.995 on average and 0.976 at worst. That the small network is worse shows in the
photos: it finds nothing of the subject in three of the 20 (a parked bicycle, a chain-link fence, a
row of palm trees), all of which the full one cuts out. By its authors' figures for DIS5K's validation set, the full
network scores 0.932 and the small one 0.907 (maximum F-measure).

### A closer look

With size 2048 the photo is squeezed to 2048 × 2048 instead, and after its look at the whole the network sees it again
in overlapping pieces of 1024 × 1024, up to nine: those with an edge of the subject in them. The first look still says
what the subject is; the pieces only say where its edges run, and the edges are then sharpened on a finer grid. It needs
a photo with detail to find: one whose longer side is under 2,048 pixels gets the finer sharpening and no pieces.

Measured on ten 10-megapixel pictures whose true mask is known: subjects from
[AIM-500](https://github.com/JizhiziLi/AIM) (MIT, masks drawn by hand: hair, fur, furniture, a plant) at their own size
on larger public domain backgrounds. "Error" is how far the mask is from the true one, averaged over the pixels within 16
of an edge, each picture against size 1024:

| | error at the edges | best and worst picture | looks |
|---|---|---|---|
| size 1024 | 1 | | 1 |
| 1024, edges sharpened on the finer grid | 0.94 | 0.82 to 1.01 | 1 |
| **size 2048** | **0.69** | **0.51 to 0.90** | **up to 10** |

Keeping the network's weights at full precision instead (the 625 MB download, unpacked) changes next to nothing: on five
of these pictures the error was 0.99 of the 4-bit weights' at size 1024, and at size 2048 the two were level (0.69 and
0.70 of size 1024's). Showing the network the whole photo at 2048 × 2048 in one look took longer than the pieces and did
less: 0.80 on the two pictures it was tried on, where the pieces came to 0.75.

It takes as long as its looks: on 4 cloud cores without a GPU, 14 s became 97 s with six pieces and 142 s with nine.

On photos of about 2 megapixels (1,080 pixels on the shorter side) the pieces made the edges 3% worse on average, which
is why small photos don't get them. By eye on large public domain photos, a bicycle's wheels gain most of
their missing spokes and lose the specks between them; a lion's mane looks much the same; and on one head of frizzy hair
against a pale sky, size 1024 kept more of the loosest strands.

### Why 4-bit floats

The same measure for ways to store the weights, over the same photos, everything else at full
precision:

| weights | size | average overlap | worst |
|---|---|---|---|
| 16-bit floats, as published | 625 MB | 0.999 | 0.994 |
| **FP4 with whole-number multipliers, used here** | **182 MB** | **0.983** | **0.886** |

On ten of them, the cactus included, against other formats:

| weights | average overlap | worst |
|---|---|---|
| 8-bit integers, twice the size | 0.995 | 0.977 |
| NVFP4, a scale for each 16 weights | 0.982 | 0.938 |
| **FP4 with whole-number multipliers** | **0.973** | **0.886** |
| 4-bit integers, a scale for each 32 | 0.967 | 0.896 |
| NF4, a scale for each 64 | 0.965 | 0.873 |
| MXFP4, a power of two for each 32 | 0.944 | 0.721 |

NVFP4 is a little closer, but its scales are fractions, which have to be applied inside the innermost loop. Here each 16
weights share a whole number from 1 to 10, so weight times multiplier is a whole number of 8 bits, and a layer is one
product of whole numbers, which every processor has fast instructions for. The numbers multiplied with the weights are
rounded to 7 bits on the CPU, except where it showed: the queries, keys and values are made from 14-bit numbers, and
attention keeps 14 bits of its weights (7 took the average from 0.983 to 0.945, and one photo to 0.490). On the GPU they
are 16-bit floats.

The alternatives:

- **[@imgly/background-removal](https://github.com/imgly/background-removal-js)**, the usual choice in a browser, is
  AGPL-3.0, which reaches the page that ships it. Not run side by side with this.
- **[rembg](https://pypi.org/project/rembg/)** (MIT) is Python, with a choice of networks, the full BiRefNet among
  them: take it for batches on a server where a gigabyte of network is fine.
- **remove.bg** and its like take your photos to their servers. Not measured here; expect better hair.

## Speed

On an Apple M2 Max with other work running (load average 3 to 6), after loading the network (0.5 s on the GPU, 0.15 s on
the CPU, 2.5 s in WebAssembly):

| | 1024 × 683 photo | 4000 × 3000 picture |
|---|---|---|
| **natively, GPU** | **1.3 s** | **1.3 s** |
| natively, CPU, 12 threads | 4.6 s | 4.7 s |
| **Chrome 159, GPU** | **3.2 s** (900 × 600) | |
| WebAssembly without a GPU, 512 × 512: 12 threads | 3.0 s | |
| 8 threads | 3.1 s | 3.3 s |
| 4 threads | 5.6 s | |
| 1 thread | 19 s | 20 s |

The network itself, 312 million weights at 1024 × 1024, takes 1.2 s of the GPU's time; at 512 × 512 it takes 0.25 s,
and 0.8 s on the CPU. Chrome takes longer because a
page can't use the 8 × 8 matrix instructions that attention and the matrix products run on natively. The small network
CutoutWorks used before took 0.6 s natively and 1.1 s on 12 WebAssembly threads: without a GPU, the better masks cost
time.

The most memory, on the 4000 × 3000 picture, was 1.2 GB on the CPU and 2.1 GB on the GPU, which shares the computer's
memory on a Mac. A 48-megapixel picture takes 0.9 GB in WebAssembly on 4 threads.

## Tests

`just cutoutworks check` runs the library and command line on drawn pictures whose true mask is known, damaged and
hostile files, one-pixel and 16,384 × 3 pictures, holds the GPU's masks to the CPU's, and runs both WebAssembly builds
under Node. `just cutoutworks browser` runs the page in a real
Chrome or Chromium.

## Licences

CutoutWorks, its engine and ImageWorks are MIT OR Apache-2.0. The network is not in this repository: everyone who uses
CutoutWorks fetches it from its authors. [LICENSE-weights](LICENSE-weights) goes with any copy of it you serve or ship
yourself, and the demo page shows it before it fetches.

The weights are [BiRefNet-V2-DIS5K](https://huggingface.co/ZhengPeng7/BiRefNet-V2-DIS5K)'s, MIT, with Meta's DINOv3
inside. The DINOv3 License allows commercial use, asks that its text goes with every copy, and rules out military,
weapons and some other uses. The photos the network was trained on, DIS5K, are for non-commercial research. Whether a
data set's terms reach a network trained on it is not settled; if that matters to you, ask a lawyer.
