# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- In JavaScript, weights are loaded with `new WeightsBuilder()`, `push(piece)` and `finish()`, which decode each
  tensor as it arrives instead of holding the file; `new Weights(bytes)` is gone. A published `.ckpt` goes through
  `toBundle` first. Rust has the same as `model::ModelBuilder`.

- Fitting now uses a GPU by default when available. Prediction does so from 1,000 new rows.
  `--device auto|cpu|gpu` replaces `--gpu`. Every build includes GPU support and the `gpu` feature is gone.
  Fit and predict report which device ran.
  The card declines models whose attention heads are not TabICL v2's (it panicked fitting the tiny test
  checkpoints and predicted them about 0.01 off); the CPU runs those.

- Moved into [just-works](https://github.com/StevenKauwe/just-works) as `tools/tabicl-anywhere`, with its history.
  The code is now licensed MIT OR Apache-2.0 (it was BSD-3-Clause). The web page's weights are no longer
  committed: `just tabicl-anywhere weights` makes them from the published checkpoints and checks them against
  pinned SHA-256 sums; `just tabicl-anywhere web` builds the page into `dist/`.

- Materialize only requested feature orders when fitting an ensemble instead of building a dense Latin square.
  The seeded member order and fit bundle format are unchanged. Inspired by [upstream TabICL #196](https://github.com/soda-inria/tabicl/pull/196).
- Count ensemble members before fitting without normalizing the training table.

### Fixed

- Keep saved models untouched when their catalogue cannot be read. Use temporary memory storage for the session and explain that reloading retries the saved catalogue.

- A saved model kept a column name, category or label that held a tab or line break (quoted in the CSV) cut at that
  character, so prediction ranked those categories wrongly. Schema fields are now escaped (`\\`, `\t`, `\n`, `\r`);
  the CLI quotes labels in its classification CSV and the page shows the decoded column names.
- Saved CSV schemas start with an epoch line (`priorworks-csv-schema-1`), which is also part of the fit's cache key,
  so a fit never reuses an older one. A model fitted before it is refused with a message to refit it from its CSV,
  in the CLI and on the page (before any weights download): reading it in the wrong format could silently change
  predictions.

- Regression variance now uses squared target units, without changing means, medians or quantiles.

- The web page would not start in Safari, and so in any browser on an iPhone or iPad: the engine file held
  WebAssembly relaxed-SIMD instructions (from `pulp`'s default `relaxed-simd` feature, compiled in though never
  run), which Safari refuses. The engine now comes in three builds (relaxed SIMD, plain SIMD, no SIMD); each
  browser is given the fastest one it accepts and downloads only that one.
- On phones and tablets that do not report their memory the page runs at most two workers, to stay within what
  the browser allows a page.

## [0.1.0] - 2026-10-14

First release.

### Added

- An independent implementation of the TabICL v2 classifier and regressor in safe Rust
  (`#![forbid(unsafe_code)]`), agreeing with the published PyTorch implementation to about 1e-5 on class
  probabilities and regression quantiles (measured differences are listed in the README).
- Fitting writes a single file (a "bundle") holding the preprocessing, the ensemble settings and the key/value
  cache; prediction streams it from a file, from memory, or from any byte-range source, holding about 12 MB.
- The reference's table preprocessing (imputation, constant-column removal, standardisation, Yeo-Johnson power
  transform, outlier squashing) and its ensemble (Latin-square feature orders, class shifts), matched member for
  member, including Python's random number generator.
- More than 10 classes (label digits and a class tree, as the reference does).
- 16-bit and 8-bit storage of the cache; half-size (16-bit) weights.
- Encryption at rest that still streams (XChaCha20-Poly1305 per 64 KiB block; see SECURITY.md).
- A warm in-memory tier with per-tenant byte budgets, and a graphics-memory tier.
- Optional graphics-card fitting and prediction (`--features gpu`: Vulkan, Metal, DirectX 12 and WebGPU through
  wgpu, portable WGSL shaders).
- A reader for published PyTorch checkpoints that needs no Python.
- The command-line program `tabicl-anywhere` (`convert`, `fit`, `predict`, `keygen`, `seal`, `split`, `join`, and
  benchmarks), reading CSV files with text columns and missing cells.
- WebAssembly bindings and a static web page that fits and predicts entirely in the visitor's browser, served
  from `docs/` by GitHub Pages, with the 16-bit weights split into parts of at most 14 MB.
- Tests against the reference's numbers that run without the large generated fixtures (a tiny committed model
  and small tables), property tests of the file formats and preprocessing, and CI on Linux, macOS and Windows.

[Unreleased]: https://github.com/StevenKauwe/tabicl-anywhere/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/StevenKauwe/tabicl-anywhere/releases/tag/v0.1.0
