# ImageWorks

Photos and pictures made ready for the web. ImageWorks takes a JPEG, PNG or WebP, turns it upright and shrinks it
to fit a box. You get a fresh JPEG, PNG or lossless WebP with just the pixels and an optional RGB colour profile.
It runs locally in Rust or as WebAssembly in a browser, so the original can stay on your device.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works.

## In a browser

`just imageworks wasm` builds `pkg/web/`; serve it at `./pkg/` beside your script. `just imageworks web` builds a demo page
into `dist/`: drop photos on it, choose a size and format, download the results.

`just imageworks threads` builds `pkg-threaded/`, the same engine on every core, for pages that are cross-origin
isolated (served with `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp`).
Call `await initThreadPool(navigator.hardwareConcurrency)` once after `init()`, in a Worker, then `fit` as below.

```js
import init, { fit } from './pkg/imageworks_wasm.js';
await init();

const picture = fit(new Uint8Array(await file.arrayBuffer()), 1600, 1200, 'webp', 80, 'auto');
const ready = new File([picture.bytes], 'image.webp', { type: picture.mime });
console.log(picture.width, picture.height, picture.profile, picture.device);
picture.free();
```

## On the command line

```sh
just imageworks cli fit IMG_0042.jpg --width 1600 --height 1200 --format jpeg --quality 80 --out ready.jpg --json
```

The default is a 2048 × 2048 box and JPEG at quality 80. The input can be a path, store id or `@name`.
`fit` saves the result as `imageworks.image` in the [just-works store](../../docs/store.md).
Use `--no-store --out FILE` to write only the file. The JSON report includes upright source and output dimensions,
byte counts, orientation, profile status and the device used.

## In Rust

```rust
let picture = imageworks::fit(&bytes, &imageworks::Options::default())?;
std::fs::write("ready.jpg", &picture.bytes)?;
```

## What it does

1. Check that each box side is 1–16,384 pixels and quality is 1–100. Only JPEG uses quality.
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
7. Refuse JPEG output for transparent pictures. PNG and WebP preserve transparency.
8. Fit the upright picture inside the box, keeping its proportions and rounding to the nearest pixel. Never enlarge.
   Swap the box axes for quarter turns so the resize can run on the stored pixels.
9. Shrink with Lanczos3 in gamma-encoded values, like sharp by default. Premultiply by alpha before filtering
   and divide it back out afterward.
10. Rotate or mirror the smaller picture as directed by EXIF.
11. Write progressive JPEG with 4:2:0 sampling, PNG or lossless WebP. Only the accepted profile travels with the
    pixels. EXIF, XMP and comments stay behind.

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
- **JPEG encoding** is our own (`src/jpeg.rs`) and follows libjpeg's arithmetic: its colour conversion, 2×2 chroma
  averaging, accurate integer DCT, quantisation, `jpeg_simple_progression` scan script and per-scan optimal Huffman
  tables. Decoded, our files are pixel for pixel libjpeg-turbo's at the same quality, and within 0.1% of its size.
  Rows of MCUs transform in parallel; each scan is modelled and coded in bands that each end their run of empty
  blocks, so the bands join without shared state. The band count depends on the picture, not the machine, so every
  machine and the WebAssembly build write the same bytes.
- **PNG encoding** (`src/png.rs`) filters bands of rows in parallel (each row by the filter with the smallest sum
  of absolute values) and deflates them at zlib level 6, each primed with the 32 KiB before it and ended on a sync
  flush, so they join into one stream (pigz's method).
- **Resizing** is fast_image_resize on every core, and the EXIF turn runs a row per task.

The photos are Wikimedia Commons originals (12–42 MP camera JPEGs); the 4:2:0, PNG and WebP inputs were made from
them with sharp. Measured on an Apple M2 Max (12 cores), fitting into 2048 × 2048 as JPEG quality 80,
median of 9 runs. Load average was 1.5–3.7 in the original comparison and 6.1 when timing the new decoder
on the two pictures without markers. sharp 0.35.6 (libvips 8.18.8, libjpeg-turbo-compatible mozjpeg build) with the same settings:
`rotate()`, Lanczos3, progressive 4:2:0 with optimised coding. Size and SSIMULACRA2 (higher is better) against
Pillow's Lanczos of the same picture, a third resizer:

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

In Chromium (headless shell, same machine), the garden photo: `pkg-threaded/` 28 ms, `pkg/` (one thread) 173 ms (166
ms before), and the canvas route (`createImageBitmap`, `drawImage` with high smoothing, `convertToBlob` at 0.8)
130 ms for a 727 kB file scoring 67.0. The 42 MP ibex: 62 ms threaded, 268 ms by canvas. The phone-style photo without
restart markers: 25 ms threaded (82 ms before this decoder), 130 ms by canvas. Lossy WebP (garden q80, forest q90): 128 and 206 ms
threaded, 187 and 263 ms by canvas.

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

`cargo run --release -p imageworks --example bench -- FILE...` times `fit` (`--batch N` for throughput).

## Devices

Every job runs on the CPU: `--device auto` and `cpu` report the CPU and why, and `--device gpu` is an error.
Decoding and encoding are entropy coding, which is CPU work; only resizing could move to the GPU, and opening a GPU
device takes 42–83 ms on an M2 Max, longer than the whole job on every core (about 25 ms for a 12 MP photo).

## Tests

Run `just check` in this folder. Rust tests cover sizing, all eight orientations, metadata, colour profiles,
transparency, unsupported inputs, truncation, corruption and image quality. Both parallel JPEG decoders are
checked against one zune-jpeg decode for 4:4:4, 4:2:2, 4:2:0 and grey. Without restart markers the largest observed
RGB channel difference was zero and the tests allow one level. The JPEG encoder must decode to the same
pixels in any number of bands and match jpeg-encoder's PSNR. The PNG encoder must round-trip exactly in any number
of bands. Node compares the WebAssembly output byte for byte with the release CLI on all eight pictures in
`crates/imageworks/tests/data/`.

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

## Third-party code

The JPEG encoder in `src/jpeg.rs` follows the Independent JPEG Group's libjpeg (its forward DCT, colour conversion,
quantisation, progressive coding and Huffman table construction). The baseline decoder in `src/baseline/pixels.rs`
also follows libjpeg's accurate integer inverse DCT and chroma upsampling.
This software is based in part on the work of the Independent JPEG Group.
See the [IJG licence](https://github.com/vstroebel/jpeg-encoder/blob/main/LICENSE-IJG).

The VP8 decoder and tables in `src/vp8.rs` and `src/vp8/` are adapted from
[image-webp 0.2.5](https://github.com/image-rs/image-webp). Copyright the image-webp contributors.
Licensed under [MIT](LICENSE-image-webp) OR [Apache-2.0](../../LICENSE-APACHE).
