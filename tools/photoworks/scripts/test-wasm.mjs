import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const require = createRequire(import.meta.url);
const { scrub } = require("../pkg/node/photoworks_wasm.js");
const data = resolve(import.meta.dirname, "../crates/photoworks/tests/data");
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const cli = join(target, "release/photoworks");
const files = readdirSync(data).filter(name => /\.(jpg|png|webp)$/.test(name)).sort();
assert.ok(files.length, `No photo fixtures in ${data}`);

const tmp = mkdtempSync(join(tmpdir(), "photoworks-"));
try {
  for (const name of files) {
    const file = join(data, name);
    const input = readFileSync(file);
    const out = join(tmp, name);
    const report = JSON.parse(execFileSync(cli, ["scrub", file, "--no-store", "--out", out, "--json"], {
      encoding: "utf8",
    }));
    const clean = scrub(input);
    try {
      const bytes = Buffer.from(clean.bytes);
      assert.deepEqual(bytes, readFileSync(out), name);
      assert.ok(!bytes.includes("PLANTED"), `${name} retained planted metadata`);
      for (const key of ["format", "mime", "orientation", "location", "removed"]) {
        assert.deepEqual(clean[key], report[key], `${name} ${key}`);
      }
      const kinds = report.removed.map(r => r.kind).join(", ") || "none";
      console.log(`${name}: ${input.length} -> ${bytes.length} bytes, removed ${kinds}`);
    } finally {
      clean.free();
    }
  }
} finally {
  rmSync(tmp, { recursive: true, force: true });
}

assert.throws(() => scrub(new Uint8Array([1, 2, 3])), error => error instanceof Error && /not a JPEG/.test(error.message));
