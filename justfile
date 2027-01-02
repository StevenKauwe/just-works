# just-works: `just` lists everything. Each tool is a module: `just <tool>` lists its recipes,
# `just <tool> check` runs exactly what CI runs for it.
set shell := ["bash", "-euo", "pipefail", "-c"]

# Tools (one line each, kept sorted).

mod brushworks 'tools/brushworks'
mod cueworks 'tools/cueworks'
mod cutoutworks 'tools/cutoutworks'
mod imageworks 'tools/imageworks'
mod inversedesignworks 'tools/inversedesignworks'
mod latticeworks 'tools/latticeworks'
mod meshworks 'tools/meshworks'
mod ocrworks 'tools/ocrworks'
mod pdfworks 'tools/pdfworks'
mod photoworks 'tools/photoworks'
mod priorworks 'tools/priorworks'
mod processworks 'tools/processworks'
mod searchworks 'tools/searchworks'
mod sheetworks 'tools/sheetworks'
mod speechworks 'tools/speechworks'
mod strainworks 'tools/strainworks'

default:
    @just --list --list-submodules

# Once per clone: the Rust targets, the pinned wasm-bindgen and cargo-deny CLIs and the privacy hooks
# (scripts/privacy-check.py).
setup:
    cargo run -q -p jw -- setup

# Say what is missing or mismatched on this machine and in this clone, and how to fix it.
doctor:
    cargo run -q -p jw -- doctor

# Make a tool that passes its check, with an example to replace: `just new photoworks "Photos safe to share."`
# (docs/adding-a-tool.md).
[positional-arguments]
new tool summary:
    @cargo run -q -p jw -- new "$@"

# List the tools.
list:
    cargo run -q -p jw -- list

# The checks a change since BASE needs, following the crates' dependencies (what CI runs).
affected base="origin/main":
    cargo run -q -p jw -- affected --base {{base}}

# Run every check a change since BASE (default origin/main) needs, here: what to pass before merging to main. Stops at
# the first that fails. One that already passed on this machine is not run again until something it depends on changes;
# `just ci --fresh` runs them all. A pass is recorded on GitHub (`ci/local` on HEAD) when what was checked is exactly a
# pushed commit (cli/src/ci.rs, gate.rs).
[positional-arguments]
ci *args:
    @cargo run -q -p jw -- ci "$@"

# Merge pull request PR into main, if its head contains main and passed `just ci`. Several (`just merge 51 52 53`) go in
# together after one `just ci` on main with all of them merged, or not at all. --check: only say whether they may.
[positional-arguments]
merge +prs:
    @cargo run -q -p jw -- merge "$@"

# Where the repository's GitHub settings differ from those declared in .github/ (rulesets/main.json, repository.json,
# pages.json); `just settings --apply` sets them (needs admin).
[positional-arguments]
settings *args:
    @cargo run -q -p jw -- settings "$@"

# List this clone's worktrees with what their builds take on disk, and say which are finished (merged, with nothing else
# in them) and why the others are kept. `just worktrees --apply` removes the finished ones and their local branches;
# `--json` is for scripts (cli/src/worktrees.rs).
[positional-arguments]
worktrees *args:
    @cargo run -q -p jw -- worktrees "$@"

# Licences, sources and bans of the crates in Cargo.lock (deny.toml), and a license text for every crate we ship
# (notices/): what `just ci` runs when they can have changed.
deps:
    cargo deny --locked check licenses bans sources
    cargo run -q -p jw -- notices --check

# A tool's third-party notices: `just notices speechworks` for its page, with `--target <triple>` for its command line.
[positional-arguments]
notices *args:
    @cargo run -q -p jw -- notices "$@"

# Known vulnerabilities and unmaintained, unsound or yanked crates in Cargo.lock (needs the network). They appear
# without a commit, so `just ci` leaves them out; CI's nightly run includes them.
advisories:
    cargo deny --locked check advisories

# Scan every tracked file for private paths and names, email addresses and meta-documents, test the check, and ask uv
# whether every script's lock still matches its header (no network): what `just ci` runs when the privacy check or a
# Python script changed. Plain Python, since only the hooks need the model the script's own header installs.
privacy:
    uv run --no-project --python 3.12 python scripts/privacy-check.py --tree
    uv run --no-project --python 3.12 python scripts/privacy_check_test.py
    git ls-files '*.py.lock' | sed 's/\.lock$//' | xargs -n1 uv lock --check --offline --quiet --script

# Refuse an author or committer address that isn't public on any commit HEAD adds over BASE: `just ci` runs it first,
# every time.
[positional-arguments]
commits base="origin/main":
    @uv run --no-project --python 3.12 python scripts/privacy-check.py --commits "$1"

# Check every tool (slow; `just ci` checks only the affected ones).
check-all:
    cargo run -q -p jw -- run-all check

# Build every tool's web page into _site/, as GitHub Pages serves it.
site:
    cargo run -q -p jw -- site

# Serve _site/ as GitHub Pages will and open every page in a real Chrome or Chromium (cli/site/check.mjs): run `just
# site` first. The pages workflow runs it before it uploads.
site-check:
    node cli/site/check.mjs

# Check the jw CLI itself and the crates every tool shares (shared/): what CI's plan job runs.
check-cli:
    cargo fmt -p jw -p jw-store -p jw-device -p jw-queue --check
    cargo clippy -p jw -p jw-store -p jw-device -p jw-queue --all-targets --all-features --locked -- -D warnings
    cargo clippy -p jw-device --target wasm32-unknown-unknown --locked -- -D warnings
    cargo test -p jw -p jw-store -p jw-device -p jw-queue --all-features --locked
