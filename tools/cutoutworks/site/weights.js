// The network's weights: fetched from their authors once, packed to 4 bits a weight as they arrive, and kept in this
// site's cache (Cache Storage, which a browser has on https and localhost). For a Worker: packing takes seconds.
const open = () => globalThis.caches?.open('cutoutworks');
const place = (packed) => new URL(`/${packed.file}?sha256=${packed.sha256}`, location.origin).href;

async function find(engine) {
  try {
    return await (await open())?.match(place(engine.weights().packed));
  } catch (error) {
    // This browser may keep nothing for the site.
    console.warn(`the network could not be looked up: ${error.message}`);
  }
}

/** The packed weights if this site has kept them. `engine` is the WebAssembly module, already initialised. */
export async function kept(engine) {
  const found = await find(engine);
  return found && new Uint8Array(await found.arrayBuffer());
}

/** Whether this site has kept them, without reading them. */
export const isKept = async (engine) => Boolean(await find(engine));

/**
 * Fetch, pack and keep them. `progress` is told how much of the download is done, 0 to 1. Throws an Error whose `kind`
 * says why there are none: "connection", "server" (its `status` says what it answered) or "weights" (not the file its
 * authors published). Nothing of a download that fails is kept.
 */
export async function fetchWeights(engine, progress = () => {}) {
  const { url, original, packed } = engine.weights();
  const lost = (error) => { throw Object.assign(error, { kind: 'connection' }); };
  const response = await fetch(url).catch(lost);
  if (!response.ok) throw Object.assign(new Error(`HTTP ${response.status}`), { kind: 'server', status: response.status });
  const packer = new engine.Packer();
  let done = 0;
  for (const reader = response.body.getReader(); ;) {
    const { value, done: over } = await reader.read().catch(lost);
    if (over) break;
    packer.push(value);
    progress((done += value.length) / original.bytes);
  }
  const weights = packer.finish(); // Checks both files against their pinned size and SHA-256.
  try {
    const cache = await open();
    for (const old of (await cache?.keys()) ?? []) await cache.delete(old);
    await cache?.put(place(packed), new Response(weights));
  } catch (error) {
    // No room, say: it works, and is fetched again next time.
    console.warn(`the network was not kept: ${error.message}`);
  }
  return weights;
}
