// BrushWorks' binding under Node (run after `just brushworks wasm`): a program and a scene of flat shapes painted
// to RGBA on the CPU (Node has no WebGPU).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { initSync, use_device, paint_program, paint_shapes } from "../pkg/brushworks_wasm.js";

initSync({ module: readFileSync(new URL("../pkg/brushworks_wasm_bg.wasm", import.meta.url)) });

const opaque = (pixels) => pixels.every((v, i) => i % 4 !== 3 || v === 255);

test("paint_program paints a program to RGBA", () => {
  const program = JSON.stringify({
    format: "brushworks-program/1", canvas: { width: 48, height: 32, ground: "#336699" },
    passes: [{
      name: "paint",
      items: [{ stroke: { seed: 1, tool: "flat", path: [[4, 16], [44, 16]], width: 10, color: "#eeddcc" } }],
    }],
  });
  const { pixels, width, height } = paint_program(program);
  assert.deepEqual([width, height, pixels.length], [48, 32, 48 * 32 * 4]);
  assert.ok(opaque(pixels));
  const at = (x, y) => [...pixels.slice(4 * (y * 48 + x), 4 * (y * 48 + x) + 3)];
  assert.notDeepEqual(at(24, 16), at(24, 2), "the stroke is not the ground");
  assert.deepEqual([...paint_program(program, 0).pixels], [...pixels], "the same every time");
  assert.throws(() => paint_program("{}"), /missing field/);
});

test("paint_program rejects a second passes array and duplicate pass fields", () => {
  const start = '{"format":"brushworks-program/1","canvas":{"width":48,"height":32,"ground":"#336699"},"passes":';
  const pass = '{"name":"sky","items":[]}';
  assert.throws(() => paint_program(start + '[' + pass + '],"pa\\u0073ses":[]}'), /duplicate field .passes./);
  assert.throws(() => paint_program(start + '[{"name":"sky","items":[],"items":[]}]}'), /duplicate field .items./);
});

test("paint_program rejects repeated names in its palette, brushes and regions", () => {
  const start = '{"format":"brushworks-program/1","canvas":{"width":48,"height":32,"ground":"#336699"},"passes":[]';
  for (const [map, name, escaped, value] of [
    ["palette", "blue", String.raw`bl\u0075e`, '"#336699"'],
    ["brushes", "broad", String.raw`br\u006fad`, '{"tool":"round"}'],
    ["regions", "water", String.raw`wa\u0074er`, '{"points":[[0,0],[48,0],[48,32]]}'],
  ]) {
    const duplicate = `${start},"${map}":{"${name}":${value},"${escaped}":${value}}}`;
    assert.throws(() => paint_program(duplicate), new RegExp("duplicate field ."+name+"."));
  }
});

test("paint_shapes paints flat shapes, showing its steps", async () => {
  // one shape: r g b flags id n x0 y0 ... (see brushworks_wasm::scene::encode), a square in the middle of 64 x 36
  const marks = new Float32Array([200, 120, 60, 1, 1, 4, 16, 6, 48, 6, 48, 30, 16, 30]);
  const steps = [];
  const options = JSON.stringify({ width: 64, height: 36, steps: 2 });
  const device = await use_device("cpu");
  const painted = await paint_shapes(marks, options, (px, k, n) => steps.push([px.length, k, n]));
  assert.equal(painted.device.kind, "cpu");
  assert.deepEqual(painted.device, device);
  assert.deepEqual([painted.width, painted.height, painted.pixels.length], [64, 36, 64 * 36 * 4]);
  assert.ok(opaque(painted.pixels));
  assert.deepEqual(steps, [[64 * 36 * 4, 1, 2]], "one step on the way, then the painting");
  await assert.rejects(paint_shapes(marks, '{"width": 0}', null), /above 0/);
});


test("paint_shapes rejects partial records before painting any marks", async () => {
  const first = [200, 120, 60, 1, 1, 4, 16, 6, 48, 6, 48, 30, 16, 30];
  const second = [40, 140, 220, 1, 2, 4, 26, 14, 44, 14, 44, 27, 26, 27];
  const stroke = [240, 240, 240, 16, 1, 2, 4, 2, 20, 18, 44, 22];
  const options = JSON.stringify({ width: 64, height: 36, steps: 2 });
  await use_device("cpu");
  const paint = async (marks, onStep = null) => paint_shapes(new Float32Array(marks), options, onStep);
  const original = await paint(first);
  for (const suffix of [
    second.slice(0, 5), second.slice(0, -1),
    stroke.slice(0, 7), stroke.slice(0, -1), [99],
    ...[-1, 0.5, NaN, Infinity].map(n => [1, 2, 3, 0, 2, n]),
  ]) {
    let callbacks = 0;
    await assert.rejects(paint([...first, ...suffix], () => callbacks++), /marks\[1\]:/);
    assert.equal(callbacks, 0, "an invalid scene must not publish partial frames");
  }
  for (const suffix of [second, stroke]) {
    const complete = await paint([...first, ...suffix]);
    assert.notDeepEqual(complete.pixels, original.pixels);
  }
  assert.deepEqual((await paint(first)).pixels, original.pixels, "a failed request does not affect the next one");
  assert.equal((await paint([])).pixels.length, 64 * 36 * 4, "an empty scene is not malformed");
});
