// PhotoWorks demo page: cleans photos in the browser with the wasm engine. Nothing is uploaded.
import init, { scrub } from './pkg/photoworks_wasm.js';
import { crc32, freeName, zip } from './zip.js';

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
const neutral = document.getElementById('neutral');
const status = document.getElementById('status');
const progress = document.getElementById('progress');
const results = document.getElementById('results');
const all = document.getElementById('all');
const clear = document.getElementById('clear');

const NO_ENGINE = 'The photo cleaner could not start in this browser. Reload the page to try again.';

// A .zip has to give each file a date. This is the earliest it can hold, so that it doesn't tell when the photos were
// cleaned or in which time zone.
const NO_DATE = new Date(1980, 0, 1);

let queue = Promise.resolve();
// What was chosen since the page was last empty: the files still to be cleaned, how many could not be, and the clean
// photos, each { own, plain, blob, crc, url, show }: the two names it can be saved under, and what puts the chosen one in
// its row. Clear starts a new one, and whatever was still queued for the old one is dropped.
let batch = newBatch();
let down = false;

const engine = init().catch((error) => {
  console.error(error);
  down = true;
  batch = newBatch();
  report();
});

// The name a clean photo is saved under, everywhere it is saved or named.
const saveName = (photo) => (neutral.checked ? photo.plain : photo.own);

function newBatch() {
  return { waiting: [], failed: 0, ready: [] };
}

// The status is the page's one live region, so a screen reader hears that cleaning started and how it ended.
// `doing`, the photo being cleaned, is only shown: a long batch would otherwise be read out name by name.
function say(message, { problem = false, doing = '' } = {}) {
  if (status.textContent !== message) status.textContent = message;
  status.classList.toggle('problem', problem);
  progress.textContent = doing;
}

// Offers every clean photo in one file, once none is waiting and there are at least two. The file only refers to the
// photos, so it is made at once and never outlives them. Returns why it could not be made, or ''.
function offerAll() {
  URL.revokeObjectURL(all.href);
  all.removeAttribute('href');
  let problem = '';
  if (batch.waiting.length === 0 && batch.ready.length > 1) {
    try {
      all.href = URL.createObjectURL(zip(batch.ready.map((photo) => ({ ...photo, name: saveName(photo) })), NO_DATE));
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

// Says how the batch is doing, what went wrong first. Call it whenever the batch changes.
function report() {
  const { waiting, failed, ready } = batch;
  const total = waiting.length + failed + ready.length;
  clear.hidden = total === 0;
  const unzipped = offerAll();
  if (down) return say(NO_ENGINE, { problem: true });
  if (total === 0) return say('');
  if (waiting.length > 0) {
    const at = total - waiting.length + 1;
    return say('Cleaning…', { doing: `${total > 1 ? `${at} of ${total}: ` : ''}${waiting[0].name || 'photo'}` });
  }

  const cleaned = `${ready.length} ${ready.length === 1 ? 'photo' : 'photos'} cleaned.`;
  if (failed === 0 && !unzipped) return say(`Done: ${cleaned}`);
  const parts = [];
  if (unzipped) parts.push(`Could not make one .zip file: ${unzipped}. Download the photos one by one.`);
  if (failed > 0) {
    const without = all.hidden ? '' : ` and ${failed === 1 ? 'is' : 'are'} not in the .zip file`;
    parts.push(`${failed} ${failed === 1 ? 'file was' : 'files were'} not cleaned${without}.`);
  }
  if (ready.length > 0) parts.push(cleaned);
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

// The names the next clean photo can be saved under. Its own is the file's, made free among the clean photos; one without
// an ending gets the format's. The plain one takes nothing from the file's name, its ending included, and counts the
// clean photos, which are cleaned in the order they were chosen.
function names(file, format) {
  const ending = `.${format === 'jpeg' ? 'jpg' : format}`;
  const [, stem, end] = /^(.*?)(\.[^.]+)?$/s.exec(file.name);
  return {
    own: freeName(stem || 'photo', end ?? ending, batch.ready.map(({ own }) => ({ name: own }))),
    plain: `photo-${batch.ready.length + 1}${ending}`,
  };
}

// Reads everything needed out of the wasm result, then releases it.
function clean(bytes) {
  const result = scrub(bytes);
  try {
    const out = result.bytes;
    return {
      blob: new Blob([out], { type: result.mime }),
      crc: crc32(out),
      format: result.format,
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

// `photo` is the clean one, unless `outcome` is an { error }.
function row(file, outcome, photo) {
  const item = el('li', 'row');
  const info = el('div', 'info');
  const title = file.name || photo?.own || 'photo';
  info.append(el('p', 'name', title));

  if (outcome.error) {
    const blank = el('div', 'noimg');
    blank.setAttribute('aria-hidden', 'true');
    item.append(blank, info);
    info.append(el('p', 'sizes', size(file.size)));
    info.append(el('p', 'problem', `Not cleaned: ${outcome.error}`));
    return item;
  }

  const preview = el('img');
  preview.src = photo.url;
  preview.width = 72;
  preview.height = 72;
  item.append(preview, info);

  const saved = el('p', 'sizes');
  info.append(saved);
  info.append(el('p', 'sizes', `${size(file.size)} → ${size(photo.blob.size)}`));
  if (outcome.location) info.append(el('p', 'badge', 'Location removed'));
  if (outcome.removed.length === 0) {
    info.append(el('p', 'nothing', 'Nothing to remove'));
  } else {
    info.append(removedList(outcome.removed));
  }

  const actions = el('div', 'actions');
  const download = el('a', 'button', 'Download');
  download.href = photo.url;
  actions.append(download);
  item.append(actions);

  photo.show = () => {
    const name = saveName(photo);
    preview.alt = `Preview of the clean ${name}`;
    saved.textContent = `Saves as ${name}`;
    saved.hidden = name === title;
    download.download = name;
    download.setAttribute('aria-label', `Download clean ${name}`);
  };
  photo.show();
  return item;
}

async function handle(file, mine) {
  await engine;
  if (mine !== batch) return;
  // Let the browser paint the status before the engine runs.
  await new Promise((resolve) => setTimeout(resolve));

  let outcome;
  try {
    outcome = clean(new Uint8Array(await file.arrayBuffer()));
  } catch (error) {
    outcome = { error: error?.message || String(error) };
  }
  if (mine !== batch) return;
  let photo;
  if (outcome.error) {
    batch.failed += 1;
  } else {
    const { blob, crc, format } = outcome;
    photo = { ...names(file, format), blob, crc, url: URL.createObjectURL(blob) };
    batch.ready.push(photo);
  }
  batch.waiting.shift();
  results.prepend(row(file, outcome, photo));
  report();
}

function add(files) {
  const list = Array.from(files ?? []);
  if (list.length === 0 || down) return;
  const mine = batch;
  mine.waiting.push(...list);
  report();
  for (const file of list) {
    queue = queue.then(() => handle(file, mine)).catch((error) => console.error(error));
  }
}

picker.addEventListener('change', () => {
  add(picker.files);
  picker.value = '';
});

// The photos already cleaned change too. Clear leaves the choice as it is.
neutral.addEventListener('change', () => {
  for (const photo of batch.ready) photo.show();
  report();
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
  for (const { url } of batch.ready) URL.revokeObjectURL(url);
}

clear.addEventListener('click', () => {
  results.replaceChildren();
  release();
  batch = newBatch();
  report();
  picker.focus();
});

window.addEventListener('pagehide', (event) => {
  if (!event.persisted) release();
});
