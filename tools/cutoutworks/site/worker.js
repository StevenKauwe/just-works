// CutoutWorks worker: the engine and its network, loaded once, off the page's thread. On the GPU where the browser
// has WebGPU; else on every core where the page is cross-origin isolated, or on one.
const words = (error) => error?.message || String(error);

async function load() {
  const cores = Math.min(navigator.hardwareConcurrency ?? 1, 16);
  const threaded = globalThis.crossOriginIsolated && cores > 1;
  const [{ default: init, Engine, initThreadPool }, response] = await Promise.all([
    import(threaded ? './pkg-threaded/cutoutworks_wasm.js' : './pkg/cutoutworks_wasm.js'),
    fetch(new URL('./weights/birefnet-v2-fp4.safetensors', import.meta.url)),
  ]);
  if (!response.ok) throw new Error(`the network: HTTP ${response.status}`);
  const [weights] = await Promise.all([response.arrayBuffer(), init()]);
  if (threaded) await initThreadPool(cores);
  // Checks them against their pinned size and SHA-256. `?device=cpu` in the page's address keeps it off the GPU.
  return Engine.load(new Uint8Array(weights), new URL(import.meta.url).searchParams.get('device') ?? 'auto');
}

const ready = load().then((engine) => ({ engine }), (error) => ({ fatal: words(error) }));
ready.then(({ fatal }) => self.postMessage(fatal ? { fatal } : { ready: true }));

// One photo at a time: a second would wait for the GPU anyway.
let last = Promise.resolve();
self.addEventListener('message', ({ data }) => { last = last.then(() => cut(data)); });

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
