// PDFWorks worker: runs the wasm engine off the page's thread. It keeps the current PDF open and sends each
// page back as soon as it is ready. A newer file stops the older run. A message with `redact` asks for a new PDF
// without what it names, one with `shrink` for a smaller one, one with `search` for one whose scans are searchable, and
// one with `newer` for what is different in that file.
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

// Workers that read scans. Each holds the networks and a page, some hundred megabytes, so there are at most four, and none
// before one is needed.
const MOST_READERS = Math.max(1, Math.min(4, Math.floor((navigator.hardwareConcurrency || 2) / 2)));
const readers = [];
let busy = false; // Whether they are reading for somebody.

function dismiss() {
  for (const reader of readers.splice(0)) reader.terminate();
  busy = false;
}

function readWith(reader, page, scan) {
  return new Promise((resolve, reject) => {
    reader.onmessage = ({ data }) => (data.read ? resolve(data.read) : reject(new Error(data.error)));
    reader.onerror = (event) => reject(new Error(event.message || 'the reader could not start'));
    const { width, height, rgba } = scan;
    reader.postMessage({ page, width, height, rgba }, [rgba.buffer]);
  });
}

// The same PDF with the words of its scans on them. Each reader takes the next page as soon as it is free.
async function search(id) {
  const read = [];
  busy = true;
  try {
    const unread = [...pdf.unread()];
    let next = 0;
    self.postMessage({ id, reading: 0, of: unread.length });
    while (readers.length < Math.min(MOST_READERS, unread.length)) {
      readers.push(new Worker(new URL('./reader.js', import.meta.url), { type: 'module' }));
    }
    await Promise.all(readers.map(async (reader) => {
      while (next < unread.length) {
        const page = unread[next];
        next += 1;
        let scan;
        try {
          scan = pdf.scan(page);
        } catch (error) {
          if (error instanceof WebAssembly.RuntimeError) throw error;
          continue; // It can't be drawn. The others can still be read, and the report says of this one that it wasn't.
        }
        const words = await readWith(reader, page, scan);
        scan.free();
        read.push(words);
        self.postMessage({ id, reading: read.length, of: unread.length });
      }
    }));
  } catch (error) {
    dismiss(); // Perhaps one is still reading, or can't any more.
    self.postMessage({ id, searchError: words(error) });
    return;
  }
  busy = false;
  make(id, () => pdf.searchable(read, 'auto'), 'searchable', 'searchError');
}

self.addEventListener('message', async ({ data }) => {
  const { id, bytes } = data;
  if (data.redact || data.shrink || data.search || data.newer) {
    if (id !== current || !pdf) return;
    if (data.newer) compare(id, data.newer);
    else if (data.search) search(id);
    else if (data.redact) make(id, () => pdf.redact(data.redact, 'auto'), 'redacted', 'redactError');
    else make(id, () => pdf.shrink(data.shrink, 'auto'), 'shrunk', 'shrinkError');
    return;
  }
  current = id;
  if (busy) dismiss(); // What they read is for the older file, and nobody waits for it now.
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
