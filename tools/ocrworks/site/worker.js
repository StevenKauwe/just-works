// OCRWorks worker: the engine and its networks, loaded once, off the page's thread.
import init, { Engine, limits } from './pkg/ocrworks_wasm.js';

const words = (error) => error?.message || String(error);

async function weights(file) {
  const response = await fetch(new URL(`./weights/${file}`, import.meta.url));
  if (!response.ok) throw new Error(`${file}: HTTP ${response.status}`);
  return new Uint8Array(await response.arrayBuffer());
}

// The engine checks both files against their pinned size and SHA-256.
const ready = Promise.all([weights('text-detection.onnx'), weights('text-recognition.onnx'), init()])
  .then(([detection, recognition]) => ({ engine: new Engine(detection, recognition), most: limits() }))
  .catch((error) => ({ fatal: words(error) }));
ready.then(({ fatal, most }) => self.postMessage(fatal ? { fatal } : { ready: most }));

let latest = 0;

self.addEventListener('message', async ({ data: { id, file } }) => {
  latest = id;
  const { engine, most } = await ready;
  if (!engine) return; // Already said so.
  if (file.size > most.bytes) return self.postMessage({ id, problem: 'bytes', detail: `${file.size} bytes` }); // Unread.
  let bytes;
  try {
    bytes = new Uint8Array(await file.arrayBuffer());
  } catch (error) {
    return self.postMessage({ id, problem: 'unopened', detail: words(error) });
  }
  if (id !== latest) return; // Another picture was chosen meanwhile.
  if (bytes.length === 0) return self.postMessage({ id, problem: 'empty', detail: 'no bytes' });
  const started = performance.now();
  try {
    const page = engine.read(bytes, 'auto');
    self.postMessage({ id, page, ms: performance.now() - started });
  } catch (error) {
    // A trap (out of memory, say) leaves the engine unusable; any other error is about this picture only.
    if (error instanceof WebAssembly.RuntimeError) self.postMessage({ fatal: words(error) });
    else self.postMessage({ id, problem: error.kind, detail: words(error) });
  }
});
