// CutoutWorks worker: the engine and its network, loaded once, off the page's thread. On the GPU where the browser
// has WebGPU; else on every core where the page is cross-origin isolated, or on one. The page asks for one photo at a
// time, once the engine is ready.
import { fetchWeights, isKept, kept } from './weights.js';

const words = (error) => error?.message || String(error);
const asked = new URL(import.meta.url).searchParams;

let agree;
const agreed = new Promise((done) => { agree = done; });

let loading = 'engine'; // What a failure that doesn't say its kind was in the middle of: this, then the "network".

async function load() {
  const cores = Math.min(navigator.hardwareConcurrency ?? 1, 16);
  const threaded = globalThis.crossOriginIsolated && cores > 1;
  const module = await import(threaded ? './pkg-threaded/cutoutworks_wasm.js' : './pkg/cutoutworks_wasm.js');
  await module.default();
  if (threaded) await module.initThreadPool(cores);
  loading = 'network';
  let weights = await kept(module);
  if (!weights) {
    // The page says what it is about to fetch, and under which licences, and asks.
    self.postMessage({ fetches: true });
    await agreed;
    let said = -1;
    weights = await fetchWeights(module, (part) => {
      const percent = Math.floor(part * 100);
      if (percent !== said) self.postMessage({ percent: (said = percent) });
    });
  }
  // `?device=cpu` in the page's address keeps it off the GPU.
  const engine = await module.Engine.load(weights, asked.get('device') ?? 'auto');
  self.postMessage({ ready: { kept: await isKept(module), pixels: module.limits().pixels } });
  return engine;
}

const ready = load();
ready.catch((error) => self.postMessage({ fatal: error?.kind ?? loading, status: error?.status, detail: words(error) }));

self.addEventListener('message', async ({ data }) => {
  if (data.fetch) return agree();
  const answer = await cut(await ready, data);
  self.postMessage(answer, answer.image ? [answer.image.buffer, answer.mask.buffer] : []);
});

async function cut(engine, { file, size }) {
  let bytes;
  try {
    bytes = new Uint8Array(await file.arrayBuffer());
  } catch (error) {
    return { problem: 'unopened', detail: words(error) };
  }
  if (bytes.length === 0) return { problem: 'empty', detail: 'no bytes' };
  const started = performance.now();
  try {
    const cutout = await engine.cut(bytes, 'png', undefined, undefined, size);
    const { image, mask, width, height, device } = cutout;
    cutout.free();
    return { image, mask, width, height, device, ms: performance.now() - started };
  } catch (error) {
    // A trap (out of memory, say) leaves the engine unusable; any other error is about this photo only.
    if (error instanceof WebAssembly.RuntimeError) return { fatal: 'stopped', detail: words(error) };
    return { problem: error?.kind ?? 'unknown', detail: words(error) };
  }
}
