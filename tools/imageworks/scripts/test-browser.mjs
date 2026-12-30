// The demo page in a real browser: what it says while photos are prepared and how it went. The engine is the real one;
// the test only holds back the page's requests to it, so every "meanwhile" is a state the test chose, not a race.
// Needs python3, whose zipfile reads back what the page zips, and Playwright: PLAYWRIGHT_MODULE points at one that isn't
// installed here, CHROME_EXECUTABLE at a browser.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import { extname, resolve, sep } from "node:path";
import { crc32, deflateSync } from "node:zlib";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");
const dist = resolve(import.meta.dirname, "../dist");
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const DOWN = "ImageWorks could not start in this browser. Reload the page to try again.";

function chunk(type, data) {
  const body = Buffer.concat([Buffer.from(type), data]);
  const out = Buffer.alloc(body.length + 8);
  out.writeUInt32BE(data.length);
  body.copy(out, 4);
  out.writeUInt32BE(crc32(body), body.length + 4);
  return out;
}

// A 64 × 64 PNG to pick, its colours from `pixel(x, y)`.
function picture(name, pixel = (x, y) => [x * 4, y * 4, 128]) {
  const rows = Buffer.alloc(64 * (1 + 64 * 3));
  for (let y = 0; y < 64; y++) for (let x = 0; x < 64; x++) rows.set(pixel(x, y), y * 193 + 1 + x * 3);
  const header = Buffer.from([0, 0, 0, 64, 0, 0, 0, 64, 8, 2, 0, 0, 0]);
  const signature = Buffer.from("89504e470d0a1a0a", "hex");
  const chunks = [chunk("IHDR", header), chunk("IDAT", deflateSync(rows)), chunk("IEND", Buffer.alloc(0))];
  return { name, mimeType: "image/png", buffer: Buffer.concat([signature, ...chunks]) };
}

// Coloured noise: no JPEG keeps it close to the original.
const speckle = (name) => picture(name, (x, y) => {
  const n = Math.imul(x * 7919 + y * 104729 + 13, 2654435761) >>> 0;
  return [n & 255, (n >>> 8) & 255, (n >>> 16) & 255];
});
const words = (name) => ({ name, mimeType: "text/plain", buffer: Buffer.from("not a picture") });

// What a .zip holds by Python's reader, not ours. It checks every CRC as it reads.
function unzip(file) {
  const script = `import json, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z:
    print(json.dumps([[i.filename, i.compress_type, i.date_time, i.create_system, i.external_attr >> 16,
                       z.read(i).hex()] for i in z.infolist()]))`;
  const entries = JSON.parse(execFileSync("python3", ["-I", "-c", script, file], { maxBuffer: 1 << 28 }));
  return entries.map(([name, method, date, system, mode, hex]) => ({ name, method, date, system, mode, bytes: Buffer.from(hex, "hex") }));
}

// One more file than the format can count.
const { zip } = await import(resolve(dist, "zip.js"));
const same = (length) => Array(length).fill({ name: "a", blob: new Blob(["a"]), crc: 0xe8b7be43 });
assert.throws(() => zip(same(65_535)), /at most 65,534 files/);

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

const problems = [];
async function open({ broken = false, unzippable = false } = {}) {
  const page = await browser.newPage({ viewport: { width: 1000, height: 900 }, timezoneId: "Asia/Kathmandu" });
  await page.clock.setFixedTime("2026-03-04T05:06:08Z");
  page.setDefaultTimeout(30_000);
  if (broken) await page.route("**/*.wasm", (route) => route.abort());
  else {
    page.on("pageerror", (error) => problems.push(error.message));
    page.on("console", (message) => message.type() === "error" && !unzippable && problems.push(message.text()));
  }
  page.on("request", (request) => {
    if (!request.url().startsWith("blob:")) assert.ok(request.url().startsWith(origin), request.url());
    assert.equal(request.method(), "GET", "nothing is uploaded");
  });
  await page.addInitScript(() => {
    // What the live region said, and the requests to the engine that wait for `letOne` or `letAll`.
    window.said = [];
    window.held = [];
    window.holding = false;
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (...request) {
      const go = () => post.apply(this, request);
      if (window.holding) window.held.push(go);
      else go();
    };
    addEventListener("DOMContentLoaded", () => {
      const status = document.getElementById("status");
      new MutationObserver(() => window.said.push(status.textContent))
        .observe(status, { childList: true, characterData: true, subtree: true });
    });
  });
  await page.goto(origin);
  const all = page.getByRole("link", { name: "Download all as .zip" });
  return {
    page,
    all,
    // Saves everything at once and checks it against what each row's link saves: the same names and the same bytes.
    // Those are read, not clicked: Chromium drops downloads that a page starts in a burst.
    async saveAll() {
      const rows = await page.getByRole("link", { name: /^Download .*-web/ }).evaluateAll(async (links) => {
        const saved = {};
        for (const { href, download } of links) saved[download] = (await (await fetch(href)).bytes()).toHex();
        return saved;
      });
      const [download] = await Promise.all([page.waitForEvent("download"), all.press("Enter")]);
      assert.equal(download.suggestedFilename(), "photos-web.zip");
      const path = await download.path();
      const entries = unzip(path);
      assert.deepEqual(Object.fromEntries(entries.map((entry) => [entry.name, entry.bytes.toString("hex")])), rows);
      assert.equal(entries.length, Object.keys(rows).length);
      for (const { method, date, system, mode } of entries) {
        assert.equal(method, 0, "stored");
        assert.deepEqual(date, [2026, 3, 4, 10, 51, 8], "the local time it was made");
        assert.deepEqual([system, mode], [3, 0o100644], "a plain file from Unix: unzip spoils UTF-8 names from MS-DOS");
      }
      return entries.map((entry) => entry.name);
    },
    pick: (...files) => page.setInputFiles("#picker", files),
    hold: () => page.evaluate(() => { window.holding = true; }),
    held: () => page.waitForFunction(() => window.held.length === 1),
    letOne: () => page.evaluate(() => window.held.shift()()),
    letAll: () => page.evaluate(() => { window.holding = false; window.held.shift()(); }),
    said: () => page.evaluate(() => window.said.splice(0)),
    // Waits for the status line to read exactly this, then checks its style.
    async shows(status, { doing = "", problem = false } = {}) {
      await page.waitForFunction(
        ([a, b]) => document.getElementById("status").textContent === a && document.getElementById("progress").textContent === b,
        [status, doing],
      ).catch(async (error) => {
        throw new Error(`wanted "${status}" "${doing}", the page says "${await page.locator(".bar p").textContent()}"`, { cause: error });
      });
      assert.equal(await page.locator("#status.problem").count(), problem ? 1 : 0, `warning style: ${status}`);
    },
  };
}

try {
  const clear = (page) => page.getByRole("button", { name: "Clear" });

  // First load: nothing to say, nothing to clear. The current file's name stays outside the live region.
  {
    const { page, pick, shows, said } = await open();
    await shows("");
    assert.ok(!(await clear(page).isVisible()));
    assert.ok(!(await page.locator("#fixed-row").isVisible()));
    assert.equal(await page.locator("[aria-live], [role=status], [role=alert]").count(), 1);
    assert.equal(await page.locator("[role=status] #progress").count(), 0);

    // One picture, then a change of settings.
    await pick(picture("one.png"));
    await shows("Done: 1 photo ready.");
    assert.ok(await clear(page).isVisible());
    assert.deepEqual(await said(), ["Preparing…", "Done: 1 photo ready."]);
    await page.getByLabel("PNG", { exact: true }).check();
    await page.getByRole("link", { name: "Download one-web.png" }).waitFor();
    assert.deepEqual(await said(), ["Preparing…", "Done: 1 photo ready."]);

    // Clear from the keyboard: focus goes to the picker, not to nowhere.
    await clear(page).press("Enter");
    await shows("");
    assert.ok(!(await clear(page).isVisible()));
    assert.equal(await page.evaluate(() => document.activeElement.id), "picker");
    await page.close();
  }

  // Several, with more added and the settings changed meanwhile.
  {
    const { page, pick, hold, held, letOne, letAll, shows, said } = await open();
    await hold();
    await pick(picture("a.png"));
    await held();
    await shows("Preparing…", { doing: "a.png" });
    await pick(picture("b.png"), picture("c.png"));
    await shows("Preparing…", { doing: "1 of 3: a.png" });
    await letOne();
    await held();
    await shows("Preparing…", { doing: "2 of 3: b.png" });
    await page.getByRole("button", { name: "1280" }).click();
    await shows("Preparing…", { doing: "1 of 3: a.png" });
    // b.png comes back made with the old settings: it isn't counted or offered.
    await letOne();
    await held();
    await shows("Preparing…", { doing: "1 of 3: a.png" });
    assert.equal(await page.getByRole("link", { name: /^Download/ }).count(), 0);
    await letAll();
    await shows("Done: 3 photos ready.");
    assert.deepEqual(await said(), ["Preparing…", "Done: 3 photos ready."]);
    assert.equal(await page.getByRole("link", { name: /^Download .*-web/ }).count(), 3);
    await page.close();
  }

  // Clear meanwhile: the picture that was out never comes back, and a new one is not kept waiting in silence.
  {
    const { page, pick, hold, held, letAll, shows, said } = await open();
    await hold();
    await pick(picture("old.png"), picture("older.png"));
    await held();
    await clear(page).click();
    await shows("");
    await pick(picture("new.png"));
    await shows("Preparing…", { doing: "new.png" });
    await letAll();
    await shows("Done: 1 photo ready.");
    assert.deepEqual(await said(), ["Preparing…", "", "Preparing…", "Done: 1 photo ready."]);
    assert.deepEqual(await page.locator(".name").allTextContents(), ["new.png"]);
    await page.close();
  }

  // What went wrong comes first, in the warning style.
  {
    const { page, pick, shows } = await open();
    const problem = true;
    await pick(words("notes.txt"));
    await shows("1 file was not prepared.", { problem });
    await pick(picture("a.png"));
    await shows("1 file was not prepared. 1 photo ready.", { problem });
    await pick(speckle("speckle.png"), words("list.txt"));
    await shows("2 files were not prepared and are not in the .zip file. 1 photo is ready, but not as close to the original as you asked. 1 more photo ready.", { problem });

    // A phone.
    await page.setViewportSize({ width: 375, height: 800 });
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "no sideways scroll");

    await clear(page).click();
    await shows("");
    await pick(speckle("s.png"), speckle("t.png"));
    await shows("2 photos are ready, but not as close to the original as you asked.", { problem });
    // A lossless format is exact, so the warning goes.
    await page.getByLabel("PNG", { exact: true }).check();
    await shows("Done: 2 photos ready.");
    await page.close();
  }

  // Everything in one file: only when the batch is done and only what is on the page now.
  {
    const { page, pick, hold, held, letOne, letAll, shows, all, saveAll } = await open();
    const problem = true;
    await hold();
    await pick(picture("a.png"), picture("b.png", (x, y) => [y * 4, 0, x * 4]));
    await held();
    assert.ok(!(await all.isVisible()));
    await letOne();
    await held();
    await shows("Preparing…", { doing: "2 of 2: b.png" });
    assert.ok(!(await all.isVisible()), "not while a photo is waiting");
    await letAll();
    await shows("Done: 2 photos ready.");
    assert.deepEqual(await saveAll(), ["a-web.jpg", "b-web.jpg"]);

    // A size typed but not entered yet: reaching for the link enters it, so the old pictures are not saved.
    await hold();
    await page.getByLabel("Longest side in pixels").fill("32");
    let saved = 0;
    page.on("download", () => { saved += 1; });
    const { x, y, width, height } = await all.boundingBox();
    await page.mouse.click(x + width / 2, y + height / 2);
    await held();
    assert.ok(!(await all.isVisible()), "not with the old settings");
    assert.equal(saved, 0);
    await letAll();
    await shows("Done: 2 photos ready.");
    await saveAll();

    // Another photo takes the link away until it is ready too, and the keyboard's place moves to the picker.
    await all.focus();
    await hold();
    await pick(picture("c.png"));
    await held();
    assert.ok(!(await all.isVisible()));
    assert.equal(await page.evaluate(() => document.activeElement.id), "picker");
    await letAll();
    await shows("Done: 3 photos ready.");
    assert.equal((await saveAll()).length, 3);

    // What failed is left out, and the page says so. What is ready but not as close as asked is in.
    await pick(words("notes.txt"), speckle("speckle.png"));
    await shows("1 file was not prepared and is not in the .zip file. 1 photo is ready, but not as close to the original as you asked. 3 more photos ready.", { problem });
    assert.deepEqual(await saveAll(), ["a-web.jpg", "b-web.jpg", "c-web.jpg", "speckle-web.jpg"]);

    // From the last link, Tab goes on to Clear. One photo needs no .zip.
    await all.focus();
    await page.keyboard.press("Tab");
    assert.equal(await page.evaluate(() => document.activeElement.id), "clear");
    await page.keyboard.press("Enter");
    assert.ok(!(await all.isVisible()));
    await pick(picture("one.png"));
    await shows("Done: 1 photo ready.");
    assert.ok(!(await all.isVisible()));
    await clear(page).click();

    // Names any disk can hold side by side: not told apart by case or by how an accent is spelled, no path or hidden file.
    await pick(...["Tree.png", "tree.png", "TREE.jpeg", "caf\u00e9.png", "cafe\u0301.png", "\u6728 \ud83c\udf33.png", ".dot.png", "a:b\\c?.png"]
      .map((name) => picture(name)));
    await shows("Done: 8 photos ready.");
    assert.deepEqual(await saveAll(), [
      "Tree-web.jpg", "tree-web-2.jpg", "TREE-web-3.jpg", "caf\u00e9-web.jpg", "cafe\u0301-web-2.jpg", "\u6728 \ud83c\udf33-web.jpg",
      "_dot-web.jpg", "a_b_c_-web.jpg",
    ]);
    await page.close();
  }

  // No .zip can be made: the page says why, and the photos can still be saved one by one.
  for (const [why, fault] of [
    ["it would be larger than 4 GB", () => Object.defineProperty(Blob.prototype, "size", { get: () => 2 ** 31 })],
    ["out of space", () => {
      window.Blob = class extends Blob {
        constructor(parts, options) {
          if (options.type === "application/zip") throw new Error("out of space");
          super(parts, options);
        }
      };
    }],
  ]) {
    const { page, pick, shows, all } = await open({ unzippable: true });
    await page.evaluate(fault);
    await pick(picture("a.png"), picture("b.png"));
    await shows(`Could not make one .zip file: ${why}. Download the photos one by one. 2 photos ready.`, { problem: true });
    assert.ok(!(await all.isVisible()));
    assert.equal(await page.getByRole("link", { name: /^Download/ }).count(), 2);
    await page.close();
  }

  // The engine can't start: said once, and still true after picking and clearing.
  {
    const { page, pick, shows, said } = await open({ broken: true });
    await shows(DOWN, { problem: true });
    assert.ok(!(await clear(page).isVisible()));
    await pick(picture("a.png"));
    await page.getByText(`Not prepared: ${DOWN}`).waitFor();
    await clear(page).click();
    await shows(DOWN, { problem: true });
    assert.ok(!(await clear(page).isVisible()));
    assert.deepEqual(await said(), [DOWN]);
    await page.close();
  }

  assert.deepEqual(problems, []);
  console.log(`${browser.version()}: the page says how a batch is going and how it went`);
} finally {
  await browser.close();
  server.close();
}
