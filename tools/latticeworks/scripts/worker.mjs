// Run the shipped browser module in a separate Node worker. Provide only
// the Web Worker messaging surface and file: fetch for the local WASM asset.
import { Worker, isMainThread, parentPort } from "node:worker_threads";
import { readFile } from "node:fs/promises";
import { once } from "node:events";
import assert from "node:assert/strict";

if (!isMainThread) {
  globalThis.self = { postMessage: data => parentPort.postMessage(data) };
  globalThis.fetch = async url => new Response(await readFile(url), {
    headers: { "Content-Type": "application/wasm" }
  });
  await import("../web/worker.mjs");
  parentPort.on("message", data => self.onmessage({ data }));
} else {
  const worker = new Worker(new URL(import.meta.url));
  const model = '{"vars":[{"lo":0,"hi":1}],"minimize":[[[0,-2]]]}';
  try {
    const events = [];
    const wait = async id => {
      for (;;) {
        const [reply] = await once(worker, "message");
        assert.equal(reply.id, id);
        if (!reply.event) return reply;
        events.push(JSON.parse(reply.event).type);
      }
    };
    worker.postMessage({ id: 1, model });
    assert.equal(JSON.parse((await wait(1)).result).tiers[0].value, -2);
    assert.deepEqual(events, ["progress", "solution"]);
    const cancel = new SharedArrayBuffer(4);
    Atomics.store(new Int32Array(cancel), 0, 1);
    worker.postMessage({ id: 2, model, cancel });
    assert.equal(JSON.parse((await wait(2)).result).status, "unknown");
    worker.postMessage({ id: 3, model: "{}" });
    assert.match((await wait(3)).error, /vars/);
    worker.postMessage({ id: 4, model, hint: "[0]" });
    const hinted = JSON.parse((await wait(4)).result);
    assert.deepEqual(hinted.hint, {given: 1, feasible: true, objectives: [0], kept: 0});
    assert.equal(hinted.tiers[0].value, -2);
    console.log("Worker solve, hints, events, cancellation and error reporting passed");
  } finally {
    await worker.terminate();
  }
}
