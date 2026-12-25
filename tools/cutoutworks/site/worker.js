// CutoutWorks worker: the engine and its network, loaded once, off the page's thread. On every core where the page is
// cross-origin isolated, else on one.
const words = (error) => error?.message || String(error);

async function load() {
  const cores = Math.min(navigator.hardwareConcurrency ?? 1, 16);
  const threaded = globalThis.crossOriginIsolated && cores > 1;
  const [{ default: init, Engine, initThreadPool }, response] = await Promise.all([
    import(threaded ? './pkg-threaded/cutoutworks_wasm.js' : './pkg/cutoutworks_wasm.js'),
    fetch(new URL('./weights/birefnet-lite-512.onnx', import.meta.url)),
  ]);
  if (!response.ok) throw new Error(`the network: HTTP ${response.status}`);
  const [weights] = await Promise.all([response.arrayBuffer(), init()]);
  if (threaded) await initThreadPool(cores);
  return new Engine(new Uint8Array(weights)); // Checks them against their pinned size and SHA-256.
}

const ready = load().then((engine) => ({ engine }), (error) => ({ fatal: words(error) }));
ready.then(({ fatal }) => self.postMessage(fatal ? { fatal } : { ready: true }));

self.addEventListener('message', async ({ data: { id, bytes } }) => {
  const { engine } = await ready;
  if (!engine) return; // Already said so.
  const started = performance.now();
  try {
    const cutout = engine.cut(new Uint8Array(bytes));
    const { image, mask, width, height, device } = cutout;
    cutout.free();
    const ms = performance.now() - started;
    self.postMessage({ id, image, mask, width, height, threads: device.threads, ms }, [image.buffer, mask.buffer]);
  } catch (error) {
    // A trap (out of memory, say) leaves the engine unusable; any other error is about this photo only.
    if (error instanceof WebAssembly.RuntimeError) self.postMessage({ fatal: words(error) });
    else self.postMessage({ id, error: words(error) });
  }
});
