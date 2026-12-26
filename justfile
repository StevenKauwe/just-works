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
mod ocrworks 'tools/ocrworks'
mod pdfworks 'tools/pdfworks'
mod photoworks 'tools/photoworks'
mod priorworks 'tools/priorworks'
mod searchworks 'tools/searchworks'
mod sheetworks 'tools/sheetworks'
mod speechworks 'tools/speechworks'

default:
    @just --list --list-submodules

# Once per clone: the Rust targets, the pinned wasm-bindgen and cargo-deny CLIs and the privacy hooks
# (scripts/privacy-check.py).
setup:
    cargo run -q -p jw -- setup

# Say what is missing or mismatched on this machine and in this clone, and how to fix it.
doctor:
    cargo run -q -p jw -- doctor

# List the tools.
list:
    cargo run -q -p jw -- list

# The checks a change since BASE needs, following the crates' dependencies (what CI runs).
affected base="origin/main":
    cargo run -q -p jw -- affected --base {{base}}

# Run every check a change since BASE needs, here: what to pass before merging to main. Formatting goes first,
# since it takes seconds and most tools' checks start with a WebAssembly build. Stops at the first check that fails.
# A pass is recorded on GitHub (`ci/local` on HEAD) when what was checked is exactly a pushed commit (cli/src/gate.rs).
ci base="origin/main":
    #!/usr/bin/env bash
    set -euo pipefail
    at=$(cargo run -q -p jw -- snapshot) || at=
    record() {
        cargo run -q -p jw -- record --base "{{base}}" --start "$at" --seconds "$SECONDS" --ran "$1" ||
            echo "ci: not recorded: jw record failed"
    }
    # Assigned on its own line, so a plan that can't be made stops here instead of reading as nothing to check.
    plan=$(cargo run -q -p jw -- affected --base {{base}})
    [ -n "$plan" ] || { echo "ci: nothing to check since {{base}}"; record ""; exit 0; }
    plan="cargo fmt --all --check"$'\n'"$plan"
    printf 'ci: to run\n%s\n' "$plan"
    checks=() times=()
    while IFS= read -r check; do checks+=("$check"); done <<<"$plan"
    for i in "${!checks[@]}"; do
        check=${checks[i]} start=$SECONDS
        echo "== $check"
        $check || {
            [ $((i + 1)) -eq ${#checks[@]} ] || printf 'ci: not run: %s\n' "${checks[@]:i+1}" >&2
            echo "ci: failed; to run just this check again: $check" >&2
            exit 1
        }
        times+=("$((SECONDS - start))s  $check")
    done
    printf '%s\n' "ci: passed" "${times[@]}"
    record "$plan"

# Merge pull request PR into main, if its head contains main and passed `just ci` (--check: only say whether it may).
[positional-arguments]
merge pr *flags:
    @cargo run -q -p jw -- merge "$@"

# Licences, sources and bans of the crates in Cargo.lock (deny.toml): what `just ci` runs when they can have changed.
deps:
    cargo deny --locked check licenses bans sources

# Known vulnerabilities and unmaintained, unsound or yanked crates in Cargo.lock (needs the network). They appear
# without a commit, so `just ci` leaves them out; CI's nightly run includes them.
advisories:
    cargo deny --locked check advisories

# Scan every tracked file for private paths and names, email addresses and meta-documents: what `just ci` runs when the
# privacy check itself changed. Plain Python, since only the hooks need the model the script's own header installs.
privacy:
    uv run --no-project --python 3.12 python scripts/privacy-check.py --tree

# Check every tool (slow; `just ci` checks only the affected ones).
check-all:
    cargo run -q -p jw -- run-all check

# Build every tool's web page into _site/, as GitHub Pages serves it.
site:
    cargo run -q -p jw -- site

# Check the jw CLI itself and the crates every tool shares (shared/): what CI's plan job runs.
check-cli:
    cargo fmt -p jw -p jw-store -p jw-device -p jw-queue --check
    cargo clippy -p jw -p jw-store -p jw-device -p jw-queue --all-targets --all-features --locked -- -D warnings
    cargo clippy -p jw-device --target wasm32-unknown-unknown --locked -- -D warnings
    cargo test -p jw -p jw-store -p jw-device -p jw-queue --all-features --locked
