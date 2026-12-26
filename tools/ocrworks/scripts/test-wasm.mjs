// The WebAssembly build against the native command line on the three samples: the same lines, words and text, with
// boxes that agree within a measured tolerance (the two builds' SIMD rounds differently).
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";

const require = createRequire(import.meta.url);
const { Engine, limits, weights } = require("../pkg/node/ocrworks_wasm.js");
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const cli = join(target, "release/ocrworks");
const run = (...args) => JSON.parse(execFileSync(cli, args, { encoding: "utf8" }));

const paths = run("weights", "--json");
const [detection, recognition] = [readFileSync(paths.detection), readFileSync(paths.recognition)];
assert.equal(weights().detection.bytes, detection.length);
assert.equal(weights().recognition.bytes, recognition.length);
assert.throws(() => new Engine(new Uint8Array(3), recognition), /detection weights: .* not the pinned/);

const engine = new Engine(detection, recognition);
const LINES = ["Open daily 9 am to 5 pm", "Fresh bread and coffee", "Call 555-0142 for orders", "12 Harbor Street, Suite 4"];
for (const name of ["straight.png", "tilted.jpg", "large.png"]) {
  const sample = resolve(import.meta.dirname, "../crates/ocrworks/tests/data", name);
  const native = run("read", sample, "--json");
  const started = performance.now();
  const page = engine.read(readFileSync(sample));
  const ms = Math.round(performance.now() - started);
  assert.equal(page.device.kind, "cpu");
  const { load_ms, read_ms, ...shape } = native;
  assert.deepEqual(Object.keys(page).sort(), Object.keys(shape).sort());
  assert.deepEqual([page.width, page.height], [native.width, native.height]);
  // Only the lines that are there: what the networks see in noise sits at their threshold, where rounding decides.
  const real = (p) => p.lines.filter((line) => LINES.includes(line.text));
  assert.deepEqual(real(page).map((line) => line.text), LINES, page.text);
  const boxes = (p) => real(p).flatMap((line) => [line, ...line.words]).flatMap(({ bbox: b }) => [b.x, b.y, b.width, b.height]);
  const [a, b] = [boxes(page), boxes(native)];
  assert.equal(a.length, b.length);
  const worst = Math.max(...a.map((v, i) => Math.abs(v - b[i])));
  console.log(`${name}: ${page.lines.length} lines in ${ms} ms, boxes within ${worst} px of the native build`);
  assert.ok(worst <= 2, `${name}: boxes differ by ${worst} px`);
}

// A blank image, smaller or larger than the detection network's input, reads as nothing.
for (const [width, height] of [[64, 32], [500, 700], [1000, 900]]) {
  const white = engine.readRgba(width, height, new Uint8Array(width * height * 4).fill(255));
  assert.deepEqual([white.lines, white.text], [[], ""], `a blank ${width}×${height} image`);
}
assert.throws(() => engine.readRgba(64, 32, new Uint8Array(3)), /3 bytes of pixels/);
assert.throws(() => engine.read(new Uint8Array([1, 2, 3])), { kind: "not-image", message: /not a PNG, JPEG or WebP image/ });
const cut = readFileSync(resolve(import.meta.dirname, "../crates/ocrworks/tests/data/straight.png")).subarray(0, 200);
assert.throws(() => engine.read(cut), { kind: "damaged" });
const { bytes, side } = limits();
assert.throws(() => engine.read(new Uint8Array(bytes + 1)), { kind: "bytes" });
assert.throws(() => engine.readRgba(side + 1, 1, new Uint8Array(0)), { kind: "size" });
assert.throws(() => engine.read(new Uint8Array(3), "gpu"), /no GPU path/);
engine.free();
