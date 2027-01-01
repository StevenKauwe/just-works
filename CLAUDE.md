# Notes for Claude

Start with [README.md](README.md); the tool contract is [docs/adding-a-tool.md](docs/adding-a-tool.md) and what is
coming is [ROADMAP.md](ROADMAP.md).

**Generic tooling only.** Everything here is a general-purpose tool anyone could use for their own work. Whatever
project a tool was first built for, nothing in this repository names that project, its customers, its domain words
or its data: no product names, no customer names, no examples, tests, comments or docs drawn from it. Examples and
test data are made up and neutral. If a change only makes sense for one product, it belongs in that product's
repository, not here.

- `just setup` once per clone: it turns on the hooks. The privacy hook refuses secrets, personal data, home-folder
  paths, private names and meta-documents (handoffs, session notes); never bypass it with `--no-verify`.
- `just ci` before you merge: it runs `just <tool> check` for every tool the change reaches and `just check-cli`
  when it touches `cli/`, `shared/` or `.github/`. Once you have fixed a failure, run it again: checks that passed
  are not repeated until something they depend on changes (`just ci --fresh` repeats them all). So whatever a check
  reads must be something `jw affected` (`cli/src/tools.rs`) knows it depends on.
- Just run `just ci`, whatever else runs on the machine: it waits its turn by itself ([docs/queue.md](docs/queue.md)).
  Never look for other jobs by process name or write a wait loop; `jw queue run check -- <command>` gives any other
  heavy build its turn.
- Library tools only: a library crate, a thin CLI and a thin WASM binding. Apps live in their own repositories.
- Rust and WebAssembly first. A tool that needs a server is not done: find the client-side way.
- Keep it simple: one way to do each thing, no compatibility paths, delete what a change replaces.
- Best hardware by default ([docs/devices.md](docs/devices.md)): every CLI and WASM build runs its heavy work on the
  GPU (wgpu: Metal, Vulkan, DirectX 12; the browser's WebGPU) when there is a real one and the job gains from it, else
  on every CPU core, and reports which ran. `--device auto|cpu|gpu` (default `auto`) through `jw-device`, nothing else.
- No heavy dependencies: no CUDA, ROCm or vendor SDK, nothing a user installs besides the tool. wgpu and Rust.
- Accelerated paths are tested against the CPU path with a measured tolerance, never for bit-exact equality.
- Profile before optimising, and put before-and-after numbers (machine, inputs, times, load) in the pull request.
- Never fix a flaky test by retrying, loosening or backing out: find why it flakes and redesign so it can't.
- GitHub Actions is off for now (both workflows disabled; the files stay in `.github/workflows/`). Merge to `main`
  only after `just ci` passes on the exact commit you merge, with `main` merged in: commit, push, `just ci`, then
  `just merge <pr>` (`--check` to only look). When several are ready, `just merge <pr> <pr> ...` merges them together
  after one `just ci`, which it runs itself on the combined commit; don't take turns. A pass is recorded as the
  `ci/local` status of the commit; if `just ci` says it was not recorded, fix what it names and run it again. Never
  `gh pr merge`, and never post the status by hand. The GitHub settings behind this are declared in `.github/`
  (`just settings` shows differences; `--apply` changes the live repository, so only when asked).
- New tools arrive through a pull request, never as a new repository. Start one with `just new <tool> "<what it does>"`:
  it makes `tools/<tool>/` and its lines in the root justfile and README table, and passes its check as it is.
