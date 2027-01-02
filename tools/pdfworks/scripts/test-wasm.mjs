// The WebAssembly build against the native command line on the sample PDF: the same text, byte for byte, and
// thumbnails of the same size whose pixels agree within a measured tolerance (the two builds round differently). Then
// redaction, on a PDF a browser printed, shrinking, on one with pictures, comparing, and a scan made searchable, with
// OCRWorks reading it in both.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { inflateSync } from "node:zlib";
import { pagePdf, photoPdf, receiptPdf, scanPdf, textPdf } from "./photo-pdf.mjs";

const require = createRequire(import.meta.url);
const { Pdf } = require("../pkg/node/pdfworks_wasm.js");
const sample = resolve(import.meta.dirname, "../crates/pdfworks/tests/data/sample.pdf");
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const cli = join(target, "release/pdfworks");

// An 8-bit RGB PNG's pixels (PNG filters undone).
function pixels(png) {
  let at = 8, width, height, idat = [];
  while (at < png.length) {
    const len = png.readUInt32BE(at), type = png.toString("latin1", at + 4, at + 8);
    const body = png.subarray(at + 8, at + 8 + len);
    if (type === "IHDR") [width, height] = [body.readUInt32BE(0), body.readUInt32BE(4)];
    if (type === "IDAT") idat.push(body);
    at += 12 + len;
  }
  const raw = inflateSync(Buffer.concat(idat)), stride = width * 3, out = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)], row = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1));
    for (let x = 0; x < stride; x++) {
      const a = x >= 3 ? out[y * stride + x - 3] : 0, b = y ? out[(y - 1) * stride + x] : 0;
      const c = x >= 3 && y ? out[(y - 1) * stride + x - 3] : 0;
      const p = a + b - c, pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
      const pred = [0, a, b, (a + b) >> 1, pa <= pb && pa <= pc ? a : pb <= pc ? b : c][filter];
      out[y * stride + x] = (row[x] + pred) & 255;
    }
  }
  return { width, height, out };
}

const pdf = new Pdf(readFileSync(sample));
const tmp = mkdtempSync(join(tmpdir(), "pdfworks-"));
try {
  assert.equal(pdf.pages, 2);
  const native = JSON.parse(execFileSync(cli, ["text", sample, "--json"], { encoding: "utf8" }));
  for (let i = 0; i < pdf.pages; i++) {
    assert.equal(pdf.text(i), native.text[i].text, `page ${i + 1} text`);
    for (const side of [256, 1024]) {
      const out = join(tmp, `${i}-${side}.png`);
      const report = JSON.parse(execFileSync(cli, [
        "thumbnail", sample, "--page", String(i + 1), "--width", String(side), "--height", String(side),
        "--no-store", "--out", out, "--json",
      ], { encoding: "utf8" }));
      const thumb = pdf.thumbnail(i, side, side, "auto");
      try {
        assert.equal(thumb.width, report.width);
        assert.equal(thumb.height, report.height);
        assert.equal(thumb.device.kind, "cpu");
        const a = pixels(Buffer.from(thumb.png)), b = pixels(readFileSync(out));
        let total = 0, worst = 0;
        for (let k = 0; k < a.out.length; k++) {
          const d = Math.abs(a.out[k] - b.out[k]);
          total += d;
          worst = Math.max(worst, d);
        }
        const mean = total / a.out.length;
        // Measured: identical (mean 0, worst 0). The mildest real defect, the page drawn one pixel to the side, gives
        // a mean of 0.24 (page 1 at 256 px) to 1.28 (page 2) and a worst pixel of 255 at an edge: the bars sit halfway.
        assert.ok(mean < 0.12, `page ${i + 1} at ${side}: mean difference ${mean}, worst ${worst}`);
        assert.ok(worst < 128, `page ${i + 1} at ${side}: worst difference ${worst}`);
        console.log(`page ${i + 1} at ${side} px: ${thumb.width}×${thumb.height}, mean difference ${mean.toFixed(4)}, worst ${worst}`);
      } finally {
        thumb.free();
      }
    }
  }
  assert.throws(() => pdf.thumbnail(0, 256, 256, "gpu"), /no GPU path/);
  assert.throws(() => pdf.text(5), /no page 6/);
  assert.throws(() => new Pdf(new Uint8Array([1, 2, 3])), /not a PDF/);

  const order = readFileSync(resolve(import.meta.dirname, "../crates/pdfworks/tests/data/browser.pdf"));
  const doc = new Pdf(order);
  const what = { find: ["magenta kite"], boxes: [{ page: 0, x: 72, y: 200, width: 60, height: 12 }] };
  const made = doc.redact(what);
  const out = join(tmp, "redacted.pdf");
  writeFileSync(join(tmp, "order.pdf"), order);
  const report = JSON.parse(execFileSync(cli, [
    "redact", join(tmp, "order.pdf"), "--find", "magenta kite", "--box", "1:72,200,60,12", "--no-store", "--out", out, "--json",
  ], { encoding: "utf8" }));
  assert.equal(made.device.threads, 1);
  assert.deepEqual(made.report.found_on, [1]);
  assert.deepEqual(made.report.found_on, report.found_on);
  // The command line counts pages from 1.
  for (const page of report.pages) for (const box of page.boxes) box.page -= 1;
  assert.deepEqual(made.report.pages, report.pages);
  const [here, there] = [new Pdf(made.pdf), new Pdf(readFileSync(out))];
  assert.equal(here.text(0), there.text(0));
  assert.match(here.text(0), /^Club order form\nPlease send one to the club house\. The has a\nlong tail\./);
  assert.doesNotMatch(here.text(0), /magenta|kite/i);
  assert.throws(() => doc.redact({ find: ["magenta kit3"] }), /nowhere in the text/);
  // A name it doesn't know is refused, not ignored.
  assert.throws(() => doc.redact({ ...what, phrases: ["club"] }), /unknown field `phrases`/);
  assert.throws(() => doc.redact({ boxes: [{ page: 0, x: NaN, y: 0, width: 9, height: 9 }] }));
  assert.throws(() => doc.redact({}), /nothing to redact/);
  assert.throws(() => doc.redact(undefined), /redact takes an object/);
  assert.throws(() => doc.redact(what, "gpu"), /no GPU path/);
  console.log(`redacted: ${made.pdf.length} bytes, ${here.text(0).length} characters`);
  for (const each of [here, there, made, doc]) each.free();

  const photos = photoPdf(), large = join(tmp, "photos.pdf"), small = join(tmp, "smaller.pdf");
  writeFileSync(large, photos);
  const album = new Pdf(photos);
  for (const [options, args] of [
    [undefined, []],
    [{ dpi: 100, target: 70 }, ["--dpi", "100", "--target", "high"]],
    [{ lossless: true }, ["--lossless"]],
  ]) {
    const packed = album.shrink(options);
    const report = JSON.parse(execFileSync(cli, [
      "shrink", large, ...args, "--no-store", "--out", small, "--json",
    ], { encoding: "utf8" }));
    const { bytes_out: bytes, furthest, ...did } = packed.report;
    assert.equal(bytes, packed.pdf.length);
    assert.equal(report.bytes_out, readFileSync(small).length);
    // Arithmetic differs in the last place between the two builds, which can move a picture's quality by a step.
    assert.ok(Math.abs(bytes / report.bytes_out - 1) < 0.05, `${bytes} here, ${report.bytes_out} there`);
    assert.ok(Math.abs(furthest - report.furthest) < 1, `${furthest} here, ${report.furthest} there`);
    for (const key of Object.keys(did)) assert.deepEqual(did[key], report[key], key);
    assert.equal(did.recoded, options?.lossless ? 0 : 2);
    const read = new Pdf(packed.pdf);
    assert.equal(read.text(0), "Blue Heron at the pond");
    // Again: nothing more to gain, so the very same bytes.
    const again = read.shrink({ lossless: true });
    assert.equal(again.report.unchanged, true);
    assert.deepEqual(again.pdf, packed.pdf);
    console.log(`shrunk with ${JSON.stringify(options ?? {})}: ${photos.length} to ${bytes} bytes`);
    for (const each of [again, read, packed]) each.free();
  }
  assert.throws(() => album.shrink({ quality: 80 }), /unknown field `quality`/);
  assert.throws(() => album.shrink({ dpi: 10 }), /from 72 to 1200/);
  assert.throws(() => album.shrink({}, "gpu"), /no GPU path/);
  album.free();

  // A black and white scan: no arithmetic that rounds, so the same bytes from both builds.
  const scan = scanPdf(), sheet = new Pdf(scan);
  writeFileSync(large, scan);
  const packed = sheet.shrink({ lossless: true });
  execFileSync(cli, ["shrink", large, "--lossless", "--no-store", "--out", small], { stdio: "ignore" });
  assert.ok(Buffer.from(packed.pdf).equals(readFileSync(small)));
  assert.deepEqual([packed.report.pictures, packed.report.exact, packed.report.furthest], [1, 1, 0]);
  assert.ok(packed.pdf.length < scan.length / 3, `${packed.pdf.length} of ${scan.length}`);
  console.log(`scan shrunk: ${scan.length} to ${packed.pdf.length} bytes`);
  for (const each of [packed, sheet]) each.free();

  // Two versions: another word, another picture, and two files with nothing in common.
  const pairs = [
    [pagePdf("Two kites over a green field"), pagePdf("Two kites over a brown field"), "different", 1],
    [photos, scan, "different"],
    [photos, photos, "identical", 0],
    [readFileSync(sample), order, "different"],
  ];
  for (const [a, b, verdict, changes] of pairs) {
    const [old, newer] = [new Pdf(a), new Pdf(b)], out = join(tmp, "compared");
    const found = old.compare(newer);
    writeFileSync(large, a);
    writeFileSync(small, b);
    execFileSync(cli, ["compare", large, small, "--no-store", "--out", out], { stdio: "ignore" });
    const there = JSON.parse(readFileSync(join(out, "report.json"), "utf8"));
    assert.equal(found.report.verdict, verdict);
    assert.equal(there.verdict, verdict);
    if (changes !== undefined) assert.equal(found.report.changes.length, changes);
    const told = (report) => report.changes.map((c) => [c.kind, c.part, c.old?.text, c.new?.text]);
    assert.deepEqual(told(found.report), told(there));
    assert.equal(found.pdf === undefined, verdict !== "different");
    if (found.pdf) assert.match(Buffer.from(found.pdf.subarray(0, 5)).toString(), /^%PDF-/);
    console.log(`compared: ${verdict}, ${found.report.changes.length} changes`);
    rmSync(out, { recursive: true, force: true });
    for (const each of [found, old, newer]) each.free();
  }

  // A scan, read by OCRWorks' own WebAssembly here and by the command line there.
  const data = (name) => readFileSync(resolve(import.meta.dirname, "../../ocrworks/crates/ocrworks/tests/data", name));
  const reader = await import("../pkg/reader/ocrworks_wasm.js");
  await reader.default({ module_or_path: readFileSync(resolve(import.meta.dirname, "../pkg/reader/ocrworks_wasm_bg.wasm")) });
  const weights = ["detection", "recognition"].map((name) => readFileSync(resolve(import.meta.dirname, `../dist/reader/text-${name}.onnx`)));
  const engine = new reader.Engine(...weights);
  for (const [name, lines] of [
    ["straight.png", "Open daily 9 am to 5 pm\nFresh bread and coffee\nCall 555-0142 for orders\n12 Harbor Street, Suite 4"],
    ["accents.png", "Crème brûlée à la carte\nGröße über Höhe, 12 €\nEl niño comió jalapeños\nŁódź, święto, żółw"],
  ]) {
    const before = textPdf(data(name)), file = new Pdf(before);
    assert.deepEqual([...file.unread()], [0, 1]);
    const read = [...file.unread()].map((page) => {
      const scan = file.scan(page);
      const { width, height } = scan;
      const found = { page, ...engine.readRgba(width, height, scan.rgba) };
      scan.free();
      return found;
    });
    const made = file.searchable(read), after = new Pdf(made.pdf);
    assert.ok(Buffer.from(made.pdf.subarray(0, before.length)).equals(before), "every old byte stays");
    assert.deepEqual(made.report.pages.map((page) => page.outcome), ["added", "nothing"]);
    assert.deepEqual([after.text(0), after.text(1)], [lines, ""]);
    assert.deepEqual([...after.unread()], [1]);
    writeFileSync(large, before);
    const there = JSON.parse(execFileSync(cli, ["searchable", large, "--no-store", "--out", small, "--json"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }));
    assert.deepEqual(there.pages.map(({ outcome, words }) => [outcome, words]), made.report.pages.map(({ outcome, words }) => [outcome, words]));
    const native = new Pdf(readFileSync(small));
    assert.equal(native.text(0), lines);
    console.log(`${name} made searchable: ${made.report.pages[0].words} words in ${made.pdf.length - before.length} bytes`);
    // Nothing handed over: the same file, and it says that nobody read it.
    const none = file.searchable([]);
    assert.ok(none.report.unchanged && Buffer.from(none.pdf).equals(before));
    assert.deepEqual(none.report.pages.map((page) => page.outcome), ["unread", "unread"]);
    assert.throws(() => file.searchable([{ page: 9, width: 1, height: 1, lines: [] }]), /no page 10/);
    assert.throws(() => file.searchable([{ page: 0 }]), /missing field `width`/);
    assert.throws(() => file.searchable([], "gpu"), /no GPU path/);
    for (const each of [none, native, after, made, file]) each.free();
  }
  engine.free();
  const receipt = new Pdf(receiptPdf()), left = receipt.searchable([]);
  assert.deepEqual([left.report.pages[0].outcome, left.report.pages[0].pictures_not_read], ["text", true]);
  writeFileSync(large, receiptPdf());
  const said = spawnSync(cli, ["searchable", large, "--no-store", "--out", small], { encoding: "utf8" });
  assert.match(said.stderr, /page 1: left alone: it has real text; its pictures were NOT read, so words in them are not searchable/);
  for (const each of [left, receipt]) each.free();

  const [kite, other] = [new Pdf(pairs[0][0]), new Pdf(pairs[0][1])];
  assert.throws(() => kite.compare(other, "gpu"), /no GPU path/);
  for (const each of [kite, other]) each.free();
} finally {
  pdf.free();
  rmSync(tmp, { recursive: true, force: true });
}
