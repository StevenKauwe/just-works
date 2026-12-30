// The kernels' test (`check` in crates/birefnet/src/kernel.rs) as both WebAssembly builds compile them, plain and
// relaxed SIMD, run under Node. A kernel that differs from the plain loops traps.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const source = resolve(import.meta.dirname, "test-kernel.rs");
const folder = mkdtempSync(join(tmpdir(), "cutoutworks-kernel-"));
try {
  for (const [build, flags] of [["plain", []], ["relaxed SIMD", ["--cfg", 'feature="relaxed-simd"']]]) {
    const built = join(folder, "kernel.wasm");
    execFileSync("rustc", ["--edition=2024", "--crate-type=cdylib", "--target=wasm32-unknown-unknown", "-Copt-level=3", "-Ctarget-feature=+simd128", ...flags, "-o", built, source], { stdio: "inherit" });
    const { instance } = await WebAssembly.instantiate(readFileSync(built));
    instance.exports.check();
    console.log(`kernels, ${build}: the same as the plain loops`);
  }
} finally {
  rmSync(folder, { recursive: true, force: true });
}
