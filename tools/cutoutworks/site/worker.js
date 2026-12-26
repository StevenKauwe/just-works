// CutoutWorks worker: the engine and its network, loaded once, off the page's thread. On the GPU where the browser
// has WebGPU; else on every core where the page is cross-origin isolated, or on one.
import { fetchWeights, kept } from './weights.js';

const words = (error) => error?.message || String(error);
const asked = new URL(import.meta.url).searchParams;

let agree;
const agreed = new Promise((done) => { agree = done; });

async function load() {
  const cores = Math.min(navigator.hardwareConcurrency ?? 1, 16);
  const threaded = globalThis.crossOriginIsolated && cores > 1;
  const module = await import(threaded ? './pkg-threaded/cutoutworks_wasm.js' : './pkg/cutoutworks_wasm.js');
  await module.default();
  if (threaded) await module.initThreadPool(cores);
  let weights = await kept(module);
  if (!weights) {
    // The page says what it is about to fetch, and under which licences, and asks.
    self.postMessage({ fetches: module.weights().original.bytes });
    await agreed;
    let said = -1;
    weights = await fetchWeights(module, (part) => {
      const percent = Math.floor(part * 100);
      if (percent !== said) self.postMessage({ percent: (said = percent) });
    });
  }
  // `?device=cpu` in the page's address keeps it off the GPU, `?size=512` shows the network a smaller picture.
  const size = asked.get('size');
  return module.Engine.load(weights, asked.get('device') ?? 'auto', size ? Number(size) : undefined);
}

const ready = load().then((engine) => ({ engine }), (error) => ({ fatal: words(error) }));
ready.then(({ fatal }) => self.postMessage(fatal ? { fatal } : { ready: true }));

// One photo at a time: a second would wait for the GPU anyway.
let last = Promise.resolve();
self.addEventListener('message', ({ data }) => {
  if (data.fetch) agree();
  else last = last.then(() => cut(data));
});

async function cut({ id, bytes }) {
  const { engine } = await ready;
  if (!engine) return; // Already said so.
  const started = performance.now();
  try {
    const cutout = await engine.cut(new Uint8Array(bytes));
    const { image, mask, width, height, device } = cutout;
    cutout.free();
    const ms = performance.now() - started;
    self.postMessage({ id, image, mask, width, height, device, ms }, [image.buffer, mask.buffer]);
  } catch (error) {
    // A trap (out of memory, say) leaves the engine unusable; any other error is about this photo only.
    if (error instanceof WebAssembly.RuntimeError) self.postMessage({ fatal: words(error) });
    else self.postMessage({ id, error: words(error) });
  }
}
