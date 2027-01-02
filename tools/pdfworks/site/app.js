// PDFWorks demo page: reads, shrinks, redacts and compares PDFs, and makes scans searchable, in the browser. The wasm engine runs in worker.js. Nothing is uploaded.

const DOWN = 'The PDF reader could not start in this browser. Reload the page to try again.';

const drop = document.getElementById('drop');
const picker = document.getElementById('picker');
const status = document.getElementById('status');
const progress = document.getElementById('progress');
const progressBar = document.getElementById('progress-bar');
const progressLabel = document.getElementById('progress-label');
const summary = document.getElementById('summary');
const results = document.getElementById('results');
const downloadAll = document.getElementById('download');

const form = document.getElementById('redact');
const phrases = document.getElementById('phrases');
const reviewed = document.getElementById('reviewed');
const make = document.getElementById('make');
const save = document.getElementById('save');
const outcome = document.getElementById('outcome');

const searchForm = document.getElementById('search');
const read = document.getElementById('read');
const found = document.getElementById('found');
const reading = document.getElementById('reading');

const shrinkForm = document.getElementById('shrink');
const pictures = document.getElementById('pictures');
const pack = document.getElementById('pack');
const smaller = document.getElementById('smaller');
const saving = document.getElementById('saving');

const compareForm = document.getElementById('compare');
const newer = document.getElementById('newer');
const hold = document.getElementById('hold');
const marked = document.getElementById('marked');
const verdict = document.getElementById('verdict');
const changes = document.getElementById('changes');

const MOST_CHANGES = 200;

const urls = new Set();
let boxes = []; // { page, x, y, width, height } in points from the page's top left corner.
let texts = [];
let name = 'document';
let run = 0; // Raised on every new file. Answers for an older file are dropped.
let job = null; // The file being read: { total, shown, done, failed, device, started }.
let down = false;

// Spoken by screen readers: use it for the start, the finish and problems only.
function say(message, problem = false) {
  status.textContent = message;
  status.classList.toggle('problem', problem);
}

// Seen, not spoken: how many pages are ready.
function step(done, shown) {
  progress.hidden = false;
  progressBar.max = Math.max(shown, 1);
  progressBar.value = done;
  progressLabel.textContent = `Page ${done} of ${shown}`;
}

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function release() {
  for (const url of urls) URL.revokeObjectURL(url);
  urls.clear();
}

function count(n) {
  return `${n} ${n === 1 ? 'page' : 'pages'}`;
}

function deviceLine(device) {
  if (!device?.kind) return '';
  const threads = Number(device.threads) || 1;
  return `${String(device.kind).toUpperCase()}, ${threads} ${threads === 1 ? 'thread' : 'threads'}`;
}

function sizeLine(size) {
  const [width, height] = size ?? [];
  const real = (value) => Number.isFinite(value) && value > 0;
  return real(width) && real(height) ? `${Math.round(width)} × ${Math.round(height)} pt` : 'size unknown';
}

// Words under a form about the PDF it makes.
function told(where, message, problem = false) {
  where.textContent = message;
  where.classList.toggle('problem', problem);
}

// A new PDF to download.
function offer(link, bytes, filename) {
  const url = URL.createObjectURL(new Blob([bytes], { type: 'application/pdf' }));
  urls.add(url);
  link.href = url;
  link.download = filename;
  link.hidden = false;
}

// A new PDF made before the last change is out of date: take it away.
function withdraw(link, button, where) {
  if (link.href) {
    URL.revokeObjectURL(link.href);
    urls.delete(link.href);
    link.removeAttribute('href');
  }
  link.hidden = true;
  button.disabled = false;
  told(where, '');
}

const changed = () => withdraw(save, make, outcome);
const unsearched = () => withdraw(found, read, reading);
const resized = () => withdraw(smaller, pack, saving);

searchForm.addEventListener('submit', (event) => {
  event.preventDefault();
  unsearched();
  read.disabled = true;
  told(reading, 'Looking for scanned pages…');
  worker.postMessage({ id: run, search: true });
});

shrinkForm.addEventListener('submit', (event) => {
  event.preventDefault();
  resized();
  const dpi = Number(pictures.value);
  pack.disabled = true;
  told(saving, 'Making the smaller PDF…');
  worker.postMessage({ id: run, shrink: dpi ? { dpi } : { lossless: true } });
});
pictures.addEventListener('change', resized);

const uncompared = () => {
  withdraw(marked, hold, verdict);
  changes.replaceChildren();
};

compareForm.addEventListener('submit', async (event) => {
  event.preventDefault();
  uncompared();
  const file = newer.files[0];
  if (!file) {
    told(verdict, 'Choose the newer PDF first.', true);
    return;
  }
  hold.disabled = true;
  told(verdict, 'Comparing…');
  const mine = run;
  try {
    const bytes = await file.arrayBuffer();
    if (mine === run) worker.postMessage({ id: run, newer: bytes }, [bytes]);
  } catch (error) {
    if (mine !== run) return;
    hold.disabled = false;
    told(verdict, `Could not read this file: ${error?.message || String(error)}`, true);
  }
});
newer.addEventListener('change', uncompared);

// The pages something is on, as "page 3" or "pages 3 to 5".
function pagesOf(side) {
  const pages = side.boxes.map((box) => box.page + 1);
  const [first, last] = [Math.min(...pages), Math.max(...pages)];
  return first === last ? `page ${first}` : `pages ${first} to ${last}`;
}

const KINDS = { added: 'Added', removed: 'Removed', replaced: 'Replaced', moved: 'Moved', restyled: 'Looks different' };
const PARTS = { running: 'header or footer', figure: 'a picture or drawing', page: 'blank pages', paper: 'colour of the paper' };
const LOOKS = { size: 'size', turned: 'turned another way', shape: 'letters or font', colour: 'colour, or something over it', shows: 'seen in only one of the two' };

// One difference, in a line: what happened, where, and the words.
function changeLine(change) {
  const item = el('li');
  const looks = (change.looks ?? []).map((look) => LOOKS[look]).join(', ');
  const part = PARTS[change.part];
  const notes = [part, looks].filter(Boolean).join('; ');
  const where = change.old && change.new
    ? `${pagesOf(change.old)}, now ${pagesOf(change.new)}`
    : pagesOf(change.new ?? change.old);
  item.append(el('strong', '', KINDS[change.kind]), ` ${notes ? `(${notes}) ` : ''}on ${where}`);
  const short = (text) => (text.length > 300 ? `${text.slice(0, 300)}…` : text);
  const same = change.old?.text === change.new?.text;
  if (change.old?.text && !same) item.append(el('del', '', short(change.old.text)));
  if (change.new?.text) item.append(el(same ? 'span' : 'ins', '', short(change.new.text)));
  return item;
}

const SEEN = { pictures: 'pictures', drawings: 'drawings', patterns: 'patterns', glyphs: 'letters whose font does not say what they are' };

// What the verdict doesn't cover, by reason, with the pages of both PDFs.
function limits(notes, names = {}) {
  const pages = new Map();
  for (const note of notes) {
    for (const what of note.what) pages.set(what, (pages.get(what) ?? 0) + 1);
  }
  return [...pages].map(([what, n]) => `${names[what] ?? what} (${count(n)})`).join('; ');
}

function compared({ compared: report, marked: bytes }) {
  hold.disabled = false;
  if (bytes) offer(marked, bytes, `${name}-compared.pdf`);
  const found = report.changes.length;
  const parts = [{
    identical: 'The two files are the same, byte for byte.',
    same: 'No difference: every word and everything that shows is the same.',
    none_found: 'No difference found, but not everything could be read.',
    different: `${found} ${found === 1 ? 'difference' : 'differences'}.`,
  }[report.verdict]];
  if (report.only_seen.length) parts.push(`Compared only by how it looks, in both PDFs: ${limits(report.only_seen, SEEN)}.`);
  if (report.not_compared.length) parts.push(`Not compared: ${limits(report.not_compared)}.`);
  if (found > MOST_CHANGES) parts.push(`The first ${MOST_CHANGES} are below; the marked PDF has them all.`);
  told(verdict, parts.join(' '));
  changes.replaceChildren(...report.changes.slice(0, MOST_CHANGES).map(changeLine));
}

function bytesLine(bytes) {
  return bytes < 1e6 ? `${Math.max(1, Math.round(bytes / 1e3))} KB` : `${(bytes / 1e6).toFixed(1)} MB`;
}

function shrunk({ shrunk: bytes, report }) {
  pack.disabled = false;
  const left = Object.entries(report.left_alone).map(([why, n]) => `${n} (${why})`);
  const back = report.put_back ? ` Pictures put back as they were, because a page looked different: ${report.put_back}.` : '';
  const kept = (left.length ? ` Pictures it leaves alone: ${left.join(', ')}.` : '') + back;
  if (report.unchanged) {
    told(saving, `This PDF is already about as small as it gets here: ${bytesLine(report.bytes_in)}.${kept}`);
    return;
  }
  offer(smaller, bytes, `${name}-smaller.pdf`);
  const share = Math.max(1, Math.round((100 * report.bytes_out) / report.bytes_in));
  told(saving, `Done: ${bytesLine(report.bytes_in)} is now ${bytesLine(report.bytes_out)}, ${share}% of what it was.${kept}`);
}

const counted = (n, one, many) => `${n.toLocaleString('en')} ${n === 1 ? one : many}`;

// What became of the pages that got no words, and whether their words can be found now.
const LEFT = {
  text: 'left alone, as the text is real',
  hidden: 'left alone, with hidden text from before (how good it is wasn\'t checked)',
  empty: 'empty',
  already: 'with nothing to add',
  nothing: 'NOT searchable, as no words were found',
  unread: 'NOT searchable, as they could not be drawn to be read',
  too_large: 'NOT searchable, as drawing them takes too much memory',
};

// 1-based pages in short: "1 to 4, 7".
function pageList(pages) {
  const runs = [];
  for (const page of pages) {
    const last = runs.at(-1);
    if (last && last[1] === page - 1) last[1] = page;
    else runs.push([page, page]);
  }
  return runs.map(([a, b]) => (a === b ? a : `${a} to ${b}`)).join(', ');
}

function searchable({ searchable: bytes, report }) {
  read.disabled = false;
  const on = (outcome) => report.pages.flatMap((page, i) => (page.outcome === outcome ? [i + 1] : []));
  const sum = (key) => report.pages.reduce((total, page) => total + page[key], 0);
  const parts = [];
  if (report.unchanged) parts.push('Nothing was added to this PDF.');
  else {
    const grew = Math.max(1, Math.round((report.bytes_out - report.bytes_in) / 1e3));
    parts.push(`Done: ${counted(sum('words'), 'word', 'words')} added on ${count(on('added').length)}, in ${grew} KB.`);
    const unsure = sum('unsure');
    if (unsure) parts.push(`The reader was less than 97% sure of ${unsure} of them.`);
    offer(found, bytes, `${name}-searchable.pdf`);
  }
  if (sum('already')) parts.push(`${counted(sum('already'), 'word was', 'words were')} there as text already.`);
  for (const [outcome, says] of Object.entries(LEFT)) {
    const pages = on(outcome);
    if (pages.length) parts.push(`${pages.length === 1 ? 'Page' : 'Pages'} ${pageList(pages)}: ${says}.`);
  }
  const pictures = report.pages.flatMap((page, i) => (page.pictures_not_read ? [i + 1] : []));
  if (pictures.length) {
    parts.push(`The pictures on ${pictures.length === 1 ? 'page' : 'pages'} ${pageList(pictures)} were NOT read: words in them are not searchable.`);
  }
  told(reading, parts.join(' '));
}

// Drag across a page's picture to draw a box; press a box to remove it.
function drawable(picture, page, [width, height]) {
  const sheet = el('div', 'thumb sheet');
  sheet.append(picture);
  const at = (event) => {
    const frame = picture.getBoundingClientRect();
    const part = (value) => Math.min(Math.max(value, 0), 1);
    return [part((event.clientX - frame.left) / frame.width), part((event.clientY - frame.top) / frame.height)];
  };
  let from = null;
  let mark = null;
  const place = ([x, y]) => {
    const [left, top] = [Math.min(x, from[0]), Math.min(y, from[1])];
    const [w, h] = [Math.abs(x - from[0]), Math.abs(y - from[1])];
    Object.assign(mark.style, { left: `${left * 100}%`, top: `${top * 100}%`, width: `${w * 100}%`, height: `${h * 100}%` });
    return { page, x: left * width, y: top * height, width: w * width, height: h * height };
  };
  const drop = () => {
    mark?.remove();
    from = mark = null;
  };
  sheet.addEventListener('pointerdown', (event) => {
    if (event.button !== 0 || event.target.closest('.box')) return;
    from = at(event);
    mark = el('button', 'box');
    mark.type = 'button';
    mark.setAttribute('aria-label', `Remove this box on page ${page + 1}`);
    sheet.append(mark);
    sheet.setPointerCapture(event.pointerId);
    place(from);
  });
  sheet.addEventListener('pointermove', (event) => from && place(at(event)));
  sheet.addEventListener('pointercancel', drop);
  sheet.addEventListener('pointerup', (event) => {
    if (!from) return;
    const box = place(at(event));
    if (box.width < 2 || box.height < 2) {
      drop();
      return;
    }
    const button = mark;
    boxes.push(box);
    button.addEventListener('click', () => {
      boxes = boxes.filter((other) => other !== box);
      button.remove();
      changed();
    });
    from = mark = null;
    changed();
  });
  return sheet;
}

form.addEventListener('submit', (event) => {
  event.preventDefault();
  changed();
  const find = phrases.value.split('\n').map((line) => line.trim()).filter(Boolean);
  make.disabled = true;
  told(outcome, 'Making the new PDF…');
  worker.postMessage({ id: run, redact: { boxes, find, reviewed: reviewed.checked } });
});
for (const input of [phrases, reviewed]) input.addEventListener('input', changed);

function redacted({ redacted: bytes, report }) {
  offer(save, bytes, `${name}-redacted.pdf`);
  make.disabled = false;
  const places = report.pages.reduce((sum, page) => sum + page.boxes.length, 0);
  const left = report.pages.reduce((sum, page) => sum + page.words_left_out, 0);
  const parts = [`Done: ${places} ${places === 1 ? 'box' : 'boxes'} blacked out. Open the new PDF and check it before you share it.`];
  if (left) parts.push(`${left} words that don't clearly show on the page were left out of its text.`);
  const lost = new Set(report.pages.flatMap((page) => page.not_drawn));
  if (lost.size) parts.push(`Not in the new PDF: ${[...lost].join(', ')}.`);
  told(outcome, parts.join(' '));
}

// Builds one page's card. The heading comes first for screen readers; CSS puts the picture beside it.
function card(data) {
  const number = data.page + 1;
  const item = el('li', 'card');

  const failed = data.textError !== undefined;
  const text = failed ? '' : data.text;
  const blank = text.trim() === '';
  texts[data.page] = text;

  const head = el('div', 'head');
  const copy = el('button', 'button quiet', 'Copy text');
  copy.type = 'button';
  copy.disabled = blank;
  copy.setAttribute('aria-label', `Copy text of page ${number}`);
  copy.addEventListener('click', () => navigator.clipboard.writeText(text).then(
    () => say(`Copied the text of page ${number}.`),
    () => say('This browser did not allow copying. Select the text and copy it instead.', true),
  ));
  head.append(el('h2', '', `Page ${number}`), el('span', 'dims', sizeLine(data.size)), copy);

  let picture;
  if (data.png) {
    const url = URL.createObjectURL(new Blob([data.png], { type: 'image/png' }));
    urls.add(url);
    picture = el('img', 'thumb');
    picture.src = url;
    picture.alt = `Picture of page ${number}`;
    picture.width = data.width;
    picture.height = data.height;
    picture.draggable = false;
    if (data.size) picture = drawable(picture, data.page, data.size);
  } else {
    picture = el('p', 'thumb problem', `Could not draw this page: ${data.thumbError}`);
  }

  let body;
  if (failed) {
    body = el('p', 'text problem', `Could not read the text of this page: ${data.textError}`);
  } else {
    body = el('pre', blank ? 'text empty' : 'text', blank ? 'No text on this page.' : text);
    body.tabIndex = 0; // Lets the keyboard scroll a long page of text.
    body.setAttribute('aria-label', `Text of page ${number}`);
  }

  item.append(head, picture, body);
  return item;
}

function finish() {
  const { total, shown, failed, device, started } = job;
  const seconds = ((performance.now() - started) / 1000).toFixed(2);
  summary.textContent = [count(total), `${seconds} s`, device].filter(Boolean).join(' · ');
  downloadAll.hidden = !texts.some((text) => text.trim() !== '');
  form.hidden = false;
  searchForm.hidden = false;
  shrinkForm.hidden = false;
  compareForm.hidden = false;
  progress.hidden = true;
  const parts = [total > shown ? `Showing the first ${shown} of ${count(total)}.` : `Done: ${count(total)}.`];
  if (failed) parts.push(`${count(failed)} had a problem: see the page.`);
  say(parts.join(' '), failed > 0);
  job = null;
}

function engineFailed(error) {
  console.error(error);
  down = true;
  job = null;
  progress.hidden = true;
  say(DOWN, true);
}

const worker = new Worker('./worker.js', { type: 'module' });
worker.addEventListener('error', (event) => engineFailed(event.message || event));
worker.addEventListener('message', ({ data }) => {
  if (data.fatal) {
    engineFailed(data.fatal);
    return;
  }
  if (data.id !== run) return;
  if (data.redacted) {
    redacted(data);
    return;
  }
  if (data.redactError !== undefined) {
    make.disabled = false;
    told(outcome, `No PDF was made: ${data.redactError}.`, true);
    return;
  }
  if (data.reading !== undefined) {
    if (data.of) told(reading, `Reading the scanned pages: ${data.reading} of ${data.of} done…`);
    return;
  }
  if (data.searchable) {
    searchable(data);
    return;
  }
  if (data.searchError !== undefined) {
    read.disabled = false;
    told(reading, `No PDF was made: ${data.searchError}.`, true);
    return;
  }
  if (data.shrunk) {
    shrunk(data);
    return;
  }
  if (data.shrinkError !== undefined) {
    pack.disabled = false;
    told(saving, `No PDF was made: ${data.shrinkError}.`, true);
    return;
  }
  if (data.compared) {
    compared(data);
    return;
  }
  if (data.compareError !== undefined) {
    hold.disabled = false;
    told(verdict, `Could not compare these: ${data.compareError}.`, true);
    return;
  }
  if (!job) return;
  if (data.error !== undefined) {
    job = null;
    progress.hidden = true;
    say(`Could not read this PDF: ${data.error}`, true);
  } else if (data.total !== undefined) {
    job.total = data.total;
    job.shown = data.shown;
    step(0, data.shown);
  } else if (data.page !== undefined) {
    results.append(card(data));
    job.done += 1;
    if (data.textError !== undefined || data.thumbError !== undefined) job.failed += 1;
    job.device ||= deviceLine(data.device);
    step(job.done, job.shown);
  } else if (data.done) {
    finish();
  }
});

async function load(file) {
  if (!file) return;
  if (down) {
    say(DOWN, true);
    return;
  }
  const mine = ++run;
  release();
  texts = [];
  boxes = [];
  form.hidden = true;
  form.reset();
  changed();
  searchForm.hidden = true;
  unsearched();
  shrinkForm.hidden = true;
  resized();
  compareForm.hidden = true;
  compareForm.reset();
  uncompared();
  results.replaceChildren();
  summary.textContent = '';
  downloadAll.hidden = true;
  progress.hidden = true;
  name = (file.name || 'document').replace(/\.pdf$/i, '');
  say(`Reading ${file.name || 'the PDF'}…`);
  job = { total: 0, shown: 0, done: 0, failed: 0, device: '', started: performance.now() };

  let bytes;
  try {
    bytes = await file.arrayBuffer();
  } catch (error) {
    if (mine === run) {
      job = null;
      say(`Could not read this file: ${error?.message || String(error)}`, true);
    }
    return;
  }
  if (mine !== run || down) return;
  worker.postMessage({ id: mine, bytes }, [bytes]);
}

downloadAll.addEventListener('click', () => {
  // Pages are separated by a line holding a form feed.
  const all = Array.from(texts, (text) => text ?? '').join('\n\f\n');
  const url = URL.createObjectURL(new Blob([all], { type: 'text/plain;charset=utf-8' }));
  const link = el('a');
  link.href = url;
  link.download = `${name}.txt`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
});

picker.addEventListener('change', () => {
  load(picker.files[0]);
  picker.value = '';
});

// Accept a drop anywhere on the page, so a near miss does not navigate away from it.
let depth = 0;
for (const type of ['dragenter', 'dragover', 'dragleave', 'drop']) {
  window.addEventListener(type, (event) => {
    if (!Array.from(event.dataTransfer?.types ?? []).includes('Files')) return;
    if (type !== 'dragleave') event.preventDefault();
    if (type === 'dragover') event.dataTransfer.dropEffect = 'copy';
    else depth = type === 'dragenter' ? depth + 1 : type === 'dragleave' ? Math.max(0, depth - 1) : 0;
    drop.classList.toggle('over', depth > 0);
    if (type === 'drop') load(event.dataTransfer.files[0]);
  });
}

window.addEventListener('pagehide', (event) => {
  if (!event.persisted) release();
});
