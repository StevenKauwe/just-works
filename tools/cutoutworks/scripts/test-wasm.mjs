// Both WebAssembly builds, on one thread and on four, against the native command line: the same mask within a measured
// tolerance (their SIMD rounds differently), the same refusals, and a photo near the size limit in the threaded build's
// 2 GB of memory.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { crc32 } from "node:zlib";
import { browserGlobals } from "../../../scripts/wasm-threads-node.mjs";
import { ball, grey, png } from "./pictures.mjs";

const THREADS = 4;
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const cli = join(target, "release/cutoutworks");
const network = readFileSync(execFileSync(cli, ["weights"], { encoding: "utf8" }).trim());
const photo = ball(900, 600);
const wall = png(300, 200, () => [200, 200, 200]);
const huge = Buffer.from(photo);
huge.writeUInt32BE(60000, 16);
huge.writeUInt32BE(60000, 20);
huge.writeUInt32BE(crc32(huge.subarray(12, 29)), 29);

const folder = mkdtempSync(join(tmpdir(), "cutoutworks-"));
let native;
try {
  writeFileSync(join(folder, "photo.png"), photo);
  execFileSync(cli, ["cut", join(folder, "photo.png"), "--mask", "--no-store", "--out", join(folder, "mask.png")], { stdio: "pipe" });
  native = grey(readFileSync(join(folder, "mask.png")));
} finally {
  rmSync(folder, { recursive: true });
}

function check({ Engine, weights }, threads, memory) {
  assert.equal(weights().bytes, network.length);
  assert.throws(() => new Engine(new Uint8Array(3)), /3 bytes, not the pinned/);
  const engine = new Engine(network);
  const started = performance.now();
  const cutout = engine.cut(photo);
  const ms = Math.round(performance.now() - started);
  assert.deepEqual([cutout.width, cutout.height, cutout.mime, cutout.profile], [900, 600, "image/png", "none"]);
  assert.equal(cutout.device.kind, "cpu");
  assert.equal(cutout.device.threads, threads);
  assert.ok(Math.abs(cutout.coverage - 0.188) < 0.005, `${cutout.coverage}`);
  assert.equal(cutout.image[25], 6, "an RGBA PNG");
  const mask = grey(cutout.mask);
  assert.deepEqual([mask.width, mask.height], [900, 600]);
  const worst = mask.pixels.reduce((most, v, at) => Math.max(most, Math.abs(v - native.pixels[at])), 0);
  console.log(`${threads} thread(s): ${ms} ms, mask within ${worst} of 255 of the native one`);
  assert.ok(worst <= 5, `${worst}`);
  cutout.free();

  const jpeg = engine.cut(photo, "jpeg", 85, "ffffff", "cpu");
  assert.equal(jpeg.mime, "image/jpeg");
  assert.deepEqual([...jpeg.image.subarray(0, 2)], [0xff, 0xd8]);
  jpeg.free();

  assert.throws(() => engine.cut(wall), /no clear subject/);
  assert.throws(() => engine.cut(huge), /limit/i);
  assert.throws(() => engine.cut(new Uint8Array([1, 2, 3])), /not a JPEG, PNG or WebP/);
  assert.throws(() => engine.cut(photo.subarray(0, photo.length / 2)), Error);
  assert.throws(() => engine.cut(photo, "jpeg"), /can't be transparent/);
  assert.throws(() => engine.cut(photo, "gif"), Error);
  assert.throws(() => engine.cut(photo, "webp", 0), /between 1 and 100/);
  assert.throws(() => engine.cut(photo, "png", undefined, "white"), /six hexadecimal digits/);
  assert.throws(() => engine.cut(photo, "png", undefined, undefined, "gpu"), /no GPU path/);
  // And it still works after all those.
  engine.cut(photo).free();
  console.log(`${threads} thread(s): ${Math.round(memory.buffer.byteLength / 1e6)} MB of memory`);
  return engine;
}

const single = await import("../pkg/web/cutoutworks_wasm.js");
const module = readFileSync(resolve(import.meta.dirname, "../pkg/web/cutoutworks_wasm_bg.wasm"));
check(single, 1, single.initSync({ module }).memory).free();

const stop = browserGlobals(THREADS);
try {
  const threaded = await import("../pkg-threaded/cutoutworks_wasm.js");
  const { memory } = await threaded.default();
  await threaded.initThreadPool(THREADS);
  const engine = check(threaded, THREADS, memory);
  const started = performance.now();
  const large = engine.cut(ball(8000, 6000));
  assert.deepEqual([large.width, large.height], [8000, 6000]);
  large.free();
  const [ms, mb] = [performance.now() - started, memory.buffer.byteLength / 1e6].map(Math.round);
  console.log(`48 megapixels on ${THREADS} threads: ${ms} ms, ${mb} MB of memory`);
  engine.free();
} finally {
  await stop();
}
