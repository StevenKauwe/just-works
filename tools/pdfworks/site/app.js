// PDFWorks demo page: reads a PDF in the browser. The wasm engine runs in worker.js. Nothing is uploaded.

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

const urls = new Set();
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
  if (data.id !== run || !job) return;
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
