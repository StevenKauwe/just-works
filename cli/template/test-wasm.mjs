// The WebAssembly build under Node gives what the native command line gives, byte for byte.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const { tidy } = createRequire(import.meta.url)("../pkg/node/__ident___wasm.js");
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const text = "one  \n\n  two\t\nthrée ";

const tmp = mkdtempSync(join(tmpdir(), "__tool__-"));
try {
  writeFileSync(join(tmp, "in.txt"), text);
  const args = ["tidy", join(tmp, "in.txt"), "--no-store", "--out", join(tmp, "out.txt")];
  execFileSync(join(target, "release/__tool__"), args);
  assert.equal(tidy(text), readFileSync(join(tmp, "out.txt"), "utf8"));
  assert.equal(tidy(text), "one\n\n  two\nthrée");
} finally {
  rmSync(tmp, { recursive: true, force: true });
}
