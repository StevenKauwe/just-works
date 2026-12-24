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
    for (const [format, ...quality] of [
      ["jpeg"], ["jpeg", "--target", "high"], ["png"], ["webp"], ["webp", "--quality", "35"],
      ["webp", "--target", "80"], ["webp-lossless"],
    ]) {
      const [flag, value] = quality;
      const wanted = flag === "--target" ? { target: Number(value) || value } : value && Number(value);
      if ((name === "alpha.png" || name === "fade.webp") && format === "jpeg") {
        assert.throws(() => fit(input, 160, 160, format, wanted, "auto"), /transparent/);
        continue;
      }
      const out = join(tmp, `${name}.${format}`);
      const report = JSON.parse(execFileSync(cli, [
        "fit", file, "--no-store", "--out", out, "--json",
        "--width", "160", "--height", "160", "--format", format, ...quality,
      ], { encoding: "utf8" }));
      const result = fit(input, 160, 160, format, wanted, "auto");
      try {
        const bytes = Buffer.from(result.bytes);
        const native = readFileSync(out);
        const first = bytes.findIndex((byte, i) => byte !== native[i]);
        assert.deepEqual(bytes, native,
          `${name} → ${format}: wasm ${bytes.length}, native ${native.length}, first difference ${first}`);
        for (const key of ["width", "height", "format", "mime", "orientation", "profile", "quality"]) {
          assert.equal(result[key] ?? null, report[key], `${name} → ${format} ${key}`);
        }
        assert.equal(result.sourceWidth, report.source_width);
        assert.equal(result.sourceHeight, report.source_height);
        // The last step to a score is a power, which each platform's maths library rounds its own way.
        if (report.score === null) assert.equal(result.score, undefined);
        else assert.ok(Math.abs(result.score - report.score) < 1e-9);
        assert.equal(result.targetMet ?? null, report.target_met);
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
for (const quality of [0, 101, 256, 80.5, NaN, "80", {}, { target: "great" }, { target: 101 }, { target: -1 }]) {
  assert.throws(() => fit(invalid, 160, 160, "webp", quality, "auto"), /quality is|a target is/, String(quality));
}
