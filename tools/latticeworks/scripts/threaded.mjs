// Exercise the repository's no-bundler worker loader with actual shared
// memory and Node threads. Supply Web Worker globals and file URL fetching.
import { Worker as Thread, parentPort, workerData } from "node:worker_threads";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { gzipSync } from "node:zlib";
import { execFileSync } from "node:child_process";

const children = [];
class BrowserWorker extends EventTarget {
  constructor(url, {name}) {
    super();
    this.thread = new Thread(new URL(import.meta.url), {workerData: {url: url.href, name}});
    this.thread.on("message", data => this.dispatchEvent(new MessageEvent("message", {data})));
    this.thread.on("error", error => this.dispatchEvent(Object.assign(new Event("error"), {error})));
    children.push(this.thread);
  }
  postMessage(value) { this.thread.postMessage(value); }
  terminate() { return this.thread.terminate(); }
}
globalThis.self = globalThis;
globalThis.fetch = async url => new Response(await readFile(url), {
  headers: {"Content-Type": "application/wasm"}
});
if (workerData) {
  globalThis.name = workerData.name;
  globalThis.location = new URL(workerData.url);
  const events = new EventTarget();
  globalThis.addEventListener = events.addEventListener.bind(events);
  globalThis.removeEventListener = events.removeEventListener.bind(events);
  globalThis.postMessage = data => parentPort.postMessage(data);
  await import(workerData.url);
  parentPort.on("message", data => events.dispatchEvent(new MessageEvent("message", {data})));
} else {
  Object.defineProperty(globalThis, "navigator", {value: { hardwareConcurrency: 4 }});
  globalThis.crossOriginIsolated = true;
  globalThis.Worker = BrowserWorker;
  const bytes = await readFile(new URL("../pkg-threaded/latticeworks_wasm_bg.wasm", import.meta.url));
  const size = gzipSync(bytes, { level: 9 }).length;
  assert.ok(size < 3_000_000);
  const model = execFileSync("python3", ["-B", "scripts/fixtures.py", "handoff/fixtures/campus_preferred.packet.json"],
    { encoding: "utf8", maxBuffer: 8_000_000 });
  const single = await import("../pkg/web/latticeworks_wasm.js");
  await single.default();
  const expected = JSON.parse(single.solve(model, "{}", "cpu"));
  try {
    let reply;
    globalThis.postMessage = message => { reply = message; };
    await import("../web/worker.mjs");
    await globalThis.onmessage({data: {id: 1, model, hint: JSON.stringify(expected.values)}});
    assert.ok(!reply.error, reply.error);
    assert.ok(!reply.fallback, reply.fallback);
    const answer = JSON.parse(reply.result);
    assert.equal(answer.device.threads, 4);
    assert.equal(answer.status, "optimal");
    assert.deepEqual(answer.tiers, expected.tiers);
    const scores = JSON.parse(single.check(model, JSON.stringify(answer.values)));
    assert.deepEqual(scores, expected.tiers.map(t => t.value));
    const kept = answer.values.filter((value, i) => value === expected.values[i]).length;
    assert.deepEqual(answer.hint, {given: expected.values.length, feasible: true, objectives: scores, kept});
    console.log(`Threaded worker matched single-CPU optima ${scores}, 4 workers, ${size} gzip bytes`);
  } finally {
    await Promise.all(children.map(t => t.terminate()));
  }
}
