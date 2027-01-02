// The WebAssembly build under Node against the native command line: the same bend, clip and shrinkage to a part in ten
// thousand (both on the CPU, where rounding still differs a little), the same files, and the errors.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { example } from "../site/example.js";

const { Model, bars, curled: ownCurl, gauge, material, materials, measured, shrinkage, snap } = createRequire(import.meta.url)("../pkg/node/strainworks_wasm.js");
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const dir = mkdtempSync(join(tmpdir(), "strainworks-"));

/** The native command line: what it prints, whether the part holds (0) or not (3). */
const native = (...args) => new Promise((done, no) => {
  execFile(join(target, "release/strainworks"), args, { cwd: dir }, (error, out, err) => {
    if (error && error.code !== 3) no(new Error(err));
    else done(out);
  });
});

/** The same shape and words, and numbers to `within`. */
function alike(a, b, where, within = 1e-4) {
  if (typeof a === "number" && typeof b === "number") {
    assert.ok(Math.abs(a - b) <= within * Math.max(Math.abs(a), Math.abs(b)) + 1e-9, `${where}: ${a} and ${b}`);
  } else if (a && b && typeof a === "object" && typeof b === "object") {
    assert.deepEqual(Object.keys(a).sort(), Object.keys(b).sort(), where);
    for (const key of Object.keys(a)) alike(a[key], b[key], `${where}.${key}`, within);
  } else assert.equal(a, b, where);
}

try {
  const hook = example();
  writeFileSync(join(dir, "hook.stl"), hook);
  const model = new Model(hook);
  assert.equal(model.positions().length, (hook.length - 84) / 50 * 9);
  // The spot is pushed from the middle of the bend, where a bag's strap lies.
  const at = { hold: ["x=min"], push: "near=14,4,6,5", toward: [0, -1, 0], cells: 6000, material: "petg" };
  const flags = ["bend", "hook.stl", "--hold", "x=min", "--push", "near=14,4,6,5", "--toward=-y", "--cells", "6000", "--material", "petg", "--device", "cpu", "--no-store", "--json"];
  const cases = [[{ newtons: 60, fill: { pattern: "grid" } }, ["--newtons", "60", "--pattern", "grid", "--out", "bent"]], [{ mm: 6, fill: { pattern: "adaptive-cubic" } }, ["--mm", "6", "--pattern", "adaptive-cubic", "--out", "far"]]];
  const printed = Promise.all(cases.map(([, more]) => native(...flags, ...more)));
  for (const [i, [by]] of cases.entries()) {
    const started = performance.now();
    const bent = await model.bend({ ...at, ...by });
    const ms = Math.round(performance.now() - started);
    const { device, ...report } = bent.report();
    const { device: ran, id, reused, ...expected } = JSON.parse((await printed)[i]);
    assert.deepEqual([device.kind, device.threads, ran.kind], ["cpu", 1, "cpu"]);
    // Where two places are strained alike, either may be named; and how the two runs differ is a small difference.
    for (const r of [report, expected]) {
      for (const s of [r.stretched, r.layers]) delete s.at;
      delete r.doubt;
      delete r.rounds;
    }
    alike(report, expected, Object.keys(by)[0], 1e-3);
    const [rest, full] = [bent.shape(0), bent.shape(1)];
    assert.equal(rest.positions.length, full.positions.length);
    assert.equal(rest.share.length * 3, rest.positions.length);
    console.log(`hook: ${report.cells} boxes, ${report.force.toFixed(1)} N, ${report.moved.toFixed(2)} mm, ${report.verdict}, ${ms} ms on one thread`);
    bent.free();
  }

  // How it curls on a table, and with a curl of one's own.
  const curled = await model.warp({ cells: 6000, material: "abs" });
  const { device: here, ...curl } = curled.report();
  const { device: there, id, reused, ...same } = JSON.parse(await native("warp", "hook.stl", "--cells", "6000", "--material", "abs", "--device", "cpu", "--no-store", "--json", "--out", "curled"));
  assert.deepEqual([here.kind, there.kind], ["cpu", "cpu"]);
  assert.equal(curl.corners.length, same.corners.length);
  for (const r of [curl, same]) delete r.corners;
  alike(curl, same, "warp", 1e-3);
  assert.ok(curl.rises > 0 && curled.shape(1).positions.length === curled.shape(0).positions.length);
  curled.free();
  alike(ownCurl("pla", 0.5), JSON.parse(await native("calibrate", "--rises", "0.5")), "curled");

  const clip = { length: 15, thickness: 2, width: 6, catch: 1.5, back: 45 };
  alike(snap(clip, "tpu"), JSON.parse(await native("snap", ..."--length 15 --thickness 2 --width 6 --catch 1.5 --back 45 --material tpu --json".split(" "))), "snap");
  const sizes = [["outside", 100, 99.7], ["inside", 80, 79.58], ["height", 40, 39.88]];
  alike(shrinkage(sizes.map(([what, drawn, measured]) => ({ what, drawn, measured }))),
    JSON.parse(await native("measure", ...sizes.map(([what, a, b]) => `${what}=${a}:${b}`), "--json")), "shrinkage");
  alike(materials(), JSON.parse(await native("materials", "--json")), "materials");
  await native("gauge", "--no-store", "--out", "gauge.stl");
  assert.ok(readFileSync(join(dir, "gauge.stl")).equals(Buffer.from(gauge())), "the same test print");
  await native("bars", "--no-store", "--out", "bars.stl");
  assert.ok(readFileSync(join(dir, "bars.stl")).equals(Buffer.from(bars())), "the same test bars");
  const mine = measured("pla", { kg: 0.5, sag: 4, breaks: 2.6 }, { kg: 0.5, sag: 5 });
  alike(mine, JSON.parse(await native("calibrate", "--lying", "0.5:4:2.6", "--standing", "0.5:5")), "measured");
  alike(snap(clip, mine).aside / snap(clip, "pla").aside, mine.young.along / 2680, "own figures", 1e-6);
  // A plastic that was kept as JSON is the same again, and one that is damaged is refused.
  assert.deepEqual(material(JSON.parse(JSON.stringify(mine))), mine);
  assert.deepEqual(material("petg"), materials()[1]);
  const { friction, ...less } = mine;
  for (const damaged of [less, { ...mine, older: 1 }, { ...mine, young: { along: -1, across: 2000 } }, "wood", null]) assert.throws(() => material(damaged));
  const ways = await model.ways({ ...at, newtons: 10, cells: 2000 }, "cpu");
  assert.deepEqual(ways.map((w) => w.up).sort(), ["x", "y", "z"]);
  assert.ok(ways[0].report.margin >= ways[1].report.margin && ways[1].report.margin >= ways[2].report.margin);
  await native("shrink", "hook.stl", "--along", "0.4", "--across", "0.3", "--no-store", "--out", "larger.stl");
  assert.ok(readFileSync(join(dir, "larger.stl")).equals(Buffer.from(model.scaled(0.004, 0.003))), "the same scaled model");

  await assert.rejects(model.bend({ ...at, newtons: 1, mm: 1 }), /one of newtons and mm/);
  await assert.rejects(model.bend({ ...at, newton: 1 }), /newton/);
  await assert.rejects(model.bend({ ...at, newtons: 1, hold: ["w=min"] }), /no place on a model/);
  await assert.rejects(model.bend({ ...at, newtons: 1, material: "wood" }), /not a material/);
  await assert.rejects(model.bend({ ...at, newtons: 1 }, "gpu"), /GPU/);
  assert.throws(() => snap({ length: 15 }), /missing field/);
  assert.throws(() => new Model(new Uint8Array([1, 2, 3])), /not an STL or a 3MF/);
} finally {
  rmSync(dir, { recursive: true });
}
