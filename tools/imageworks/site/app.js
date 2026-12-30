// ImageWorks demo page: makes photos ready for the web in the browser. The wasm engine runs in worker.js.
// Nothing is uploaded.
import { zip } from './zip.js';

const DOWN = 'ImageWorks could not start in this browser. Reload the page to try again.';
const PROFILE = {
  kept: 'Colour profile kept',
  none: 'No colour profile in this picture',
  dropped: 'Colour profile left out',
};

const drop = document.getElementById('drop');
const picker = document.getElementById('picker');
const controls = document.getElementById('controls');
const side = document.getElementById('side');
const presets = Array.from(controls.querySelectorAll('[data-side]'));
const quality = document.getElementById('quality');
const qualityValue = document.getElementById('quality-value');
const qualityRow = document.getElementById('quality-row');
const target = document.getElementById('target');
const targetRow = document.getElementById('target-row');
const fixedRow = document.getElementById('fixed-row');
const status = document.getElementById('status');
const progress = document.getElementById('progress');
const results = document.getElementById('results');
const all = document.getElementById('all');
const clear = document.getElementById('clear');

// One entry per chosen file: { file, row, ready, stale, result }. `ready` is the prepared picture, { name, blob, crc,
// url }, or null. `stale` means the file still has to be sent to the engine; `result` is 'waiting', 'ready', 'loose'
// (ready, but not as close to the original as asked) or 'failed'.
let items = [];
let running = false;
let down = false;

// One worker, one picture at a time: `answer` settles the request that is out.
const worker = new Worker('./worker.js', { type: 'module' });
let answer = null;
let sent = 0;

function engineFailed(error) {
  console.error(error);
  down = true;
  answer?.({ error: DOWN });
  for (const item of items) {
    item.stale = false;
    show(item, { error: DOWN });
  }
  report();
}

worker.addEventListener('message', ({ data }) => {
  if (data.fatal) engineFailed(data.fatal);
  else if (data.id === sent) answer?.(data);
});
worker.addEventListener('error', (event) => engineFailed(event.message || event));

function prepare(buffer, { side: box, format, quality: q }) {
  return new Promise((resolve) => {
    answer = resolve;
    sent += 1;
    worker.postMessage({ id: sent, bytes: buffer, maxWidth: box, maxHeight: box, format, quality: q }, [buffer]);
  });
}

// The status is the page's one live region, so a screen reader hears that preparing started and how it ended.
// `doing`, the photo being prepared, is only shown: a long batch would otherwise be read out name by name.
function say(message, { problem = false, doing = '' } = {}) {
  if (status.textContent !== message) status.textContent = message;
  status.classList.toggle('problem', problem);
  progress.textContent = doing;
}

// Offers every prepared picture in one file, once none is waiting and there are at least two. The file only refers to
// the pictures, so it is made at once and never outlives them. Returns why it could not be made, or ''.
function offerAll() {
  URL.revokeObjectURL(all.href);
  all.removeAttribute('href');
  const ready = items.some((item) => item.result === 'waiting') ? [] : items.map((item) => item.ready).filter(Boolean);
  let problem = '';
  if (ready.length > 1) {
    try {
      all.href = URL.createObjectURL(zip(ready));
    } catch (error) {
      console.error(error);
      problem = error?.message || String(error);
    }
  }
  const gone = !all.hasAttribute('href');
  // Focus must not vanish with the link.
  if (gone && document.activeElement === all) picker.focus({ preventScroll: true });
  all.hidden = gone;
  return problem;
}

// Says how the photos on the page are doing, what went wrong first. Call it whenever the list changes.
function report() {
  clear.hidden = items.length === 0;
  const unzipped = offerAll();
  if (down) return say(DOWN, { problem: true });
  if (items.length === 0) return say('');

  const count = (result) => items.filter((item) => item.result === result).length;
  const waiting = count('waiting');
  if (waiting > 0) {
    const at = items.length - waiting + 1;
    const next = items.find((item) => item.result === 'waiting');
    return say('Preparing…', { doing: `${items.length > 1 ? `${at} of ${items.length}: ` : ''}${next.file.name || 'photo'}` });
  }

  const [ready, loose, failed] = ['ready', 'loose', 'failed'].map(count);
  const photos = (n, more = '') => `${n} ${more}${n === 1 ? 'photo' : 'photos'}`;
  if (loose + failed === 0 && !unzipped) return say(`Done: ${photos(ready)} ready.`);
  const parts = [];
  if (unzipped) parts.push(`Could not make one .zip file: ${unzipped}. Download the photos one by one.`);
  if (failed > 0) {
    const without = all.hidden ? '' : ` and ${failed === 1 ? 'is' : 'are'} not in the .zip file`;
    parts.push(`${failed} ${failed === 1 ? 'file was' : 'files were'} not prepared${without}.`);
  }
  if (loose > 0) parts.push(`${photos(loose)} ${loose === 1 ? 'is' : 'are'} ready, but not as close to the original as you asked.`);
  if (ready > 0) parts.push(`${photos(ready, loose > 0 ? 'more ' : '')} ready.`);
  say(parts.join(' '), { problem: true });
}

function size(bytes) {
  if (bytes < 1000) return `${bytes} B`;
  const units = ['kB', 'MB', 'GB'];
  let value = bytes;
  let unit = -1;
  do {
    value /= 1000;
    unit += 1;
  } while (value >= 999.5 && unit < units.length - 1);
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function settings() {
  const wanted = Math.round(Number(side.value));
  return {
    side: Math.min(16384, Math.max(16, Number.isFinite(wanted) && wanted > 0 ? wanted : 2048)),
    format: controls.elements.format.value,
    quality: controls.elements.mode.value === 'target' ? { target: target.value } : Number(quality.value),
  };
}

// Shows the controls as they will be used: a tidy number, the matching preset, quality only for the formats that have one.
function syncControls() {
  const now = settings();
  side.value = now.side;
  for (const button of presets) button.setAttribute('aria-pressed', String(Number(button.dataset.side) === now.side));
  qualityValue.textContent = quality.value;
  qualityRow.disabled = now.format === 'png' || now.format === 'webp-lossless';
  qualityRow.classList.toggle('off', qualityRow.disabled);
  targetRow.hidden = typeof now.quality === 'number';
  fixedRow.hidden = !targetRow.hidden;
}

// Mac and Windows disks take names that differ only in case, or in how an accent is spelled, for the same file.
const sameFile = (name) => name.normalize('NFC').toUpperCase();

// "<base>-web.<ext>", with -2, -3… when another row already has that name. What Windows refuses in a name, and a dot
// that would hide the file, become "_", as browsers do when they save: nothing does that for a name inside a .zip.
function outputName(item, format) {
  const base = (item.file.name || '')
    .replace(/\.[^./\\]*$/, '')
    .replace(/^\.|[\\/:*?"<>|\p{Cc}\p{Cs}]/gu, '_') || 'photo';
  const ext = { jpeg: 'jpg', 'webp-lossless': 'webp' }[format] ?? format;
  const taken = new Set(items.filter((other) => other !== item && other.ready).map((other) => sameFile(other.ready.name)));
  let name = `${base}-web.${ext}`;
  for (let n = 2; taken.has(sameFile(name)); n += 1) name = `${base}-web-${n}.${ext}`;
  return name;
}

function device(ran) {
  if (!ran?.kind) return '';
  const threads = ran.threads ? `, ${ran.threads} ${ran.threads === 1 ? 'thread' : 'threads'}` : '';
  return `${String(ran.kind).toUpperCase()}${threads}`;
}

// What the quality search found, in words. Nothing for a fixed quality or an exact format.
function chosen({ quality: q, score, targetMet }) {
  if (score === undefined) return '';
  const close = `scores ${score.toFixed(1)} of 100 for closeness`;
  return targetMet
    ? `Quality ${q} is enough: ${close}`
    : `Not as close as you asked, even at quality ${q}: ${close}. Try another format.`;
}

function change(before, after) {
  if (before <= 0 || after === before) return 'same size';
  const percent = Math.round((Math.abs(before - after) / before) * 100);
  return `${percent}% ${after < before ? 'smaller' : 'larger'}`;
}

function release(item) {
  if (item.ready) URL.revokeObjectURL(item.ready.url);
  item.ready = null;
}

// Fills a file's row. `outcome` is { waiting }, { error } or a prepared picture.
function show(item, outcome) {
  const name = item.file.name || 'photo';
  const info = el('div', 'info');
  info.append(el('p', 'name', name));
  release(item);
  item.result = 'ready';
  if (outcome.waiting) item.result = 'waiting';
  else if (outcome.error) item.result = 'failed';
  else if (outcome.targetMet === false) item.result = 'loose';

  if (outcome.waiting || outcome.error) {
    const blank = el('div', 'noimg');
    blank.setAttribute('aria-hidden', 'true');
    info.append(el('p', 'sizes', size(item.file.size)));
    info.append(outcome.error ? el('p', 'problem', `Not prepared: ${outcome.error}`) : el('p', 'note', 'Waiting…'));
    item.row.replaceChildren(blank, info);
    return;
  }

  const blob = new Blob([outcome.bytes], { type: outcome.mime });
  const url = URL.createObjectURL(blob);
  const saveAs = outputName(item, outcome.format);
  item.ready = { name: saveAs, blob, crc: outcome.crc, url };

  const preview = el('img');
  preview.src = url;
  preview.alt = `Preview of ${saveAs}`;
  preview.width = 72;
  preview.height = 72;

  const before = item.file.size;
  const after = outcome.bytes.byteLength;
  info.append(el('p', 'sizes', `${outcome.sourceWidth} × ${outcome.sourceHeight} → ${outcome.width} × ${outcome.height} pixels`));
  const weight = el('p', 'sizes', `${size(before)} → ${size(after)} `);
  weight.append(el('span', after < before ? 'saved' : '', after < before ? change(before, after) : `(${change(before, after)})`));
  info.append(weight);
  const how = chosen(outcome);
  if (how) info.append(el('p', outcome.targetMet === false ? 'problem' : 'note', how));
  info.append(el('p', 'note', PROFILE[outcome.profile] ?? PROFILE.none));
  const ran = device(outcome.device);
  if (ran) info.append(el('p', 'note device', ran));

  const actions = el('div', 'actions');
  const download = el('a', 'button', 'Download');
  download.href = url;
  download.download = saveAs;
  download.setAttribute('aria-label', `Download ${saveAs}`);
  actions.append(download);
  item.row.replaceChildren(preview, info, actions);
}

// Works through every file that is new or whose settings changed, one at a time.
async function run() {
  if (running || down) return;
  running = true;
  try {
    let item;
    while (!down && (item = items.find((entry) => entry.stale))) {
      item.stale = false;
      const now = settings();
      let outcome;
      try {
        outcome = await prepare(await item.file.arrayBuffer(), now);
      } catch (error) {
        outcome = { error: error?.message || String(error) };
      }
      // Skip the answer if the engine failed, the file was cleared or the settings changed meanwhile.
      if (down || !items.includes(item) || item.stale) continue;
      show(item, outcome);
      report();
    }
  } finally {
    running = false;
  }
}

function add(files) {
  const list = Array.from(files ?? []);
  if (list.length === 0) return;
  for (const file of list) {
    const item = { file, row: el('li', 'row'), ready: null, stale: !down };
    show(item, down ? { error: DOWN } : { waiting: true });
    items.push(item);
    results.prepend(item.row);
  }
  report();
  run();
}

function rerun() {
  syncControls();
  if (down) return;
  // Results made with the old settings go at once, so no row offers a stale download.
  for (const item of items) {
    item.stale = true;
    show(item, { waiting: true });
  }
  report();
  run();
}

for (const button of presets) {
  button.addEventListener('click', () => {
    side.value = button.dataset.side;
    rerun();
  });
}
// `change` fires when a number is committed, a format is picked or the slider is let go.
controls.addEventListener('change', rerun);
quality.addEventListener('input', () => { qualityValue.textContent = quality.value; });
controls.addEventListener('submit', (event) => event.preventDefault());
syncControls();

picker.addEventListener('change', () => {
  add(picker.files);
  picker.value = '';
});

function hasFiles(event) {
  return Array.from(event.dataTransfer?.types ?? []).includes('Files');
}

// Accept a drop anywhere on the page, so a near miss does not navigate away from it.
let depth = 0;
window.addEventListener('dragenter', (event) => {
  if (!hasFiles(event)) return;
  event.preventDefault();
  depth += 1;
  drop.classList.add('over');
});
window.addEventListener('dragover', (event) => {
  if (!hasFiles(event)) return;
  event.preventDefault();
  event.dataTransfer.dropEffect = 'copy';
});
window.addEventListener('dragleave', (event) => {
  if (!hasFiles(event)) return;
  depth = Math.max(0, depth - 1);
  if (depth === 0) drop.classList.remove('over');
});
window.addEventListener('drop', (event) => {
  if (!hasFiles(event)) return;
  event.preventDefault();
  depth = 0;
  drop.classList.remove('over');
  add(event.dataTransfer.files);
});

window.addEventListener('paste', (event) => {
  const files = event.clipboardData?.files;
  if (!files || files.length === 0) return;
  event.preventDefault();
  add(files);
});

clear.addEventListener('click', () => {
  items.forEach(release);
  items = [];
  results.replaceChildren();
  report();
  picker.focus();
});

window.addEventListener('pagehide', (event) => {
  if (!event.persisted) items.forEach(release);
});
