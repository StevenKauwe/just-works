// CutoutWorks demo page: cuts out a photo's subject in the browser. The engine runs in worker.js. Nothing is uploaded.

const at = (id) => document.getElementById(id);
const [drop, picker, status, summary, bar, result] = ['drop', 'picker', 'status', 'summary', 'bar', 'result'].map(at);
const [first, agree, detail] = ['first', 'fetch', 'detail'].map(at);
const [photo, cutout, behind, save, saveMask] = ['photo', 'cutout', 'behind', 'save', 'save-mask'].map(at);

let run = 0; // Raised on every new file. Answers for an older file are dropped.
let file = null;
let loaded = false;
let down = '';
let urls = [];

function say(message, problem = false) {
  status.textContent = message;
  status.classList.toggle('problem', problem);
}

// What it is waiting for with a photo chosen.
let waiting = 'Loading the network…';

const cutting = () => say(`Cutting out ${file.name || 'the photo'}…`);

function fail(message) {
  console.error(message);
  down = `The engine stopped: ${message}. Reload the page to try again.`;
  say(down, true);
}

const worker = new Worker(`./worker.js${location.search}`, { type: 'module' });
worker.addEventListener('error', (event) => fail(event.message || 'the worker failed'));
worker.addEventListener('message', ({ data }) => {
  if (data.fatal) return fail(data.fatal);
  if (data.fetches) {
    first.hidden = false;
    waiting = 'The network has to be fetched first: see below.';
    if (file) say(waiting);
    return;
  }
  if (data.percent !== undefined) {
    waiting = `Fetching the network, once: ${data.percent}%`;
    return say(waiting);
  }
  if (data.ready) {
    loaded = true;
    if (!file) say('Ready.');
    if (file) cutting();
    return;
  }
  if (data.id !== run) return;
  if (data.error) return say(`Could not cut this out: ${data.error}`, true);
  for (const url of urls) URL.revokeObjectURL(url);
  const png = (bytes) => new Blob([bytes], { type: 'image/png' });
  urls = [file, png(data.image), png(data.mask)].map((blob) => URL.createObjectURL(blob));
  [photo.src, cutout.src] = urls;
  [, save.href, saveMask.href] = urls;
  const { kind, threads } = data.device;
  const ran = kind === 'gpu' ? 'GPU' : `CPU, ${threads} ${threads === 1 ? 'thread' : 'threads'}`;
  summary.textContent = `${data.width} × ${data.height} · ${(data.ms / 1000).toFixed(2)} s · ${ran}`;
  bar.hidden = false;
  result.hidden = false;
  say('Done.');
});

async function load(next) {
  if (!next) return;
  if (down) return say(down, true);
  const id = ++run;
  file = next;
  bar.hidden = true;
  result.hidden = true;
  if (loaded) cutting();
  else say(waiting);
  try {
    const bytes = await next.arrayBuffer();
    if (id === run) worker.postMessage({ id, bytes, size: Number(detail.value) || undefined }, [bytes]);
  } catch (error) {
    if (id === run) say(`Could not open this file: ${error.message}`, true);
  }
}

agree.addEventListener('click', () => {
  first.hidden = true;
  worker.postMessage({ fetch: true });
});

detail.addEventListener('change', () => load(file));

behind.addEventListener('change', () => {
  cutout.className = behind.value;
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

window.addEventListener('paste', (event) => {
  const files = Array.from(event.clipboardData?.files ?? []);
  if (files.length === 0) return;
  event.preventDefault();
  const pasted = files.find(({ type }) => type.startsWith('image/'));
  if (pasted) load(pasted);
  else say('The pasted file is not a picture.', true);
});
