import init, { paint_photo } from "./brushworks_web.js";
import { boot } from "./engine-loader.mjs";
const ready = boot(init, {engine: new URL(import.meta.url).searchParams.get("engine")}).then(engine=>({engine}), error=>({error}));
let queue = Promise.resolve();
self.onmessage = ({data}) => {
  // One WASM instance/painting at a time. New jobs never interleave GPU submissions.
  queue = queue.then(async () => {
    const loaded = await ready;
    if (loaded.error) throw loaded.error;
    const engine = loaded.engine;
    const result = await paint_photo(data.pixels, data.width, data.height, data.resolution ?? 540, data.seed ?? 1, !!data.steady, data.cpu ? "cpu" : "auto");
    self.postMessage({id: data.id, engine, ...result,
      backend: result.device.kind,
      detail: result.device.kind === "gpu" ? result.device.name : result.device.why,
    }, [result.pixels.buffer]);
  }).catch(error => self.postMessage({id: data.id, error: String(error)}));
};
