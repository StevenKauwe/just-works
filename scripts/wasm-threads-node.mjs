// A page's Web Worker surroundings in Node, enough to run a package that scripts/wasm-threaded.sh built: its rayon
// threads are Web Workers, stood in for here by Node threads on real shared memory. For tests:
//
//   const stop = browserGlobals(4);
//   try { const pkg = await import(".../pkg-threaded/tool_wasm.js"); await pkg.default(); await pkg.initThreadPool(4); }
//   finally { await stop(); }
import { readFile } from "node:fs/promises";
import { Worker as Thread, parentPort, workerData } from "node:worker_threads";

const children = [];
class BrowserWorker extends EventTarget {
  constructor(url, { name }) {
    super();
    this.thread = new Thread(new URL(import.meta.url), { workerData: { rayonWorker: url.href, name } });
    this.thread.on("message", (data) => this.dispatchEvent(new MessageEvent("message", { data })));
    this.thread.on("error", (error) => this.dispatchEvent(Object.assign(new Event("error"), { error })));
    children.push(this.thread);
  }
  postMessage(value) { this.thread.postMessage(value); }
  terminate() { return this.thread.terminate(); }
}

function shared() {
  globalThis.self = globalThis;
  globalThis.fetch = async (url) => new Response(await readFile(url), {
    headers: { "Content-Type": "application/wasm" },
  });
}

/** Set the globals of a cross-origin-isolated page's Worker on `cores` cores. Returns what stops its threads. */
export function browserGlobals(cores) {
  shared();
  Object.defineProperty(globalThis, "navigator", { value: { hardwareConcurrency: cores } });
  globalThis.crossOriginIsolated = true;
  globalThis.Worker = BrowserWorker;
  return () => Promise.all(children.map((thread) => thread.terminate()));
}

// This file is also what each of those threads runs: it takes the place of the browser loading the worker's script.
if (workerData?.rayonWorker) {
  shared();
  globalThis.name = workerData.name;
  globalThis.location = new URL(workerData.rayonWorker);
  const events = new EventTarget();
  globalThis.addEventListener = events.addEventListener.bind(events);
  globalThis.removeEventListener = events.removeEventListener.bind(events);
  globalThis.postMessage = (data) => parentPort.postMessage(data);
  await import(workerData.rayonWorker);
  parentPort.on("message", (data) => events.dispatchEvent(new MessageEvent("message", { data })));
}
