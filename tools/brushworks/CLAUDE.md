# BrushWorks: notes for Claude

A pure-Rust oil painter (see README.md), the `brushworks` tool of just-works. Commands below run in `tools/brushworks/`;
the repo's rules are in the root CLAUDE.md. Apps that use it pin a tag here.

## Rules
- **Steadiness first.** Everything about a stroke comes from its shape and its place on it (stable per-stroke and
  per-bristle seeds), never list order, frame or canvas edge. A threshold is a cross-fade (`Fade`), never a switch.
  A flicker fix comes with a test in `crates/brushworks/src/lib.rs` built from the case that flickered.
- **Pixels don't change by accident.** A speed or tidy change must give byte-identical frames: hash frames
  before and after. A change that is meant to change the look says so in its commit and in the consumers' PRs
  (a consumer may fail on any byte of drift).
- **CPU is the reference; the GPU mirrors it.** `strokes.wgsl` follows `Painting::stroke` line by line: change both.
- **No film-specific code.** Films pass a `Style`. The `OIL_*` switches are engine features: keep them working.
- **100% Rust.** The CPU path builds for wasm32.

## Painting with it
A painting is a program (`brushworks-program/1` JSON). Start at [docs/quick-start.md](docs/quick-start.md) (one study,
start to finish), then [docs/paintings-as-code.md](docs/paintings-as-code.md) (the method),
[docs/principles.md](docs/principles.md) (techniques), [docs/program-format.md](docs/program-format.md) (fields),
[docs/handling/](docs/handling/) (painter profiles) and [docs/limits.md](docs/limits.md) (what the engine can't do yet).
Tools: `brushworks render | expand | sheet | lint | figure | studio` and `impression compare | sample | grid`; a head is
built with `figures` and checked with `figure --drawn`.

The CLI takes `--device auto|cpu|gpu`. Programs keep their paint wet, so they paint on the CPU and `--device gpu` is an error. `animate` paints frames on every core.

`run` and `run_clip` take a `Choice`. For frames, `use_device(Choice::Auto)` tries a real GPU and hands a
refused frame and subsequent frames to the CPU. `Choice::Cpu` requests the CPU and `Choice::Gpu` requires
the GPU. Check `device()` for the result. Parity tests run wherever a GPU is available.

## Before every commit
`just brushworks check` (fmt, clippy, the release tests, the wasm32
builds, the loader's node test and the binding under Node: what CI runs). With a GPU, also
`OIL_TEST_BACKEND=gpu cargo test --release -p brushworks`.

## The binding and the demo page
`crates/brushworks-wasm` is the WebAssembly binding (scene of flat shapes, `paint_shapes`/`paint_program`/
`paint_photo`, `use_device`, `set_progress`); `just brushworks wasm` builds it into `pkg/`. The demo page is
`crates/brushworks-web` (its UI in Rust, built with the binding into one module) and `web/` (the HTML, and the
workers, which call the binding).
`just brushworks web` builds `dist/`; `cargo run -p webcheck -- --dir dist [--phone]` checks it paints, and
`just brushworks webcheck` runs the old CI's WebKit checks (needs `wasm-tools` and WebKitWebDriver). just-works
publishes `dist/` to GitHub Pages at `/brushworks/`. Keep `RUSTFLAGS` empty: iPhone
WebKit rejects relaxed SIMD. The worker paints on the GPU through WebGPU when the browser has a real adapter
(`use_device` / `paint_frame_async_revealed`: never block on wasm), else on the CPU. Headless Chromium only offers a software
adapter (declined); to check the GPU path locally: `webcheck --browser chrome --headed --compare --expect-backend gpu`
(on Hyprland add `WEBCHECK_CHROME_ARGS="--ozone-platform=wayland --start-fullscreen"`). Drawn outlines go through
`stabilize.rs` (its tests: straight stays straight, loops stay closed, paused-on corners stay crisp).

## Releasing
How a release is tagged from just-works is not settled yet. Until it is: tag on a green main, then bump the consumers'
pins.
