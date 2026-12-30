// A stand-in for the engine and its network, for testing the page: it cuts nothing out, and each long wait (the
// download, loading, a cut) is a request to the test's server, which answers when the test says so. This text is served
// in place of pkg-relaxed/cutoutworks_wasm.js.
export const NETWORK = 1000; // Bytes of the pretended download.

export const STAND_IN = `
const ask = async (what) => {
  const { kind, ...answer } = await (await fetch('/stand-in/' + what)).json();
  if (kind === 'trap') throw new WebAssembly.RuntimeError('the engine\\'s own words');
  if (kind) throw Object.assign(new Error('the engine\\'s own words'), { kind });
  return answer;
};
export default async () => {};
export const weights = () => ({
  url: location.origin + '/stand-in/network',
  original: { bytes: ${NETWORK} },
  packed: { file: 'network', sha256: '0' },
});
export const limits = () => ({ pixels: 50_000_000 });
export class Packer {
  bytes = 0;
  push(piece) { this.bytes += piece.length; }
  finish() {
    if (this.bytes !== ${NETWORK}) throw Object.assign(new Error('the engine\\'s own words'), { kind: 'weights' });
    return new Uint8Array(1000);
  }
}
export const Engine = {
  async load() {
    await ask('load');
    return {
      async cut(bytes, format, quality, background, size) {
        const { png } = await ask('cut?' + new URLSearchParams({ bytes: bytes.length, size: size ?? '' }));
        const file = Uint8Array.from(atob(png), (c) => c.charCodeAt(0));
        return { image: file, mask: file.slice(), width: 90, height: 60, device: { kind: 'gpu' }, free() {} };
      },
    };
  },
};
`;
