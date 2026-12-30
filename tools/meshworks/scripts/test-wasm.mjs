// The WebAssembly build against the native command line, then four threads against one: the same report on made-up
// parts, a 3MF among them, to a millionth; the errors; and a part of a million triangles, timed.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { crc32 } from "node:zlib";
import { browserGlobals } from "../../../scripts/wasm-threads-node.mjs";
import { example, stl } from "../site/example.js";
import { bumpy } from "./bumpy.mjs";

const THREADS = 4;
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const single = createRequire(import.meta.url)("../pkg/node/meshworks_wasm.js");
const dir = mkdtempSync(join(tmpdir(), "meshworks-"));

/** A ZIP of files that are not compressed. */
function zip(files) {
  const [parts, list] = [[], []];
  let at = 0;
  for (const [name, text] of files) {
    const [n, data] = [Buffer.from(name), Buffer.from(text)];
    const facts = Buffer.alloc(26);
    facts.writeUInt16LE(20, 0);
    facts.writeUInt32LE(crc32(data), 10);
    facts.writeUInt32LE(data.length, 14);
    facts.writeUInt32LE(data.length, 18);
    facts.writeUInt16LE(n.length, 22);
    parts.push(Buffer.from("PK\x03\x04"), facts, n, data);
    const where = Buffer.alloc(14);
    where.writeUInt32LE(at, 10);
    list.push(Buffer.from("PK\x01\x02"), Buffer.from([20, 0]), facts, where, n);
    at += 30 + n.length + data.length;
  }
  const directory = Buffer.concat(list);
  const end = Buffer.alloc(18);
  end.writeUInt16LE(files.length, 4);
  end.writeUInt16LE(files.length, 6);
  end.writeUInt32LE(directory.length, 8);
  end.writeUInt32LE(at, 12);
  return Buffer.concat([...parts, directory, Buffer.from("PK\x05\x06"), end]);
}

const tetrahedron = `<?xml version="1.0"?><model unit="centimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources>
  <object id="1"><mesh><vertices><vertex x="0" y="0" z="1"/><vertex x="1" y="0" z="1"/><vertex x="0" y="1" z="1"/><vertex x="0" y="0" z="0"/></vertices>
  <triangles><triangle v1="0" v2="1" v3="2"/><triangle v1="0" v2="3" v3="1"/><triangle v1="0" v2="2" v3="3"/><triangle v1="1" v2="3" v3="2"/></triangles></mesh></object>
  </resources><build><item objectid="1"/><item objectid="1" transform="1 0 0 0 1 0 0 0 1 3 0 2"/></build></model>`;

/** The same shape and words, and the same numbers to a millionth. */
function alike(a, b, where = "report") {
  if (typeof a === "number" && typeof b === "number") {
    assert.ok(Math.abs(a - b) <= 1e-6 * Math.max(1, Math.abs(a)), `${where}: ${a} and ${b}`);
  } else if (a && b && typeof a === "object" && typeof b === "object") {
    assert.deepEqual(Object.keys(a).sort(), Object.keys(b).sort(), where);
    for (const key of Object.keys(a)) alike(a[key], b[key], `${where}.${key}`);
  } else assert.equal(a, b, where);
}

function check(engine, bytes, options) {
  const started = performance.now();
  const model = new engine.Model(bytes);
  const { device, ...report } = model.check(options);
  model.free();
  return { report, device, ms: Math.round(performance.now() - started) };
}

const stop = browserGlobals(THREADS);
try {
  const threaded = await import("../pkg-threaded/meshworks_wasm.js");
  await threaded.default();
  await threaded.initThreadPool(THREADS);
  assert.deepEqual(single.defaultOptions(), { layer_height: 0.2, first_layer: 0.2, line_width: 0.4, overhang: 45, bridge: 10, gap: 0.3, bed_width: 256, bed_depth: 256, max_height: 256 });

  const files = {
    "example.stl": example(),
    "box.stl": stl([[[0, 0, 0], [10, 10, 10]]]),
    "two.3mf": zip([["3D/3dmodel.model", tetrahedron]]),
    "small ball.stl": bumpy(60, 120),
    "ball.stl": bumpy(500, 1000),
  };
  for (const [name, bytes] of Object.entries(files)) {
    const path = join(dir, name);
    writeFileSync(path, bytes);
    const run = (...args) => {
      try {
        return execFileSync(join(target, "release/meshworks"), ["check", path, "--json", "--no-store", "--out", join(dir, "report.json"), ...args], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], maxBuffer: 1 << 28 });
      } catch (error) {
        assert.equal(error.status, 3); // It has errors: the report is there all the same.
        return error.stdout;
      }
    };
    const { device, id, reused, ...native } = JSON.parse(run("--bridge", "12"));
    const one = check(single, bytes, { bridge: 12 });
    const many = check(threaded, bytes, { bridge: 12 });
    assert.deepEqual([one.device.kind, one.device.threads, many.device.threads], ["cpu", 1, THREADS]);
    alike(one.report, native);
    alike(many.report, one.report);
    console.log(`${name}: ${one.report.mesh.triangles} triangles, ${one.report.findings.length} findings, ${one.report.verdict}; ${one.ms} ms on one thread, ${many.ms} ms on ${THREADS}`);
  }

  // The example has one of each, in the places it was drawn with.
  const { report } = check(single, files["example.stl"]);
  assert.deepEqual(report.findings.map((f) => `${f.severity} ${f.kind}`), ["error island", "error overhang", "warning bridge", "warning thin", "note bridge"]);
  const [island, , bridge, thin] = report.findings;
  assert.ok(Math.abs(island.height[0] - 12) < 1e-6 && Math.abs(island.joins_at - 18) < 1e-6);
  assert.ok(Math.abs(bridge.span - 18) < 0.01 && Math.abs(thin.width - 0.25) < 0.001);
  const box = check(single, files["box.stl"]).report;
  assert.deepEqual([box.verdict, box.findings, box.layers], ["good", [], 50]);

  const drawn = new single.Model(files["box.stl"]);
  assert.equal(drawn.positions().length, 12 * 9);
  assert.throws(() => drawn.check({ layer_hight: 1 }), /layer_hight/);
  assert.throws(() => drawn.check({ layer_height: 0 }), /layer height is 0/);
  assert.throws(() => drawn.check(undefined, "gpu"), /no GPU path/);
  assert.throws(() => new single.Model(new Uint8Array([1, 2, 3])), /not an STL or a 3MF/);
  assert.throws(() => new single.Model(files["box.stl"].subarray(0, 300)), /room for 4/);
} finally {
  await stop();
  rmSync(dir, { recursive: true });
}
