// PDFWorks' reader: OCRWorks and its networks (about 10 MB), in a worker of its own. One page's pixels in, its words out.
import init, { Engine } from './reader/ocrworks_wasm.js';

async function weights(file) {
  const response = await fetch(new URL(`./reader/${file}`, import.meta.url));
  if (!response.ok) throw new Error(`${file}: HTTP ${response.status}`);
  return new Uint8Array(await response.arrayBuffer());
}

// The engine checks both files against their pinned size and SHA-256.
const ready = Promise.all([weights('text-detection.onnx'), weights('text-recognition.onnx'), init()])
  .then(([detection, recognition]) => new Engine(detection, recognition));
ready.catch(() => {}); // Said for each page below.

self.addEventListener('message', async ({ data: { page, width, height, rgba } }) => {
  try {
    const { lines } = (await ready).readRgba(width, height, rgba, 'auto');
    self.postMessage({ read: { page, width, height, lines } });
  } catch (error) {
    self.postMessage({ error: error?.message || String(error) });
  }
});
