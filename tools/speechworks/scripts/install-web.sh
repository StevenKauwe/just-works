#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
repo=$(CDPATH= cd -- "$root/../.." && pwd)
"$root/scripts/build-web.sh"
if [ "${SPEECHWORKS_WASM_THREADS:-0}" = 1 ]; then
  SPEECHWORKS_THREAD_DEST="$root/pkg/threaded" SPEECHWORKS_THREAD_RELAXED=1 \
    "$root/scripts/build-web-threaded.sh"
  printf '%s\n' 'export const runtimeConfig = Object.freeze({threadedAvailable: true});' \
    > "$root/pkg/runtime-config.js"
fi
cargo run --locked --release --manifest-path "$repo/Cargo.toml" -p speechworks-cli -- models bundle --pkg "$root/pkg" "$@"
