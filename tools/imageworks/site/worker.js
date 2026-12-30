// ImageWorks worker: runs the wasm engine off the page's thread, one picture at a time.
import init, { fit } from './pkg/imageworks_wasm.js';
import { crc32 } from './zip.js';

const words = (error) => error?.message || String(error);

// If the engine cannot load, say so once now and again for every request.
const ready = init().then(
  () => null,
  (error) => {
    const fatal = words(error);
    self.postMessage({ fatal });
    return fatal;
  },
);

self.addEventListener('message', async ({ data }) => {
  const { id, bytes, maxWidth, maxHeight, format, quality } = data;
  const fatal = await ready;
  if (fatal) {
    self.postMessage({ id, error: fatal, fatal });
    return;
  }
  let result;
  try {
    result = fit(new Uint8Array(bytes), maxWidth, maxHeight, format, quality, 'auto');
    const out = result.bytes;
    self.postMessage({
      id,
      bytes: out.buffer,
      crc: crc32(out),
      mime: result.mime,
      format: result.format,
      width: result.width,
      height: result.height,
      sourceWidth: result.sourceWidth,
      sourceHeight: result.sourceHeight,
      profile: result.profile,
      quality: result.quality,
      score: result.score,
      targetMet: result.targetMet,
      device: { ...result.device },
    }, [out.buffer]);
  } catch (error) {
    self.postMessage({ id, error: words(error) });
  } finally {
    result?.free();
  }
});
