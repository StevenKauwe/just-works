# just-works: `just` lists everything. Each tool is a module: `just <tool>` lists its recipes,
# `just <tool> check` runs exactly what CI runs for it.
set shell := ["bash", "-euo", "pipefail", "-c"]

# Tools (one line each, kept sorted).

mod brushworks 'tools/brushworks'
mod cueworks 'tools/cueworks'
mod imageworks 'tools/imageworks'
mod inversedesignworks 'tools/inversedesignworks'
mod latticeworks 'tools/latticeworks'
mod pdfworks 'tools/pdfworks'
mod photoworks 'tools/photoworks'
mod priorworks 'tools/priorworks'
mod sheetworks 'tools/sheetworks'
mod speechworks 'tools/speechworks'

default:
    @just --list --list-submodules

# Install what every tool needs to build: Rust targets and the matching wasm-bindgen CLI.
setup:
    cargo run -q -p jw -- setup

# Say what is missing or mismatched on this machine, and how to fix it.
doctor:
    cargo run -q -p jw -- doctor

# List the tools.
list:
    cargo run -q -p jw -- list

# The checks a change since BASE needs, following the crates' dependencies (what CI runs).
affected base="origin/main":
    cargo run -q -p jw -- affected --base {{base}}

# Run every check a change since BASE needs, here: what to pass before pushing or merging to main.
ci base="origin/main":
    #!/usr/bin/env bash
    set -euo pipefail
    # Assigned on its own line, so a plan that can't be made stops here instead of reading as nothing to check.
    plan=$(cargo run -q -p jw -- affected --base {{base}})
    [ -n "$plan" ] || { echo "ci: nothing to check since {{base}}"; exit 0; }
    printf 'ci: to run\n%s\n' "$plan"
    checks=() times=()
    while IFS= read -r check; do checks+=("$check"); done <<<"$plan"
    for check in "${checks[@]}"; do
        echo "== $check"
        start=$SECONDS
        $check || { echo "ci: failed: $check" >&2; exit 1; }
        times+=("$((SECONDS - start))s  $check")
    done
    printf '%s\n' "ci: passed" "${times[@]}"

# Turn on the privacy hooks for this clone (scripts/privacy-check.py; needs uv).
hooks:
    git config core.hooksPath .githooks

# Scan every tracked file for secrets, personal data, private paths and names, and meta-documents.
privacy:
    scripts/privacy-check.py --tree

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
