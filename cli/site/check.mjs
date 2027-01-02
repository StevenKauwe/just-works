// The built site (`just site`) as GitHub Pages will serve it, opened in a real Chrome or Chromium: `just site-check`,
// and the pages workflow before it uploads. Under /just-works/, with no cross-origin isolation headers, names matched
// case by case, dot files left out (the upload leaves them out) and 404 for anything else. Every page must get ready
// and every link on it resolve; an error on a page or in its workers, a request for something that isn't there or
// outside /just-works/, and any request to another host fail it. A page that needs a large model is followed as far
// as asking for it, which is never answered. The browser is the one cutoutworks' own test drives; CHROME says where it
// is if it isn't in a usual place. `node cli/site/check.mjs [folder]` checks another folder than _site/.
import { createReadStream, existsSync, lstatSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { extname, join, resolve } from "node:path";
import { launch, serve, within } from "../../tools/cutoutworks/scripts/browser.mjs";
import { ball } from "../../tools/cutoutworks/scripts/pictures.mjs";

const repo = resolve(import.meta.dirname, "../..");
const site = resolve(process.argv[2] ?? join(repo, "_site"));
const BASE = "/just-works/";
const NOTICES = "THIRD_PARTY_NOTICES.txt";
const MOST = 1e9; // Bytes GitHub Pages publishes at most.
const SECONDS = 120; // For anything a page does: a shared runner paints and parses slowly.

const types = {
  ".css": "text/css", ".html": "text/html", ".js": "application/javascript", ".json": "application/json",
  ".mjs": "application/javascript", ".svg": "image/svg+xml", ".txt": "text/plain; charset=utf-8",
  ".wasm": "application/wasm", ".wav": "audio/wav",
};

const text = (id) => `document.getElementById('${id}').textContent`;
const click = (id) => `document.getElementById('${id}').click()`;

// A one-page PDF saying "Hello", with the table of offsets a reader looks its objects up in.
function pdf() {
  const stream = "BT /F1 24 Tf 20 100 Td (Hello) Tj ET";
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`,
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
  ];
  let out = "%PDF-1.7\n";
  const at = objects.map((body, i) => {
    const here = out.length;
    out += `${i + 1} 0 obj\n${body}\nendobj\n`;
    return String(here).padStart(10, "0");
  });
  const table = out.length;
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${at.map((a) => `${a} 00000 n \n`).join("")}`;
  return `${out}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${table}\n%%EOF\n`;
}

// What shows that each page works, by its path: `model` names the files it may ask for and is never given, and `ready`
// drives the page until it has done what it can without them. A tool with a page needs an entry here.
const priorworks = {
  model: /\/weights\/.*\.bin$/,
  async ready({ run, until }, asked) {
    await until("!document.getElementById('sample').disabled", SECONDS);
    await run(click("sample"));
    await until("!document.getElementById('fit').disabled", SECONDS);
    await run(click("fit"));
    await asked();
  },
};
const PAGES = {
  "index.html": { async ready() {} },
  "brushworks/index.html": {
    async ready({ run, until }) {
      await until(`${text("status")} !== 'Loading the painter…'`, SECONDS);
      await run(click("paint"));
      await until("document.getElementById('canvas').dataset.state === 'painted'", SECONDS);
    },
  },
  "brushworks/photo.html": {
    async ready({ run, until }) {
      await run("document.getElementById('resolution').value = '270'");
      await run(click("paint"));
      await until("['painted', 'failed'].includes(document.body.dataset.state)", SECONDS);
      if ((await run("document.body.dataset.state")) !== "painted") throw new Error(await run(text("status")));
    },
  },
  "cutoutworks/index.html": {
    // It asks before it fetches its network from the authors.
    async ready({ choose, until }) {
      await choose(picture);
      await until("!document.getElementById('first').hidden", SECONDS);
    },
  },
  "imageworks/index.html": {
    async ready({ choose, until }) {
      await choose(picture);
      await until(`${text("status")} === 'Done: 1 photo ready.'`, SECONDS);
    },
  },
  "meshworks/index.html": {
    async ready({ until }) {
      await until(`${text("status")}.startsWith('Checked the example part')`, SECONDS);
    },
  },
  "ocrworks/index.html": {
    model: /\/weights\/.*\.onnx$/,
    async ready(_, asked) {
      await asked(2);
    },
  },
  "pdfworks/index.html": {
    async ready({ choose, until }) {
      await choose(paper);
      await until(`${text("summary")}.startsWith('1 page')`, SECONDS);
    },
  },
  "photoworks/index.html": {
    async ready({ choose, until }) {
      await choose(picture);
      await until(`${text("status")}.startsWith('Done')`, SECONDS);
    },
  },
  "priorworks/index.html": priorworks,
  "priorworks/page.html": priorworks,
  "speechworks/index.html": {
    model: /\/runtime\/models\/.*\.gguf$/,
    async ready({ run, until }, asked) {
      await until("!document.getElementById('sample').disabled", SECONDS);
      await run(click("sample"));
      await asked();
    },
  },
  "strainworks/index.html": {
    // It opens its example hook and bends it without being asked.
    async ready({ until }) {
      await until("document.getElementById('facts').childElementCount > 0", SECONDS);
    },
  },
};

const problems = [];

/** Every file under `folder`, by its path from the site's root. */
function files(folder = "") {
  return readdirSync(join(site, folder), { withFileTypes: true }).flatMap((entry) => {
    const path = folder ? `${folder}/${entry.name}` : entry.name;
    return entry.isDirectory() ? files(path) : [path];
  });
}

/** What is published, before any browser: its size, that it holds no links, and a page with notices for every tool. */
function layout(all) {
  let bytes = 0;
  for (const path of all) {
    const stat = lstatSync(join(site, path));
    if (stat.isSymbolicLink()) problems.push(`${path}: a symbolic link, which Pages does not publish`);
    bytes += stat.size;
  }
  if (bytes > MOST) problems.push(`the site is ${bytes} bytes; Pages publishes at most ${MOST}`);
  console.log(`site-check: ${all.length} files, ${(bytes / 1e6).toFixed(0)} MB of the ${MOST / 1e6} MB Pages allows`);

  const tools = readdirSync(join(repo, "tools")).filter((tool) => {
    const manifest = join(repo, "tools", tool, "tool.toml");
    return existsSync(manifest) && /^web\s*=/m.test(readFileSync(manifest, "utf8"));
  });
  const index = readFileSync(join(site, "index.html"), "utf8");
  for (const tool of tools) {
    if (!PAGES[`${tool}/index.html`]) problems.push(`${tool}: say in cli/site/check.mjs how its page shows it works`);
    if (!all.includes(`${tool}/index.html`)) problems.push(`${tool}: no page in the site`);
    const notices = all.includes(`${tool}/${NOTICES}`) ? readFileSync(join(site, tool, NOTICES), "utf8") : "";
    if (!notices.startsWith(`Third-party notices for the ${tool} page`)) problems.push(`${tool}: no ${NOTICES} for its page`);
    for (const link of [`href="${tool}/"`, `href="${tool}/${NOTICES}"`]) {
      if (!index.includes(link)) problems.push(`index.html: no ${link}`);
    }
  }
  for (const path of all.filter((p) => p.endsWith(".html") && !PAGES[p])) {
    problems.push(`${path}: a page cli/site/check.mjs doesn't open; say there how it shows it works`);
  }
}

/** The file Pages answers `path` (already decoded, from the site's root) with, or null. */
function find(path) {
  let at = site;
  for (const name of path.split("/").filter(Boolean)) {
    // Compared with the names themselves: a Mac would open `App.js` when asked for `app.js`.
    if (name.startsWith(".") || !existsSync(at) || !lstatSync(at).isDirectory() || !readdirSync(at).includes(name)) return null;
    at = join(at, name);
  }
  return existsSync(at) ? at : null;
}

// What the page now open has done wrong, which files it may not have, and who waits for it to ask for one.
let found = [];
let model = null;
let asked = [];
let tell = () => {};

function answer(request, response, { pathname }) {
  const refuse = (what) => {
    // The browser asks for this itself, of the host's root, for a page that names no icon.
    if (pathname !== "/favicon.ico") found.push(`${what}: ${pathname}`);
    response.writeHead(404).end();
    return true;
  };
  if (!pathname.startsWith(BASE)) return refuse(`asked outside ${BASE}`);
  const path = decodeURIComponent(pathname.slice(BASE.length));
  let file = find(path);
  if (file && lstatSync(file).isDirectory()) {
    if (path && !path.endsWith("/")) {
      response.writeHead(301, { Location: `${pathname}/` }).end();
      return true;
    }
    file = find(`${path}index.html`);
  } else if (path.endsWith("/")) file = null;
  if (!file) return refuse("not found");
  if (request.method === "GET" && model?.test(pathname)) {
    asked.push(pathname);
    tell();
    return true; // Left unanswered: the page waits for it until it is closed.
  }
  response.writeHead(200, {
    "Content-Type": types[extname(file)] ?? "application/octet-stream",
    "Content-Length": lstatSync(file).size,
  });
  if (request.method === "HEAD") response.end();
  else createReadStream(file).pipe(response);
  return true;
}

/** What the browser says about a page or one of its workers that counts as wrong. */
function heard(method, params) {
  if (method === "Runtime.exceptionThrown") {
    const { exception, text: said, url } = params.exceptionDetails;
    found.push(`page error: ${exception?.description ?? said} ${url ?? ""}`);
  } else if (method === "Runtime.consoleAPICalled" && ["error", "assert"].includes(params.type)) {
    found.push(`console error: ${params.args.map((a) => a.description ?? a.value).join(" ")}`);
  } else if (method === "Log.entryAdded" && params.entry.level === "error" && !params.entry.url?.endsWith("/favicon.ico")) {
    found.push(`console error: ${params.entry.text} ${params.entry.url ?? ""}`);
  }
}

const all = files();
layout(all);

// Nothing but this machine answers, so a page that asks another host fails here instead of reaching it.
const browser = await launch({ args: ["--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"] });
const server = await serve(site, answer);
const picture = join(browser.folder, "ball.png");
writeFileSync(picture, ball(64, 64));
const paper = join(browser.folder, "hello.pdf");
writeFileSync(paper, pdf());

try {
  for (const [path, page] of Object.entries(PAGES)) {
    if (!all.includes(path)) continue;
    const started = Date.now();
    [found, asked, model] = [[], [], page.model ?? null];
    const url = `${server.origin}${BASE}${path.replace(/(^|\/)index\.html$/, "$1")}`;
    try {
      const tab = await browser.open(url, { watch: heard });
      await page.ready(tab, (count = 1) => within(new Promise((done) => {
        tell = () => asked.length >= count && done();
        tell();
      }), "the page to ask for its model", SECONDS));
      // Every file the page names, whether or not anyone has followed it yet.
      const links = await tab.run("[...document.querySelectorAll('a[href], link[href], img[src]')].map((e) => e.href || e.src)");
      for (const link of new Set(links.map((l) => l.split("#")[0]))) {
        if (!link.startsWith(`${server.origin}/`)) continue;
        const { pathname } = new URL(link);
        if (!pathname.startsWith(BASE)) found.push(`links outside ${BASE}: ${pathname}`);
        else if (!(await fetch(link, { method: "HEAD" })).ok) found.push(`broken link: ${pathname}`);
      }
      await tab.close({ crashes: false }); // `heard` has them.
    } catch (error) {
      found.push(error.message);
    }
    const upTo = asked.length ? ", as far as asking for its model" : "";
    console.log(`site-check: ${found.length ? "FAIL" : "ok  "} ${path} (${((Date.now() - started) / 1000).toFixed(1)} s${upTo})`);
    for (const line of new Set(found)) problems.push(`${path}: ${line}`);
  }
} finally {
  await browser.close();
  server.close();
}

if (problems.length) {
  console.error(`site-check: ${problems.length} problem(s):\n  ${problems.join("\n  ")}`);
  process.exit(1);
}
console.log("site-check: every page works as GitHub Pages serves it");
