// The demo page in a real browser: what it shows and says when a picture doesn't go to plan. The engine is the real one;
// the test only holds back the page's requests to it and the browser's decoding of the picture, so every "meanwhile" is
// a state the test chose, not a race.
// Needs Playwright: PLAYWRIGHT_MODULE points at one that isn't installed here, CHROME_EXECUTABLE at a browser.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { extname, join, resolve, sep } from "node:path";
import { crc32 } from "node:zlib";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");
const dist = resolve(import.meta.dirname, "../dist");
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const LOADING = "Loading the text reader (about 14 MB, once)…";
const DOWN = "The text reader could not load. Check your connection and reload the page to try again.";
const LINES = "Open daily 9 am to 5 pm\nFresh bread and coffee\nCall 555-0142 for orders\n12 Harbor Street, Suite 4";

const png = (name, buffer) => ({ name, mimeType: "image/png", buffer });
const sample = readFileSync(resolve(import.meta.dirname, "../crates/ocrworks/tests/data/straight.png"));
const notice = (name) => png(name, sample); // 760 × 330, black on white: LINES.
const words = (name) => ({ name, mimeType: "text/plain", buffer: Buffer.from("not a picture") });

// The sample with a header that claims to be `width` × `height`.
function claiming(name, width, height) {
  const buffer = Buffer.from(sample);
  buffer.writeUInt32BE(width, 16);
  buffer.writeUInt32BE(height, 20);
  buffer.writeUInt32BE(crc32(buffer.subarray(12, 29)), 29);
  return png(name, buffer);
}

const server = http.createServer((request, response) => {
  const file = resolve(dist, new URL(request.url, "http://localhost").pathname.slice(1) || "index.html");
  try {
    if (!file.startsWith(dist + sep)) throw new Error("outside");
    const body = readFileSync(file);
    response.setHeader("Content-Type", types[extname(file)] || "application/octet-stream");
    response.end(body);
  } catch {
    response.writeHead(404);
    response.end();
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch(
  process.env.CHROME_EXECUTABLE ? { executablePath: process.env.CHROME_EXECUTABLE } : {},
);

async function open({ without, engineAfter } = {}) {
  const context = await browser.newContext({ viewport: { width: 1000, height: 900 } });
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin });
  const page = await context.newPage();
  page.setDefaultTimeout(15_000);
  if (without) await page.route(without, (route) => route.abort());
  if (engineAfter) await page.route("**/*.wasm", (route) => engineAfter.then(() => route.continue()));
  const crashes = [];
  const logged = [];
  page.on("pageerror", (error) => crashes.push(error.message));
  page.on("console", (message) => message.type() === "error" && logged.push(message.text()));
  page.on("request", (request) => {
    assert.ok(request.url().startsWith(origin), request.url());
    assert.equal(request.method(), "GET", "nothing is uploaded");
  });
  await page.addInitScript(() => {
    // What the live region said, the engine's answers, and what waits for `let go`: the requests to the engine
    // (`posts`) and the pictures the browser is to decode (`bitmaps`).
    window.said = [];
    window.answered = [];
    window.held = { posts: [], bitmaps: [] };
    window.holding = { posts: false, bitmaps: false };
    window.undrawable = false;
    window.decoded = 0;
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (...request) {
      if (!window.answering) {
        window.answering = true;
        this.addEventListener("message", ({ data }) => window.answered.push(data.id ?? "engine"));
      }
      const go = () => post.apply(this, request);
      if (window.holding.posts) window.held.posts.push(go);
      else go();
    };
    const decode = window.createImageBitmap;
    window.createImageBitmap = async (...request) => {
      if (window.holding.bitmaps) await new Promise((go) => window.held.bitmaps.push(go));
      if (window.undrawable) throw new Error("no decoder");
      const bitmap = await decode(...request);
      window.decoded += 1;
      return bitmap;
    };
    addEventListener("DOMContentLoaded", () => {
      const status = document.getElementById("status");
      new MutationObserver(() => window.said.push(status.textContent))
        .observe(status, { childList: true, characterData: true, subtree: true });
    });
  });
  await page.goto(origin);
  return {
    page,
    logged: () => logged.splice(0),
    pick: (file) => page.setInputFiles("#picker", file),
    // Drops or pastes several files at once, as { name, mimeType, buffer }.
    give: (how, ...files) => page.evaluate(([kind, list]) => {
      const data = new DataTransfer();
      for (const { name, type, bytes } of list) {
        data.items.add(new File([Uint8Array.from(atob(bytes), (c) => c.charCodeAt(0))], name, { type }));
      }
      dispatchEvent(kind === "drop"
        ? new DragEvent("drop", { dataTransfer: data, cancelable: true })
        : new ClipboardEvent("paste", { clipboardData: data, cancelable: true }));
    }, [how, files.map(({ name, mimeType, buffer }) => ({ name, type: mimeType, bytes: buffer.toString("base64") }))]),
    hold: (what) => page.evaluate((key) => { window.holding[key] = true; }, what),
    held: (what, count = 1) => page.waitForFunction(([key, n]) => window.held[key].length === n, [what, count]),
    letOne: (what) => page.evaluate((key) => window.held[key].shift()(), what),
    letAll: (what) => page.evaluate((key) => {
      window.holding[key] = false;
      for (const go of window.held[key].splice(0)) go();
    }, what),
    answered: (id) => page.waitForFunction((n) => window.answered.includes(n), id),
    said: () => page.evaluate(() => window.said.splice(0)),
    // Waits for the status line to read exactly this, then checks its style and what is on the page: the text, "" when
    // there should be none, and whether there is a picture.
    async shows(status, { problem = false, text = "", picture = text !== "" } = {}) {
      await page.waitForFunction((wanted) => document.getElementById("status").textContent === wanted, status)
        .catch(async (error) => {
          throw new Error(`wanted "${status}", the page says "${await page.locator("#status").textContent()}"`, { cause: error });
        });
      assert.equal(await page.locator("#status.problem").count(), problem ? 1 : 0, `warning style: ${status}`);
      assert.equal(await page.locator("#picture").isVisible(), picture, `a picture: ${status}`);
      const region = page.getByRole("region", { name: "Text found", exact: true });
      assert.equal(await region.count() ? await region.textContent() : "", text, `the text: ${status}`);
      assert.equal(await page.getByRole("button", { name: "Copy text" }).isVisible(), text !== "", `copy: ${status}`);
    },
    // The page never threw, and logged nothing the case didn't take with `logged`.
    async close() {
      assert.deepEqual(crashes, []);
      assert.deepEqual(logged, []);
      await context.close();
    },
  };
}

// The size of the picture on the page.
const canvas = (page) => page.locator("#picture").evaluate(({ width, height }) => [width, height]);

// A page of the browser's own drawing, so its text and size differ from the sample's: "" for a blank one.
const drawn = async (page, name, line) => png(name, Buffer.from(await page.evaluate(async (words) => {
  const paper = Object.assign(document.createElement("canvas"), { width: 640, height: 200 });
  const pen = paper.getContext("2d");
  pen.fillStyle = "#ffffff";
  pen.fillRect(0, 0, 640, 200);
  pen.fillStyle = "#000000";
  pen.font = "48px sans-serif";
  pen.fillText(words, 40, 110);
  return paper.toDataURL("image/png").split(",")[1];
}, line), "base64"));

try {
  // First load, then a picture chosen while the engine loads and another before the first was read: only the last is read.
  {
    let loadEngine;
    const { page, pick, shows, said, close } = await open({ engineAfter: new Promise((go) => { loadEngine = go; }) });
    await shows("");
    assert.equal(await page.locator("[aria-live], [role=status], [role=alert]").count(), 1);
    await pick(words("first.txt"));
    await pick(notice("second.png"));
    await shows(LOADING);
    loadEngine();
    await shows("Done: 4 lines in second.png.", { text: LINES });
    assert.deepEqual(await said(), [LOADING, LOADING, "Reading second.png…", "Done: 4 lines in second.png."]);
    assert.deepEqual(await page.evaluate(() => window.answered), ["engine", 2]);

    // Copy, twice: both are announced, and the text is on the clipboard.
    await page.getByRole("button", { name: "Copy text" }).click();
    await shows("Copied the text.", { text: LINES });
    await page.getByRole("button", { name: "Copy text" }).click();
    await page.waitForFunction(() => window.said.length === 4);
    assert.deepEqual(await said(), ["", "Copied the text.", "", "Copied the text."]);
    assert.equal(await page.evaluate(() => navigator.clipboard.readText()), LINES);
    await page.evaluate(() => { navigator.clipboard.writeText = () => Promise.reject(new Error("refused")); });
    await page.getByRole("button", { name: "Copy text" }).click();
    await shows("This browser did not allow copying. Select the text and copy it instead.", { text: LINES, problem: true });
    await close();
  }

  // The picture shown is always the one the text is from, or there is none.
  {
    const { page, pick, hold, held, letOne, letAll, answered, shows, logged, close } = await open();
    const other = await drawn(page, "other.png", "Blue paper boats");
    await pick(notice("a.png")); // 1
    await shows("Done: 4 lines in a.png.", { text: LINES });
    assert.deepEqual(await canvas(page), [760, 330]);

    // Read, but not drawn yet: nothing of either picture shows.
    await hold("bitmaps");
    await pick(other); // 2
    await held("bitmaps");
    await shows("Reading other.png…");
    await letAll("bitmaps");
    await shows("Done: 1 line in other.png.", { text: "Blue paper boats" });
    assert.deepEqual(await canvas(page), [640, 200]);

    // Another picture is chosen while the first is being drawn, and the first is ready last.
    await hold("bitmaps");
    await pick(notice("slow.png")); // 3
    await held("bitmaps");
    await pick(other); // 4
    await held("bitmaps", 2);
    await page.evaluate(() => window.held.bitmaps.pop()());
    await shows("Done: 1 line in other.png.", { text: "Blue paper boats" });
    await letAll("bitmaps");
    await page.waitForFunction(() => window.decoded === 4);
    await shows("Done: 1 line in other.png.", { text: "Blue paper boats" });
    assert.deepEqual(await canvas(page), [640, 200]);

    // Another picture is chosen while the first is being read: what was wrong with the first is not said.
    await hold("posts");
    await pick(words("late.txt")); // 5
    await pick(other); // 6
    await held("posts", 2);
    await letOne("posts");
    await answered(5);
    await shows("Reading other.png…");
    await letAll("posts");
    await shows("Done: 1 line in other.png.", { text: "Blue paper boats" });

    // It can't be drawn: the text alone.
    await page.evaluate(() => { window.undrawable = true; });
    await pick(notice("odd.png"));
    await shows("Done: 4 lines in odd.png. This browser could not show the picture.", { problem: true, text: LINES, picture: false });
    assert.match(logged().join(), /no decoder/);
    await page.evaluate(() => { window.undrawable = false; });
    await pick(notice("a.png"));
    await shows("Done: 4 lines in a.png.", { text: LINES });

    // No text: the picture, and no empty text beside it.
    await pick(await drawn(page, "blank.png", ""));
    await shows("No text found in blank.png. If its text is small, crop the picture closer to it and try again.", { picture: true });
    await close();
  }

  // Files it can't read: which, what is wrong and what to do, with the engine's words in the console only.
  {
    const { page, pick, give, hold, held, letAll, shows, logged, close } = await open();
    const problem = true;
    await pick(notice("a.png"));
    await shows("Done: 4 lines in a.png.", { text: LINES });
    const NOT = "it is not a JPEG, PNG or WebP picture. Save it as one of those, or take a screenshot of it, and choose that.";
    const gif = { name: "wave.gif", mimeType: "image/gif", buffer: Buffer.from("GIF89a\x01\0\x01\0\0\0\0;", "latin1") };
    const cases = [
      [words("notes.txt"), NOT, /not a PNG/],
      [gif, NOT, /Gif/],
      [png("cut.png", sample.subarray(0, 200)), "the picture is damaged, incomplete or of a rare kind. Open it in another app, save it as a new JPEG or PNG, and choose that.", /damaged or unsupported/],
      [claiming("wide.png", 16_385, 10), "the picture has too many pixels. The most is 40 million, and 16,384 on a side. Crop it or save a smaller copy, and choose that.", /16385×10/],
      [png("empty.png", Buffer.alloc(0)), "the file is empty. Choose another copy of it.", /no bytes/],
    ];
    for (const [file, why, detail] of cases) {
      await pick(file);
      await shows(`Could not read ${file.name}: ${why}`, { problem });
      assert.match(logged().join(), detail);
    }

    // Larger than the test can hand over: made in the page.
    await page.evaluate(() => {
      const data = new DataTransfer();
      data.items.add(new File([new Uint8Array((64 << 20) + 1)], "scan.png", { type: "image/png" }));
      dispatchEvent(new DragEvent("drop", { dataTransfer: data, cancelable: true }));
    });
    await shows("Could not read scan.png: the file is too large. The most is 67 MB. Save a smaller copy and choose that.", { problem });
    assert.match(logged().join(), /67108865 bytes/);

    // Gone from the disk between being chosen and being read.
    const folder = mkdtempSync(join(tmpdir(), "ocrworks-"));
    try {
      const path = join(folder, "gone.png");
      writeFileSync(path, sample);
      await hold("posts");
      await pick(path);
      await held("posts");
    } finally {
      rmSync(folder, { recursive: true });
    }
    await letAll("posts");
    await shows("Could not read gone.png: the file could not be opened. It may be a folder, or have been moved or changed. Choose it again.", { problem });
    assert.equal(logged().length, 1);

    // Several at once: it says which one it read and that it left the others out, however they came.
    const rest = "left out: OCRWorks reads one picture at a time.";
    await give("drop", notice("a.png"), notice("b.png"), notice("c.png"));
    await shows(`Done: 4 lines in a.png. 2 other files were ${rest}`, { text: LINES });
    await give("paste", words("notes.txt"), notice("b.png"));
    await shows(`Done: 4 lines in b.png. 1 other file was ${rest}`, { text: LINES });
    await give("drop", words("notes.txt"), words("list.txt"));
    await shows(`Could not read notes.txt: ${NOT} 1 other file was ${rest}`, { problem });
    logged();
    await give("paste", notice("b.png"));
    await shows("Done: 4 lines in b.png.", { text: LINES });

    // Pasting from the text, which goes: the focus moves to the picker, not to nowhere.
    await page.getByRole("region", { name: "Text found" }).focus();
    await give("paste", notice("d.png"));
    assert.equal(await page.evaluate(() => document.activeElement.id), "picker");
    await shows("Done: 4 lines in d.png.", { text: LINES });

    // A phone.
    await page.setViewportSize({ width: 375, height: 800 });
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "no sideways scroll");
    await close();
  }

  // The engine or a network can't load: said in plain words, and still true after choosing a picture.
  for (const without of ["**/*.wasm", "**/text-recognition.onnx"]) {
    const { pick, shows, logged, close } = await open({ without });
    await shows(DOWN, { problem: true });
    await pick(notice("a.png"));
    await shows(DOWN, { problem: true });
    assert.match(logged().join(), /fetch/);
    await close();
  }

  console.log(`${browser.version()}: the picture and the words on the page belong together, whatever is chosen`);
} finally {
  await browser.close();
  server.close();
}
