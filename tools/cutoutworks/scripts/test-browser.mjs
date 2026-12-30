// The page in dist/ in a real Chrome or Chromium. First with a stand-in for the engine, whose every wait the test holds
// and lets go: what the page says and does meanwhile, and when something goes wrong. Then with the real engine and
// network, on one thread and cross-origin isolated on many, then both again as a browser without relaxed SIMD, which must
// get the plain engines: a photo is cut out and saved, and what can't be is refused.
// Nothing is downloaded: the network is the one `cutoutworks weights` has put in the store. SHOTS names a folder for
// pictures of each state.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createReadStream, mkdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { crc32 } from "node:zlib";
import { launch, serve, within } from "./browser.mjs";
import { ball, png } from "./pictures.mjs";
import { NETWORK, STAND_IN } from "./stand-in.mjs";

const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const network = execFileSync(join(target, "release/cutoutworks"), ["weights"], { encoding: "utf8" }).trim();

let relaxed = true; // Whether the browser says it has relaxed SIMD.
let standIn = true;
let missing = false; // Whether the engine is gone from the server.
let held = []; // Requests of the stand-in the test hasn't taken yet, and who waits for one.
let waiting = [];
const asked = new Set();
const site = await serve(resolve(import.meta.dirname, "../dist"), (request, response, { pathname, searchParams }) => {
  asked.add(pathname);
  if (pathname === "/blank") return response.writeHead(200, { "Content-Type": "text/html" }).end("");
  if (pathname === "/kept") {
    response.writeHead(200, { "Content-Length": statSync(network).size });
    return createReadStream(network).pipe(response);
  }
  if (standIn && pathname === "/pkg-relaxed/cutoutworks_wasm.js") {
    if (missing) return response.writeHead(404).end();
    return response.writeHead(200, { "Content-Type": "text/javascript" }).end(STAND_IN);
  }
  // Chrome can't turn relaxed SIMD off, so its worker is told that the question whether it has it was answered no.
  if (!relaxed && pathname === "/worker.js") {
    response.writeHead(200, { "Content-Type": "text/javascript" }).write("WebAssembly.validate = () => false;\n");
    return createReadStream(resolve(import.meta.dirname, "../dist/worker.js")).pipe(response);
  }
  if (!pathname.startsWith("/stand-in/")) return false;
  const closed = new Promise((done) => response.on("close", done));
  const one = { what: basename(pathname), ...Object.fromEntries(searchParams), response, closed };
  if (waiting.length) waiting.shift()(one);
  else held.push(one);
  return true;
});
const { folder, send, open, close } = await launch();

const STATUS = "document.getElementById('status').textContent";
const before = `addEventListener('DOMContentLoaded', () => {
  window.said = [];
  new MutationObserver(() => said.push(${STATUS})).observe(document.getElementById('status'), { childList: true });
});`;

/** The page, with the checks both halves use. */
async function visit({ context } = {}) {
  const tab = await open(`${site.origin}/`, { context, before });
  const { page, run, until } = tab;
  const visible = (id) => run(`document.getElementById('${id}').checkVisibility()`);
  return {
    ...tab,
    visible,
    click: (id) => run(`{ const it = document.getElementById('${id}'); it.focus(); it.click(); }`),
    focus: () => run("document.activeElement.id"),
    /** Chooses these details, one right after the other. */
    look: (...sizes) => run(`for (const size of ${JSON.stringify(sizes)}) {
      const detail = document.getElementById('detail');
      detail.value = size;
      detail.dispatchEvent(new Event('change'));
    }`),
    /** Drops or pastes files of these names, holding a few bytes. */
    give: (how, ...names) => run(`{
      const data = new DataTransfer();
      for (const [name, type] of ${JSON.stringify(names)}) data.items.add(new File(['bytes'], name, { type }));
      dispatchEvent('${how}' === 'drop'
        ? new DragEvent('drop', { dataTransfer: data, cancelable: true })
        : new ClipboardEvent('paste', { clipboardData: data, cancelable: true }));
    }`),
    /** Waits until the status line reads exactly this; then what else is there must fit. */
    shows: async (status, { problem = false, done = false, again = false, ask = false, bar = false } = {}) => {
      await until(`${STATUS} === ${JSON.stringify(status)}`);
      assert.equal(await run("document.getElementById('status').classList.contains('problem')"), problem, status);
      const there = { result: done, bar: done, again, first: ask, progress: bar };
      for (const [id, wanted] of Object.entries(there)) assert.equal(await visible(id), wanted, `${id}: ${status}`);
    },
    said: () => run("said.splice(0)"),
    shot: async (what) => {
      if (!process.env.SHOTS) return;
      mkdirSync(process.env.SHOTS, { recursive: true });
      for (const [kind, width, scheme] of [["desktop", 1000, "light"], ["phone", 375, "light"], ["dark", 1000, "dark"]]) {
        await page("Emulation.setDeviceMetricsOverride", { width, height: 700, deviceScaleFactor: 1, mobile: width < 500 });
        await page("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: scheme }, { name: "prefers-reduced-motion", value: "reduce" }] });
        const { data } = await page("Page.captureScreenshot", { captureBeyondViewport: true });
        writeFileSync(join(process.env.SHOTS, `${what}-${kind}.png`), Buffer.from(data, "base64"));
      }
      await page("Emulation.clearDeviceMetricsOverride");
    },
  };
}

/** The stand-in's next request, which must be for this. */
async function next(what, wanted = {}) {
  const one = await within(held.length ? held.shift() : new Promise((done) => waiting.push(done)), `the page to ask for ${what}`);
  const { what: got, response, closed, ...rest } = one;
  assert.deepEqual({ got, ...rest }, { got: what, ...wanted });
  let sent = 0;
  return {
    closed,
    answer: (body = {}) => response.end(JSON.stringify(body)),
    refuse: (status) => response.writeHead(status).end(),
    begin: () => response.writeHead(200, { "Content-Length": NETWORK }),
    piece: (bytes) => {
      response.write(Buffer.alloc(bytes));
      if ((sent += bytes) === NETWORK) response.end();
    },
    cutOff: () => response.destroy(),
  };
}

const keep = (name, bytes) => {
  const path = join(folder, name);
  writeFileSync(path, bytes);
  return path;
};
const [a, b, c] = [["a.jpg", 90], ["b.photo.png", 120], ["c", 150]].map(([name, width]) => {
  const bytes = ball(width, 60);
  return { path: keep(name, bytes), cut: (size = "") => ({ bytes: String(bytes.length), size }) };
});
const cutout = { png: ball(90, 60).toString("base64") };

const ASK = (name) => `The network has to be fetched before ${name} can be cut out: see below.`;
const FETCHING = "Fetching the network, once.";
const PREPARING = "The network has arrived. Getting it ready…";
const LOST = "The network could not be fetched: the connection failed or was cut off. Check it and try again. It starts from the beginning: what had arrived is not kept.";
const UNKEPT = " This browser could not keep the network: the next visit has to fetch it again.";
const Done = (name) => `Done: the subject of ${name} is cut out.`;
const problem = true;
const done = true;
const bar = true;
const again = true;

/** From the question to a network fetched and ready. */
async function fetchAll(tab) {
  await tab.until("document.getElementById('first').checkVisibility()");
  await tab.click("fetch");
  const download = await next("network");
  download.begin();
  download.piece(NETWORK);
  (await next("load")).answer();
}

async function theDownload() {
  const tab = await visit();
  const { until, click, focus, shows, said, choose, run, close: leave } = tab;
  await until("document.getElementById('first').checkVisibility()");
  await shows("", { ask: true });
  assert.equal(await run("document.querySelectorAll('[aria-live], [role=status], [role=alert]').length"), 1);
  await choose(a.path);
  await shows(ASK("a.jpg"), { ask: true });
  await tab.shot("asking");
  await click("fetch");
  assert.equal(await focus(), "picker", "the button goes, the focus does not");
  await shows(`${FETCHING} Then it cuts out a.jpg.`, { bar });
  await said();

  // Its progress is a labelled bar's, and not spoken.
  const download = await next("network");
  download.begin();
  for (let part = 1; part < 10; part++) {
    download.piece(NETWORK / 10);
    await until(`document.getElementById('progress-bar').value === ${part * 10}`);
  }
  assert.equal(await run("document.getElementById('progress-bar').labels[0].textContent"), "90% of 625 MB");
  assert.deepEqual(await said(), []);
  await tab.shot("fetching");
  // A second photo chosen meanwhile: that one is next, and the first is never cut.
  await choose(b.path);
  await shows(`${FETCHING} Then it cuts out b.photo.png.`, { bar });
  // All of it is there, but not ready yet.
  download.piece(NETWORK / 10);
  const loading = await next("load");
  await shows(`${PREPARING} Then it cuts out b.photo.png.`);
  await tab.shot("preparing");
  loading.answer();
  const cut = await next("cut", b.cut());
  await shows("Cutting out b.photo.png…");
  cut.answer(cutout);
  await shows(Done("b.photo.png"), { done });
  assert.equal((await said()).length, 4, "each state is said once");
  assert.deepEqual(await run("[document.getElementById('save').download, document.getElementById('save-mask').download]"), ["b.photo-cutout.png", "b.photo-mask.png"]);
  await tab.shot("done");
  await leave();
}

async function changesOfMind() {
  const tab = await visit();
  const { shows, choose, look, give, focus, run, context, close: leave } = tab;
  await fetchAll(tab);
  await shows("Ready.");

  // Another photo while one is being cut: that one is over soon, and it says so. What was replaced since is not cut.
  await choose(a.path);
  const first = await next("cut", a.cut());
  await shows("Cutting out a.jpg…");
  await choose(b.path);
  await shows("Finishing the photo before, then cutting out b.photo.png…");
  await look("full");
  first.answer(cutout);
  // High detail takes long: another choice stops it.
  const slow = await next("cut", b.cut("full"));
  await shows("Cutting out b.photo.png in high detail, which can take minutes…");
  await choose(a.path);
  await within(slow.closed, "the cut to be stopped");
  await shows("Loading the network…");
  // And another before the engine is back: only the last is cut.
  await choose(c.path);
  (await next("load")).answer();
  const last = await next("cut", c.cut("full"));
  await shows("Cutting out c in high detail, which can take minutes…");
  await tab.shot("high-detail");
  last.answer(cutout);
  await shows(Done("c"), { done });
  assert.equal(await run("document.getElementById('save').download"), "c-cutout.png");
  assert.deepEqual(held, []);

  // With nothing under way, the engine stays.
  await look("");
  (await next("cut", c.cut())).answer(cutout);
  await shows(Done("c"), { done });

  // Several files at once: it says which one it took, and that it left the others, however they came.
  const rest = "left out: CutoutWorks cuts out one photo at a time.";
  const some = { bytes: "5", size: "" };
  await give("drop", ["notes.txt", "text/plain"], ["one.png", "image/png"], ["two.png", "image/png"]);
  (await next("cut", some)).answer(cutout);
  await shows(`${Done("one.png")} 2 other files were ${rest}`, { done });
  // Pasting from the links, which go: the focus moves to the picker.
  await run("document.getElementById('save').focus()");
  await give("paste", ["one.png", "image/png"], ["two.png", "image/png"]);
  assert.equal(await focus(), "picker");
  (await next("cut", some)).answer(cutout);
  await shows(`${Done("one.png")} 1 other file was ${rest}`, { done });
  await give("paste", ["one.png", "image/png"]);
  (await next("cut", some)).answer(cutout);
  await shows(Done("one.png"), { done });

  // The engine stops: Try again cuts the same photo, and so would another.
  await choose(a.path);
  (await next("cut", a.cut())).answer({ kind: "trap" });
  const STOPPED = "CutoutWorks stopped while cutting out a.jpg. This device may be short of memory: close other tabs and try again, or choose a smaller photo.";
  await shows(STOPPED, { problem, again });
  await tab.click("retry");
  assert.equal(await focus(), "picker");
  (await next("load")).answer();
  (await next("cut", a.cut())).answer({ kind: "trap" });
  await shows(STOPPED, { problem, again });
  await choose(b.path);
  (await next("load")).answer();
  (await next("cut", b.cut())).answer(cutout);
  await shows(Done("b.photo.png"), { done });
  await leave();

  // Another visit: nothing is fetched again. That the network can't be started is said, and can be tried again.
  const later = await visit({ context });
  (await next("load")).answer({ kind: "network" });
  await later.shows("The network could not be started. This device may be short of memory: close other tabs and try again.", { problem, again });
  await later.click("retry");
  (await next("load")).answer();
  await later.shows("Ready.");
  await later.close();
}

async function downloadsThatFail() {
  const tab = await visit();
  const { until, click, shows, choose, close: leave } = tab;
  await until("document.getElementById('first').checkVisibility()");
  await click("fetch");
  let download = await next("network");
  download.begin();
  download.piece(NETWORK / 2);
  await until("document.getElementById('progress-bar').value === 50");
  download.cutOff();
  await shows(LOST, { problem, again });
  await tab.shot("connection-lost");
  // Again, from the beginning and without asking twice.
  await click("retry");
  download = await next("network");
  await shows(FETCHING, { bar });
  assert.equal(await tab.run("document.getElementById('progress-bar').value"), 0);
  download.refuse(503);
  await shows("The network could not be fetched: its authors' server answered with an error (HTTP 503). Try again in a while.", { problem, again });
  await click("retry");
  download = await next("network");
  download.begin();
  download.piece(NETWORK - 1);
  download.piece(1);
  (await next("load")).answer({ kind: "weights" });
  await shows("The network could not be used: the file is incomplete, or not the one its authors published. Try again. It starts from the beginning.", { problem, again });
  await choose(a.path);
  (await next("load")).answer();
  (await next("cut", a.cut())).answer(cutout);
  await shows(Done("a.jpg"), { done });
  await leave();
}

async function noRoom() {
  const tab = await visit();
  const { shows, choose, look, page, close: leave } = tab;
  await page("Storage.overrideQuotaForOrigin", { origin: site.origin, quotaSize: 1 });
  await fetchAll(tab);
  await shows(`Ready.${UNKEPT}`);
  // Stopping would mean fetching it again: the photo under way is finished first, and what was replaced since is not cut.
  await look("full");
  await choose(a.path);
  const first = await next("cut", a.cut("full"));
  await look("");
  await choose(b.path);
  await shows(`Finishing the photo before, then cutting out b.photo.png…${UNKEPT}`);
  first.answer(cutout);
  const second = await next("cut", b.cut());
  await shows(`Cutting out b.photo.png…${UNKEPT}`);
  second.answer(cutout);
  await shows(`${Done("b.photo.png")}${UNKEPT}`, { done });
  await leave();
}

async function noEngine() {
  missing = true;
  const { shows, click, until, close: leave } = await visit();
  await shows("CutoutWorks could not load. Check your connection and try again.", { problem, again });
  missing = false;
  await click("retry");
  await until("document.getElementById('first').checkVisibility()");
  await shows("", { ask: true });
  await leave();
}

const NOT_IMAGE = "it is not a JPEG, PNG or WebP picture. Save it as one of those, or take a screenshot of it, and choose that.";

/** The real engine. `context` is a browser that has kept the network. */
async function forReal(context) {
  asked.clear();
  const tab = await visit({ context });
  const { shows, said, choose, run, look } = tab;
  const { isolated } = site;
  assert.equal(await run("crossOriginIsolated"), isolated);
  await shows("Ready.");
  const photo = keep("photo.png", ball(900, 600));
  await choose(photo);
  await shows(Done("photo.png"), { done });
  const summary = await run("document.getElementById('summary').textContent");
  assert.match(summary, isolated ? /GPU$|CPU, \d+ threads/ : /GPU$|CPU, 1 thread$/);
  // What the two links would save, as the browser itself reads it.
  const saved = await run(`(async () => {
    const read = async (id) => {
      const bitmap = await createImageBitmap(await (await fetch(document.getElementById(id).href)).blob());
      const canvas = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d');
      canvas.drawImage(bitmap, 0, 0);
      const at = (x, y) => [...canvas.getImageData(x, y, 1, 1).data];
      return { size: [bitmap.width, bitmap.height], ball: at(378, 270), wall: at(880, 20) };
    };
    return { cutout: await read('save'), mask: await read('save-mask') };
  })()`);
  assert.deepEqual([saved.cutout.size, saved.mask.size], [[900, 600], [900, 600]]);
  assert.equal(saved.cutout.ball[3], 255);
  assert.ok(saved.cutout.ball[0] > saved.cutout.ball[2] + 50, `an orange ball: ${saved.cutout.ball}`);
  assert.deepEqual(saved.cutout.wall, [0, 0, 0, 0]);
  assert.deepEqual([saved.mask.ball[0], saved.mask.wall[0]], [255, 0]);
  await tab.shot(isolated ? "real-isolated" : "real");

  // Nothing in it, though the file is fine: no empty cutout.
  await choose(keep("wall.png", png(300, 200, () => [200, 200, 200])));
  await shows("No clear subject found in wall.png: nothing stands out from the background. Crop the photo closer to what you want, or choose another.", { problem });
  await tab.shot("no-subject");
  if (isolated) {
    // Another choice of detail cuts the same photo again, and stops the cut under way.
    await choose(photo);
    await shows(Done("photo.png"), { done });
    await said();
    await look("full", "");
    await shows(Done("photo.png"), { done });
    assert.deepEqual(await said(), ["Loading the network…", "Cutting out photo.png…", Done("photo.png")]);
  } else {
    // Files the engine refuses, by its own names for why.
    const huge = Buffer.from(ball(90, 60));
    huge.writeUInt32BE(8_000, 16);
    huge.writeUInt32BE(7_000, 20);
    huge.writeUInt32BE(crc32(huge.subarray(12, 29)), 29);
    const moving = ball(90, 60);
    const DAMAGED = "the picture is damaged, incomplete or of a rare kind. Open it in another app, save it as a new JPEG or PNG, and choose that.";
    for (const [name, bytes, why] of [
      ["notes.txt", "not a picture", NOT_IMAGE],
      ["short.png", ball(90, 60).subarray(0, 200), DAMAGED],
      ["huge.png", huge, "the picture has too many pixels. The most is 50 million. Crop it or save a smaller copy, and choose that."],
      ["moving.png", Buffer.concat([moving.subarray(0, 33), Buffer.from("\0\0\0\0acTL\0\0\0\0", "latin1"), moving.subarray(33)]), "it is an animated picture. Save one frame of it, or take a screenshot, and choose that."],
      ["print.jpg", Buffer.from("ffd8ffc00014080001000104011100021100031100041100", "hex"), "its colours are for printing (CMYK). Open it in another app, save it with RGB colours, and choose that."],
      ["empty.png", "", "the file is empty. Choose another copy of it."],
    ]) {
      await choose(keep(name, bytes));
      await shows(`Could not cut out ${name}: ${why}`, { problem });
    }
    // Gone from the disk since it was chosen.
    const gone = keep("gone.png", ball(90, 60));
    await choose(gone);
    await shows(Done("gone.png"), { done });
    rmSync(gone);
    await look("full");
    await shows("Could not cut out gone.png: the file could not be opened. It may be a folder, or have been moved or changed. Choose it again.", { problem });
    await tab.shot("unreadable");
  }
  // One engine was asked for, the one for this browser and this page.
  const engine = `${isolated ? "pkg-threaded" : "pkg"}${relaxed ? "-relaxed" : ""}`;
  assert.deepEqual(
    [...asked].filter((path) => /^\/pkg[^/]*\/cutoutworks_wasm(\.js|_bg\.wasm)$/.test(path)).sort(),
    [`/${engine}/cutoutworks_wasm.js`, `/${engine}/cutoutworks_wasm_bg.wasm`],
  );
  await tab.close();
  return `${isolated ? "isolated" : "one thread"}, ${engine}: ${summary}`;
}

try {
  const { product } = await send("Browser.getVersion");
  for (const part of [theDownload, changesOfMind, downloadsThatFail, noRoom, noEngine]) {
    await part();
    assert.deepEqual([held, waiting], [[], []], `${part.name}: nothing else was asked for`);
  }
  standIn = false;
  // The browser as the page leaves it once it has fetched the network.
  const { run, context, close: leave } = await open(`${site.origin}/blank`);
  await run(`(async () => {
    const engine = await import('/pkg/cutoutworks_wasm.js');
    await engine.default();
    const { file, sha256 } = engine.weights().packed;
    await (await caches.open('cutoutworks')).put('/' + file + '?sha256=' + sha256, await fetch('/kept'));
  })()`);
  await leave();
  const summaries = [];
  for ([relaxed, site.isolated] of [[true, false], [true, true], [false, false], [false, true]]) {
    summaries.push(await forReal(context));
  }
  console.log(`${product}: ${summaries.join("; ")}`);
} finally {
  await close();
  site.close();
}
