// All four WebAssembly builds, plain and relaxed SIMD on one thread and on four, on a drawn picture whose true mask is
// known: the same mask from all, close to the true one, the same refusals, and a photo near the size limit in the
// threaded builds' 2 GB of memory. Node has no GPU, so this is the CPU's path.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { crc32 } from "node:zlib";
import { browserGlobals } from "../../../scripts/wasm-threads-node.mjs";
import { ball, grey, inBall, png } from "./pictures.mjs";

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

let first;
let closeUp;

async function check(build, { Engine, Packer, weights }, threads, memory) {
  assert.equal(weights().packed.bytes, network.length);
  assert.throws(() => new Packer().push(Buffer.from("<!doctype html>")), /not a safetensors file/);
  assert.throws(() => new Packer().finish(), { kind: "weights", message: /0 bytes, not the pinned/ });
  await assert.rejects(Engine.load(new Uint8Array(3)), /3 bytes, not the pinned/);
  await assert.rejects(Engine.load(network, "gpu"), /no GPU adapter/);
  await assert.rejects(Engine.load(network, "tpu"), /is not a device/);
  const engine = await Engine.load(network);
  const started = performance.now();
  const cutout = await engine.cut(photo);
  const ms = Math.round(performance.now() - started);
  assert.deepEqual([cutout.width, cutout.height, cutout.mime, cutout.profile], [900, 600, "image/png", "none"]);
  assert.equal(cutout.device.kind, "cpu");
  assert.equal(cutout.device.threads, threads);
  assert.equal(cutout.seen, 512);
  assert.ok(Math.abs(cutout.coverage - 0.188) < 0.005, `${cutout.coverage}`);
  assert.equal(cutout.image[25], 6, "an RGBA PNG");
  const mask = grey(cutout.mask);
  assert.deepEqual([mask.width, mask.height], [900, 600]);
  const off = mask.pixels.reduce((sum, v, at) => sum + Math.abs(v / 255 - inBall(900, 600, at % 900, Math.floor(at / 900))), 0);
  const wrong = off / mask.pixels.length;
  console.log(`${build}, ${threads} thread(s): ${ms} ms, mask off by ${wrong.toFixed(5)}`);
  assert.ok(wrong < 0.004, `${wrong}`);
  first ??= mask.pixels;
  assert.deepEqual(mask.pixels, first);
  cutout.free();

  await assert.rejects(engine.cut(wall), { kind: "no-subject", message: /no clear subject/ });
  await assert.rejects(engine.cut(huge), /limit/i);
  await assert.rejects(engine.cut(new Uint8Array([1, 2, 3])), { kind: "not-image", message: /not a JPEG, PNG or WebP/ });
  await assert.rejects(engine.cut(photo.subarray(0, photo.length / 2)), { kind: "damaged" });
  await assert.rejects(engine.cut(photo, "jpeg"), /can't be transparent/);
  await assert.rejects(engine.cut(photo, "gif"), Error);
  await assert.rejects(engine.cut(photo, "webp", 0), /between 1 and 100/);
  await assert.rejects(engine.cut(photo, "png", undefined, "white"), /six hexadecimal digits/);
  await assert.rejects(engine.cut(photo, "png", undefined, undefined, "640"), /512, 1024 or full/);
  // And it still works after all those.
  const jpeg = await engine.cut(photo, "jpeg", 85, "ffffff");
  assert.equal(jpeg.mime, "image/jpeg");
  assert.deepEqual([...jpeg.image.subarray(0, 2)], [0xff, 0xd8]);
  jpeg.free();
  console.log(`${build}, ${threads} thread(s): ${Math.round(memory.buffer.byteLength / 1e6)} MB of memory`);
  return engine;
}

for (const build of ["web", "web-relaxed"]) {
  const single = await import(`../pkg/${build}/cutoutworks_wasm.js`);
  const module = readFileSync(resolve(import.meta.dirname, `../pkg/${build}/cutoutworks_wasm_bg.wasm`));
  (await check(build, single, 1, single.initSync({ module }).memory)).free();
}

const stop = browserGlobals(THREADS);
try {
  for (const build of ["pkg-threaded", "pkg-threaded-relaxed"]) {
    const threaded = await import(`../${build}/cutoutworks_wasm.js`);
    const { memory } = await threaded.default();
    await threaded.initThreadPool(THREADS);
    const engine = await check(build, threaded, THREADS, memory);
    const close = await engine.cut(photo, "png", undefined, undefined, "full");
    assert.equal(close.seen, 1024);
    assert.ok(Math.abs(close.coverage - 0.188) < 0.005, `${close.coverage}`);
    closeUp ??= grey(close.mask).pixels;
    assert.deepEqual(grey(close.mask).pixels, closeUp);
    close.free();
    const started = performance.now();
    const large = await engine.cut(ball(8000, 6000));
    assert.deepEqual([large.width, large.height], [8000, 6000]);
    large.free();
    const [ms, mb] = [performance.now() - started, memory.buffer.byteLength / 1e6].map(Math.round);
    console.log(`48 megapixels, ${build}, ${THREADS} threads: ${ms} ms, ${mb} MB of memory`);
    engine.free();
  }
} finally {
  await stop();
}
