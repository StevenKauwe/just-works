// The threaded WebAssembly build on four real threads against the one-thread build (which scripts/test-wasm.mjs holds
// to the native command line): the same lines and words, with boxes within the same tolerance, and the device it
// reports.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { browserGlobals } from "../../../scripts/wasm-threads-node.mjs";

const THREADS = 4;
const LINES = ["Open daily 9 am to 5 pm", "Fresh bread and coffee", "Call 555-0142 for orders", "12 Harbor Street, Suite 4"];
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const paths = JSON.parse(execFileSync(join(target, "release/ocrworks"), ["weights", "--json"], { encoding: "utf8" }));
const weights = [readFileSync(paths.detection), readFileSync(paths.recognition)];

const single = createRequire(import.meta.url)("../pkg/node/ocrworks_wasm.js");
const stop = browserGlobals(THREADS);
try {
  const threaded = await import("../pkg-threaded/ocrworks_wasm.js");
  await threaded.default();
  await threaded.initThreadPool(THREADS);
  const engines = [new single.Engine(...weights), new threaded.Engine(...weights)];
  for (const name of ["straight.png", "tilted.jpg", "large.png"]) {
    const image = readFileSync(resolve(import.meta.dirname, "../crates/ocrworks/tests/data", name));
    const [one, many] = engines.map((engine) => {
      const started = performance.now();
      const page = engine.read(image);
      return { page, ms: Math.round(performance.now() - started) };
    });
    assert.equal(one.page.device.threads, 1);
    assert.equal(many.page.device.threads, THREADS);
    // Only the lines that are there: what the networks see in noise sits at their threshold, where rounding decides.
    const real = ({ page }) => page.lines.filter((line) => LINES.includes(line.text));
    assert.deepEqual(real(many).map((line) => line.text), LINES, many.page.text);
    const boxes = (read) => real(read).flatMap((line) => [line, ...line.words])
      .flatMap(({ bbox: b }) => [b.x, b.y, b.width, b.height]);
    const [a, b] = [boxes(one), boxes(many)];
    assert.equal(a.length, b.length);
    const worst = Math.max(...a.map((v, i) => Math.abs(v - b[i])));
    console.log(`${name}: ${one.ms} ms on one thread, ${many.ms} ms on ${THREADS}, boxes within ${worst} px`);
    assert.ok(worst <= 2, `${name}: boxes differ by ${worst} px`);
  }
} finally {
  await stop();
}
