// The WebAssembly build under Node gives what the native command line gives. Not to the last bit: the two have their
// own exp and ln.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const wasm = createRequire(import.meta.url)("../pkg/node/processworks_wasm.js");
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const example = (name) => join(import.meta.dirname, "../examples", name);
const text = (name) => readFileSync(example(name), "utf8");
const native = (...args) => {
  const folder = mkdtempSync(join(tmpdir(), "processworks-"));
  try {
    const out = join(folder, "result.json");
    execFileSync(join(target, "release/processworks"), [...args, "--no-store", "--out", out], { stdio: "pipe" });
    return JSON.parse(readFileSync(out, "utf8"));
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
};

// The same shape, words and numbers. How often a solver went round, and what is left of its error, may differ.
const counts = /passes|steps|iterations|evaluations|solves|rejected|error|residual|balance|certificate|worst|work\.|device/;
function same(a, b, off, at = "") {
  const amount = (x) => typeof x === "string" && /^(-?[\d.]+(?:e-?\d+)?)(?: (\S+))?$/.exec(x);
  const [one, other] = [amount(a), amount(b)];
  if (one && other) {
    assert.equal(one[2], other[2], at);
    same(Number(one[1]), Number(other[1]), off, at);
  } else if (typeof a === "number" && typeof b === "number") {
    const scale = Math.max(Math.abs(a), Math.abs(b), 1e-6);
    assert.ok(Math.abs(a - b) <= off * scale, `${at}: ${a} and ${b}`);
  } else if (a && b && typeof a === "object") {
    const keys = (o) => Object.keys(o).filter((k) => !counts.test(k));
    assert.deepEqual(keys(a), keys(b), at);
    for (const k of keys(a)) same(a[k], b[k], off, `${at}.${k}`);
  } else assert.equal(a, b, at);
}

for (const name of ["starter.json", "hydrodealkylation.json", "distillation.json", "evaporator.json", "wellhead.json"]) {
  const [here, there] = [JSON.parse(wasm.run(text(name))), native("run", example(name))];
  same(here, there, 1e-6, name);
  // The certificate bounds what is left of the solver's error: the same bounds are there, each of its own size.
  same(here.certificate, there.certificate, Infinity, `${name} certificate`);
  assert.ok(here.certificate.plant.material < 1e-6 && here.certificate.plant.energy < 1, name);
}

same(
  JSON.parse(wasm.sweep(text("starter.json"), ["feeds.feed.flow=50,100"], ["streams.vapor.flow"], false)),
  native("sweep", example("starter.json"), "--vary", "feeds.feed.flow=50,100", "--show", "streams.vapor.flow"),
  1e-6,
  "sweep",
);

// With steps finer than the comparison: on the way through a coarse one the two take steps of their own.
const fine = JSON.stringify({ ...JSON.parse(text("drum.json")), tolerance: 1e-9 });
const over = JSON.parse(wasm.simulate(fine));
const last = (name) => over.columns.find((c) => c.name === name).values.at(-1);
const folder = mkdtempSync(join(tmpdir(), "processworks-"));
writeFileSync(join(folder, "drum.json"), fine);
const there = native("simulate", join(folder, "drum.json"));
rmSync(folder, { recursive: true, force: true });
same(over.columns, there.columns, 1e-4, "drum");
assert.ok(Math.abs(last("drum.p") / 8e5 - 1) < 1e-3);

assert.equal(JSON.parse(wasm.compounds("benzene"))[0].cas, "71-43-2");
assert.throws(() => wasm.run("{}"), /missing field/);
assert.throws(() => wasm.run(text("starter.json"), "gpu"), /no GPU path/);
assert.equal(JSON.parse(wasm.run(text("starter.json"), "cpu")).device.why, "asked for");
