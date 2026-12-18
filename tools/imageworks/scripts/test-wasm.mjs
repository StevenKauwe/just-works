import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const require = createRequire(import.meta.url);
const { fit } = require("../pkg/node/imageworks_wasm.js");
const data = resolve(import.meta.dirname, "../crates/imageworks/tests/data");
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const cli = join(target, "release/imageworks");

const tmp = mkdtempSync(join(tmpdir(), "imageworks-"));
try {
  for (const name of [
    "oriented.jpg", "alpha.png", "photo.webp",
    "odd.webp", "simple.webp", "narrow.webp", "eight.webp", "fade.webp",
  ]) {
    const file = join(data, name);
    const input = readFileSync(file);
    for (const format of ["jpeg", "png", "webp"]) {
      if ((name === "alpha.png" || name === "fade.webp") && format === "jpeg") {
        assert.throws(() => fit(input, 160, 160, format, 80, "auto"), /transparent/);
        continue;
      }
      const out = join(tmp, name + "." + format);
      const report = JSON.parse(execFileSync(cli, [
        "fit", file, "--no-store", "--out", out, "--json",
        "--width", "160", "--height", "160", "--format", format,
      ], { encoding: "utf8" }));
      const result = fit(input, 160, 160, format, 80, "auto");
      try {
        const bytes = Buffer.from(result.bytes);
        const native = readFileSync(out);
        const first = bytes.findIndex((byte, i) => byte !== native[i]);
        assert.deepEqual(bytes, native,
          `${name} → ${format}: wasm ${bytes.length}, native ${native.length}, first difference ${first}`);
        for (const key of ["width", "height", "format", "mime", "orientation", "profile"]) {
          assert.equal(result[key], report[key], `${name} → ${format} ${key}`);
        }
        assert.equal(result.sourceWidth, report.source_width);
        assert.equal(result.sourceHeight, report.source_height);
        assert.equal(result.device.kind, "cpu");
        assert.equal(result.device.threads, 1);
        console.log(`${name} → ${format}: ${bytes.length} bytes`);
      } finally {
        result.free();
      }
    }
  }
} finally {
  rmSync(tmp, { recursive: true, force: true });
}

const invalid = new Uint8Array([1, 2, 3]);
assert.throws(() => fit(invalid, 160, 160, "jpeg", 80, "auto"), /not a JPEG/);
assert.throws(() => fit(invalid, 160, 160, "jpeg", 80, "gpu"), /no GPU path/);
