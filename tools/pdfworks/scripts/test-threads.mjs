// The threaded WebAssembly build on four real threads against the one-thread build (which scripts/test-wasm.mjs holds
// to the native command line): the same boxes, words and text in the redacted PDF. The pixels may round differently, as
// this build has SIMD. Then the same smaller PDF, give or take a step of a picture's quality, and the same differences
// between two PDFs.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { photoPdf } from "./photo-pdf.mjs";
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
  const [one, many] = [single, threaded].map(({ Pdf }) => {
    const pdf = new Pdf(photoPdf());
    const made = pdf.shrink();
    const out = { report: made.report, threads: made.device.threads };
    made.free();
    pdf.free();
    return out;
  });
  assert.equal(many.threads, THREADS);
  assert.equal(many.report.recoded, 2);
  assert.ok(Math.abs(many.report.bytes_out / one.report.bytes_out - 1) < 0.05);
  console.log(`photos: ${one.report.bytes_in} to ${one.report.bytes_out} bytes on one thread, ${many.report.bytes_out} on ${THREADS}`);
  const [alone, together] = [single, threaded].map(({ Pdf }) => {
    const [old, newer] = [new Pdf(data("sample.pdf")), new Pdf(data("browser.pdf"))];
    const made = old.compare(newer);
    const { verdict, changes } = made.report;
    const out = { verdict, told: changes.map((c) => [c.kind, c.part, c.old?.text, c.new?.text]), threads: made.device.threads };
    for (const each of [made, old, newer]) each.free();
    return out;
  });
  assert.equal(together.threads, THREADS);
  assert.equal(together.verdict, "different");
  assert.deepEqual(together.told, alone.told);
  console.log(`compared: the same ${alone.told.length} differences on ${THREADS} threads as on one`);
} finally {
  await stop();
}
