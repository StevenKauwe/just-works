// Start as a module Worker. Keep model, incumbent and result as JSON strings
// so values outside JavaScript's safe integer range survive the round trip.
async function open() {
  const count = Math.min(32, globalThis.navigator?.hardwareConcurrency ?? 1);
  if (globalThis.crossOriginIsolated && count > 1 && typeof Worker === "function") {
    try {
      const pkg = await import("../pkg-threaded/latticeworks_wasm.js");
      await pkg.default();
      await pkg.initThreadPool(count);
      return { solve: pkg.solve };
    } catch (error) {
      return single(String(error));
    }
  }
  return single();
}

async function single(fallback) {
  const pkg = await import("../pkg/web/latticeworks_wasm.js");
  await pkg.default();
  return { solve: pkg.solve, fallback };
}

const ready = open().catch(error => ({ error }));
self.onmessage = async ({ data: { id, model, limits = "{}", device = "auto", cancel, hint } }) => {
  try {
    const { solve, fallback, error } = await ready;
    if (error) throw error;
    const flag = cancel && new Int32Array(cancel);
    const result = solve(model, limits, device, event => {
      if (event) self.postMessage({ id, event });
      return flag ? Atomics.load(flag, 0) !== 0 : false;
    }, hint);
    self.postMessage({ id, result, fallback });
  } catch (error) {
    self.postMessage({ id, error: String(error) });
  }
};
