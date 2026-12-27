#!/bin/sh
set -eu
usage() {
  echo "Usage: $0 <package> <feature> <plain|relaxed> <out-dir> <out-name>" >&2
  exit 1
}
[ "$#" -eq 5 ] || usage
package=$1
feature=$2
case "$3" in
  plain) relaxed=-relaxed-simd ;;
  relaxed) relaxed=+relaxed-simd ;;
  *) usage ;;
esac
out=$4
name=$5
repo=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)

# WebAssembly threads need std rebuilt with atomics via -Z build-std, available
# only on nightly Rust. Everything else stays on stable.
nightly=nightly-2026-11-14
# Installed once (and never made the default); a present toolchain is used offline.
if ! rustup run "$nightly" rustc --print target-list 2>/dev/null | grep -qx wasm32-unknown-unknown ||
  [ ! -d "$(rustup run "$nightly" rustc --print sysroot 2>/dev/null)/lib/rustlib/src/rust/library" ] ||
  [ ! -d "$(rustup run "$nightly" rustc --print sysroot 2>/dev/null)/lib/rustlib/wasm32-unknown-unknown" ]; then
  rustup toolchain install "$nightly" --profile minimal --component rust-src --target wasm32-unknown-unknown
fi
version=$(awk '/^name = "wasm-bindgen"$/ { getline; gsub(/[^0-9.]/, ""); print; exit }' "$repo/Cargo.lock")
if [ "$(wasm-bindgen --version 2>/dev/null || true)" != "wasm-bindgen $version" ]; then
  echo "Needs wasm-bindgen-cli $version on PATH: run \`just setup\`" >&2
  exit 1
fi

# Given to cargo as an option: a compiler cache (sccache) counts every CARGO_ variable, so with this worktree's path in
# one it would find nothing another worktree compiled.
target=${JW_THREADS_TARGET:-$repo/target/wasm-threaded}
case "$target" in /*) ;; *) target="$repo/$target" ;; esac
export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+simd128,$relaxed,+atomics,+bulk-memory,+mutable-globals -C link-arg=--shared-memory -C link-arg=--max-memory=2147483648 -C link-arg=--import-memory -C link-arg=--export=__wasm_init_tls -C link-arg=--export=__tls_size -C link-arg=--export=__tls_align -C link-arg=--export=__tls_base"
cargo +"$nightly" build --locked --release --target-dir "$target" --target wasm32-unknown-unknown -p "$package" --features "$feature" -Z build-std=panic_abort,std
mkdir -p "$out"
wasm-bindgen "$target/wasm32-unknown-unknown/release/$(printf '%s' "$package" | tr '-' '_').wasm" --target web --out-dir "$out" --out-name "$name"

set -- "$out"/snippets/wasm-bindgen-rayon-*/src/workerHelpers.no-bundler.js
if [ "$#" -ne 1 ] || [ ! -f "$1" ]; then
  echo 'Expected exactly one pinned wasm-bindgen-rayon no-bundler helper' >&2
  exit 1
fi
cp "$repo/scripts/wasm-rayon-worker.js" "$1"
mkdir -p "$out/licenses"
cp "$repo/scripts/licenses/wasm-bindgen-rayon.txt" "$out/licenses/"
printf './%s\n' "${1#"$out"/}"
