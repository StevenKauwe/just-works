# Roadmap

## In

Library tools only; apps built on them live in their own repositories. BrushWorks (formerly brushwork), CueWorks
(first milestone), ImageWorks, InverseDesignWorks (formerly king-ddd), PhotoWorks, PriorWorks (formerly
tabicl-anywhere) and SpeechWorks.

## Next

- CueWorks: the browser studio with WebCodecs encoding ([its roadmap](tools/cueworks/README.md#roadmap)).
- InverseDesignWorks: a browser page around its worker.
- BrushWorks: the demo page's UI in JavaScript on `brushworks-wasm` (`stabilize` into the binding), so `brushworks-web`
  goes and the page ships the binding's `pkg/` as it is.

- ImageWorks: smaller JPEGs with trellis quantisation, AVIF (if a pure-Rust encoder is quick enough in WebAssembly),
  and conversion of a non-sRGB profile to sRGB, measured against what it costs in the browser.

## A CAD kernel library

Parametric solids, booleans and STL/3MF/STEP export as a Rust library that is as fast in the browser (SIMD WASM, WebGPU
for the heavy kernels) as natively, with a thin CLI and WASM binding like every tool here. Apps built on it, such as
a Gridfinity bin designer, live in their own repositories.

## Later

- Per-tool releases: `<tool>-v<version>` tags build the tool's native CLI for macOS, Linux and Windows.
- `jw install <tool>`: install a released tool's CLI without cloning.
- Shared crates as the second user of something appears (model fetching with SHA pins, the wasm worker bridge, the
  browser test harness), never before.
- Buffer reuse in hot paths: evaluate [flaque](https://mnt.io/articles/flaque-a-fast-concurrent-lock-free-pool/), a
  lock-free concurrent object pool, for PriorWorks' CPU and threaded-WASM inference, SpeechWorks' audio buffers,
  CueWorks' frames and BrushWorks' strokes. Adopt it only where profiling shows allocation churn.
