# OCRWorks

The text in a photo or scan, read on the device (OCR). OCRWorks takes a JPEG, PNG or WebP and gives back its text in
lines and words, each with its box, in Rust natively and in a browser as WebAssembly: a picture someone picks never
has to leave their machine to be read. No server, no service, no upload.

Two small neural networks of [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) (Apache-2.0) find and read the text,
10 MB together, run by [rten](https://github.com/robertknight/rten) (MIT OR Apache-2.0, pure Rust). OCRWorks is what goes
around them: pinned and checked weights, safe decoding, text found at any angle, words boxed by their own ink, lines put
in reading order, and one result shape for Rust, JavaScript and the command line.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea. The
networks' weights have their own licence (below).

## In a browser

```js
import init, { Engine } from './pkg/ocrworks_wasm.js';
await init();

const get = async (url) => new Uint8Array(await (await fetch(url)).arrayBuffer());
const engine = new Engine(await get('weights/text-detection.onnx'), await get('weights/text-recognition.onnx'));

const page = engine.read(new Uint8Array(await file.arrayBuffer())); // throws when it can't be read
console.log(page.text);
for (const { text, confidence, bbox, words } of page.lines) console.log(text, confidence, bbox, words);
```

Every line and word has its `text`; its `confidence`, from 0 to 1; its `bbox`, `{x, y, width, height}` in the picture's
pixels; and its `corners`, `[x, y]` each, top left, top right, bottom right, bottom left *as it reads*, which fit text that
is tilted or turned. `page.turned` says how far the page is turned clockwise: 0, 90, 180 or 270.

A picture that can't be read throws an Error whose `kind` says why, to word as you like: `not-image` (not a PNG, JPEG or
WebP), `damaged`, or `bytes` or `size` (over `limits()`, which gives `{bytes, pixels, side}`).

`readRgba(width, height, pixels)` reads a canvas's pixels instead of a file. Reading takes seconds on a full page, so
run it in a Web Worker, as [site/worker.js](site/worker.js) does.

`just ocrworks wasm` builds `pkg/web/` (2.8 MB of WebAssembly, 0.9 MB gzipped; it needs 128-bit SIMD, which every
browser has had since 2023). Serve the two weight files yourself, beside the page: `just ocrworks cli weights`
downloads them pinned and prints where they are, and `new Engine` refuses any other bytes. `just ocrworks web` builds
a demo page with everything in `dist/`: choose, drop or paste a picture, see the lines found, copy the text.
`just ocrworks browser` tests that page in Chromium; it needs Playwright
([scripts/test-browser.mjs](scripts/test-browser.mjs) says how it is found).

### On every core

`just ocrworks threads` builds `pkg-threaded/` (3.6 MB, 1 MB gzipped), the same engine on several threads, for pages
that are cross-origin isolated (served with `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy:
require-corp`). Start its threads once, in a Worker, before making an `Engine`; everything else is the same, and
`page.device.threads` says how many ran. A page that may not be isolated picks when it loads:

```js
const threads = Math.min(navigator.hardwareConcurrency ?? 1, 32);
const threaded = globalThis.crossOriginIsolated && threads > 1;
const { default: init, Engine, initThreadPool } =
  await import(threaded ? './pkg-threaded/ocrworks_wasm.js' : './pkg/ocrworks_wasm.js');
await init();
if (threaded) await initThreadPool(threads);
```

Serve all of `pkg-threaded/`, its `snippets/` folder included: that is the script its threads start from.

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
3. Find the text, on the picture shrunk to 2,400 pixels if its longest side is more: each piece of a line with the angle
   it lies at.
4. Tell which way up the page is, by reading a few pieces both ways.
5. Read each piece drawn level. Lines the network is less than half sure of are left out: that is how noise and patterns
   read.
6. Fit each word's box to its ink, and put the lines in order: columns one after the other, the cells of a table row by
   row.

## What it can't do yet

- **Other alphabets.** The networks know the Latin one with its accents, digits and punctuation: not Greek, Cyrillic,
  Arabic, Chinese and so on.
- **Handwriting.** Untested; expect little of it.
- **Some accents.** Czech ď and ť tend to come out as d' and t', and ź now and then as ż. It isn't told the language, so
  it can't guess from it either.
- **Speed on one core.** A dense page takes four to five times as long as with tesseract.js in a browser on one thread
  (below).
- **Text in curves**, as on a round label. Untested; each piece is read as if it lay straight.

## How it compares

Against [tesseract.js](https://github.com/naptha/tesseract.js) 7.0.0, which was told each page's language, and the networks
OCRWorks had before, on 69 pages made up for this, about 52,000 words: 150, 200 and 300 dpi, grey and 1-bit, 8 to 12 pt,
five typefaces. The share of the words that were found, letter for letter:

| | OCRWorks | tesseract.js | before |
|---|---|---|---|
| clean scans, 200 and 300 dpi | **99.8%** | **99.8%** | 98.0% |
| clean scans, 150 dpi | **98.6%** | 98.2% | 93.7% |
| tilted up to 3°, noisy, faint, strongly compressed; columns, tables | **99.9%** | 98.8% | 96.5% |
| Czech, French, German, Polish, Spanish | 97.9% | **98.9%** | 41.5% |
| like a phone photo: shadow, slant, blur (2 pages) | **99.9%** | 18% | 78.6% |
| all pages, and in reading order | **99.3%** | 95.7% | 87.4% |

A word's box ends within 0.4 pt of the truth sideways and 0.3 pt up and down for half the words, and within 0.8 and 0.7 pt
for 95 in 100.

As WebAssembly on one core, under Node on an Apple M2 Max (best of 2 or more, load average 4 to 8):

| | OCRWorks | tesseract.js |
|---|---|---|
| a clean 1700 × 2200 page of 696 words | 14.6 s | **3.2 s** |
| a page like a phone photo, 609 words | 12.5 s | **4.9 s** (and reads few of them) |
| to download, gzipped | 10 MB | **4 MB** |

So take tesseract.js for clean pages when only one core is to be had, and OCRWorks for photos, tilted pages and tables,
natively from Rust, or in a browser on [every core](#on-every-core), where with eight of them it is the faster on clean
pages too.

## Speed

rten runs on the CPU only, so there is no GPU path; `--device gpu` says so. Nearly all the time is the recognition
network's own arithmetic, so it grows with the amount of text, not with the picture. Natively it uses every physical core
(on a Mac, the performance cores: 8 of an M2 Max's 12). In a browser `pkg/web/` runs on one core and `pkg-threaded/` on as
many as it is given. The same pages on the same machine (best of 3, under Node):

| | natively | one core | 4 threads | 8 | 12 |
|---|---|---|---|---|---|
| 1700 × 2200 page, 696 words | 1.4 s | 14.6 s | 4.3 s | 2.6 s | 2.5 s |
| page like a photo, 609 words | 1.2 s | 12.5 s | 3.8 s | 2.4 s | 2.3 s |

Reading the first takes about 1 GB of memory natively. Pieces are read in batches of a fixed size, so a page with more
text takes longer, not more memory. The WebAssembly builds find the same lines and boxes as the native one
(`scripts/test-wasm.mjs`, `scripts/test-threads.mjs`).

## Licences

OCRWorks and rten are MIT OR Apache-2.0. The networks are PaddleOCR's, Apache-2.0: they are not in this repository, and
[LICENSE-weights](LICENSE-weights) goes with any copy you serve or ship (`just ocrworks web` puts it beside them). The test
images are made up, drawn by `scripts/make-samples.py`.
