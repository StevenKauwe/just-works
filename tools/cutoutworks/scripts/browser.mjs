// A real Chrome or Chromium, driven over its own debugging protocol, so there is nothing to install; and a server for
// it whose answers a test can hold back. CHROME says where the browser is if it isn't in a usual place.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createReadStream, existsSync, mkdtempSync, rmSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, resolve, sep } from "node:path";

const usual = [
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
];

/** `promise`, or an error saying `what` when it takes longer than anything here should. */
export function within(promise, what, seconds = 30) {
  let timer;
  const late = new Promise((_, fail) => {
    const tell = async () => fail(new Error(`waited too long for ${typeof what === "string" ? what : await what()}`));
    timer = setTimeout(tell, seconds * 1000);
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };

/** Serves `folder`. `answer(request, response, url)` goes first, and returns true for what it takes on itself. */
export async function serve(folder, answer) {
  const site = { isolated: false };
  const server = createServer((request, response) => {
    const url = new URL(request.url, "http://localhost");
    if (site.isolated) {
      response.setHeader("Cross-Origin-Opener-Policy", "same-origin");
      response.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
    }
    if (answer(request, response, url)) return;
    const path = resolve(folder, `.${decodeURIComponent(url.pathname)}`);
    const file = path === folder ? join(folder, "index.html") : path;
    if (!file.startsWith(folder + sep) || !existsSync(file) || !statSync(file).isFile()) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { "Content-Type": types[extname(file)] ?? "application/octet-stream" });
    createReadStream(file).pipe(response);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return Object.assign(site, {
    origin: `http://127.0.0.1:${server.address().port}`,
    close: () => {
      server.closeAllConnections();
      server.close();
    },
  });
}

/** Starts the browser. `folder` is a new one for the test's own files, deleted by `close`. */
export async function launch({ args = [] } = {}) {
  const chrome = process.env.CHROME || usual.find(existsSync);
  assert.ok(chrome, "no Chrome or Chromium found: say where it is in CHROME");
  const folder = mkdtempSync(join(tmpdir(), "cutoutworks-browser-"));
  const browser = spawn(chrome, [
    "--headless=new", "--no-first-run", "--remote-debugging-port=0", `--user-data-dir=${join(folder, "profile")}`, ...args, "about:blank",
  ], { stdio: ["ignore", "ignore", "pipe"] });
  const closed = new Promise((done) => browser.once("exit", done));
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
  const heard = new Map(); // What each page's session is told, by session.
  socket.onmessage = ({ data }) => {
    const { id, result, error, method, params, sessionId } = JSON.parse(data);
    if (id) {
      const [done, fail] = waiting.get(id);
      waiting.delete(id);
      error ? fail(new Error(error.message)) : done(result);
    } else heard.get(sessionId)?.(method, params);
  };
  let last = 0;
  const send = (method, params = {}, sessionId) => new Promise((done, fail) => {
    waiting.set(++last, [done, fail]);
    socket.send(JSON.stringify({ id: last, method, params, sessionId }));
  });

  /**
   * A page at `url`, with storage of its own unless given another's `context`. `before` runs in it first. `watch` is told
   * what the browser reports about the page and about every worker it starts, errors in the console among it.
   */
  async function open(url, { context, before = "", watch } = {}) {
    context ??= (await send("Target.createBrowserContext")).browserContextId;
    const { targetId } = await send("Target.createTarget", { url: "about:blank", browserContextId: context });
    const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
    const crashes = [];
    // Each worker is held until it is watched, so that nothing it does is missed.
    const follow = (session) => send("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: true, flatten: true }, session);
    const hear = (method, params) => {
      if (method === "Runtime.exceptionThrown") crashes.push(params.exceptionDetails);
      watch?.(method, params);
      if (method !== "Target.attachedToTarget") return;
      const worker = params.sessionId;
      heard.set(worker, hear);
      // A worker can end before it has answered: then there is nothing left to watch.
      Promise.all([
        send("Runtime.enable", {}, worker), send("Log.enable", {}, worker), follow(worker),
        send("Runtime.runIfWaitingForDebugger", {}, worker),
      ]).catch(() => {});
    };
    heard.set(sessionId, hear);
    const page = (method, params) => send(method, params, sessionId);
    const run = async (expression) => {
      const { result, exceptionDetails } = await page("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      assert.ok(!exceptionDetails, JSON.stringify(exceptionDetails));
      return result.value;
    };
    await page("Runtime.enable");
    if (watch) {
      await page("Log.enable");
      await follow(sessionId);
    }
    await page("Page.enable");
    await page("Page.addScriptToEvaluateOnNewDocument", { source: before });
    await page("Page.navigate", { url }); // Answered once the new page has taken the old one's place.
    await within(run("document.readyState === 'complete' || new Promise((done) => addEventListener('load', () => done(true)))"), url);
    return {
      context,
      page,
      run,
      /** Waits until `condition` holds in the page, looking again whenever anything on it changes. */
      until: (condition, seconds) => within(run(`new Promise((done) => {
        const look = () => { if (${condition}) { seen.disconnect(); done(); } };
        const seen = new MutationObserver(look);
        seen.observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
        look();
      })`), async () => `${condition}, and the page says: ${await run("document.body.innerText")}`, seconds),
      choose: async (...files) => {
        const { root } = await page("DOM.getDocument");
        const { nodeId } = await page("DOM.querySelector", { nodeId: root.nodeId, selector: "input[type=file]" });
        await page("DOM.setFileInputFiles", { nodeId, files });
      },
      /** Closes the page, which must never have thrown unless the caller has seen to that itself. */
      close: async ({ crashes: checked = true } = {}) => {
        if (checked) assert.deepEqual(crashes, []);
        heard.delete(sessionId);
        await send("Target.closeTarget", { targetId });
      },
    };
  }

  return {
    folder,
    send,
    open,
    close: async () => {
      // Asked to close, it first finishes writing its profile, which is deleted below; killed, it can still be writing.
      await within(send("Browser.close").then(() => closed), "the browser to close", 10).catch(() => browser.kill());
      await closed;
      rmSync(folder, { recursive: true, force: true, maxRetries: 5 });
    },
  };
}
