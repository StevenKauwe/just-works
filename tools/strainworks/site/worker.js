// StrainWorks worker: the engine, off the page's thread. One question in, one answer out, in turn.
import init, { Model, bars, curled, gauge, material, materials, measured, shrinkage, snap } from './pkg/strainworks_wasm.js';

const words = (error) => error?.message || String(error);
let model = null;
let have = 0; // The number of the file the model is from.

/** How many boxes to cut a part into: many on a GPU, fewer on this one thread. */
async function cells() {
  const adapter = await navigator.gpu?.requestAdapter().catch(() => null);
  const soft = !adapter || adapter.info?.isFallbackAdapter || /swiftshader|llvmpipe/i.test(`${adapter.info?.architecture} ${adapter.info?.description}`);
  return soft ? 25_000 : 120_000;
}
let many;

/** Every question about a file has the file in it, and it is read again only when its number is new. */
async function read({ number, blob }) {
  if (number === have) return;
  const bytes = new Uint8Array(await blob.arrayBuffer());
  model?.free();
  [model, have] = [null, 0];
  model = new Model(bytes);
  have = number;
}

const answers = {
  materials: () => [materials()],
  material: (asked) => [material(asked.material)],
  snap: ({ clip, material }) => [snap(clip, material)],
  shrinkage: ({ sizes }) => [shrinkage(sizes)],
  gauge: () => [gauge()],
  bars: () => [bars()],
  curled: ({ material, rises }) => [curled(material, rises)],
  measured: ({ material, lying, standing }) => [measured(material, lying, standing)],
  async open({ file }) {
    await read(file);
    const positions = model.positions();
    return [{ positions, bounds: model.bounds() }, [positions.buffer]];
  },
  async scaled({ file, along, across }) {
    await read(file);
    return [model.scaled(along, across)];
  },
  async ways({ file, options }) {
    await read(file);
    many ??= await cells();
    return [await model.ways({ cells: Math.round(many / 3), ...options })];
  },
  bend: (asked) => moved('bend', asked),
  warp: (asked) => moved('warp', asked),
};

/** The part bent or curled: the report, and where each corner to draw is and goes. */
async function moved(how, { file, options }) {
  await read(file);
  const started = performance.now();
  many ??= await cells();
  const bent = await model[how]({ cells: many, ...options });
  const report = bent.report();
  const [rest, full] = [bent.shape(0), bent.shape(1)];
  const [positions, moves, share] = [rest.positions, full.positions, full.share];
  for (let i = 0; i < moves.length; i++) moves[i] -= positions[i];
  for (const used of [rest, full, bent]) used.free();
  const ms = performance.now() - started;
  return [{ report, positions, moves, share, ms }, [positions.buffer, moves.buffer, share.buffer]];
}

const ready = init().then(() => null, words);
let turn = ready;
self.addEventListener('message', ({ data }) => {
  turn = turn.then(async () => {
    const fatal = await ready;
    if (fatal) return self.postMessage({ fatal });
    try {
      const [answer, moved = []] = await answers[data.ask](data);
      self.postMessage({ id: data.id, answer }, moved);
    } catch (error) {
      // A trap (out of memory, say) leaves the engine unusable; any other error is about this question only.
      const trap = error instanceof WebAssembly.RuntimeError || error instanceof RangeError;
      self.postMessage(trap ? { fatal: words(error) } : { id: data.id, problem: words(error) });
    }
  });
});
