// The demo page in a real browser: what it says while photos are prepared and how it went. The engine is the real one;
// the test only holds back the page's requests to it, so every "meanwhile" is a state the test chose, not a race.
// Needs Playwright: PLAYWRIGHT_MODULE points at one that isn't installed here, CHROME_EXECUTABLE at a browser.
import assert from "node:assert/strict";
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
async function open({ broken = false } = {}) {
  const page = await browser.newPage({ viewport: { width: 1000, height: 900 } });
  page.setDefaultTimeout(30_000);
  if (broken) await page.route("**/*.wasm", (route) => route.abort());
  else {
    page.on("pageerror", (error) => problems.push(error.message));
    page.on("console", (message) => message.type() === "error" && problems.push(message.text()));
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
  return {
    page,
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
    assert.equal(await page.getByRole("link", { name: /^Download/ }).count(), 3);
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
    await shows("2 files were not prepared. 1 photo is ready, but not as close to the original as you asked. 1 more photo ready.", { problem });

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
