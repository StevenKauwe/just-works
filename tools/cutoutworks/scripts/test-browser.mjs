// The page in dist/ in a real Chrome or Chromium: fetch the network from its authors (625 MB), choose a photo, see it
// cut out, save it; first on one thread, then cross-origin isolated on many, where the network must have been kept;
// then both again as a browser without relaxed SIMD, which must get the plain engines. Uses the browser's own
// debugging protocol, so there is nothing to install. CHROME says where the browser is if it isn't in a usual place.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createReadStream, existsSync, mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, resolve, sep } from "node:path";
import { ball, png } from "./pictures.mjs";

const usual = [
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
];
const chrome = process.env.CHROME || usual.find(existsSync);
assert.ok(chrome, "no Chrome or Chromium found: say where it is in CHROME");

const dist = resolve(import.meta.dirname, "../dist");
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
let isolated = false;
let relaxed = true;
const asked = new Set();
const server = createServer((request, response) => {
  const path = resolve(dist, `.${decodeURIComponent(new URL(request.url, "http://localhost").pathname)}`);
  const file = path === dist ? join(dist, "index.html") : path;
  if (!file.startsWith(dist + sep) || !existsSync(file) || !statSync(file).isFile()) {
    response.writeHead(404).end();
    return;
  }
  asked.add(file.slice(dist.length + 1).replaceAll(sep, "/"));
  const headers = { "Content-Type": types[extname(file)] ?? "application/octet-stream" };
  if (isolated) {
    headers["Cross-Origin-Opener-Policy"] = "same-origin";
    headers["Cross-Origin-Embedder-Policy"] = "require-corp";
  }
  response.writeHead(200, headers);
  // Chrome can't turn relaxed SIMD off, so its worker is told that the question whether it has it was answered no.
  if (!relaxed && file === join(dist, "worker.js")) response.write("WebAssembly.validate = () => false;\n");
  createReadStream(file).pipe(response);
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const origin = `http://127.0.0.1:${server.address().port}/`;

const folder = mkdtempSync(join(tmpdir(), "cutoutworks-browser-"));
const [photo, wall] = [join(folder, "photo.png"), join(folder, "wall.png")];
writeFileSync(photo, ball(900, 600));
writeFileSync(wall, png(300, 200, () => [200, 200, 200]));
const browser = spawn(chrome, [
  "--headless=new", "--no-first-run", "--remote-debugging-port=0", `--user-data-dir=${join(folder, "profile")}`, "about:blank",
], { stdio: ["ignore", "ignore", "pipe"] });
const closed = new Promise((done) => browser.once("exit", done));

/** Send commands to the browser and wait for their answers. */
async function connect() {
  const address = await new Promise((done, fail) => {
    let said = "";
    browser.stderr.on("data", (data) => {
      said += data;
      const found = said.match(/listening on (ws:\S+)/);
      if (found) done(found[1]);
    });
    browser.once("error", fail);
    browser.once("exit", () => fail(new Error(`the browser stopped: ${said}`)));
  });
  const socket = new WebSocket(address);
  await new Promise((done, fail) => Object.assign(socket, { onopen: done, onerror: fail }));
  const waiting = new Map();
  const problems = [];
  socket.onmessage = ({ data }) => {
    const { id, result, error, method, params } = JSON.parse(data);
    if (id) {
      const [done, fail] = waiting.get(id);
      waiting.delete(id);
      error ? fail(new Error(error.message)) : done(result);
    } else if (method === "Runtime.exceptionThrown") problems.push(params.exceptionDetails);
  };
  let last = 0;
  const send = (method, params = {}, sessionId) => new Promise((done, fail) => {
    waiting.set(++last, [done, fail]);
    socket.send(JSON.stringify({ id: last, method, params, sessionId }));
  });
  return { send, problems };
}

try {
  const { send, problems } = await connect();
  const { product } = await send("Browser.getVersion");
  for ([relaxed, isolated] of [[true, false], [true, true], [false, false], [false, true]]) {
    asked.clear();
    const { targetId } = await send("Target.createTarget", { url: "about:blank" });
    const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
    const page = (method, params) => send(method, params, sessionId);
    const run = async (expression) => {
      const { result, exceptionDetails } = await page("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      assert.ok(!exceptionDetails, JSON.stringify(exceptionDetails));
      return result.value;
    };
    const until = async (words) => {
      for (const started = Date.now(); Date.now() - started < 600_000; await new Promise((done) => setTimeout(done, 100))) {
        const said = await run("document.getElementById('status')?.textContent ?? ''");
        if (words.test(said)) return said;
        assert.doesNotMatch(said, /stopped|Could not open/);
      }
      throw new Error(`waited too long for ${words}: ${await run("document.body.innerText")}`);
    };
    const choose = async (file) => {
      const { root } = await page("DOM.getDocument");
      const { nodeId } = await page("DOM.querySelector", { nodeId: root.nodeId, selector: "#picker" });
      await page("DOM.setFileInputFiles", { nodeId, files: [file] });
    };
    await page("Runtime.enable");
    await page("Page.enable");
    await page("Network.enable");
    await page("Network.setCacheDisabled", { cacheDisabled: true });
    await page("Page.navigate", { url: origin });
    for (let i = 0; i < 100 && !(await run("document.readyState === 'complete' && !!document.getElementById('picker')")); i++) {
      await new Promise((done) => setTimeout(done, 100));
    }
    assert.equal(await run("crossOriginIsolated"), isolated);

    // The first visit is the one that fetches the network.
    if (relaxed && !isolated) {
      await until(/^$/);
      for (let i = 0; i < 100 && (await run("document.getElementById('first').hidden")); i++) {
        await new Promise((done) => setTimeout(done, 100));
      }
      await choose(photo);
      await until(/has to be fetched first/);
      await run("document.getElementById('fetch').click()");
    } else {
      await until(/^Ready/);
      await choose(photo);
    }
    await until(/^Done/);
    assert.equal(await run("document.getElementById('first').hidden"), true);
    const summary = await run("document.getElementById('summary').textContent");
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
    assert.match(summary, isolated ? /GPU$|CPU, \d+ threads/ : /GPU$|CPU, 1 thread$/);
    if (process.env.SHOT) {
      const { data } = await page("Page.captureScreenshot", { captureBeyondViewport: true });
      writeFileSync(process.env.SHOT, Buffer.from(data, "base64"));
    }

    if (isolated) {
      // Another choice of detail cuts the same photo again.
      const look = (size) => run(`{
        const detail = document.getElementById('detail');
        detail.value = '${size}';
        detail.dispatchEvent(new Event('change'));
      }`);
      await look("full");
      await until(/^Done/);
      assert.equal(await run("document.getElementById('bar').hidden"), false);
      await look("");
      await until(/^Done/);
    }
    await choose(wall);
    assert.match(await until(/^Could not cut/), /no clear subject/);
    await choose(photo);
    await until(/^Done/);
    // One engine was asked for, the one for this browser and this page.
    const engine = `${isolated ? "pkg-threaded" : "pkg"}${relaxed ? "-relaxed" : ""}`;
    assert.deepEqual(
      [...asked].filter((path) => /^pkg[^/]*\/cutoutworks_wasm(\.js|_bg\.wasm)$/.test(path)).sort(),
      [`${engine}/cutoutworks_wasm.js`, `${engine}/cutoutworks_wasm_bg.wasm`],
    );
    assert.deepEqual(problems, []);
    console.log(`${product}${isolated ? ", isolated" : ""}, ${engine}: ${summary}`);
    await send("Target.closeTarget", { targetId });
  }
  // Asked to close, it first finishes writing its profile, which is deleted below; killed, it can still be writing.
  await send("Browser.close");
} finally {
  browser.kill();
  await closed;
  server.close();
  rmSync(folder, { recursive: true, force: true, maxRetries: 5 });
}
