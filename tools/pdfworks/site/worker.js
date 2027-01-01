// PDFWorks worker: runs the wasm engine off the page's thread. It keeps the current PDF open and sends each
// page back as soon as it is ready. A newer file stops the older run. A message with `redact` asks for a new PDF
// without what it names, one with `shrink` for a smaller one, and one with `newer` for what is different in that file.
import init, { Pdf } from './pkg/pdfworks_wasm.js';

const MAX_PAGES = 200;
const THUMB = 640;

const words = (error) => error?.message || String(error);

// If the engine cannot load, say so once now and again for every request.
const ready = init().then(
  () => null,
  (error) => {
    const fatal = words(error);
    self.postMessage({ fatal });
    return fatal;
  },
);

let current = 0; // The id of the newest file. A run with an older id stops.
let pdf = null; // The open PDF of the newest file.

// One page: its size, text and picture. A part that fails is reported in its own error field.
function page(id, index) {
  const out = { id, page: index };
  const transfer = [];
  try {
    const [width, height] = pdf.size(index);
    out.size = [width, height];
  } catch {
    out.size = null;
  }
  try {
    out.text = pdf.text(index);
  } catch (error) {
    out.textError = words(error);
  }
  let thumb;
  try {
    thumb = pdf.thumbnail(index, THUMB, THUMB, 'auto');
    const png = thumb.png;
    out.png = png.buffer;
    out.width = thumb.width;
    out.height = thumb.height;
    out.device = { ...thumb.device };
    transfer.push(png.buffer);
  } catch (error) {
    out.thumbError = words(error);
  } finally {
    thumb?.free();
  }
  self.postMessage(out, transfer);
}

// What is different in the newer PDF, and the PDF that shows it, if anything is.
function compare(id, bytes) {
  let newer;
  let found;
  try {
    newer = new Pdf(new Uint8Array(bytes));
    found = pdf.compare(newer, 'auto');
    const marked = found.pdf;
    self.postMessage({ id, compared: found.report, marked: marked?.buffer }, marked ? [marked.buffer] : []);
  } catch (error) {
    self.postMessage({ id, compareError: words(error) });
  } finally {
    found?.free();
    newer?.free();
  }
}

// A new PDF, sent as `done`, or why there is none, as `failed`.
function make(id, job, done, failed) {
  let made;
  try {
    made = job();
    const bytes = made.pdf;
    self.postMessage({ id, [done]: bytes.buffer, report: made.report, device: made.device }, [bytes.buffer]);
  } catch (error) {
    self.postMessage({ id, [failed]: words(error) });
  } finally {
    made?.free();
  }
}

self.addEventListener('message', async ({ data }) => {
  const { id, bytes } = data;
  if (data.redact || data.shrink || data.newer) {
    if (id !== current || !pdf) return;
    if (data.newer) compare(id, data.newer);
    else if (data.redact) make(id, () => pdf.redact(data.redact, 'auto'), 'redacted', 'redactError');
    else make(id, () => pdf.shrink(data.shrink, 'auto'), 'shrunk', 'shrinkError');
    return;
  }
  current = id;
  const fatal = await ready;
  if (id !== current) return;
  if (fatal) {
    self.postMessage({ id, error: fatal, fatal });
    return;
  }
  pdf?.free();
  pdf = null;
  let total;
  try {
    pdf = new Pdf(new Uint8Array(bytes));
    total = pdf.pages;
  } catch (error) {
    self.postMessage({ id, error: words(error) });
    return;
  }
  const shown = Math.min(total, MAX_PAGES);
  self.postMessage({ id, total, shown });
  for (let index = 0; index < shown; index += 1) {
    // Let a newer file's message in between pages.
    await new Promise((resolve) => setTimeout(resolve));
    if (id !== current) return;
    try {
      page(id, index);
    } catch (error) {
      self.postMessage({ id, page: index, size: null, textError: words(error), thumbError: words(error) });
    }
  }
  self.postMessage({ id, done: true });
});
