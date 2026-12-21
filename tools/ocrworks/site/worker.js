// OCRWorks worker: the engine and its networks, loaded once, off the page's thread.
import init, { Engine } from './pkg/ocrworks_wasm.js';

const words = (error) => error?.message || String(error);

async function weights(file) {
  const response = await fetch(new URL(`./weights/${file}`, import.meta.url));
  if (!response.ok) throw new Error(`${file}: HTTP ${response.status}`);
  return new Uint8Array(await response.arrayBuffer());
}

// The engine checks both files against their pinned size and SHA-256.
const ready = Promise.all([weights('text-detection.onnx'), weights('text-recognition.onnx'), init()])
  .then(([detection, recognition]) => ({ engine: new Engine(detection, recognition) }))
  .catch((error) => ({ fatal: words(error) }));
ready.then(({ fatal }) => self.postMessage(fatal ? { fatal } : { ready: true }));

self.addEventListener('message', async ({ data: { id, bytes } }) => {
  const { engine } = await ready;
  if (!engine) return; // Already said so.
  const started = performance.now();
  try {
    const page = engine.read(new Uint8Array(bytes), 'auto');
    self.postMessage({ id, page, ms: performance.now() - started });
  } catch (error) {
    // A trap (out of memory, say) leaves the engine unusable; any other error is about this picture only.
    if (error instanceof WebAssembly.RuntimeError) self.postMessage({ fatal: words(error) });
    else self.postMessage({ id, error: words(error) });
  }
});
