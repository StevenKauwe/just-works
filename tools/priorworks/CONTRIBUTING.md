# Contributing to priorworks

Thank you for helping. Bug reports, questions and pull requests are all welcome on the
[issue tracker](https://github.com/StevenKauwe/just-works/issues). priorworks lives in `tools/priorworks`
of [just-works](../../README.md); the commands below run in that folder unless they say otherwise.

## What this project is

An independent implementation of the TabICL v2 tabular model in safe Rust (`#![forbid(unsafe_code)]` in the
core crate), for the command line, as a library, on a graphics card, and in the browser as WebAssembly. The
published PyTorch implementation of TabICL (the "reference") is used only as the thing to agree with: every
numerical part of this crate is tested against numbers the reference produced.

## Building

`just setup` (at the top of the repository) installs the Rust and wasm-bindgen that the repository pins.

```
cargo build --release -p priorworks-cli    # with graphics-card support (Vulkan, Metal, DirectX 12)
just priorworks wasm                # the browser and Node engine, in pkg/
just priorworks weights             # the web page's 16-bit weights, in models/ (from Hugging Face; pinned)
just priorworks web                 # the web page, in dist/
```

## Testing

```
just priorworks check               # everything below that CI runs
cargo test -p priorworks -p priorworks-cli --release   # includes graphics-card tests (skipped without a card)
node scripts/test-wasm.cjs [simd|relaxed|scalar]   # the WebAssembly engine under Node (after `wasm` and `weights`)
node scripts/test-site.mjs               # the web page's own logic under Node (after `web`)
NODE_PATH=... node scripts/test-browser.mjs   # the page in headless Chromium (see the file's header)
python3 scripts/test-webkit.py           # the page in WebKit, Safari's engine (needs WebKitGTK 4.1; see the file)
```

Use `--release`: the tests run real models and are slow without optimisation.

### Test data: what is committed and what is generated

* `crates/priorworks/tests/data/` (committed, about 0.6 MB) and the web page's weights in `models/` (from
  `just priorworks weights`, which `check` runs) are enough for every comparison to run, which is what CI does:
  * `tiny-clf.ckpt`, `tiny-reg.ckpt`: tiny randomly initialised TabICL v2 checkpoints with the same architecture
    as the published ones (made by `scripts/make_tiny.py`), and `tiny-*.tirs`, the reference's numbers for them.
    These are compared at full precision (differences of about 1e-6).
  * `table-b`, `many-a`, `reg-a`, `reg-b` `.tirs`: small tables with the reference's answers from the real
    published weights. Compared using the 16-bit copy of the real weights in `models/` (the web page's).
* `fixtures/` (not committed, about 1.2 GB) holds the full-precision published weights and larger tables. Tests
  that need it print `fixtures missing, skipping ...` and pass. To generate it you need the reference:

```
python -m venv ref/venv && ref/venv/bin/pip install tabicl          # the reference, in ref/ (git-ignored)
# the published checkpoints, from https://huggingface.co/jingang/TabICL, into ref/ckpt/
cargo run --release -p priorworks-cli -- convert ref/ckpt/tabicl-classifier-v2-20260212.ckpt fixtures/classifier-v2.tirs
cargo run --release -p priorworks-cli -- convert ref/ckpt/tabicl-regressor-v2-20260212.ckpt fixtures/regressor-v2.tirs
cargo run --release -p priorworks-cli -- convert fixtures/classifier-v2.tirs fixtures/classifier-v2-half.tirs --half
cargo run --release -p priorworks-cli -- convert fixtures/regressor-v2.tirs fixtures/regressor-v2-half.tirs --half
PY="ref/venv/bin/python -I"   # -I: never import from the current folder
CK=ref/ckpt/tabicl-classifier-v2-20260212.ckpt RK=ref/ckpt/tabicl-regressor-v2-20260212.ckpt
# arguments: train rows, test rows, features, [classes,] seed, [ensemble members]
$PY scripts/dump_raw.py   $CK fixtures/raw-small.tirs 64 8 7 3 SEED
$PY scripts/dump_raw.py   $CK fixtures/raw-mid.tirs 500 20 20 5 SEED
$PY scripts/dump_table.py $CK fixtures/table-a.tirs 300 40 12 3 SEED 8
$PY scripts/dump_table.py $CK fixtures/table-b.tirs 150 30 6 2 SEED 3
$PY scripts/dump_table.py $CK fixtures/many-a.tirs 400 40 7 14 SEED 2 nocache
$PY scripts/dump_table.py $CK fixtures/many-b.tirs 1500 40 6 120 SEED 1 nocache
$PY scripts/dump_reg.py   $RK fixtures/reg-a.tirs 300 40 8 SEED 4
$PY scripts/dump_reg.py   $RK fixtures/reg-b.tirs 120 25 5 SEED 1
```

The shapes above are those of the existing fixtures; the seeds they were made with were not recorded, and any
seed works (the tests read every number they compare from the fixture itself). A table with more than 10
classes needs `nocache`, as the reference cannot cache those. The copies of `table-b`, `many-a`, `reg-a` and
`reg-b` in `crates/priorworks/tests/data` are these fixtures.

To regenerate the tiny test data (`D=crates/priorworks/tests/data`):

```
$PY scripts/make_tiny.py $D/tiny-clf.ckpt classifier 1
$PY scripts/make_tiny.py $D/tiny-reg.ckpt regressor 2
$PY scripts/dump_raw.py   $D/tiny-clf.ckpt $D/tiny-raw.tirs 120 16 7 3 5
$PY scripts/dump_table.py $D/tiny-clf.ckpt $D/tiny-table.tirs 150 24 8 3 6 8
$PY scripts/dump_table.py $D/tiny-clf.ckpt $D/tiny-many.tirs 200 16 7 14 7 2 nocache
$PY scripts/dump_table.py $D/tiny-clf.ckpt $D/tiny-one.tirs 60 10 6 2 3 1
$PY scripts/dump_reg.py   $D/tiny-reg.ckpt $D/tiny-reg-a.tirs 120 16 5 8 4
$PY scripts/dump_reg.py   $D/tiny-reg.ckpt $D/tiny-reg-b.tirs 80 12 4 9 1
```

### Why the reference is not in the repository

`ref/` holds a copy of the reference's source, its Python environments (several GB with PyTorch) and the
published checkpoints (110 MB each). None of it is needed to build or use priorworks, it is third-party code
under its own licence, and the checkpoints are better fetched from their source. It is listed in `.gitignore`.
The weights the web page needs are not committed either: `just priorworks weights` makes them from the
published checkpoints and checks them against `weights.sha256`; their licence is in `licenses/`.

### Coverage

```
cargo install cargo-llvm-cov
cargo llvm-cov --release -p priorworks -p priorworks-cli --html
```

## Style

* `cargo fmt` (settings in this folder's `rustfmt.toml`: lines up to 200 columns) and clippy (`clippy.toml`)
  must be clean; `just priorworks check` checks both.
* No `unsafe` anywhere (the repository forbids it).
* A change that touches numbers comes with a test against the reference, or against an existing path that is
  already tested (for example "the same as the CPU path to 1e-4").
* Say in the pull request what you measured: accuracy against the reference, and speed if it matters.

## Releases

Versions follow [Semantic Versioning](https://semver.org); changes are listed in [CHANGELOG.md](CHANGELOG.md).

## Regression fixture variance

Use [the upstream TabICL variance fix](https://github.com/soda-inria/tabicl/pull/189) when generating new regression fixtures. In the four committed table fixtures, only the saved variance values changed. The earlier output was `scale * standardized_variance + mean`; `(old - mean) * scale` converts it to squared target units using the original float32 training targets. Other tensors are identical.
