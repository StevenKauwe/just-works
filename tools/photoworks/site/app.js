// PhotoWorks demo page: cleans photos in the browser with the wasm engine. Nothing is uploaded.
import init, { scrub } from './pkg/photoworks_wasm.js';

const WORDS = {
  exif: 'camera details (Exif)',
  xmp: 'editing details (XMP)',
  iptc: 'captions and names (IPTC)',
  comment: 'comments',
  thumbnail: 'a hidden thumbnail',
  text: 'text notes',
  time: 'a saved time',
  'after-end': 'data hidden after the picture',
  other: 'other hidden data',
};

const drop = document.getElementById('drop');
const picker = document.getElementById('picker');
const status = document.getElementById('status');
const progress = document.getElementById('progress');
const results = document.getElementById('results');
const clear = document.getElementById('clear');

const NO_ENGINE = 'The photo cleaner could not start in this browser. Reload the page to try again.';

const urls = new Set();
let queue = Promise.resolve();
// What the list on the page adds up to. Clear starts a new one, and whatever was still queued for the old one is dropped.
let batch = newBatch();

const engine = init().then(
  () => true,
  (error) => {
    console.error(error);
    say(NO_ENGINE, { problem: true });
    return false;
  },
);

function newBatch() {
  return { total: 0, cleaned: 0, failed: 0 };
}

// The status is the page's one live region, so a screen reader hears that cleaning started and how it ended.
// `doing`, the photo being cleaned, is only shown: a long batch would otherwise be read out name by name.
function say(message, { problem = false, doing = '' } = {}) {
  if (status.textContent !== message) status.textContent = message;
  status.classList.toggle('problem', problem);
  progress.textContent = doing;
}

function sayResult({ cleaned, failed }) {
  const done = `${cleaned} ${cleaned === 1 ? 'photo' : 'photos'} cleaned.`;
  if (failed === 0) return say(`Done: ${done}`);
  const missed = `${failed} ${failed === 1 ? 'file was' : 'files were'} not cleaned.`;
  say(cleaned === 0 ? missed : `${missed} ${done}`, { problem: true });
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

function extension(format) {
  return format === 'jpeg' ? 'jpg' : format;
}

// Reads everything needed out of the wasm result, then releases it.
function clean(bytes) {
  const result = scrub(bytes);
  try {
    return {
      bytes: result.bytes,
      format: result.format,
      mime: result.mime,
      location: result.location,
      removed: Array.from(result.removed, (item) => ({ kind: item.kind, bytes: Number(item.bytes) })),
    };
  } finally {
    result.free();
  }
}

function removedList(removed) {
  const totals = new Map();
  for (const { kind, bytes } of removed) {
    const key = kind in WORDS ? kind : 'other';
    totals.set(key, (totals.get(key) ?? 0) + bytes);
  }
  const list = el('ul', 'removed');
  list.setAttribute('aria-label', 'Removed');
  for (const [kind, bytes] of totals) {
    const item = el('li', '', `${WORDS[kind]} `);
    item.append(el('span', '', size(bytes)));
    list.append(item);
  }
  return list;
}

function row(name, before, outcome) {
  const item = el('li', 'row');
  const info = el('div', 'info');
  info.append(el('p', 'name', name));

  if (outcome.error) {
    const blank = el('div', 'noimg');
    blank.setAttribute('aria-hidden', 'true');
    item.append(blank, info);
    info.append(el('p', 'sizes', size(before)));
    info.append(el('p', 'problem', `Not cleaned: ${outcome.error}`));
    return item;
  }

  const url = URL.createObjectURL(new Blob([outcome.bytes], { type: outcome.mime }));
  urls.add(url);
  item.dataset.url = url;

  const preview = el('img');
  preview.src = url;
  preview.alt = `Preview of the clean ${name}`;
  preview.width = 72;
  preview.height = 72;
  item.append(preview, info);

  info.append(el('p', 'sizes', `${size(before)} → ${size(outcome.bytes.length)}`));
  if (outcome.location) info.append(el('p', 'badge', 'Location removed'));
  if (outcome.removed.length === 0) {
    info.append(el('p', 'nothing', 'Nothing to remove'));
  } else {
    info.append(removedList(outcome.removed));
  }

  const actions = el('div', 'actions');
  const download = el('a', 'button', 'Download');
  download.href = url;
  download.download = name;
  download.setAttribute('aria-label', `Download clean ${name}`);
  actions.append(download);
  item.append(actions);
  return item;
}

async function handle(file, mine) {
  if (mine !== batch) return;
  const at = mine.cleaned + mine.failed + 1;
  say('Cleaning…', { doing: `${mine.total > 1 ? `${at} of ${mine.total}: ` : ''}${file.name || 'photo'}` });
  if (!(await engine)) {
    batch = newBatch();
    say(NO_ENGINE, { problem: true });
    return;
  }
  // Let the browser paint the status before the engine runs.
  await new Promise((resolve) => setTimeout(resolve));

  let outcome;
  try {
    const bytes = new Uint8Array(await file.arrayBuffer());
    outcome = clean(bytes);
  } catch (error) {
    outcome = { error: error?.message || String(error) };
  }
  if (mine !== batch) return;
  const name = file.name || `photo.${outcome.format ? extension(outcome.format) : 'jpg'}`;
  results.prepend(row(name, file.size, outcome));
  clear.hidden = false;
  mine[outcome.error ? 'failed' : 'cleaned'] += 1;
  if (mine.cleaned + mine.failed === mine.total) sayResult(mine);
}

function add(files) {
  const list = Array.from(files ?? []);
  if (list.length === 0) return;
  const mine = batch;
  mine.total += list.length;
  for (const file of list) {
    queue = queue.then(() => handle(file, mine)).catch((error) => console.error(error));
  }
}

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

function release() {
  for (const url of urls) URL.revokeObjectURL(url);
  urls.clear();
}

clear.addEventListener('click', () => {
  results.replaceChildren();
  release();
  clear.hidden = true;
  batch = newBatch();
  say('');
  picker.focus();
});

window.addEventListener('pagehide', (event) => {
  if (!event.persisted) release();
});
