# Adding a tool

just-works holds generic library tools, not apps. A tool is general-purpose: it names no product, customer or
domain it was first built for, and its examples, tests and docs use made-up, neutral data. Every tool has the same
shape:

- a library crate that is the tool (`crates/<tool>`), usable natively and on `wasm32-unknown-unknown`;
- a thin CLI over it (`crates/<tool>-cli`, binary `<tool>`), with JSON output for scripts and agents, which saves
  what it makes in the store through [`jw-store`](store.md): its producing verbs take `jw_store::cli::Save`, its
  file arguments take ids and `@name`s, and it has the store's verbs (`jw_store::cli::Verb`). Only the CLI uses
  the store: the library and the WASM binding never do. A tool with heavy work (numbers, pixels, audio, models)
  takes `--device` (`jw_device::cli::Device`) and reports what ran ([devices.md](devices.md)); one without, such as a
  file rewriter that copies bytes, has no device to choose and takes none. A verb that loads the GPU, the video encoder or the speech recogniser runs its
  heavy part in that lane of the [queue](queue.md) (`jw_queue::run`);
- a thin WASM binding over it (`crates/<tool>-wasm`), and at most a small demo page built from it. A tool with heavy
  work takes the same device choice (`jw_device::Choice`, `"auto"` by default) and returns what ran.

`just new <tool> "<what it does>"` makes one in this shape, which passes `just <tool> check` as it is: the folder, its
crates in Cargo.lock, and its lines in the root justfile and the README's table. It holds a small example to replace.
Its files are in [cli/template](../cli/template): change them together with this page (`cli/tests/new.rs`).

An app built on a tool (a game, a designer, a site) lives in its own repository and depends on the tool.

A tool is a folder `tools/<tool>/` (lower-case, hyphens) with:

- `tool.toml`:

  ```toml
  summary = "One line: what it does."
  needs = []        # tools this one uses beyond its crates (a command line its tests run); see below
  programs = []     # optional: programs `check` runs that `just setup` doesn't bring (`jw doctor` looks for them)
  web = "dist"      # optional: the folder `just <tool> web` fills; published at /<tool>/
  ```

- `justfile`, a module of the root justfile (add `mod <tool> 'tools/<tool>'` to the root justfile's tool list,
  kept sorted). Recipes run in the tool's folder. Every tool has:
  - `check`: exactly what CI runs: `cargo fmt --check`, `cargo clippy ... -D warnings` and `cargo test` for its own
    crates (`-p`), plus a `wasm32-unknown-unknown` check of its web crate, plus any node or browser tests.
    Tests too slow unoptimised run with `cargo test --profile release-test` (root Cargo.toml), not `--release`, whose
    link-time optimisation every test binary would repeat; what ships is built with `--release`.
  - `cli`: the tool's command line, run in the folder the user is in, with the arguments exactly as typed:

    ```just
    # The command line, run where you are: `just <tool> cli read notice.jpg`.
    [no-cd]
    [positional-arguments]
    cli *args:
        cargo run -q --release --locked --manifest-path "{{source_directory()}}/crates/<tool>-cli/Cargo.toml" -- "$@"
    ```

    Any other recipe that takes the user's files or free arguments passes them on the same way: `{{args}}` would be
    split and expanded again by the shell. `cli/tests/recipes.rs` runs every tool's `cli` to check it.
  - `web`, when `tool.toml` has `web`: builds the static page into that folder. Pages serve it under `/<tool>/`,
    so every URL in it is relative. Say in [cli/site/check.mjs](../cli/site/check.mjs) how each of its pages shows it
    works, and run `just site` and `just site-check`.
  - A tool with a threaded WebAssembly build adds a `threads` recipe. CI builds it.
  - Anything else the tool needs (`serve`, `bench`, `models` ...). Keep the names plain.
- `crates/<crate>/` for every Rust crate. The workspace picks them up by glob; use
  `edition.workspace = true`, `license.workspace = true` and `[lints] workspace = true`, and
  `wasm-bindgen = { workspace = true }`.
- `README.md`: what it is, how to try it, how to use it. Its third-party notices and licences stay beside it.

Rules:

- Best hardware by default, through `jw-device` ([devices.md](devices.md)): heavy work runs on the GPU (wgpu, from
  `jw_device::wgpu`; WebGPU in a browser) when there is a real one and the job gains from it, else on every CPU core,
  and `auto` finishes on the CPU what the GPU fails at. No cargo feature leaves the GPU out, and no CUDA or other
  vendor SDK comes in. The CPU path is the reference: accelerated paths are tested against it with a measured
  tolerance, and speed changes come with before-and-after numbers.
- One Cargo.lock and one Rust (`rust-toolchain.toml`) for the repo. Release profiles live in the root Cargo.toml.
  Crates two or more tools share live in `shared/` (`just check-cli` checks them).
- Dependencies come from crates.io under a licence [deny.toml](../deny.toml) allows (`just deps`). A licence or crate
  that asks for more than that gets its own line there, saying why it is fine to ship.
- Every crate shipped needs its licence text (`just notices <tool>`, checked by `just deps`). For one whose package
  holds none, add the file its authors publish to `notices/` and name it in `notices/notices.toml`. A page built from
  something other than `<tool>-wasm` with its default features says so under `[wasm]` in tool.toml. Code, weights,
  fonts or data copied into a tool keep a hand-written notice beside them: Cargo can't see them.
- A tool uses another tool's crates by path. CI follows those dependencies through Cargo.lock by itself
  (`jw affected`); `needs` lists only what Cargo can't see, such as another tool's command line that this one's tests
  run, or a file its page copies from another tool's (`../<tool>/...` in the justfile). When a check reads a file that neither covers, changing that file doesn't run the check: `jw affected` can't
  list it, and once it has passed it isn't repeated.
- Big files (models, rendered output) are not committed: they are downloaded pinned by URL, size and SHA-256
  (`jw_store::fetch_pinned`, or a recipe), and rendered output goes to the store.
- A tool that moves in from its own repository keeps its history: `git subtree add --prefix=tools/<tool>` of a
  branch where the old repository has been rearranged into this layout.
