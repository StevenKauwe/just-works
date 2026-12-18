#!/bin/sh
# Optional shared-memory runtime. Does not change the ordinary build or server headers.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
repo=$(CDPATH= cd -- "$root/../.." && pwd)
cd "$root"
out=${SPEECHWORKS_THREAD_DEST:-"$root/pkg-threaded"}
case "$out" in /*) ;; *) out="$root/$out" ;; esac
mode=plain
if [ "${SPEECHWORKS_THREAD_RELAXED:-0}" = 1 ]; then mode=relaxed; fi
result=$("$repo/scripts/wasm-threaded.sh" speechworks-wasm wasm-threads "$mode" "$out" speechworks_web)
helper=$(printf '%s\n' "$result" | tail -n 1)
python3 - "$out" "$mode" "$helper" <<'PY'
from pathlib import Path
import sys
out=Path(sys.argv[1])
requires_relaxed=sys.argv[2]=="relaxed"
relative=sys.argv[3]
(out/'thread-pool.js').write_text("import * as wasm from './speechworks_web.js';\nexport {terminateWorkers, setWorkerOwner, setWorkerErrorHandler} from "+repr(relative)+";\nexport {wasm};\nexport const requiresRelaxedSimd="+str(requires_relaxed).lower()+";\n")
PY
cp "$repo/LICENSE-MIT" "$repo/LICENSE-APACHE" "$root/THIRD_PARTY_NOTICES.md" "$out/"
cp "$root/docs/wasm-threads.md" "$out/README.md"
printf 'Optional shared-memory runtime: %s\n' "$out"
