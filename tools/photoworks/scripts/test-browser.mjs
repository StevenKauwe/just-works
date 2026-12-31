// The demo page in a real browser: what it says while photos are cleaned, how it went, and what it saves. The engine is
// the real one; the test only holds back the page's reading of the photos, so every "meanwhile" is a state the test
// chose, not a race. Needs python3 and unzip, which read back what the page zips, and Playwright: PLAYWRIGHT_MODULE
// points at one that isn't installed here, CHROME_EXECUTABLE at a browser.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { extname, join, resolve, sep } from "node:path";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");
const dist = resolve(import.meta.dirname, "../dist");
const data = resolve(import.meta.dirname, "../crates/photoworks/tests/data");
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const DOWN = "The photo cleaner could not start in this browser. Reload the page to try again.";

// Pictures with PLANTED in every place a file hides details.
const fixture = (kind) => readFileSync(join(data, `planted.${kind}`));
const picture = (name, kind = "jpg") => ({ name, mimeType: `image/${kind === "jpg" ? "jpeg" : kind}`, buffer: fixture(kind) });
const words = (name) => ({ name, mimeType: "text/plain", buffer: Buffer.from("not a picture") });
for (const kind of ["jpg", "png", "webp"]) assert.ok(fixture(kind).includes("PLANTED"), kind);

// What a .zip holds by Python's reader, not ours. It checks every CRC as it reads.
function unzip(file) {
  const script = `import json, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z:
    print(json.dumps([z.comment.hex(), [[i.filename, i.compress_type, i.date_time, i.create_system, i.external_attr >> 16,
                       (i.extra + i.comment).hex(), z.read(i).hex()] for i in z.infolist()]]))`;
  const [comment, entries] = JSON.parse(execFileSync("python3", ["-I", "-c", script, file], { maxBuffer: 1 << 28 }));
  assert.equal(comment, "");
  return entries.map(([name, method, date, system, mode, more, hex]) => ({ name, method, date, system, mode, more, hex }));
}

// The files the system's unzip makes of it, names as NFC: a Mac's disk may spell an accent its own way.
function unpack(file) {
  const folder = mkdtempSync(join(tmpdir(), "photoworks-zip-"));
  try {
    execFileSync("unzip", ["-q", file, "-d", folder], { stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, LC_ALL: "en_US.UTF-8" } });
    return Object.fromEntries(readdirSync(folder).map((name) => [name.normalize("NFC"), readFileSync(join(folder, name), "hex")]));
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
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

const problems = [];
async function open({ broken = false, unzippable = false, time = "2026-03-04T05:06:08Z", timezoneId = "Asia/Kathmandu" } = {}) {
  const page = await browser.newPage({ viewport: { width: 1000, height: 900 }, timezoneId });
  await page.clock.setFixedTime(time);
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
    // What the live region said, and the photos the page wants to read that wait for `letOne` or `letAll`.
    window.said = [];
    window.held = [];
    window.holding = false;
    const read = File.prototype.arrayBuffer;
    File.prototype.arrayBuffer = async function () {
      if (window.holding) await new Promise((go) => window.held.push(go));
      return read.call(this);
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
    clear: page.getByRole("button", { name: "Clear" }),
    // Saves everything at once and checks it against what each row's link saves: the same names and the same bytes.
    // Those are read, not clicked: Chromium drops downloads that a page starts in a burst. Returns the names and the
    // .zip's own bytes.
    async saveAll() {
      const rows = await page.getByRole("link", { name: /^Download clean / }).evaluateAll(async (links) => {
        const saved = {};
        for (const { href, download } of links) saved[download] = (await (await fetch(href)).bytes()).toHex();
        return saved;
      });
      const [download] = await Promise.all([page.waitForEvent("download"), all.press("Enter")]);
      assert.equal(download.suggestedFilename(), "photos-clean.zip");
      const path = await download.path();
      const entries = unzip(path);
      assert.deepEqual(Object.fromEntries(entries.map(({ name, hex }) => [name, hex])), rows);
      assert.equal(entries.length, Object.keys(rows).length);
      assert.deepEqual(unpack(path), Object.fromEntries(entries.map(({ name, hex }) => [name.normalize("NFC"), hex])));

      const bytes = readFileSync(path);
      assert.ok(!bytes.includes("PLANTED"), "a hidden detail is in the .zip");
      let known = 22;
      for (const { name, method, date, system, mode, more, hex } of entries) {
        assert.equal(method, 0, "stored");
        assert.deepEqual(date, [1980, 1, 1, 0, 0, 0], "a date that says nothing");
        assert.deepEqual([system, mode, more], [3, 0o100644, ""], "the same for everyone, and nothing extra");
        known += 30 + 46 + 2 * Buffer.byteLength(name) + hex.length / 2;
      }
      assert.equal(bytes.length, known, "headers, names and photos, and not a byte more");
      return { names: entries.map(({ name }) => name), bytes };
    },
    pick: (...files) => page.setInputFiles("#picker", files),
    hold: () => page.evaluate(() => { window.holding = true; }),
    held: () => page.waitForFunction(() => window.held.length === 1),
    letOne: () => page.evaluate(() => window.held.shift()()),
    letAll: () => page.evaluate(() => { window.holding = false; window.held.shift()(); }),
    said: () => page.evaluate(() => window.said.splice(0)),
    focused: () => page.evaluate(() => document.activeElement.id),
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
  // First load: nothing to say, nothing to clear or save. The current file's name stays outside the live region.
  {
    const { page, pick, shows, said, all, clear, focused } = await open();
    await shows("");
    assert.ok(!(await clear.isVisible()));
    assert.ok(!(await all.isVisible()));
    assert.equal(await page.locator("[aria-live], [role=status], [role=alert]").count(), 1);
    assert.equal(await page.locator("[role=status] #progress").count(), 0);

    // One photo needs no .zip. Its row says what was hidden in it.
    await pick(picture("one.jpg"));
    await shows("Done: 1 photo cleaned.");
    assert.deepEqual(await said(), ["Cleaning…", "Done: 1 photo cleaned."]);
    assert.ok(!(await all.isVisible()));
    await page.getByText("Location removed").waitFor();
    assert.match(await page.getByRole("list", { name: "Removed" }).textContent(), /camera details \(Exif\)/);

    // Clear from the keyboard: focus goes to the picker, not to nowhere.
    await clear.press("Enter");
    await shows("");
    assert.ok(!(await clear.isVisible()));
    assert.equal(await page.locator(".row").count(), 0);
    assert.equal(await focused(), "picker");
    await page.close();
  }

  // Several, with more added meanwhile: the .zip is offered only once every one is done.
  {
    const { page, pick, hold, held, letOne, letAll, shows, said, all, clear, saveAll, focused } = await open();
    await hold();
    await pick(picture("a.jpg"));
    await held();
    await shows("Cleaning…", { doing: "a.jpg" });
    await pick(picture("b.png", "png"), picture("c.webp", "webp"));
    await shows("Cleaning…", { doing: "1 of 3: a.jpg" });
    await letOne();
    await held();
    await shows("Cleaning…", { doing: "2 of 3: b.png" });
    await letOne();
    await held();
    await shows("Cleaning…", { doing: "3 of 3: c.webp" });
    assert.equal(await page.getByRole("link", { name: /^Download clean / }).count(), 2);
    assert.ok(!(await all.isVisible()), "not while a photo is waiting");
    await letAll();
    await shows("Done: 3 photos cleaned.");
    assert.deepEqual(await said(), ["Cleaning…", "Done: 3 photos cleaned."]);
    assert.deepEqual((await saveAll()).names, ["a.jpg", "b.png", "c.webp"]);

    // Another photo takes the link away until it is done too, and the keyboard's place moves to the picker.
    await all.focus();
    await hold();
    await pick(picture("d.jpg"));
    await held();
    await shows("Cleaning…", { doing: "4 of 4: d.jpg" });
    assert.ok(!(await all.isVisible()));
    assert.equal(await focused(), "picker");
    await letAll();
    await shows("Done: 4 photos cleaned.");
    assert.equal((await saveAll()).names.length, 4);

    // From the link, Tab goes on to Clear, which takes everything away.
    await all.focus();
    await page.keyboard.press("Tab");
    assert.equal(await focused(), "clear");
    await page.keyboard.press("Enter");
    await shows("");
    assert.ok(!(await all.isVisible()));
    await pick(picture("e.jpg"));
    await shows("Done: 1 photo cleaned.");
    assert.ok(!(await all.isVisible()), "nothing cleared is offered again");
    await pick(picture("f.jpg"));
    await shows("Done: 2 photos cleaned.");
    assert.deepEqual((await saveAll()).names, ["e.jpg", "f.jpg"]);
    await page.close();
  }

  // Clear meanwhile: the photo that was being read never comes back, and a new one is not kept waiting in silence.
  {
    const { page, pick, hold, held, letAll, shows, said, clear } = await open();
    await hold();
    await pick(picture("old.jpg"), picture("older.jpg"));
    await held();
    await clear.click();
    await shows("");
    await pick(picture("new.jpg"));
    await shows("Cleaning…", { doing: "new.jpg" });
    await letAll();
    await shows("Done: 1 photo cleaned.");
    assert.deepEqual(await said(), ["Cleaning…", "", "Cleaning…", "Done: 1 photo cleaned."]);
    assert.deepEqual(await page.locator(".name").allTextContents(), ["new.jpg"]);
    await page.close();
  }

  // What went wrong comes first, in the warning style, and what failed is not in the .zip.
  {
    const { page, pick, shows, all, saveAll } = await open();
    const problem = true;
    await pick(words("notes.txt"));
    await shows("1 file was not cleaned.", { problem });
    assert.match(await page.locator(".row .problem").textContent(), /^Not cleaned: ./);
    await pick(picture("a.jpg"));
    await shows("1 file was not cleaned. 1 photo cleaned.", { problem });
    assert.ok(!(await all.isVisible()));
    await pick(picture("b.png", "png"));
    await shows("1 file was not cleaned and is not in the .zip file. 2 photos cleaned.", { problem });
    assert.deepEqual((await saveAll()).names, ["a.jpg", "b.png"]);
    await pick(words("list.txt"));
    await shows("2 files were not cleaned and are not in the .zip file. 2 photos cleaned.", { problem });

    // A phone.
    await page.setViewportSize({ width: 375, height: 800 });
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "no sideways scroll");
    await page.close();
  }

  // Names any disk can hold side by side: not told apart by case or by how an accent is spelled, no path or hidden file.
  {
    const { page, pick, shows, saveAll } = await open();
    await pick(...["Tree.jpg", "tree.jpg", "TREE.JPG", "tree-2.jpg", "tree.png", "caf\u00e9.jpg", "cafe\u0301.jpg",
      "\u6728 \ud83c\udf33.jpg", ".dot.jpg", "a:b\\c?.jpg", "scan"].map((name) => picture(name)));
    await shows("Done: 11 photos cleaned.");
    assert.deepEqual((await saveAll()).names, ["Tree.jpg", "tree-2.jpg", "TREE-3.JPG", "tree-2-2.jpg", "tree.png",
      "caf\u00e9.jpg", "cafe\u0301-2.jpg", "\u6728 \ud83c\udf33.jpg", "_dot.jpg", "a_b_c_.jpg", "scan.jpg"]);
    await page.close();
  }

  // The same photos make the same .zip whenever and wherever it is made, so it can't tell either.
  {
    const made = [];
    for (const where of [{}, { time: "2031-11-12T23:59:58Z", timezoneId: "America/St_Johns" }]) {
      const { page, pick, shows, saveAll } = await open(where);
      await pick(picture("a.jpg"), picture("b.webp", "webp"));
      await shows("Done: 2 photos cleaned.");
      made.push((await saveAll()).bytes);
      await page.close();
    }
    assert.ok(made[0].equals(made[1]));
  }

  // No .zip can be made: the page says why, and the photos can still be saved one by one.
  {
    const { page, pick, shows, all } = await open({ unzippable: true });
    await page.evaluate(() => {
      window.Blob = class extends Blob {
        constructor(parts, options) {
          if (options.type === "application/zip") throw new Error("out of space");
          super(parts, options);
        }
      };
    });
    await pick(picture("a.jpg"), picture("b.jpg"), words("notes.txt"));
    await shows("Could not make one .zip file: out of space. Download the photos one by one. 1 file was not cleaned. 2 photos cleaned.", { problem: true });
    assert.ok(!(await all.isVisible()));
    assert.equal(await page.getByRole("link", { name: /^Download/ }).count(), 2);
    await page.close();
  }

  // The engine can't start: said once, and still true after picking.
  {
    const { page, pick, shows, said, clear } = await open({ broken: true });
    await shows(DOWN, { problem: true });
    await pick(picture("a.jpg"));
    await shows(DOWN, { problem: true });
    assert.equal(await page.locator(".row").count(), 0);
    assert.ok(!(await clear.isVisible()));
    assert.deepEqual(await said(), [DOWN]);
    await page.close();
  }

  assert.deepEqual(problems, []);
  console.log(`${browser.version()}: the page says how a batch is going and how it went, and its .zip adds nothing`);
} finally {
  await browser.close();
  server.close();
}
