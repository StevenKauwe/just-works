#!/bin/sh
# Build the serial WASM runtime (plain and relaxed SIMD) and its JS bridge into pkg/.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
repo=$(CDPATH= cd -- "$root/../.." && pwd)
cd "$root"
if [ "$(wasm-bindgen --version 2>/dev/null || true)" != 'wasm-bindgen 0.2.129' ]; then
  echo 'Needs wasm-bindgen-cli 0.2.129 on PATH: run `just setup` in just-works.' >&2; exit 1
fi
target=${CARGO_TARGET_DIR:-"$repo/target"}
case "$target" in /*) ;; *) target="$repo/$target" ;; esac
mkdir -p "$root/pkg"
# Never ship an optional shared-memory build left over from different source. The
# opt-in installer rebuilds it after both compatible single-thread artifacts.
rm -rf "$root/pkg/threaded"
flags=${RUSTFLAGS:-}
for variant in plain relaxed; do
  feature=-relaxed-simd
  out="$root/pkg"
  if [ "$variant" = relaxed ]; then
    feature=+relaxed-simd
    out="$root/pkg/relaxed"
  fi
  RUSTFLAGS="$flags -C target-feature=+simd128,$feature" \
    cargo build --locked --release --target wasm32-unknown-unknown -p speechworks-wasm
  mkdir -p "$out"
  wasm-bindgen "$target/wasm32-unknown-unknown/release/speechworks_wasm.wasm" \
    --target web --out-dir "$out" --out-name speechworks_web
done
cp "$root"/web/*.js "$root/pkg/"
cp "$repo/LICENSE-MIT" "$repo/LICENSE-APACHE" "$root/THIRD_PARTY_NOTICES.md" "$root/pkg/"
mkdir -p "$root/pkg/licenses"
cp "$root"/licenses/*.txt "$root/pkg/licenses/"
