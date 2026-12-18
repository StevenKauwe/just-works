// The painting worker: BrushWorks' binding (brushworks-wasm, built into the page's module) paints each request.
// It receives [marks: Float32Array, seed, width, height, backend, light, from, steps, shade, brushes] and posts
// progress (a number from 0 to 1, every 2 %), ["step", pixels, k, steps] as it paints, then [pixels, milliseconds,
// backend]: each set of pixels is the region's RGBA in a Uint8ClampedArray.
//
// It paints on the GPU when the browser offers WebGPU with a real adapter, else on the CPU. It chooses at startup
// and when the request changes, and tells the page ["backend", kind, detail] (kind is "gpu" or "cpu"). A request with backend "cpu" is
// painted on the CPU whatever was found. If the GPU fails in the middle of a painting (the device is lost, say),
// that painting is done again on the CPU and the next one looks for the GPU afresh, once; after a second failure
// the worker stays on the CPU. Requests that arrive while the module is still loading wait in the queue.
import init, { use_device, paint_shapes, set_progress } from "./brushworks_web.js";
import { boot } from "./engine-loader.mjs";

const queue = [];
let running = false;
let gpu = "unknown"; // "unknown" (not looked for), "ready", "missing" or "failed" (look again before the next)
let fails = 0;
let last = -1;

const announce = (kind, detail) => self.postMessage(["backend", kind, detail]);

let chosen;
async function choose(want) {
  const d = await use_device(want);
  chosen = want;
  announce(d.kind, d.kind === "gpu" ? d.name : d.why);
  gpu = d.kind === "gpu" ? "ready" : "missing";
}

async function paint([marks, seed, width, height, backend, light, from, steps, shade, brushes]) {
  const want = backend === "cpu" ? "cpu" : "auto";
  if (want !== chosen || gpu === "unknown" || gpu === "failed") await choose(want);
  const options = JSON.stringify({
    seed: seed ?? 1, width: width ?? 1024, height: height ?? 576, light: light ?? 0, from: from ?? 0,
    shade: shade ?? 0, steps: steps ?? 1, brushes: brushes ?? 1,
  });
  const painted = await paint_shapes(marks, options, (pixels, k, n) => self.postMessage(["step", pixels, k, n]));
  if (painted.device.kind === "cpu" && gpu === "ready") {
    fails += 1;
    gpu = fails < 2 ? "failed" : "missing";
    announce("cpu", `the GPU failed (${painted.device.why}); painted on the CPU`);
  }
  return painted;
}

async function run() {
  if (running) return;
  running = true;
  try {
    while (queue.length) {
      const request = queue.shift();
      last = -1;
      const t0 = Date.now();
      try {
        const painted = await paint(request);
        self.postMessage([painted.pixels, Date.now() - t0, painted.device.kind]);
      } catch (error) {
        self.postMessage(["error", "Painting failed: " + (error.message ?? error)]);
      }
    }
  } finally {
    running = false;
  }
}

self.onmessage = (e) => { queue.push(e.data); };
boot(init, { engine: new URL(import.meta.url).searchParams.get("engine") }).then(async () => {
  set_progress((f) => {
    if (f < last || f - last >= 0.02) { // (a painting the GPU failed starts again on the CPU)
      last = f;
      self.postMessage(f);
    }
  });
  self.onmessage = (e) => { queue.push(e.data); run(); };
  // look for the GPU straight away, so the page can say which backend paints before anything is asked of it
  running = true;
  await choose("auto");
  running = false;
  run();
}).catch(error => self.postMessage(["error", "Painter failed to start: " + error.message]));
