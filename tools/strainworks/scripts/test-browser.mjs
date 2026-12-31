// The page in a real browser: its example bent, a place clicked, a file opened and one refused, a clip checked, and a
// size measured. Pictures of the page go to the folder given, if one is.
// Needs Playwright: PLAYWRIGHT_MODULE points at one that isn't installed here, CHROME_EXECUTABLE at a browser.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync } from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import { extname, join, resolve, sep } from "node:path";
import { box, stl } from "../site/example.js";

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || "playwright");
const root = resolve(import.meta.dirname, "../dist");
const pictures = process.argv[2] && resolve(process.argv[2]);
if (pictures) mkdirSync(pictures, { recursive: true });
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm" };

const server = http.createServer((request, response) => {
  const path = new URL(request.url, "http://localhost").pathname;
  const file = resolve(root, `.${path === "/" ? "/index.html" : path}`);
  try {
    if (!file.startsWith(root + sep)) throw new Error("outside");
    const body = readFileSync(file);
    response.setHeader("Content-Type", types[extname(file)] || "application/octet-stream");
    response.end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({ executablePath: process.env.CHROME_EXECUTABLE });
try {
  const problems = [];
  const solved = (page) => page.getByText(/boxes solved on/).waitFor({ timeout: 120_000 });
  const open = async (viewport, colorScheme) => {
    // Without motion, so that a picture is of the part fully bent.
    const page = await browser.newPage({ viewport, colorScheme, deviceScaleFactor: 2, reducedMotion: "reduce", acceptDownloads: true });
    page.on("pageerror", (error) => problems.push(error.message));
    page.on("console", (message) => message.type() === "error" && problems.push(message.text()));
    page.on("request", (request) => {
      if (!request.url().startsWith("blob:")) assert.ok(request.url().startsWith(origin), request.url());
      assert.equal(request.method(), "GET", "nothing is uploaded");
    });
    await page.goto(origin);
    await solved(page);
    return page;
  };
  const shot = async (page, name) => {
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    if (pictures) await page.screenshot({ path: join(pictures, `${name}.png`), fullPage: true });
  };
  const fact = (page, list, name) => page.locator(`#${list} dt`, { hasText: name }).locator("xpath=following-sibling::dd[1]").textContent();
  const number = async (...of) => parseFloat(await fact(...of));

  const page = await open({ width: 1240, height: 900 }, "light");
  console.log(`page: ${await page.locator("#status").textContent()}`);
  await shot(page, "bend");
  assert.equal(await number(page, "facts", "Push"), 20);
  const stiff = await number(page, "facts", "Stiffness");
  // The colour of strained plastic is on the canvas.
  const warm = () => page.evaluate(() => {
    const from = document.getElementById("view");
    const to = Object.assign(document.createElement("canvas"), { width: from.width, height: from.height }).getContext("2d");
    window.viewer.paint(); // What was painted is only there until the browser shows it.
    to.drawImage(from, 0, 0);
    const { data } = to.getImageData(0, 0, from.width, from.height);
    let count = 0;
    for (let i = 0; i < data.length; i += 4) if (data[i] > data[i + 2] + 60 && data[i + 3] > 200) count++;
    return count;
  });
  const before = await warm();
  const slide = (to) => page.locator("#amount").fill(String(to));
  await slide(0);
  assert.equal(await warm(), 0, "at rest nothing is strained");
  await slide(1);
  assert.ok(before > 100 && (await warm()) === before, `strain is drawn in colour: ${before}`);
  // It is drawn again after the browser takes the canvas's GPU memory away, as it may at any time.
  await page.evaluate(() => new Promise((done) => {
    const lose = window.viewer.gl.getExtension("WEBGL_lose_context");
    document.getElementById("view").addEventListener("webglcontextrestored", done);
    document.getElementById("view").addEventListener("webglcontextlost", () => setTimeout(() => lose.restoreContext()));
    lose.loseContext();
  }));
  assert.equal(await warm(), before);

  // A push a twentieth as hard gives the same stiffness, near enough.
  await page.locator("#much").fill("1");
  assert.ok(!(await page.locator("#result").isVisible()), "an old answer is taken away");
  await page.getByRole("button", { name: "Push it", exact: true }).click();
  await solved(page);
  assert.ok(Math.abs((await number(page, "facts", "Stiffness")) / stiff - 1) < 0.1);
  await page.locator("#verdict.springs-back").waitFor();

  // A block, clicked in the middle of what is seen: its top, so the push is down into it.
  const file = (name, bytes) => ({ name, mimeType: "model/stl", buffer: Buffer.from(bytes) });
  await page.setInputFiles("#file", file("beam.stl", stl(box([0, 0, 0], [60, 10, 5]))));
  await page.getByText("beam.stl: 60.0 × 10.0 × 5.0 mm").waitFor();
  await page.locator("#hold").selectOption("x=min");
  await page.locator("#view").click();
  assert.equal(await page.locator("#push").inputValue(), "spots");
  await page.locator("#push").selectOption("x=max");
  await page.locator("#toward").selectOption("0,0,-1");
  await page.locator("#material").selectOption("pla");
  await page.locator("#infill").fill("100");
  await page.getByRole("button", { name: "Push it", exact: true }).click();
  await solved(page);
  // A beam held at one end: 3EI/L³, less a little for shear.
  const beam = (3 * 2680 * ((10 * 5 ** 3) / 12)) / 60 ** 3;
  assert.ok(Math.abs((await number(page, "facts", "Stiffness")) / beam - 1) < 0.05);
  await shot(page, "beam");
  const solid = await number(page, "facts", "Stiffness");
  await page.locator("#infill").fill("15");
  await page.getByRole("button", { name: "Push it", exact: true }).click();
  await solved(page);
  const filled = await number(page, "facts", "Stiffness");
  assert.ok(filled < 0.95 * solid && filled > 0.4 * solid, `with infill ${filled}, solid ${solid}`);
  // On end, its layers are pulled apart where it is held.
  await page.getByRole("button", { name: "Which way up is strongest?" }).click();
  await page.getByText(/^Strongest .* times the weakest/).waitFor({ timeout: 120_000 });
  assert.match(await page.locator("#ways-facts dt").last().textContent(), /on its left or right end/);
  await shot(page, "ways");
  // A plate 100 mm long curls off the bed: every corner by the same, by what a formula gives.
  await page.setInputFiles("#file", file("plate.stl", stl(box([0, 0, 0], [100, 30, 3]))));
  await page.getByText("plate.stl: 100.0 × 30.0 × 3.0 mm").waitFor();
  await page.getByRole("button", { name: "Will it warp?" }).click();
  await page.getByText(/^Off the bed, its underside rises up to/).waitFor({ timeout: 120_000 });
  for (const corner of ["Front left", "Front right", "Back left", "Back right"]) {
    const rises = await number(page, "facts", corner);
    assert.ok(Math.abs(rises - 2.4e-4 * (100 ** 2 + 30 ** 2) / 8) < 0.02, `${corner} rises ${rises}`);
  }
  await shot(page, "warp");
  await page.setInputFiles("#file", file("notes.stl", "hello"));
  await page.getByText(/notes.stl: .*not an STL or a 3MF/).waitFor();
  await page.getByRole("button", { name: "Push it", exact: true }).click();
  await page.getByText("Choose a model first.").waitFor();

  // A clip, and one made too thick.
  await page.getByRole("tab", { name: "Check a clip" }).click();
  await page.locator("#clip-verdict.springs-back").waitFor();
  await shot(page, "clip");
  await page.locator("#thickness").fill("4");
  await page.locator("#clip-verdict.too-much").waitFor();
  const advice = (await fact(page, "clip-facts", "To spring back")).match(/thickness ([\d.]+) mm/)[1];
  await page.locator("#thickness").fill(advice);
  await page.locator("#clip-verdict.springs-back").waitFor();
  await page.locator("#thickness").fill("");
  await page.getByText("One of the sizes is missing or out of range.").waitFor();

  // Shrinkage from a ring that came out 0.4% small with walls 0.05 mm too thick a side.
  await page.setInputFiles("#file", file("beam.stl", stl(box([0, 0, 0], [60, 10, 5]))));
  await page.getByRole("tab", { name: "Fix the size" }).click();
  await page.locator("#outside").fill("99.70");
  await page.locator("#inside").fill("79.58");
  await page.locator("#height").fill("39.88");
  await page.getByText("from your measurements").waitFor();
  assert.equal(await number(page, "size-facts", "Shrinkage"), 99.6);
  assert.equal(await number(page, "size-facts", "The same in height"), 99.7);
  assert.equal(await number(page, "size-facts", "Contour"), -0.05);
  await shot(page, "size");
  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: "Download the model, scaled" }).click();
  const saved = readFileSync(await (await download).path());
  let [low, high] = [Infinity, -Infinity];
  for (let at = 84; at < saved.length; at += 50) for (let k = 0; k < 3; k++) {
    const x = saved.readFloatLE(at + 12 + k * 12);
    [low, high] = [Math.min(low, x), Math.max(high, x)];
  }
  assert.ok(Math.abs(high - low - 60 / 0.996) < 0.001, `60 mm became ${high - low}`);

  // Your own plastic, stiffer than most PLA: used everywhere, and still there after a reload.
  await page.getByRole("tab", { name: "Your plastic" }).click();
  const bars = page.waitForEvent("download");
  await page.getByRole("button", { name: "Download the bars" }).click();
  assert.equal((await bars).suggestedFilename(), "test-bars.stl");
  await page.getByRole("button", { name: "Use my figures" }).click();
  await page.getByText("Fill in a weight").waitFor();
  for (const [id, value] of [["lying-kg", "0.5"], ["lying-sag", "4"], ["lying-breaks", "2.6"]]) await page.locator(`#${id}`).fill(value);
  await page.getByRole("button", { name: "Use my figures" }).click();
  await page.getByText("In use as “PLA (measured)”").waitFor();
  await shot(page, "own");
  assert.equal(await page.locator("#material").inputValue(), "own");
  await page.reload();
  await page.getByRole("tab", { name: "Check a clip" }).click();
  await page.locator("#clip-verdict.verdict:not(:empty)").waitFor();
  assert.equal(await page.locator("#clip-material").inputValue(), "own");

  const phone = await open({ width: 390, height: 844 }, "dark");
  await shot(phone, "phone");
  await phone.getByRole("tab", { name: "Check a clip" }).click();
  await phone.locator("#clip-verdict.springs-back").waitFor();
  await shot(phone, "phone-clip");
  assert.ok(await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "it fits a phone");
  assert.deepEqual(problems, []);
} finally {
  await browser.close();
  server.close();
}
