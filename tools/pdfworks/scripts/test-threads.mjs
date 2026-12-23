// The threaded WebAssembly build on four real threads against the one-thread build (which scripts/test-wasm.mjs holds
// to the native command line): the same boxes, words and text in the redacted PDF. The pixels may round differently, as
// this build has SIMD.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { browserGlobals } from "../../../scripts/wasm-threads-node.mjs";

const THREADS = 4;
const single = createRequire(import.meta.url)("../pkg/node/pdfworks_wasm.js");
const stop = browserGlobals(THREADS);
try {
  const threaded = await import("../pkg-threaded/pdfworks_wasm.js");
  await threaded.default();
  await threaded.initThreadPool(THREADS);
  const data = (name) => readFileSync(resolve(import.meta.dirname, "../crates/pdfworks/tests/data", name));
  for (const [name, what] of [
    ["browser.pdf", { find: ["magenta kite"] }],
    ["sample.pdf", { find: ["water"], reviewed: true }],
  ]) {
    const [one, many] = [single, threaded].map(({ Pdf }) => {
      const pdf = new Pdf(data(name));
      const made = pdf.redact(what);
      const read = new Pdf(made.pdf);
      const text = Array.from({ length: read.pages }, (_, i) => read.text(i));
      const out = { text, report: made.report, threads: made.device.threads };
      read.free();
      made.free();
      pdf.free();
      return out;
    });
    assert.equal(one.threads, 1);
    assert.equal(many.threads, THREADS);
    assert.deepEqual(many.report, one.report);
    assert.deepEqual(many.text, one.text);
    console.log(`${name}: the same on ${THREADS} threads as on one`);
  }
} finally {
  await stop();
}
