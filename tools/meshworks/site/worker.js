// MeshWorks worker: reads and checks a model off the page's thread.
import init, { Model } from './pkg/meshworks_wasm.js';

const words = (error) => error?.message || String(error);
const ready = init().then(() => null, words);
ready.then((fatal) => self.postMessage(fatal ? { fatal } : { ready: true }));

let model = null;
let have = 0; // The number of the file the model is from.

// Every message has the file in it, and it is read again only when its number is new.
self.addEventListener('message', async ({ data: { id, number, file, options } }) => {
  if (await ready) return; // Already said so.
  try {
    const bytes = number === have ? null : new Uint8Array(await file.arrayBuffer());
    const started = performance.now();
    if (bytes) {
      model?.free();
      [model, have] = [null, 0];
      model = new Model(bytes);
      have = number;
      const positions = model.positions();
      self.postMessage({ number, positions }, [positions.buffer]);
    }
    const report = model.check(options);
    self.postMessage({ id, report, ms: performance.now() - started });
  } catch (error) {
    // A trap (out of memory, say) leaves the engine unusable; any other error is about this file only.
    const trap = error instanceof WebAssembly.RuntimeError || error instanceof RangeError;
    self.postMessage(trap ? { fatal: words(error) } : { id, problem: words(error) });
  }
});
