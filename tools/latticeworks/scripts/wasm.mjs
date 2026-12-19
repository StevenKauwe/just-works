import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import init, { solve, check } from "../pkg/web/latticeworks_wasm.js";

const bytes = readFileSync(new URL("../pkg/web/latticeworks_wasm_bg.wasm", import.meta.url));
await init({ module_or_path: bytes });
if (process.argv[2]) {
  const data = readFileSync(process.argv[2], "utf8");
  const native = JSON.parse(readFileSync(process.argv[3], "utf8"));
  const hint = process.argv[4] ? readFileSync(process.argv[4], "utf8") : undefined;
  const callback = hint === undefined ? undefined : message => {
    if (message) {
      const event = JSON.parse(message);
      if (event.type === "solution") {
        assert.deepEqual(JSON.parse(check(data, JSON.stringify(event.values))), event.objectives);
      }
    }
    return false;
  };
  const answer = JSON.parse(solve(data, '{"seed":1729,"time_ms":60000}', "auto", callback, hint));
  assert.deepEqual(answer.hint, native.hint);
  assert.equal(answer.status, native.status);
  assert.deepEqual(answer.tiers, native.tiers);
  assert.deepEqual(answer.core, native.core);
  assert.equal(answer.core_minimal, native.core_minimal);
  assert.equal(answer.device.kind, "cpu");
  assert.equal(answer.device.threads, 1);
  process.stdout.write(JSON.stringify(answer));
  if (answer.values) {
    assert.deepEqual(JSON.parse(check(data, JSON.stringify(answer.values))), answer.tiers.map(t => t.value));
  }
} else {
  const size = gzipSync(bytes, { level: 9 }).length;
  assert.ok(size < 3_000_000);
  const model = '{"vars":[{"lo":0,"hi":1}],"minimize":[[[0,-2]]]}';
  const events = [];
  const answer = JSON.parse(solve(model, "{}", "cpu", message => {
    if (message) events.push(JSON.parse(message).type);
    return false;
  }));
  assert.equal(answer.status, "optimal");
  assert.equal(answer.hint, null);
  assert.deepEqual(events, ["progress", "solution"]);
  const solutions = [];
  const hinted = JSON.parse(solve(model, "{}", "cpu", message => {
    if (message) {
      const event = JSON.parse(message);
      if (event.type === "solution") solutions.push(event);
    }
    return false;
  }, "[0]"));
  assert.deepEqual(solutions[0], {type: "solution", tier: 0, values: [0], objectives: [0]});
  assert.deepEqual(hinted.hint, {given: 1, feasible: true, objectives: [0], kept: 0});
  assert.equal(hinted.status, answer.status);
  assert.deepEqual(hinted.tiers, answer.tiers);
  const early = JSON.parse(solve(model, '{"max_nodes":0}', "cpu", undefined, "[0]"));
  assert.equal(early.status, "feasible");
  assert.deepEqual(early.values, [0]);
  const partialHint = JSON.parse(solve(model, "{}", "cpu", undefined, "[null]"));
  assert.deepEqual(partialHint.hint, {given: 0, feasible: false, objectives: null, kept: 0});
  assert.deepEqual(partialHint.tiers, answer.tiers);
  for (const badHint of ["{", "[]", "[2]"]) {
    assert.throws(() => solve(model, "{}", "cpu", undefined, badHint));
  }
  assert.equal(JSON.parse(solve(model, "{}", "auto", () => true)).status, "unknown");
  assert.equal(JSON.parse(solve(model, '{"time_ms":0}', "auto")).status, "unknown");
  const conflict = JSON.stringify({
    vars: [{lo:0,hi:1}, {lo:0,hi:1}],
    constraints: [
      {name:"pin:A", kind:{exactly_one:[0]}},
      {name:"pin:B", kind:{exactly_one:[1]}},
      {name:"exclusive", kind:{at_most_one:[0,1]}},
      {name:"unused", kind:{at_most_one:[0]}}
    ]
  });
  const partial = JSON.parse(solve(conflict, '{"max_nodes":2}', "cpu"));
  assert.equal(partial.status, "infeasible");
  assert.equal(partial.core_minimal, false);
  assert.deepEqual(partial.core, ["exclusive","pin:A","pin:B","unused"]);
  const complete = JSON.parse(solve(conflict, "{}", "cpu"));
  assert.equal(complete.core_minimal, true);
  assert.deepEqual(complete.core, ["exclusive","pin:A","pin:B"]);
  assert.throws(() => check(model, "[2]"));
  assert.throws(() => solve(model, "{}", "gpu"));
  console.log(`WebAssembly smoke passed, ${size} gzip bytes`);
}
