// The demo page in a real browser: open a PDF, refuse a phrase it doesn't have, find one, draw a box, download the
// redacted PDF and look inside it, make one with pictures smaller, compare two, make a
// scan searchable. Then the threaded engine in a
// cross-origin-isolated page's Worker.
// Needs Playwright: PLAYWRIGHT_MODULE points at one that isn't installed here, CHROME_EXECUTABLE at a browser.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import { extname, resolve, sep } from "node:path";
import { inflateSync } from "node:zlib";
import { pagePdf, photoPdf, receiptPdf, scanPdf, textPdf } from "./photo-pdf.mjs";

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");
const tool = resolve(import.meta.dirname, "..");
const input = process.argv[2] || resolve(tool, "crates/pdfworks/tests/data/browser.pdf");
const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".pdf": "application/pdf" };

// Every stream of a PDF, unpacked, after the file itself.
function unpacked(pdf) {
  const parts = [pdf];
  for (let at = 0; (at = pdf.indexOf("stream\n", at)) >= 0;) {
    const end = pdf.indexOf("endstream", at);
    try {
      parts.push(inflateSync(pdf.subarray(at + 7, end)));
    } catch { /* Not Flate. */ }
    at = end + 9;
  }
  return parts;
}

const server = http.createServer((request, response) => {
  // Isolated, so the threaded engine can run; /site/ is the page and /threads/ that engine.
  response.setHeader("Cross-Origin-Opener-Policy", "same-origin");
  response.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
  const [, top, ...rest] = new URL(request.url, "http://localhost").pathname.split("/");
  const root = { site: "dist", threads: "pkg-threaded" }[top];
  const file = resolve(tool, root ?? "", rest.join("/") || "index.html");
  try {
    if (!root || !file.startsWith(resolve(tool, root) + sep)) throw new Error("outside");
    const body = readFileSync(file);
    response.setHeader("Content-Type", types[extname(file)] || "application/octet-stream");
    response.end(body);
  } catch {
    response.writeHead(top === "blank" ? 200 : 404, { "Content-Type": "text/html" });
    response.end("<!doctype html><link rel=icon href=data:,>");
  }
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch(
  process.env.CHROME_EXECUTABLE ? { executablePath: process.env.CHROME_EXECUTABLE } : {},
);
try {
  const page = await browser.newPage({ viewport: { width: 1000, height: 1100 } });
  const problems = [];
  page.on("pageerror", (error) => problems.push(error.message));
  page.on("console", (message) => message.type() === "error" && problems.push(message.text()));
  page.on("request", (request) => {
    if (!request.url().startsWith("blob:")) assert.ok(request.url().startsWith(origin), request.url());
    assert.equal(request.method(), "GET", "nothing is uploaded");
  });
  await page.goto(`${origin}/site/`);
  await page.setInputFiles("#picker", input);
  await page.waitForSelector("#redact:not([hidden])");

  const phrases = page.getByLabel("Words or phrases to remove");
  const make = page.getByRole("button", { name: "Make the redacted PDF" });
  const save = page.getByRole("link", { name: "Download the redacted PDF" });
  await make.click();
  await page.getByText("No PDF was made: nothing to redact").waitFor();
  await phrases.fill("magenta kit3");
  await make.click();
  await page.getByText("No PDF was made: phrase 1 is nowhere in the text").waitFor();
  assert.ok(!(await save.isVisible()));

  await phrases.fill("magenta kite");
  // A box over the heading: "Club order form", at 72 to 250 points across and 78 to 105 down.
  const first = page.locator(".sheet").first();
  await first.evaluate((el) => el.scrollIntoView({ block: "start" }));
  const sheet = await first.boundingBox();
  const at = (x, y) => [sheet.x + (x / 612) * sheet.width, sheet.y + (y / 792) * sheet.height];
  await page.mouse.move(...at(70, 78));
  await page.mouse.down();
  await page.mouse.move(...at(200, 90), { steps: 4 });
  await page.mouse.move(...at(260, 108));
  await page.mouse.up();
  assert.equal(await page.getByRole("button", { name: "Remove this box on page 1" }).count(), 1);
  await make.click();
  await save.waitFor();
  assert.match(await page.locator("#outcome").textContent(), /^Done: 3 boxes blacked out\./);
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT, fullPage: true });
  const [download] = await Promise.all([page.waitForEvent("download"), save.click()]);
  assert.equal(download.suggestedFilename(), "browser-redacted.pdf");
  const made = readFileSync(await download.path());
  for (const part of unpacked(made)) {
    const text = part.toString("latin1").replaceAll("\0", "");
    assert.ok(!/magenta|kite|chromium|example\.com/i.test(text));
  }

  // The new PDF, read by the page itself.
  await page.setInputFiles("#picker", { name: "new.pdf", mimeType: "application/pdf", buffer: made });
  const said = await page.getByLabel("Text of page 1", { exact: true }).textContent();
  assert.match(said, /^Please send one to the club house\. The has a\nlong tail\./);
  // Changing what to remove takes the old download away.
  await page.waitForSelector("#redact:not([hidden])");
  assert.ok(!(await save.isVisible()));

  // Smaller, and smaller still when asked for fewer pixels.
  const photos = photoPdf();
  await page.setInputFiles("#picker", { name: "pond.pdf", mimeType: "application/pdf", buffer: photos });
  await page.waitForSelector("#shrink:not([hidden])");
  const smaller = page.getByRole("link", { name: "Download the smaller PDF" });
  const sizes = [photos.length];
  for (const choice of ["200", "150"]) {
    await page.getByLabel("Picture quality").selectOption(choice);
    assert.ok(!(await smaller.isVisible()), "the old one is taken away");
    await page.getByRole("button", { name: "Make a smaller PDF" }).click();
    await smaller.waitFor();
    assert.match(await page.locator("#saving").textContent(), /^Done: 2\.\d MB is now \d+ KB, \d+% of what it was\.$/);
    const [packed] = await Promise.all([page.waitForEvent("download"), smaller.click()]);
    assert.equal(packed.suggestedFilename(), "pond-smaller.pdf");
    sizes.push(readFileSync(await packed.path()).length);
    if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT.replace(".png", "-shrink.png") });
    if (choice === "150") await page.setInputFiles("#picker", await packed.path());
  }
  assert.ok(sizes[1] < sizes[0] / 5 && sizes[2] < sizes[1], sizes.join(" "));
  await page.waitForSelector("#shrink:not([hidden])");
  assert.equal(await page.getByLabel("Text of page 1", { exact: true }).textContent(), "Blue Heron at the pond");
  await page.getByLabel("Picture quality").selectOption("0");
  await page.getByRole("button", { name: "Make a smaller PDF" }).click();
  await page.getByText("This PDF is already about as small as it gets here").waitFor();

  // A black and white scan, with every pixel it had.
  const scan = scanPdf();
  await page.setInputFiles("#picker", { name: "sheet.pdf", mimeType: "application/pdf", buffer: scan });
  await page.waitForSelector("#shrink:not([hidden])");
  await page.getByLabel("Picture quality").selectOption("0");
  await page.getByRole("button", { name: "Make a smaller PDF" }).click();
  await smaller.waitFor();
  const [less] = await Promise.all([page.waitForEvent("download"), smaller.click()]);
  assert.equal(less.suggestedFilename(), "sheet-smaller.pdf");
  const coded = readFileSync(await less.path());
  assert.ok(coded.length < scan.length / 3 && coded.includes("/JBIG2Decode"), `${coded.length} of ${scan.length}`);
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT.replace(".png", "-scan.png") });

  // Two versions: another word, and nothing else.
  const old = pagePdf("Two kites over a green field"), next = pagePdf("Two kites over a brown field");
  await page.setInputFiles("#picker", { name: "field.pdf", mimeType: "application/pdf", buffer: old });
  await page.waitForSelector("#compare:not([hidden])");
  const hold = page.getByRole("button", { name: "Compare the two" });
  const marked = page.getByRole("link", { name: "Download the marked PDF" });
  await hold.click();
  await page.getByText("Choose the newer PDF first.").waitFor();
  const choose = page.getByLabel("Newer version");
  await choose.setInputFiles({ name: "next.pdf", mimeType: "application/pdf", buffer: next });
  await hold.click();
  await marked.waitFor();
  assert.equal(await page.locator("#verdict").textContent(), "1 difference.");
  assert.equal(await page.locator("#changes li").textContent(), "Replaced on page 1, now page 1greenbrown");
  const [shows] = await Promise.all([page.waitForEvent("download"), marked.click()]);
  assert.equal(shows.suggestedFilename(), "field-compared.pdf");
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT.replace(".png", "-compare.png") });
  await choose.setInputFiles({ name: "same.pdf", mimeType: "application/pdf", buffer: old });
  assert.ok(!(await marked.isVisible()), "the old one is taken away");
  await hold.click();
  await page.getByText("The two files are the same, byte for byte.").waitFor();
  await choose.setInputFiles({ name: "not.pdf", mimeType: "application/pdf", buffer: Buffer.from("kite") });
  await hold.click();
  await page.getByText("Could not compare these: not a PDF").waitFor();
  await page.setInputFiles("#picker", await shows.path());
  await page.waitForSelector("#compare:not([hidden])");
  assert.equal(await page.getByLabel("Text of page 1", { exact: true }).textContent(), "Old, page 1 of 1 New, page 1 of 1");

  // A scan, read in the page, and a page with nothing to read on it. The networks are fetched only now.
  const fetched = [];
  page.on("request", (request) => fetched.push(new URL(request.url()).pathname));
  const sheetOf = (name) => textPdf(readFileSync(resolve(tool, "../ocrworks/crates/ocrworks/tests/data", name)));
  const notice = sheetOf("straight.png");
  await page.setInputFiles("#picker", { name: "notice.pdf", mimeType: "application/pdf", buffer: notice });
  await page.waitForSelector("#search:not([hidden])");
  assert.ok(!fetched.some((path) => path.includes("/reader/")));
  const search = page.getByRole("button", { name: "Make it searchable" });
  const found = page.getByRole("link", { name: "Download the searchable PDF" });
  await search.click();
  await found.waitFor();
  assert.ok(fetched.some((path) => path.endsWith("/reader/text-recognition.onnx")));
  assert.match(await page.locator("#reading").textContent(), /^Done: 20 words added on 1 page, in \d KB\. Page 2: NOT searchable, as no words were found\.$/);
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT.replace(".png", "-search.png") });
  const [read] = await Promise.all([page.waitForEvent("download"), found.click()]);
  assert.equal(read.suggestedFilename(), "notice-searchable.pdf");
  const readable = readFileSync(await read.path());
  assert.ok(readable.subarray(0, notice.length).equals(notice), "every old byte stays");
  // Chosen while another is being read: that one is given up, and this one gets its own words.
  await search.click();
  await page.locator("#reading", { hasText: "Reading the scanned pages" }).waitFor();
  await page.setInputFiles("#picker", { name: "menu.pdf", mimeType: "application/pdf", buffer: sheetOf("accents.png") });
  await page.waitForSelector("#search:not([hidden])");
  await search.click();
  await found.waitFor();
  const [menu] = await Promise.all([page.waitForEvent("download"), found.click()]);
  await page.setInputFiles("#picker", await menu.path());
  await page.waitForSelector("#search:not([hidden])");
  assert.match(await page.getByLabel("Text of page 1", { exact: true }).textContent(), /^Crème brûlée à la carte\nGröße über Höhe, 12 €\n/);
  await page.setInputFiles("#picker", { name: "notice-searchable.pdf", mimeType: "application/pdf", buffer: readable });
  await page.waitForSelector("#search:not([hidden])");
  assert.match(await page.getByLabel("Text of page 1", { exact: true }).textContent(), /^Open daily 9 am to 5 pm\n/);

  // A page that is left alone for its one typed line: it says that nobody read the picture.
  await page.setInputFiles("#picker", { name: "receipt.pdf", mimeType: "application/pdf", buffer: receiptPdf() });
  await page.waitForSelector("#search:not([hidden])");
  await search.click();
  await page.getByText("Nothing was added to this PDF. Page 1: left alone, as the text is real. The pictures on page 1 were NOT read: words in them are not searchable.").waitFor();

  // A phone.
  await page.setViewportSize({ width: 375, height: 800 });
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "no sideways scroll");
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT.replace(".png", "-phone.png") });

  // Both engines, each in a Worker of an isolated page.
  await page.goto(`${origin}/blank/`);
  const timings = await page.evaluate(async ({ bytes, origin }) => {
    const run = (url, threads) => new Promise((done, failed) => {
      const code = `
        import init, * as engine from "${url}";
        await init();
        if (${threads}) await engine.initThreadPool(${threads});
        self.onmessage = ({ data }) => {
          const pdf = new engine.Pdf(data);
          const times = [];
          let made;
          for (let i = 0; i < 3; i++) {
            const start = performance.now();
            made = pdf.redact({ find: ["magenta kite"], reviewed: true });
            times.push(performance.now() - start);
          }
          self.postMessage({ ms: Math.round(Math.min(...times)), bytes: made.pdf.length, device: made.device, found: made.report.found_on });
        };
        self.postMessage("ready");`;
      const worker = new Worker(URL.createObjectURL(new Blob([code], { type: "text/javascript" })), { type: "module" });
      worker.onerror = (event) => failed(new Error(event.message));
      worker.onmessage = ({ data }) => (data === "ready" ? worker.postMessage(new Uint8Array(bytes)) : done(data));
    });
    return [
      await run(`${origin}/site/pkg/pdfworks_wasm.js`, 0),
      await run(`${origin}/threads/pdfworks_wasm.js`, 4),
    ];
  }, { bytes: [...readFileSync(input)], origin });
  const [one, many] = timings;
  assert.equal(one.device.threads, 1);
  assert.ok(many.device.threads > 1);
  assert.deepEqual(one.found, many.found);
  assert.deepEqual(problems, []);
  console.log(`${await browser.version()}: page works; redacting took ${one.ms} ms on one thread, ${many.ms} ms on ${many.device.threads}`);
} finally {
  await browser.close();
  server.close();
}
