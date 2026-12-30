# ImageWorks

Photos and pictures made ready for the web. ImageWorks takes a JPEG, PNG or WebP, turns it upright and shrinks it to fit
a box. You get a fresh JPEG, PNG or WebP with just the pixels and an optional RGB colour profile. Say how close it must
look to the original and it searches for a JPEG or lossy WebP that just reaches that, picture by picture. It runs
locally in Rust or as WebAssembly in a browser, so the original can stay on your device.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works.

## In a browser

`just imageworks wasm` builds `pkg/web/`; serve it at `./pkg/` beside your script. `just imageworks web` builds a demo
page into `dist/`: drop photos on it, choose a size and format, download the results one by one or
together in a .zip. `just imageworks browser` tests that page in Chromium; it needs Playwright and python3.

`just imageworks threads` builds `pkg-threaded/`, the same engine on every core, for pages that are cross-origin
isolated (served with `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp`).
Call `await initThreadPool(navigator.hardwareConcurrency)` once after `init()`, in a Worker, then `fit` as below.

```js
import init, { fit } from './pkg/imageworks_wasm.js';
await init();

const picture = fit(new Uint8Array(await file.arrayBuffer()), 1600, 1200, 'webp', { target: 'high' }, 'auto');
const ready = new File([picture.bytes], 'image.webp', { type: picture.mime });
console.log(picture.width, picture.height, picture.quality, picture.score, picture.targetMet);
picture.free();
```

The format is `jpeg`, `png`, `webp` (lossy) or `webp-lossless`. The quality is a number from 1 to 100, or `{ target }`
for automatic quality. PNG and lossless WebP take no notice of it.

## On the command line

```sh
just imageworks cli fit IMG_0042.jpg --width 1600 --height 1200 --format webp --target high --out ready.webp --json
```

The default is a 2048 × 2048 box and JPEG at quality 80. `--quality` and `--target` are for JPEG and lossy WebP. The
input can be a path, store id or `@name`. `fit` saves the result as `imageworks.image` in the [just-works
store](../../docs/store.md). Use `--no-store --out FILE` to write only the file. The JSON report includes upright source
and output dimensions, byte counts, orientation, profile status, the quality used, the score, whether it meets the
target, and the device.

## In Rust

```rust
let picture = imageworks::fit(&bytes, &imageworks::Options::default())?;
std::fs::write("ready.jpg", &picture.bytes)?;
```

To change pixels in between, `Picture::decode` reads a file into upright RGB or RGBA pixels under the same limits, and
its `encode` writes them with the same encoders. [CutoutWorks](../cutoutworks) does.

## Automatic quality

One quality number suits no two pictures: 80 is wasteful on one and visibly rough on another. Give a target instead.
ImageWorks codes the fitted picture, decodes the result, scores how close the two look, and searches for a quality
that reaches the target only just.

| Target | Score | What it means |
|---|---|---|
| `medium` | 50 | An average viewer sees differences but isn't bothered by them |
| `high` | 70 | Hard to notice without comparing |
| `very-high` | 80 | Hard to notice even when comparing |
| `visually-lossless` | 90 | No visible difference side by side |

Any number from 0 to 100 works too. The score is [SSIMULACRA2](https://github.com/cloudinary/ssimulacra2), which
was fitted to thousands of people's opinions of compressed pictures; the names and meanings are its authors'.

- The comparison is with the picture after resizing, never with the full-size original.
- The score in the report is always the score of the file you get, and when the target is met, one quality lower would
  miss it.
- If no quality the search tried reaches the target, you get the file at quality 100 and the report says the target
  wasn't met. Both formats store colour at half resolution, so sharp edges between strong colours can put a target out
  of reach. Our lossy WebP tops out at 88.6–90.3 on the five photos below, so `visually-lossless` usually needs JPEG or
  a lossless format.
- A transparent picture is judged on a dark and on a light background, and the worse score counts.
- Pictures under 8 pixels on a side are padded to 8 for scoring, where the metric is defined.
- The score reads the pixels as sRGB, whatever profile travels with them.

### What the search doesn't promise

The search tries a few qualities, not all 100. On photos the score rises with quality, and then the answer is the lowest
quality that will do: on the 24 Kodak pictures, at nine targets in both formats, its files were within 2% of the
smallest that trying all 100 found.

Faint grain on flat colour, as in a night sky or a scan of blank paper, breaks that rule. A low quality smooths the
grain away and can score higher than a middling one, and the score jumps up and down between them. So when fewer than a
quarter of a picture's 8 × 8 blocks have any real detail, the search climbs from quality 1 instead, in up to 16 steps,
to the first one that reaches the target. A lucky quality between two steps can still go unseen:

- Of 1,278 searches on 71 made-up pictures of grain, skies, text and busy patches (640 × 480), 29 gave a file more
  than 2% larger than the smallest that would do. The worst was 9.9 times its size (27.5 KB for 2.8 KB), where a narrow
  run of qualities cleared the target by a third of a point. The other 28 were at most 1.8 times.
- None of those called a reachable target missed. On smaller pictures we have seen it, where the best quality passed
  by less than half a point.
- A picture just over the quarter gets the ordinary search, with the same weakness.

Telling the two kinds apart takes 0.4–0.7 ms for a photo of 2048 × 1536 on every core (3 ms on one). The climb costs
less than the ordinary search when a low quality will do, and more when it won't: on three flat 2048 × 1536 pictures it
took 27–249 ms as JPEG and 33–561 ms as WebP, on a busy machine (load 6 to 19).

## What it does

1. Check that each box side is 1–16,384 pixels and quality is 1–100, or a target 0–100. Only JPEG and lossy
   WebP use it.
2. Identify JPEG, PNG or WebP from the file signature. Accept stills only and refuse CMYK JPEGs. A browser should
   run it in a Web Worker: a picture that still exhausts memory traps that Worker, not the page.
3. Check dimensions before decoding pixels. The limit is 50 megapixels, with a 512 MiB decoder allocation budget.
4. Read the EXIF orientation and ICC profile, then decode the picture.
5. Convert to 8-bit RGB, expanding grayscale and keeping alpha only if a pixel is transparent.
6. Keep an ICC profile only if it is an RGB profile (`acsp` signature, `RGB ` colour space) whose declared size
   and tag table agree with its bytes, so nothing rides after or between its tags; drop any other. Report `kept`,
   `dropped` or `none`. A kept profile is copied as it is: its description tags can still name a device or
   software, and a tag can hold text. A PNG profile over 64 KiB compressed is refused (it could inflate past the
   memory budget), and every WebP chunk must fit inside the file.
7. Refuse JPEG output for transparent pictures. PNG and both kinds of WebP keep alpha exactly. Lossy WebP doesn't
   keep the colour under wholly transparent pixels. Its sides are at most 16,383 pixels.
8. Fit the upright picture inside the box, keeping its proportions and rounding to the nearest pixel. Never enlarge.
   Swap the box axes for quarter turns so the resize can run on the stored pixels.
9. Shrink with Lanczos3 in gamma-encoded values, like sharp by default. Premultiply by alpha before filtering
   and divide it back out afterward.
10. Rotate or mirror the smaller picture as directed by EXIF.
11. Write progressive JPEG or lossy WebP, both with 4:2:0 sampling, PNG or lossless WebP. Only the accepted profile
    travels with the pixels. EXIF, XMP and comments stay behind.

## Speed

ImageWorks shares the work across cores with rayon natively and in the browser's `pkg-threaded/` build.

- **JPEG decoding** splits a baseline scan at restart markers and decodes the bands in parallel with zune-jpeg.
  Each band includes a row of context on either side when chroma is subsampled vertically.
  Without restart markers, workers start at guessed bit positions and keep the decoded coefficients.
  Starting at bit zero, the decoder follows the true stream until it meets a guessed start of a minimum coded
  unit (MCU). From there the two decodes agree on every boundary. The decoder corrects the DC predictors,
  continues through any gaps and reconstructs the rows in parallel with smooth chroma upsampling.
  Progressive JPEGs, separate scans and single-threaded builds use zune-jpeg directly. When the workers are
  already busy decoding separate pictures, they can also use zune-jpeg for each picture.
- **Lossy WebP decoding** (`src/vp8.rs`) overlaps reading prediction modes, decoding coefficients, reconstructing
  pixels and filtering edges. Each stage works on eight macroblock rows. The predictor keeps the unfiltered
  borders so the filter can change earlier rows safely. Most photos have one token partition, whose arithmetic
  decoder must read the coefficients in order. With several partitions, workers advance on a diagonal so each
  row can use the nonzero coefficient flags from the row above. The three planes filter separately, then
  workers interpolate chroma and convert rows to RGB. Compressed alpha uses image-webp's lossless decoder.
- **JPEG encoding** is our own (`src/jpeg.rs`). It follows libjpeg's arithmetic for colour conversion, 2×2 chroma
  averaging, the accurate integer DCT and per-scan optimal Huffman tables, and chooses the steps, the scans and what
  each block keeps itself (see [Smaller JPEGs](#smaller-jpegs)). Rows of MCUs transform in parallel, blocks are
  quantised in parallel, and each scan is modelled and coded in bands that each end their run of empty blocks, so the
  bands join without shared state. The band count depends on the picture, not the machine, so every
  machine and the WebAssembly build write the same bytes.
- **Lossy WebP encoding** (`src/vp8/encode.rs`) is our own. Each macroblock is coded every way that looks promising,
  exactly as a decoder will rebuild it, and the way with the least error for its price in bits is kept. Busy
  macroblocks get coarser steps, which hides the loss in texture. Each row of macroblocks runs a few columns behind
  the one above, so many rows advance at once. The coefficients go into eight partitions that are written, and can be
  read, in parallel (one below 1,024 macroblocks). The file is the same for any number of threads.
- **Scoring** (`src/score.rs`) streams bands of rows through nine-tap blurs on every core. It skips the maps to which
  the metric gives almost no weight, and combines two of its five blurs.
- **The quality search** works out what doesn't depend on quality once: the DCT for JPEG, the colour planes and alpha
  for WebP, the smaller scales of the original. Each try quantises and rebuilds the pixels without writing a file. It
  starts from what an average photo needs and took 2.7 tries on average for 11 targets on the five photos below. A
  mostly flat picture is climbed from quality 1 instead (see above).
- **PNG encoding** (`src/png.rs`) filters bands of rows in parallel (each row by the filter with the smallest sum
  of absolute values) and deflates them at zlib level 6, each primed with the 32 KiB before it and ended on a sync
  flush, so they join into one stream (pigz's method).
- **Resizing** is fast_image_resize on every core, and the EXIF turn runs a row per task.

The tables from here to "Smaller JPEGs", and the counts of searches above, were measured with the JPEG encoder before
that change. At quality 80 its files were about a quarter larger and took about as long.

The photos are Wikimedia Commons originals (12–42 MP camera JPEGs); the 4:2:0, PNG and WebP inputs were made from them
with sharp. Measured on an Apple M2 Max (12 cores), fitting into 2048 × 2048 as JPEG quality 80, median of 9 runs. Load
average was 1.5–3.7 in the original comparison and 6.1 when timing the new decoder on the two pictures without markers.
sharp 0.35.6 (libvips 8.18.8, libjpeg-turbo-compatible mozjpeg build) with the same settings: `rotate()`, Lanczos3,
progressive 4:2:0 with optimised coding. Size and SSIMULACRA2 (higher is better) against Pillow's Lanczos of the same
picture, a third resizer:

| Photo | ImageWorks before | ImageWorks now | sharp | sharp, mozjpeg |
|---|---|---|---|---|
| Garden, 12 MP 4:4:4, restart markers | 92 ms, 825 kB, 71.8 | **22 ms**, 737 kB, 73.2 | 128 ms, 737 kB, 71.6 | 369 ms, 652 kB, 70.9 |
| Lake, 12 MP 4:4:4, restart markers | 113 ms, 800 kB, 74.1 | **27 ms**, 729 kB, 75.1 | 152 ms, 729 kB, 74.9 | 387 ms, 612 kB, 72.5 |
| Garden as a phone saves it: 4:2:0, turned, no markers | 78 ms, 819 kB, 72.8 | **19 ms**, 736 kB, 74.3 | 107 ms, 736 kB, 72.8 | 354 ms, 647 kB, 72.3 |
| Ibex, 42 MP 4:4:4, restart markers | 200 ms, 291 kB, 75.7 | **49 ms**, 258 kB, 76.5 | 201 ms, 256 kB, 76.1 | 315 ms, 212 kB, 73.9 |
| Ibex, 42 MP 4:2:0, no markers | 127 ms, 288 kB, 76.0 | **36 ms**, 256 kB, 76.6 | 118 ms, 253 kB, 76.4 | 230 ms, 209 kB, 74.1 |
| Lake as a 28 MB PNG | 106 ms, 797 kB, 74.1 | **85 ms**, 726 kB, 75.1 | 170 ms, 726 kB, 74.9 | 405 ms, 609 kB, 72.5 |
| Forest as a lossy WebP | 382 ms | **164 ms** | 223 ms | 416 ms |
| Garden to PNG | 336 ms, 5.37 MB | **39 ms**, 5.35 MB | 183 ms, 5.40 MB | |

For the phone photo and the 4:2:0 ibex, parallelising the continuous scan cut decoding alone from 39.9 to
6.5 ms and from 93.5 to 15.1 ms respectively. In batches of 24, throughput went from 77.8 to 77.9 and from
40.0 to 39.3 pictures per second. On one core the whole jobs still took 105 and 192 ms.

With 24 copies of the original garden photo, ImageWorks processed 70.5 pictures per second, up from 69.2.
In the original comparison sharp processed 57 with 12 libuv threads. One core took about 114 ms per job.

In Chromium (headless shell, same machine), the garden photo: `pkg-threaded/` 28 ms, `pkg/` (one thread) 173 ms (166 ms
before), and the canvas route (`createImageBitmap`, `drawImage` with high smoothing, `convertToBlob` at 0.8) 130 ms for
a 727 kB file scoring 67.0. The 42 MP ibex: 62 ms threaded, 268 ms by canvas. The phone-style photo without restart
markers: 25 ms threaded (82 ms before this decoder), 130 ms by canvas. Lossy WebP (garden q80, forest q90): 128 and 206
ms threaded, 187 and 263 ms by canvas.

For lossy WebP, the same M2 Max decoded the four single-partition files below. Each pair shows the change
from image-webp 0.2.5 to the VP8 decoder. Times are medians of nine runs after warm-up, seven for sharp.
Throughput is the median of five batches of 24. One-minute load averages ranged from 2.4 to 7.1.
The transparent lake uses PNG output at compression level 6. For the decode comparison, we called
`WebPDecodeRGB` or `WebPDecodeRGBA` directly in sharp's bundled libwebp 1.6.0.

| WebP photo | Decode, ms | libwebp, ms | Whole job, ms | sharp, ms | Whole job on one core, ms | Pictures/s |
|---|---|---|---|---|---|---|
| Forest, 12 MP, q90 | 369.0 → 151.8 | 192.6 | 382.4 → **163.5** | 223.2 | 426.9 → 272.5 | 21.0 → 26.9 |
| Garden, 12 MP, q80 | 258.6 → 89.6 | 122.0 | 271.0 → **100.5** | 160.3 | 313.4 → 199.6 | 28.1 → 39.0 |
| Ibex, 42 MP, q80 | 481.2 → 96.4 | 155.4 | 504.5 → **115.9** | 156.9 | 579.5 → 329.9 | 14.5 → 21.8 |
| Lake, 4 MP, alpha | 99.1 → 36.0 | 48.5 | 127.6 → **64.5** | 262.7 | 295.2 → 257.6 | 30.1 → 33.1 |

### Lossy WebP and automatic quality

Five Wikimedia Commons camera originals (12 and 38 MP) fitted into 2048 × 2048, on an Apple M2 Max (12 cores), median of
9 runs with load averages of 3.3 to 4.6. These are not all the files of the tables above. libwebp 1.6 and mozjpeg
are sharp 0.35.6's; webp-lossy 0.2.0 is the pure-Rust encoder we would otherwise have used, at method 2. All three
use one thread.

Encoding the fitted pixels at quality 80:

| Photo | ImageWorks | ImageWorks, one core | libwebp, effort 4 | effort 6 | webp-lossy | mozjpeg |
|---|---|---|---|---|---|---|
| Garden | **24 ms** | 184 ms | 273 ms | 684 ms | 327 ms | 341 ms |
| Ibex | **25 ms** | 157 ms | 220 ms | 450 ms | 275 ms | 241 ms |

File size at the same SSIMULACRA2 score, against libwebp at effort 4 (its default). The five photos were used to tune
the encoder. The 24 [Kodak](https://r0k.us/graphics/kodak/) pictures (768 × 512) were not. We tuned for the score we
measure by, so another metric would show a smaller lead.

| Score | Five photos | Kodak | libwebp effort 6, Kodak | webp-lossy, Kodak | mozjpeg, Kodak | Our JPEG, Kodak |
|---|---|---|---|---|---|---|
| 50 | −13.2% | −16.4% | −6.8% | −6.9% | −1.0% | +20.4% |
| 60 | −11.2% | −12.6% | −6.4% | −4.7% | −1.4% | +14.6% |
| 70 | −9.1% | −10.1% | −5.8% | −3.7% | −0.2% | +12.8% |
| 80 | −3.5% | −3.2% | −3.6% | +0.6% | +3.1% | +11.5% |
| 85 | −4.1% | −1.5% | −3.1% | +0.4% | +3.0% | +8.6% |
| Mean of 50 to 85 | **−7.7%** | **−7.8%** | −5.0% | −2.0% | +0.9% | +13.0% |

On the five larger photos mozjpeg is the smallest at −8.6%, and our own JPEG is at +1.9%. At high scores libwebp's
effort 6 matches or beats us.

The whole job from the camera JPEG, milliseconds on every core (on one core):

| Photo | JPEG q80 | WebP q80 | JPEG for 70 | WebP for 70 | Quality found, JPEG and WebP | WebP for 80 |
|---|---|---|---|---|---|---|
| Garden, 12 MP | 22 (101) | 42 (268) | 54 (276) | 198 (1278) | 71, 64 | 117 |
| Lake, 12 MP | 22 (98) | 39 (242) | 55 (273) | 136 (842) | 69, 74 | 110 |
| Ibex, 38 MP | 51 (300) | 72 (437) | 74 (417) | 152 (883) | 67, 72 | 126 |
| Forest, 12 MP | 24 (135) | 42 (287) | 77 (401) | 215 (1354) | 64, 58 | 111 |
| Tarn, 12 MP | 18 (90) | 34 (224) | 76 (388) | 162 (1001) | 65, 72 | 77 |

A fixed-quality JPEG took 24, 24, 55, 34 and 21 ms before this work, and writes the same bytes as before. In
batches of 24 garden photos we make 64 JPEGs, 30 WebPs, or 6.6 WebPs that score 70, per second.

One comparison of two 2048 × 1536 pictures takes 9.3 ms (52 ms on one core). The ssimulacra2 crate takes 244 ms and
fast-ssim2 80 ms.

In Chromium 159 (headless shell, load 5) the same jobs took, on 12 threads and on one:

| Photo | JPEG q80 | WebP q80 | JPEG for 70 | WebP for 70 |
|---|---|---|---|---|
| Garden | 30, 148 ms | 49, 309 ms | 84, 420 ms | 253, 1565 ms |
| Lake | 29, 146 ms | 46, 280 ms | 85, 415 ms | 200, 1022 ms |
| Ibex | 68, 443 ms | 88, 583 ms | 106, 646 ms | 187, 1120 ms |

The WebAssembly grew from 1,424,187 to 1,704,982 bytes (480,205 to 578,005 gzipped).

### Smaller JPEGs

Rounding every coefficient to the nearest step wastes bits: a lone 1 far out in a block can cost ten of them and change
nothing you would see. `src/jpeg/trellis.rs` prices every symbol by how often the picture uses it, then finds, for each
block, the values with the least error and bits together (rate-distortion optimisation by dynamic programming, known as
trellis quantisation). A bit has to earn more in a busy block, where an error shows less. Two things around it changed
too: the steps, fine for slow changes and coarse for fast ones, and the scans, which send each coefficient whole.

The steps and prices were fitted on 29 pictures with SSIMULACRA2, the score we search by. The table is for 32 others
of 0.4 to 2.6 MP: 27 photos and a wallpaper that come with macOS, and four paintings. It gives the size at the same
SSIMULACRA2 score, against mozjpeg as sharp 0.35.6 runs it:

| Score | ImageWorks before | ImageWorks now | Now against before |
|---|---|---|---|
| 50 | +25.4% | **−12.3%** | −30% |
| 60 | +21.9% | **−9.6%** | −26% |
| 70 | +17.6% | **−7.8%** | −22% |
| 80 | +13.3% | **−6.7%** | −18% |
| 85 | +9.5% | **−7.9%** | −16% |

Metrics we didn't fit to are less kind. The same pictures at the same reading of each, at five levels from low to high
quality, against mozjpeg:

| Metric | ImageWorks before | ImageWorks now |
|---|---|---|
| Butteraugli, 3-norm | +28, +20, +16, +11, +6% | +5, +4, +3, 0, −2% |
| DSSIM | +24, +18, +14, +12, +11% | −3, −2, −1, −2, −1% |
| PSNR | +22, +18, +16, +13, +9% | +5, +3, 0, −3, −6% |

So the files are smaller than before by every measure, and against mozjpeg they are smaller by the score we use and
about level by the others. On three made-up pages of text and flat shapes our files are 3–14% larger than mozjpeg's by
DSSIM at all but the highest quality (7–32% before), probably because it also softens the ringing around
letters. Use PNG or lossless WebP there.

A quality number means nearly what it did: 80 scores about one point lower than before, in a fifth fewer bytes.

Near the top the steps between quality numbers are coarse, so a target of 90 can come out larger than before on a single
picture, when the number that used to reach it now just misses. That happened in 10 of 64 tries (the same 32 pictures,
fitted into 512 × 512 and into 2048 × 2048), by up to 15%, and on a 512 × 512 portrait by 27% (quality 98 became 99).

Whole jobs on an Apple M2 Max from two 12 MP JPEGs into 2048 × 2048, medians of 9 runs (5 on one core, 6 in Node), load
4 to 7 (10 in Node):

| Job | Building, before | now | Hills, before | now |
|---|---|---|---|---|
| Quality 80 | 22.5 ms, 544 kB | 22.7 ms, 428 kB | 21.4 ms, 91 kB | 17.9 ms, 85 kB |
| Quality 80, one core | 83 ms | 109 ms | 64 ms | 77 ms |
| Quality 98 | 22 ms, 1479 kB | 32 ms, 1393 kB | 17 ms, 527 kB | 22 ms, 396 kB |
| Target 70 | 76 ms, 365 kB | 66 ms, 280 kB | 207 ms, 57 kB | 244 ms, 42 kB |
| Target 90 | 93 ms, 913 kB | 144 ms, 842 kB | 237 ms, 260 kB | 321 ms, 195 kB |
| Quality 80, WebAssembly, one thread | 123 ms | 150 ms | 96 ms | 111 ms |

The WebAssembly grew by 16 KB (5 KB gzipped).

`cargo run --release -p imageworks --example bench -- FILE...` times `fit` (`--quality Q` or `--target T`, `--batch N`
for throughput).

## Devices

Every job runs on the CPU: `--device auto` and `cpu` report the CPU and why, and `--device gpu` is an error.
Decoding and encoding are entropy coding, which is CPU work; only resizing could move to the GPU, and opening a GPU
device takes 42–83 ms on an M2 Max, longer than the whole job on every core (about 25 ms for a 12 MP photo).

Scoring would suit a GPU. But the 2.7 comparisons of an average search take about 25 ms on every core, less than opening
the device, before any pixels are uploaded or sums read back. The rest of a WebP try is choosing modes, where each
macroblock waits for its neighbours.

## Tests

Run `just check` in this folder. Rust tests cover sizing, all eight orientations, metadata, colour profiles,
transparency, unsupported inputs, truncation, corruption and image quality. Both parallel JPEG decoders are
checked against one zune-jpeg decode for 4:4:4, 4:2:2, 4:2:0 and grey. Without restart markers the largest observed
RGB channel difference was zero and the tests allow one level. The JPEG encoder must decode to the same
pixels in any number of bands and match jpeg-encoder's PSNR. Its quantisation is checked against every other choice on
400 blocks, and on a made-up scene its files must be under 75% of jpeg-encoder's at the same score (67% was the
worst). The PNG encoder must round-trip exactly in any number of bands. Node compares the WebAssembly output byte for
byte with the release CLI on all eight pictures in `crates/imageworks/tests/data/`.

The VP8 tests compare the padded Y, U and V planes and alpha exactly with image-webp. The largest measured
RGB difference was zero on the fixtures and four photos. The tests allow one level per colour channel.
They generate extra sizes with image-webp and exercise all four alpha filters on raw and compressed data.

The five lossy fixtures are synthetic. sharp 0.35.6 encoded `odd.webp` (257 × 145) and `fade.webp`
(47 × 33) at WebP quality 78. The RGB channels are `7*x+y`, `11*y` and `x*y`, each modulo 256.
The fade adds alpha `5*x+y` modulo 256. FFmpeg encoded one `testsrc2` frame per remaining fixture with
`-c:v libvpx -slices N -b:v 1M -f ivf`. The VP8 payload after the 32-byte IVF header and 12-byte frame
header was wrapped in a WebP RIFF chunk with even padding.

| File | Size | Slices | Coverage |
|---|---|---|---|
| `simple.webp` | 98 × 66 | 2 | Simple loop filter (`-profile:v 1 -qmin 35 -qmax 45 -crf 40`) |
| `narrow.webp` | 18 × 146 | 4 | More partitions than macroblock columns |
| `eight.webp` | 258 × 194 | 8 | All partitions and a partial final band |

The lossy WebP encoder must predict exactly what our decoder and image-webp make of its files, plane by plane. The
search is run on flat, grey, noisy, transparent and one-pixel pictures, for targets from 0 to 100: the file must be the
one that quality writes, its reported score must be what a separate decode scores, and the quality below it must miss.
The metric is held against a plain 64-bit version of its formulas: the largest difference was 0.002 and the tests allow
0.01. (The ssimulacra2 crate works in 32 bits with a recursive filter whose rounding adds up: on a photo with a smooth
sky, at a score near 90, it reads 1.7 lower than the 64-bit version.)

Flat pictures with faint grain are held against all 100 qualities: the file must be under 1.5 times the smallest that
would do (1.37 was the worst), and a target may only be called missed when no quality passes it by half a point.

By hand, libwebp decoded our files to the same pixels as our decoder at qualities 1, 30 and 100 and for a target, from 1
× 40 to 16,383 pixels wide and 50 megapixels of noise. Chromium decoded what the page made. On Linux x86,
libwebp 1.6 read about 175 more awkward files of ours, with exact alpha. There, 50 megapixels of noise needed 681 MB
of memory at a fixed quality and 1,428 MB with a target.

## Third-party code

The JPEG encoder in `src/jpeg.rs` follows the Independent JPEG Group's libjpeg (its forward DCT, colour conversion,
quality scale, progressive coding and Huffman table construction). Its trellis quantisation, steps and scans are our
own, written from the published idea and not from mozjpeg's code. The baseline decoder in `src/baseline/pixels.rs`
also follows libjpeg's accurate integer inverse DCT and chroma upsampling.
This software is based in part on the work of the Independent JPEG Group.
See the [IJG licence](https://github.com/vstroebel/jpeg-encoder/blob/main/LICENSE-IJG).

The VP8 decoder and tables in `src/vp8.rs` and `src/vp8/` are adapted from
[image-webp 0.2.5](https://github.com/image-rs/image-webp). Copyright the image-webp contributors.
Licensed under [MIT](LICENSE-image-webp) OR [Apache-2.0](../../LICENSE-APACHE).

The lossy WebP encoder's rate-distortion choices, segments and quality scale follow
[webp-lossy 0.2.0](https://crates.io/crates/webp-lossy). Copyright (c) 2026 Alakazam Labs.
Licensed under [MIT](LICENSE-webp-lossy) OR [Apache-2.0](../../LICENSE-APACHE).

The metric in `src/score.rs` takes its constants and formulas from
[ssimulacra2 0.5.1](https://github.com/rust-av/ssimulacra2), a port of Cloudinary's SSIMULACRA2.
Copyright (c) 2022-2022, the rav1e contributors. Licensed under [BSD-2-Clause](LICENSE-ssimulacra2).
