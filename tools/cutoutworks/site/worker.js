// CutoutWorks worker: the engine and its network, loaded once, off the page's thread. On the GPU where the browser
// has WebGPU; else on every core where the page is cross-origin isolated, or on one.
import { fetchWeights, kept } from './weights.js';

const words = (error) => error?.message || String(error);
const asked = new URL(import.meta.url).searchParams;

let agree;
const agreed = new Promise((done) => { agree = done; });

// The engine is built twice over: with relaxed SIMD, much faster on the CPU, and without, for browsers that lack it
// (older Safari among them). A browser refuses a whole engine that holds one instruction it does not know, so it is asked
// first, with a module of one function that uses one: `f32x4.relaxed_madd` of three zeros.
const zero = [0xfd, 0x0c, ...new Array(16).fill(0)];
const body = [0x00, ...zero, ...zero, ...zero, 0xfd, 0x85, 0x02, 0x1a, 0x0b];
const relaxed = WebAssembly.validate(new Uint8Array([
  0x00, 0x61, 0x73, 0x6d, 1, 0, 0, 0, 1, 4, 1, 0x60, 0, 0, 3, 2, 1, 0, 0x0a, body.length + 2, 1, body.length, ...body,
]));

async function load() {
  const cores = Math.min(navigator.hardwareConcurrency ?? 1, 16);
  const threaded = globalThis.crossOriginIsolated && cores > 1;
  const folder = `${threaded ? 'pkg-threaded' : 'pkg'}${relaxed ? '-relaxed' : ''}`;
  const module = await import(`./${folder}/cutoutworks_wasm.js`);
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
  // `?device=cpu` in the page's address keeps it off the GPU.
  return module.Engine.load(weights, asked.get('device') ?? 'auto');
}

const ready = load().then((engine) => ({ engine }), (error) => ({ fatal: words(error) }));
ready.then(({ fatal }) => self.postMessage(fatal ? { fatal } : { ready: true }));

// One photo at a time: a second would wait for the GPU anyway.
let last = Promise.resolve();
self.addEventListener('message', ({ data }) => {
  if (data.fetch) agree();
  else last = last.then(() => cut(data));
});

async function cut({ id, bytes, size }) {
  const { engine } = await ready;
  if (!engine) return; // Already said so.
  const started = performance.now();
  try {
    const cutout = await engine.cut(new Uint8Array(bytes), 'png', undefined, undefined, size);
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
