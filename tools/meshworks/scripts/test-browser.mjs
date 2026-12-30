// The demo page in a real browser: its example, picking a finding, a setting changed, a file opened and one refused.
// Then the engine on one thread and on four in a cross-origin-isolated page's Worker, on a part of a million triangles.
// Pictures of the page go to the folder given, if one is.
// Needs Playwright: PLAYWRIGHT_MODULE points at one that isn't installed here, CHROME_EXECUTABLE at a browser.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync } from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import { extname, join, resolve, sep } from "node:path";
import { stl } from "../site/example.js";
import { bumpy } from "./bumpy.mjs";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");
const tool = resolve(import.meta.dirname, "..");
const pictures = process.argv[2] && resolve(process.argv[2]);
if (pictures) mkdirSync(pictures, { recursive: true });
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const ball = Buffer.from(bumpy(500, 1000));

const server = http.createServer((request, response) => {
  // Isolated, so the threaded engine can run; /site/ is the page and /threads/ that engine.
  response.setHeader("Cross-Origin-Opener-Policy", "same-origin");
  response.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
  const [, top, ...rest] = new URL(request.url, "http://localhost").pathname.split("/");
  if (top === "ball.stl") return response.end(ball);
  const root = { site: "dist", threads: "pkg-threaded" }[top];
  const file = resolve(tool, root ?? "", rest.join("/") || "index.html");
  try {
    if (!root || !file.startsWith(resolve(tool, root) + sep)) throw new Error("outside");
    const body = readFileSync(file);
    response.setHeader("Content-Type", types[extname(file)] || "application/octet-stream");
    response.end(body);
  } catch {
    response.writeHead(top === "blank" ? 200 : 404, { "Content-Type": "text/html" });
    response.end("<!doctype html><link rel=icon href=data:,>");
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch(process.env.CHROME_EXECUTABLE ? { executablePath: process.env.CHROME_EXECUTABLE } : {});
try {
  const problems = [];
  const open = async (viewport, colorScheme) => {
    const page = await browser.newPage({ viewport, colorScheme, deviceScaleFactor: 2 });
    page.on("pageerror", (error) => problems.push(error.message));
    page.on("console", (message) => message.type() === "error" && problems.push(message.text()));
    page.on("request", (request) => {
      if (!request.url().startsWith("blob:")) assert.ok(request.url().startsWith(origin), request.url());
      assert.equal(request.method(), "GET", "nothing is uploaded");
    });
    await page.goto(`${origin}/site/`);
    await page.getByText("Checked the example part").waitFor();
    return page;
  };
  const shot = async (page, name) => {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    if (pictures) await page.screenshot({ path: join(pictures, `${name}.png`), fullPage: true });
  };

  const page = await open({ width: 1200, height: 860 }, "light");
  const findings = page.locator("#findings button");
  assert.deepEqual(await findings.locator("strong").allTextContents(), ["Starts in mid-air", "Overhang", "Bridge", "Thin wall", "Bridge"]);
  await shot(page, "example");
  // Red is on the canvas: what is marked is drawn.
  const reds = () => page.evaluate(() => new Promise((done) => requestAnimationFrame(() => {
    const from = document.getElementById("view");
    const to = Object.assign(document.createElement("canvas"), { width: from.width, height: from.height }).getContext("2d");
    const { viewer } = window;
    viewer.paint(); // What was painted is only there until the browser shows it.
    to.drawImage(from, 0, 0);
    const { data } = to.getImageData(0, 0, from.width, from.height);
    let count = 0;
    for (let i = 0; i < data.length; i += 4) if (data[i] > 90 && data[i] > 2 * data[i + 1] && data[i + 3] > 200) count++;
    done(count);
  })));
  assert.ok((await reds()) > 500, "the errors are drawn in red");
  await findings.nth(1).click();
  assert.equal(await findings.nth(1).getAttribute("aria-pressed"), "true");
  await shot(page, "picked");
  await page.getByRole("button", { name: "Show all" }).click();
  assert.equal(await page.locator("#findings [aria-pressed=true]").count(), 0);

  // A longer bridge allowed and a finer line: the bridge is only a note and the wall is fine.
  await page.getByLabel("Bridge (mm)").fill("20");
  await page.getByLabel("Line width (mm)").fill("0.2");
  await page.getByLabel("Line width (mm)").blur();
  await page.locator("#findings li").nth(3).waitFor();
  await page.waitForFunction(() => document.querySelectorAll("#findings li").length === 4);
  assert.equal(await page.locator("#findings .warning").count(), 0);

  const file = (name, bytes) => ({ name, mimeType: "model/stl", buffer: Buffer.from(bytes) });
  await page.setInputFiles("#file", file("box.stl", stl([[[0, 0, 0], [10, 10, 10]]])));
  await page.getByText("Checked box.stl").waitFor();
  await page.getByText("Nothing in the way of printing it as it stands.").waitFor();
  assert.equal(await findings.count(), 0);
  await page.setInputFiles("#file", file("notes.stl", "hello"));
  await page.getByText("notes.stl: this is not an STL or a 3MF").waitFor();
  assert.ok(!(await page.locator("#result").isVisible()));
  // Asked again with another setting, it says the same again.
  await page.evaluate(() => { document.getElementById("status").textContent = ""; });
  await page.getByLabel("Overhang (°)").fill("50");
  await page.getByText("notes.stl: this is not an STL or a 3MF").waitFor();
  // A file chosen while a setting is out of range is checked once that is put right.
  await page.getByLabel("Bridge (mm)").fill("-1");
  await page.setInputFiles("#file", file("wide.stl", stl([[[0, 0, 0], [30, 10, 10]]])));
  await page.getByText("One of the settings is out of range.").waitFor();
  await page.getByLabel("Bridge (mm)").fill("20");
  await page.getByLabel("Bridge (mm)").blur();
  await page.getByText("Checked wide.stl").waitFor();
  await page.getByText("30.0 × 10.0 × 10.0 mm").waitFor();
  await page.setInputFiles("#file", file("ball.stl", ball));
  await page.getByText("Checked ball.stl").waitFor({ timeout: 120_000 });
  console.log(`page: ${await page.locator("#status").textContent()}`);
  await shot(page, "ball");

  await shot(await open({ width: 390, height: 844 }, "dark"), "phone");
  assert.deepEqual(problems, []);

  // The engines themselves, each in a Worker of its own so that memory is its own too.
  const bare = await browser.newPage();
  await bare.goto(`${origin}/blank`);
  const run = (path, threads) => bare.evaluate(([path, threads]) => new Promise((done, fail) => {
    const source = `
      const engine = await import(${JSON.stringify(path)});
      const wasm = await engine.default();
      if (${threads} > 1) await engine.initThreadPool(${threads});
      const bytes = new Uint8Array(await (await fetch("${location.origin}/ball.stl")).arrayBuffer());
      const start = performance.now();
      const model = new engine.Model(bytes);
      const read = performance.now() - start;
      const { device, mesh, findings } = model.check();
      postMessage({ read, all: performance.now() - start, threads: device.threads, triangles: mesh.triangles,
        found: findings.length, mb: wasm.memory.buffer.byteLength / 2 ** 20 });`;
    const worker = new Worker(URL.createObjectURL(new Blob([source], { type: "text/javascript" })), { type: "module" });
    worker.onmessage = ({ data }) => { worker.terminate(); done(data); };
    worker.onerror = (e) => fail(new Error(e.message));
  }), [`${origin}${path}`, threads]);
  const one = await run("/site/pkg/meshworks_wasm.js", 1);
  const four = await run("/threads/meshworks_wasm.js", 4);
  assert.deepEqual([one.threads, four.threads, one.triangles, four.found], [1, 4, 1_000_000, one.found]);
  for (const r of [one, four]) {
    console.log(`Chromium, ${r.threads} thread(s): ${r.triangles} triangles read in ${Math.round(r.read)} ms, all in ${Math.round(r.all)} ms, ${Math.round(r.mb)} MB of memory`);
  }
} finally {
  await browser.close();
  server.close();
}
