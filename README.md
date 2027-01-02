# just-works

Open tools that just work: Rust, compiled to WebAssembly so they run in your browser, and native where that is
faster. One command sets up a machine, one builds or tests any tool, and every tool builds, tests and ships on its
own.

Every tool here is **generic**: a general-purpose building block with no product, customer or domain of its own.
Apps and products that use these tools live in their own repositories and depend on them.

```sh
brew install just rustup node uv    # or each project's own installer
just setup                  # once per clone: Rust targets, the matching wasm-bindgen CLI and the privacy hooks
just                        # every recipe, tool by tool
just <tool> check           # every check for that tool
just ci                     # every check a change since origin/main needs and hasn't passed yet
just merge <pr>...          # merge a pull request that passed them, or several after one run
just new <tool> "<summary>" # start a tool that passes its check
just <tool> cli ...         # the tool's own command line, on files in the folder you are in
```

From a folder outside this repository, say where it is: `just -f path/to/just-works/justfile photoworks cli scrub
"my photo.jpg"`.

The hooks (`.githooks/`, needs [uv](https://docs.astral.sh/uv/)) run `scripts/privacy-check.py` on every commit's added
lines and message: path and email rules, private names you list in `.git/info/privacy-terms` (untracked), and OpenAI's
local [Privacy Filter](https://github.com/openai/privacy-filter) model (on your own machine only, on the GPU on a Mac;
cloud agent sessions skip it). Its packages and model are pinned by hash, what builds them from source by version. A
Python script that names its own packages keeps them in a lock beside it (`uv lock --script <file>` after changing its
header, `--upgrade` for newer ones). `just privacy` scans the whole tree. A finding that is meant to be public goes in
`.privacy-allow`. A commit's author and committer addresses must pass the same email rule (use your GitHub no-reply
address): the hooks refuse one when you commit and when you push, and `just ci` checks every commit the branch adds.

`just doctor` says what is missing and how to fix it, down to the programs only some tools need. `jw` (in
`cli/`) is the command line behind the recipes; `cargo run -q -p jw -- --help` lists it, and `--json` makes its output
easy for scripts and agents.

What the tools make (models, transcripts, timing maps, frames, paintings) goes into one local store,
`~/.just-works`, by id and name, with where it came from; one tool's result is another's input, and a size budget
keeps it in check. `jw store list|du|gc|config` covers it all: [docs/store.md](docs/store.md).

Heavy jobs (checking a change, painting frames, encoding video, transcribing) take turns on the machine through one
queue, a lane each for checks, the GPU, the video encoder and transcription, first come first served, with no job run
twice at once. `jw queue` shows it, and `jw queue run gpu -- <command>` puts any command in it:
[docs/queue.md](docs/queue.md).

## Tools

| Tool | What it does |
|---|---|
| [BrushWorks](tools/brushworks) | An oil painter in pure Rust: repaints flat shapes, film frames or a photo as bristle strokes, steady from frame to frame. |
| [CueWorks](tools/cueworks) | Songs in, music videos out: a song's beats, bars, sections, lyric lines and individual words drive a film written in Rust and painted by BrushWorks. |
| [CutoutWorks](tools/cutoutworks) | The subject of a photo cut out of its background: a transparent PNG or WebP and its mask, with clean edges, natively or in the browser. |
| [ImageWorks](tools/imageworks) | Pictures ready for the web: turned upright, shrunk to fit with Lanczos3 and encoded as JPEG, PNG or WebP with nothing but the pixels and the colour profile, at a quality chosen by how close to the original it looks, natively or in the browser. |
| [InverseDesignWorks](tools/inversedesignworks) | A workbook-driven decision engine: inputs with bounds and constraints, outcomes predicted by TabICL, and an evolutionary search for the rows that best meet your goals. |
| [LatticeWorks](tools/latticeworks) | Solve integer and Boolean models with ranked objectives and named conflicts. Independent LPs run in parallel on CPU cores natively and in WebAssembly. |
| [MeshWorks](tools/meshworks) | Will this 3D model print, and where won't it? STL and 3MF checked layer by layer for what starts in mid-air, hangs too far, bridges too long a gap or is too thin, natively or in the browser. |
| [OCRWorks](tools/ocrworks) | The text in photos and scans (OCR), in lines and words with their boxes, natively or in the browser. |
| [PDFWorks](tools/pdfworks) | PDFs read, made searchable, shrunk, redacted and compared on the device: each page's text in words and lines, page thumbnails as PNG, scans whose words can be searched and copied, smaller PDFs that look the same, new PDFs without the words or areas you black out, and what is different between two versions, natively or in the browser. |
| [PhotoWorks](tools/photoworks) | Photos safe to share: strips location, camera and editing details from JPEG, PNG and WebP without re-encoding a pixel, natively or in the browser (50 KB of WebAssembly). |
| [PriorWorks](tools/priorworks) | TabICL v2 tabular prediction in safe Rust: fit and predict natively or entirely in the browser ([try it](https://stevenkauwe.github.io/tabicl-anywhere/)) |
| [ProcessWorks](tools/processworks) | Chemical processes worked out on the device: phase equilibrium, distillation, reactors and whole flowsheets with recycles, with sweeps and optimisation, natively or in the browser. |
| [SearchWorks](tools/searchworks) | Full-text search for a static site with no server: one index file built when you publish, searched on the reader's device as they type, natively or in the browser. |
| [SheetWorks](tools/sheetworks) | Workbooks as the way in: a reviewed JSON mapping, with Starlark for what a mapping can't say, reads a sheet into typed rows, makes every assumption a visible knob column and plans the exact cells to write back, natively or in the browser. |
| [SpeechWorks](tools/speechworks) | Local speech in Rust, natively and in the browser: live dictation and word-timed file transcription with Moonshine, and long-form text to speech with Kokoro. |
| [StrainWorks](tools/strainworks) | How a printed part bends, warps, shrinks and snaps, before you print it: push on an STL or 3MF, check a clip, make up for cooling, natively or in the browser. |

Each tool lives in `tools/<tool>/`, with a `tool.toml`, a `justfile` and its crates in `crates/`.
[docs/adding-a-tool.md](docs/adding-a-tool.md) is the whole contract. Plans: [ROADMAP.md](ROADMAP.md).

## Principles

- **The best hardware by default.** Every tool runs its heavy work on the GPU when there is a real one (Metal,
  Vulkan, DirectX 12 or the browser's WebGPU, through wgpu) and the job gains from it, else on every CPU core, and
  says which ran. `--device auto|cpu|gpu` (default `auto`) in every command line: [docs/devices.md](docs/devices.md).
- **Nothing heavy to install.** Rust and WebAssembly; no CUDA or other vendor SDK, no server.
- **The CPU is the reference.** Accelerated paths are tested against it with a measured tolerance, not for
  bit-exact equality.
- **Measured, not guessed.** Speed work starts from a profile and lands with before-and-after numbers. A flaky test
  is redesigned so it can't flake, never retried or backed out.
- **One way to do each thing.** A change deletes what it replaces.

## Checks

Monorepo, not mono-deploy: a change checks only what it touches, with `just ci`. `jw affected` maps the changed files
to crates, follows Cargo.lock to every crate that uses them (so a change to a shared crate checks its users, and a
dependency bump checks only what uses that dependency), and runs `just <tool> check` for those tools and `just
check-cli` for the CLI and `shared/`. Docs check nothing, except this page and docs/adding-a-tool.md, which check the
CLI; `just check-all` checks every tool. A change to Cargo.lock, a Cargo.toml, a tool.toml, [deny.toml](deny.toml) or
`notices/` also runs `just deps`: the licences, sources and banned crates of everything locked, and a licence text for
every crate shipped. A change to the privacy check's allow list or hooks (`.privacy-allow`, `.githooks/`) only runs
`just privacy`; a change to a Python script or its lock runs `just privacy` and `just check-cli`. `just advisories`
looks for known vulnerabilities, which appear without any change here, so it is run on its own and nightly.

`just ci` stops at the first check that fails, and remembers the ones that passed, so the next run goes on from there:
a tool's check or `just check-cli` that passed on this machine is not run again until `jw affected` says that
something it depends on has changed since, be it an edit, a commit or a merged `main`. It says which checks it left
out and when they passed. `just ci --fresh` runs them all. A pass is remembered only if no file changed while the
check ran, and counts only on the same setup: system, compiler, the programs checks run, the variables that alter a
build and cargo's own settings (`cli/src/passes.rs`). The passes are in `jw-ci/` in the clone's git folder, shared by
its worktrees; deleting that folder forgets them.

Runs in several worktrees take turns by themselves ([docs/queue.md](docs/queue.md)), so just run `just ci`: don't look
for other jobs or wait for them first.

`just worktrees` lists the clone's worktrees with what their builds take on disk, and says which are finished and why
each of the others is kept (`--json` for scripts). `just worktrees --apply` removes the finished ones and their local
branches: those whose last commit was made there and is in `main` on GitHub, with no other work, lock or queued job.

A new worktree compiles everything once. [sccache](https://github.com/mozilla/sccache), if cargo is set up to use it
(`rustc-wrapper` in your own `~/.cargo/config.toml`), brings the dependencies over from other worktrees; nothing here
needs it. It counts every `CARGO_` variable, so a recipe gives cargo a folder with `--target-dir`, never
`CARGO_TARGET_DIR`. Don't share a target folder between worktrees: cargo can take one's build for the other's.

For now the checks run locally: GitHub Actions is turned off for the repository, so neither workflow in
`.github/workflows/` (`ci`, with a nightly full run, and `pages`) runs. A passing `just ci` records
itself on GitHub as the commit status `ci/local`, which tells the checks that ran from those that had passed before,
only when the working tree was exactly HEAD from start to end, HEAD is pushed and the base was `origin/main`;
otherwise it passes and says why it was not recorded. So commit and push first. `just merge <pr>` merges only an open,
ready pull request into `main` whose head contains `main` and has that status (or a green Actions `ci` check), with a
merge commit pinned to that head; `--check` only says whether it may. Both need [gh](https://cli.github.com), signed
in.

The repository's settings that hold `main` to this are declared in `.github/`: a
[ruleset](.github/rulesets/main.json) (no deletion, no force push, `ci/local` required on a head that is up to date, no
bypass), [secret scanning with push protection](.github/repository.json) and a
[Pages site built by a workflow](.github/pages.json). `just settings` shows where GitHub differs and
`just settings --apply` sets them (needs admin). If Actions takes over from `ci/local`, change the ruleset's
required check to `ci`.

This is a record among collaborators, not a security boundary: anyone with write access can post a status or merge
some other way. It also can't see files git ignores, or an edit undone before the check it was made in ends. GitHub
can't pin what a merge goes into, so `just merge` looks afterwards and fails loudly if `main` moved in between.

`just merge 51 52 53` merges several with one run. Each must be open, ready and target `main`, but needs neither
`main` in it nor a pass of its own. They are merged in that order onto `main` as one commit, checked out in a worktree
kept beside the clone (`<clone>-merge`, so later runs build on what is there; `git worktree remove` it to free the
space), and pushed as the branch `jw-merge/51-52-53` until the run ends, so that `just ci` can record its pass. What
has passed in any worktree is not run again, by the same rule as always. Then `main` moves to exactly that commit, by an
ordinary push that GitHub refuses if `main` has moved, and GitHub marks each pull request
[merged](https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/incorporating-changes-from-a-pull-request/about-pull-request-merges#indirect-merges).
A conflict, a failed check, a head that moved or a `main` that moved merges nothing and says what to do next. A second
run in the same clone waits for the first. `--check` says whether they are ready and merge without conflicts; it runs no
checks and changes no branch or file.

## The web pages

`just site` builds every tool's page into `_site/`, each with its third-party notices, and an index. `just site-check`
then serves that folder as GitHub Pages will (under `/just-works/`, without cross-origin isolation, names matched case
by case) and opens every page in a real Chrome or Chromium: an error on a page, a missing file, a request outside the
site or to another host, or more than the 1 GB Pages allows fails it. Large models are asked for but not loaded.

To put the site online:

1. Allow Actions in the repository's settings (this turns `ci` and its nightly run on too).
2. `just settings --apply` (creates the Pages site).
3. `gh workflow run pages`. From then on every push to `main` builds, checks and publishes.

## Licence

MIT OR Apache-2.0, at your option ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)). Third-party code
and model weights keep their own licences, kept beside them in each tool.

The Rust crates compiled into a tool bring their own notices, which are generated, never committed: `just site` writes
them beside each page as `THIRD_PARTY_NOTICES.txt`, and `just notices <tool> --target <triple>` prints those to ship
with a command line. The texts are the files each crate's package holds; for a package with none, the text its authors
publish is kept in [notices/](notices/notices.toml).
