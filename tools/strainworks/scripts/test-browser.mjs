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
  // `arrange` is done to the page before it is opened; `ready` says when it has started.
  const open = async (viewport, colorScheme, { arrange, ready = solved } = {}) => {
    // Without motion, so that a picture is of the part fully bent.
    const page = await browser.newPage({ viewport, colorScheme, deviceScaleFactor: 2, reducedMotion: "reduce", acceptDownloads: true });
    page.on("pageerror", (error) => problems.push(error.message));
    page.on("console", (message) => message.type() === "error" && problems.push(message.text()));
    page.on("request", (request) => {
      if (!request.url().startsWith("blob:")) assert.ok(request.url().startsWith(origin), request.url());
      assert.equal(request.method(), "GET", "nothing is uploaded");
    });
    await arrange?.(page);
    await page.goto(origin);
    await ready(page);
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

  // A file that can't be read, dropped here, leaves nothing to scale.
  await page.evaluate(() => {
    const dataTransfer = new DataTransfer();
    dataTransfer.items.add(new File(["hello"], "notes.stl"));
    document.dispatchEvent(new DragEvent("drop", { dataTransfer, cancelable: true }));
  });
  await page.getByText("Open a model under “Push on a part” first.").waitFor();
  assert.ok(await page.getByRole("button", { name: "Download the model, scaled" }).isDisabled());

  // Your own plastic, stiffer than most PLA. What is half filled in is named, and none of it is used.
  const KEY = "strainworks-plastic";
  const kept = (on) => on.evaluate((key) => localStorage.getItem(key), KEY);
  const press = (on, name) => on.getByRole("button", { name, exact: true }).click();
  const fill = async (on, figures) => { for (const [id, value] of Object.entries(figures)) await on.locator(`#${id}`).fill(value); };
  const told = (on, text) => on.locator("#own-status", { hasText: text }).waitFor();
  const shown = (on) => on.locator("#own-facts dt").count();
  const removes = (on) => on.getByRole("button", { name: "Remove my figures" });
  await page.getByRole("tab", { name: "Your plastic" }).click();
  const bars = page.waitForEvent("download");
  await page.getByRole("button", { name: "Download the bars" }).click();
  assert.equal((await bars).suggestedFilename(), "test-bars.stl");
  assert.ok(!(await removes(page).isVisible()), "nothing to remove yet");
  await press(page, "Use my figures");
  await told(page, "Fill in a weight");
  for (const [figures, text] of [
    [{ "lying-kg": "0.5", rises: "0.4" }, "Lying bar: fill in how far it sinks too, or clear its other figures."],
    [{ "lying-sag": "4", "standing-breaks": "2" }, "Standing bar: fill in the weight and how far it sinks too, or clear its other figures."],
    [{ "lying-kg": "", "standing-sag": "5" }, "Lying bar: fill in the weight too, or clear its other figures. Standing bar: fill in the weight too, or clear its other figures."],
    [{ "lying-kg": "-1" }, "One of the figures is not a number, or is less than 0."],
  ]) {
    await fill(page, figures);
    await press(page, "Use my figures");
    await told(page, text);
    assert.equal(await page.locator("#own-status").textContent(), text);
  }
  assert.deepEqual([await shown(page), await kept(page), await page.locator("#material option[value=own]").count()], [0, null, 0], "half a bar is not used");
  await fill(page, { "lying-kg": "0.5", "lying-breaks": "2.6", "standing-sag": "", "standing-breaks": "", rises: "" });
  await press(page, "Use my figures");
  await told(page, "In use as “PLA (measured)”, and kept in this browser.");
  await shot(page, "own");
  const figures = await page.locator("#own-facts").textContent();
  const mine = await kept(page);
  assert.equal(await shown(page), 4);
  assert.deepEqual([await page.locator("#material").inputValue(), await page.locator("#clip-material").inputValue()], ["own", "own"]);
  // Figures that are refused leave it as it was, and shown.
  await fill(page, { "lying-kg": "500", "lying-breaks": "" });
  await press(page, "Use my figures");
  await told(page, /MPa stiff.* “PLA \(measured\)” stays as it was\.$/);
  assert.equal(await page.locator("#own-facts").textContent(), figures);

  // It is still there after a reload: used for a clip, and shown.
  await page.reload();
  await solved(page);
  await page.getByRole("tab", { name: "Check a clip" }).click();
  await page.locator("#clip-verdict.verdict:not(:empty)").waitFor();
  assert.equal(await page.locator("#clip-material").inputValue(), "own");
  const strain = await fact(page, "clip-facts", "Strain");
  await page.getByRole("tab", { name: "Your plastic" }).click();
  await told(page, "In use as “PLA (measured)”, and kept in this browser.");
  assert.equal(await page.locator("#own-facts").textContent(), figures);
  await shot(page, "own-kept");
  // The example keeps a plastic of its own; a model of yours is bent with the one you chose, here also after the
  // example was opened again.
  const beams = async (on) => {
    await on.setInputFiles("#file", file("beam.stl", stl(box([0, 0, 0], [60, 10, 5]))));
    await on.getByText("beam.stl: 60.0 × 10.0 × 5.0 mm").waitFor({ state: "attached" });
    return on.locator("#material").inputValue();
  };
  assert.equal(await page.locator("#material").inputValue(), "petg");
  assert.equal(await beams(page), "own", "your model, your plastic");
  await page.getByRole("tab", { name: "Push on a part" }).click();
  await press(page, "Example hook");
  await solved(page);
  assert.equal(await page.locator("#material").inputValue(), "petg");
  assert.equal(await beams(page), "own", "and after the example again");
  await press(page, "Example hook");
  await solved(page);
  await page.getByRole("tab", { name: "Your plastic" }).click();

  // Removed, by keyboard: gone from the lists and the browser. The clip is checked with the plastic it starts on; what
  // was bent with another plastic stays.
  const started = (on) => on.locator("#clip-verdict:not(:empty)").waitFor({ state: "attached" });
  const without = await open({ width: 1240, height: 900 }, "light", { ready: started });
  const usual = await fact(without, "clip-facts", "Strain");
  await without.close();
  assert.notEqual(usual, strain);
  await removes(page).press("Enter");
  await told(page, "Removed.");
  await shot(page, "own-removed");
  assert.deepEqual([await shown(page), await kept(page), await removes(page).isVisible()], [0, null, false]);
  assert.equal(await page.evaluate(() => document.activeElement.id), "own-material", "the keyboard is not sent back to the top");
  assert.equal(await page.locator("option[value=own]").count(), 0);
  assert.deepEqual([await page.locator("#material").inputValue(), await page.locator("#clip-material").inputValue()], ["petg", "petg"]);
  await page.locator("#clip-facts dd", { hasText: usual }).waitFor({ state: "attached" });
  await page.getByRole("tab", { name: "Push on a part" }).click();
  assert.ok(await page.locator("#result").isVisible(), "what was bent with another plastic stays");
  assert.equal(await beams(page), "pla", "the removed one does not come back");
  // What was bent with it goes.
  await page.getByRole("tab", { name: "Your plastic" }).click();
  await fill(page, { rises: "0.4" });
  await press(page, "Use my figures");
  await told(page, "In use as");
  await page.getByRole("tab", { name: "Push on a part" }).click();
  await press(page, "Push it");
  await solved(page);
  await page.getByRole("tab", { name: "Your plastic" }).click();
  await removes(page).click();
  await page.getByRole("tab", { name: "Push on a part" }).click();
  assert.ok(!(await page.locator("#result").isVisible()), "what was bent with it is taken away");
  assert.equal(await page.locator("#material").inputValue(), "pla");

  // What is kept but no longer fits is dropped, and that is said: also when only the engine can tell.
  const { friction, ...older } = JSON.parse(mine);
  for (const damaged of ["not JSON", "null", '{"name":"Older","young":2000}', JSON.stringify(older), JSON.stringify({ friction, ...older, poisson: 2 })]) {
    const old = await open({ width: 1240, height: 900 }, "light", { arrange: (on) => on.addInitScript(([key, value]) => localStorage.setItem(key, value), [KEY, damaged]), ready: started });
    await old.getByRole("tab", { name: "Your plastic" }).click();
    await told(old, "The plastic kept in this browser could not be used any more, so it was removed.");
    assert.deepEqual([await shown(old), await kept(old), await old.locator("option[value=own]").count()], [0, null, 0], damaged);
    await old.locator("#clip-verdict.springs-back").waitFor({ state: "attached" });
    await old.close();
  }

  // Where nothing may be kept, it is used all the same, and not said to be kept.
  const closed = await open({ width: 1240, height: 900 }, "light", {
    arrange: (on) => on.addInitScript(() => Object.defineProperty(window, "localStorage", { get() { throw new DOMException("no", "SecurityError"); } })),
    ready: started,
  });
  await closed.getByRole("tab", { name: "Your plastic" }).click();
  await fill(closed, { rises: "0.4" });
  await press(closed, "Use my figures");
  await told(closed, "In use as “PLA (measured)” until this page is closed or reloaded: this browser would not keep it.");
  await removes(closed).click();
  await told(closed, "Removed.");
  await closed.close();

  // An engine that stops says so wherever something is asked of it, and what is kept stays.
  const silent = problems.length;
  const stopped = await open({ width: 1240, height: 900 }, "light", {
    arrange: async (on) => {
      await on.addInitScript((key) => localStorage.setItem(key, "{}"), KEY);
      await on.route("**/*.wasm", (route) => route.abort());
    },
    ready: (on) => on.locator("#status", { hasText: "The solver stopped" }).waitFor(),
  });
  await stopped.locator("#clip-verdict", { hasText: "The solver stopped" }).waitFor({ state: "attached" });
  await stopped.getByRole("tab", { name: "Your plastic" }).click();
  await press(stopped, "Download the bars");
  await told(stopped, "The solver stopped");
  assert.equal(await kept(stopped), "{}");
  await stopped.close();
  // The same when it stops while it looks at what is kept.
  const halted = await open({ width: 1240, height: 900 }, "light", {
    arrange: async (on) => {
      await on.addInitScript(([key, value]) => localStorage.setItem(key, value), [KEY, mine]);
      const worker = readFileSync(join(root, "worker.js"), "utf8").replace("[material(asked.material)]", "{ throw new WebAssembly.RuntimeError('unreachable'); }");
      await on.route("**/worker.js", (route) => route.fulfill({ contentType: "text/javascript", body: worker }));
    },
    ready: started,
  });
  await halted.getByRole("tab", { name: "Your plastic" }).click();
  await told(halted, "The solver stopped: unreachable. Reload the page to start again.");
  assert.equal(await kept(halted), mine);
  await halted.close();
  for (const problem of problems.splice(silent)) assert.match(problem, /Failed to load resource/);

  const phone = await open({ width: 390, height: 844 }, "dark");
  await shot(phone, "phone");
  // A plastic chosen while the example is open is a choice too.
  await phone.locator("#material").selectOption("abs");
  assert.equal(await beams(phone), "abs");
  await press(phone, "Example hook");
  await phone.getByText("Example hook: ").waitFor();
  await phone.getByRole("tab", { name: "Check a clip" }).click();
  await phone.locator("#clip-verdict.springs-back").waitFor();
  await shot(phone, "phone-clip");
  await phone.getByRole("tab", { name: "Your plastic" }).click();
  await fill(phone, { "lying-kg": "0.5", "lying-sag": "4", rises: "0.4" });
  await press(phone, "Use my figures");
  await told(phone, "In use as");
  await shot(phone, "phone-own");
  assert.equal(await beams(phone), "own", "so are your figures, when they are put to use");
  assert.ok(await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "it fits a phone");
  assert.deepEqual(problems, []);
} finally {
  await browser.close();
  server.close();
}
