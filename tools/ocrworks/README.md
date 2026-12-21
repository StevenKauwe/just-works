# OCRWorks

The text in a photo or scan, read on the device (OCR). OCRWorks takes a JPEG, PNG or WebP and gives back its text in
lines and words, each with its box, in Rust natively and in a browser as WebAssembly: a picture someone picks never
has to leave their machine to be read. No server, no service, no upload.

Finding and reading text is [ocrs](https://github.com/robertknight/ocrs) on
[rten](https://github.com/robertknight/rten) (both MIT OR Apache-2.0, pure Rust): two small neural networks, 12 MB
together. OCRWorks adds pinned and checked weights, safe decoding, photos turned upright, clean edges on small
pictures, and one result shape for Rust, JavaScript and the command line.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea. The
networks' weights have their own licence (below).

## In a browser

```js
import init, { Engine } from './pkg/ocrworks_wasm.js';
await init();

const get = async (url) => new Uint8Array(await (await fetch(url)).arrayBuffer());
const engine = new Engine(await get('weights/text-detection.onnx'), await get('weights/text-recognition.onnx'));

const page = engine.read(new Uint8Array(await file.arrayBuffer())); // throws an Error saying why it can't be read
console.log(page.text);
for (const { text, bbox, words } of page.lines) console.log(text, bbox.x, bbox.y, bbox.width, bbox.height, words);
```

`readRgba(width, height, pixels)` reads a canvas's pixels instead of a file. Reading takes seconds on a full page, so
run it in a Web Worker, as [site/worker.js](site/worker.js) does.

`just ocrworks wasm` builds `pkg/web/` (4.2 MB of WebAssembly, 1.3 MB gzipped; it needs 128-bit SIMD, which every
browser has had since 2023). Serve the two weight files yourself, beside the page: `just ocrworks cli weights`
downloads them pinned and prints where they are, and `new Engine` refuses any other bytes. `just ocrworks web` builds
a demo page with everything in `dist/`: drop a picture on it, see the lines found, copy the text.

## On the command line

```sh
just ocrworks cli read notice.jpg            # the text, a line of output for each line found
just ocrworks cli read notice.jpg --json     # with every line's and word's box
just ocrworks cli weights                    # fetch the networks (once) and print their paths
```

The input can be a path, store id or `@name`. The networks are downloaded once into the
[just-works store](../../docs/store.md)'s cache.

## In Rust

```rust
let engine = ocrworks::Engine::new(std::fs::read(detection)?, std::fs::read(recognition)?)?;
let page = engine.read(&ocrworks::Image::decode(&std::fs::read("notice.jpg")?)?)?;
println!("{}", page.text());
```

## What it does

1. Refuse an image over 64 MiB, 40 million pixels or 16,384 pixels a side, from its header, before decoding it.
2. Decode it, turn it upright by its EXIF orientation and lay transparency on white. Boxes are in the upright image's
   pixels.
3. Grow an image smaller than the detection network's input (600 × 800) to that size in the average colour of its
   border. ocrs would pad it with black, and the network reads the edge that makes as letters, even on a blank page.
4. Find words, group them into lines in reading order, and read each line.

## What it can't do yet

- **Other alphabets, and accents.** The networks know printable ASCII: English, and digits and punctuation.
- **Handwriting.** Untested; expect little of it.
- **Small text in a big picture.** Detection sees the whole picture at 600 × 800, so text that is tiny next to the
  picture is missed: crop first.
- **Knowing noise from text.** Film grain and hard edges can come out as extra lines of a letter or two. They are kept,
  because a line can really be one letter.
- **Text turned on its side** when the file doesn't say so. A few degrees of tilt are fine.

## How it compares

Against [tesseract.js](https://github.com/naptha/tesseract.js) 7.0.0 as it comes, on pages made up for this, both as
WebAssembly under Node on an Apple M2 Max (best of 3, load average 3 to 21):

| | OCRWorks | tesseract.js |
|---|---|---|
| 16 clean pages, 18 to 80 px, 1 to 12 megapixels: words right of 13,913 | 98.0% | **99.8%** |
| a clean 1700 × 2200 page of 472 words | 9.6 s | **2.8 s** |
| 6 pages like phone photos (tilt or slant, shadow, noise, blur): words right of 1,247 | **68%** | 14% |
| one of those, 1800 × 2400 | **3.7 to 6.1 s** | 11 to 29 s |
| to download, gzipped | 13 MB | **4 MB** |

So take tesseract.js for clean scans and screenshots in a browser, and OCRWorks for photos, or natively from Rust.

## Speed

rten runs on the CPU only, so there is no GPU path; `--device gpu` says so. Natively it uses every physical core
(on a Mac, the performance cores: 8 of an M2 Max's 12). The WebAssembly build runs on one; SIMD makes it 2 to 4 times
as fast as without. On the same machine a 760 × 330 card takes 0.1 s natively and 0.8 s in WebAssembly, the 472-word
page 0.6 to 1.5 s and 9.6 s, and a 3000 × 4000 page of 1,535 words 1.3 s and 17 s. Threads in WebAssembly are the next
step ([IDEAS.md](../../IDEAS.md)). The WebAssembly build finds the same lines and boxes as the native one
(`scripts/test-wasm.mjs`).

## Licences

OCRWorks, ocrs and rten are MIT OR Apache-2.0. The networks' weights are the ocrs project's, CC BY-SA 4.0: they are
not in this repository, and [LICENSE-weights](LICENSE-weights) goes with any copy you serve or ship
(`just ocrworks web` puts it beside them). The test images are made up, drawn by `scripts/make-samples.py`.
