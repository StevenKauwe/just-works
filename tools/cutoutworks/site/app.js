// CutoutWorks demo page: cuts out a photo's subject in the browser. The engine runs in worker.js. Nothing is uploaded.

const at = (id) => document.getElementById(id);
const [drop, picker, status, summary, bar, result] = ['drop', 'picker', 'status', 'summary', 'bar', 'result'].map(at);
const [first, agree, detail, again, retry] = ['first', 'fetch', 'detail', 'again', 'retry'].map(at);
const [progress, progressBar, progressLabel] = ['progress', 'progress-bar', 'progress-label'].map(at);
const [photo, cutout, behind, save, saveMask] = ['photo', 'cutout', 'behind', 'save', 'save-mask'].map(at);

// Why a photo can't be cut out and what to do, by the kind the worker names.
const PROBLEMS = {
  'not-image': 'it is not a JPEG, PNG or WebP picture. Save it as one of those, or take a screenshot of it, and choose that.',
  damaged: 'the picture is damaged, incomplete or of a rare kind. Open it in another app, save it as a new JPEG or PNG, and choose that.',
  cmyk: 'its colours are for printing (CMYK). Open it in another app, save it with RGB colours, and choose that.',
  animated: 'it is an animated picture. Save one frame of it, or take a screenshot, and choose that.',
  empty: 'the file is empty. Choose another copy of it.',
  unopened: 'the file could not be opened. It may be a folder, or have been moved or changed. Choose it again.',
};

// Why the engine isn't running, by the kind the worker names. Try again starts a new one.
const FAILURES = {
  engine: () => 'CutoutWorks could not load. Check your connection and try again.',
  connection: () => 'The network could not be fetched: the connection failed or was cut off. Check it and try again. It starts from the beginning: what had arrived is not kept.',
  server: ({ status: code }) => `The network could not be fetched: its authors' server answered with an error (HTTP ${code}). Try again in a while.`,
  weights: () => 'The network could not be used: the file is incomplete, or not the one its authors published. Try again. It starts from the beginning.',
  network: () => 'The network could not be started. This device may be short of memory: close other tabs and try again.',
  stopped: () => `CutoutWorks stopped while cutting out ${name()}. This device may be short of memory: close other tabs and try again, or choose a smaller photo.`,
};

let worker = null; // None once it has failed.
let stage = ''; // What the worker is doing: 'loading', 'asking' whether to fetch, 'fetching', 'preparing' or 'ready'.
let kept = false; // Whether the browser has kept the network, so that a new worker has it in seconds.
let most = 0; // The most pixels a photo may have.
let agreed = false; // To the fetching, on this visit.
let run = 0; // Raised for every cut asked for.
let busy = 0; // The run the worker is on. It does one at a time.
let close = false; // Whether that one is in high detail.
let file = null;
let leftOut = ''; // Says that files given together with `file` were not used.
let urls = [];

const name = () => file?.name || 'the photo';

function say(message, problem = false) {
  status.textContent = message;
  status.classList.toggle('problem', problem);
}

// What is about to be hidden can't keep the focus.
function hide(...parts) {
  if (parts.some((part) => part.contains(document.activeElement))) picker.focus();
  for (const part of parts) part.hidden = true;
}

// Says what it is doing or waiting for.
function tell() {
  const then = file ? ` Then it cuts out ${name()}.` : '';
  const doing = {
    loading: file ? 'Loading the network…' : '',
    asking: file ? `The network has to be fetched before ${name()} can be cut out: see below.` : '',
    fetching: `Fetching the network, once.${then}`,
    preparing: `The network has arrived. Getting it ready…${then}`,
    ready: !file ? 'Ready.'
      : busy !== run ? `Finishing the photo before, then cutting out ${name()}…`
      : detail.value ? `Cutting out ${name()} in high detail, which can take minutes…`
      : `Cutting out ${name()}…`,
  }[stage];
  say(doing && `${doing}${unkept()}${leftOut}`);
}

const unkept = () => (stage === 'ready' && !kept ? ' This browser could not keep the network: the next visit has to fetch it again.' : '');

function start() {
  const mine = new Worker(`./worker.js${location.search}`, { type: 'module' });
  // One that was stopped may still have something under way to the page.
  mine.addEventListener('message', ({ data }) => mine === worker && hear(data));
  mine.addEventListener('error', (event) => mine === worker && fail({ fatal: 'engine', detail: event.message }));
  worker = mine;
  stage = 'loading';
  busy = 0;
  hide(again);
}

function stop() {
  worker.terminate();
  worker = null;
}

function fail(data) {
  console.error(data.detail);
  stop();
  hide(first, progress);
  again.hidden = false;
  say(FAILURES[data.fatal](data), true);
}

// Has the worker cut out the photo, once it can. What it is on instead is no longer wanted.
function go() {
  if (busy && close && kept) {
    // Nothing else ends a cut under way. In high detail it can take minutes, and loading the kept network again takes
    // seconds; a standard one is over about as soon.
    stop();
    start();
  }
  if (stage === 'ready' && !busy) {
    busy = run;
    close = detail.value !== '';
    worker.postMessage({ file, size: detail.value || undefined });
  }
  tell();
}

function fetched(percent) {
  progressBar.value = percent;
  progressLabel.textContent = `${percent}% of 625 MB`;
}

function hear(data) {
  if (data.fatal) return fail(data);
  if (data.fetches) {
    if (agreed) return fetchNetwork();
    stage = 'asking';
    first.hidden = false;
    return tell();
  }
  if (data.percent !== undefined) {
    fetched(data.percent);
    if (data.percent < 100) return;
    stage = 'preparing';
    hide(progress);
    return tell();
  }
  if (data.ready) {
    stage = 'ready';
    ({ kept, pixels: most } = data.ready);
    return file ? go() : tell();
  }
  const wanted = busy === run;
  busy = 0;
  if (wanted) show(data);
  else go();
}

function show(data) {
  const rest = `${unkept()}${leftOut}`;
  if (data.problem) {
    console.error(data.detail);
    if (data.problem === 'no-subject') {
      return say(`No clear subject found in ${name()}: nothing stands out from the background. Crop the photo closer to what you want, or choose another.${rest}`, true);
    }
    const why = data.problem === 'size'
      ? `the picture has too many pixels. The most is ${most / 1e6} million. Crop it or save a smaller copy, and choose that.`
      : PROBLEMS[data.problem] ?? 'something went wrong with it. Try another photo.';
    return say(`Could not cut out ${name()}: ${why}${rest}`, true);
  }
  for (const url of urls) URL.revokeObjectURL(url);
  const png = (bytes) => new Blob([bytes], { type: 'image/png' });
  urls = [file, png(data.image), png(data.mask)].map((blob) => URL.createObjectURL(blob));
  [photo.src, cutout.src] = urls;
  [, save.href, saveMask.href] = urls;
  const stem = file.name.replace(/\.[^.]*$/, '') || 'photo';
  save.download = `${stem}-cutout.png`;
  saveMask.download = `${stem}-mask.png`;
  const { kind, threads } = data.device;
  const ran = kind === 'gpu' ? 'GPU' : `CPU, ${threads} ${threads === 1 ? 'thread' : 'threads'}`;
  summary.textContent = `${data.width} × ${data.height} · ${(data.ms / 1000).toFixed(2)} s · ${ran}`;
  bar.hidden = false;
  result.hidden = false;
  say(`Done: the subject of ${name()} is cut out.${rest}`);
}

// Cuts out one of the files given: the first of a kind it can read, else the first, to say what is wrong with it.
function load(files) {
  if (files.length === 0) return;
  const kinds = picker.accept.split(',');
  file = files.find(({ type }) => kinds.includes(type)) ?? files[0];
  const others = files.length - 1;
  leftOut = others === 0 ? '' : ` ${others} other ${others === 1 ? 'file was' : 'files were'} left out: CutoutWorks cuts out one photo at a time.`;
  cutAgain();
}

function cutAgain() {
  run += 1;
  hide(bar, result);
  if (!worker) start();
  go();
}

function fetchNetwork() {
  agreed = true;
  stage = 'fetching';
  hide(first);
  fetched(0);
  progress.hidden = false;
  worker.postMessage({ fetch: true });
  tell();
}

agree.addEventListener('click', fetchNetwork);

retry.addEventListener('click', () => {
  start();
  tell();
});

detail.addEventListener('change', () => file && cutAgain());

behind.addEventListener('change', () => {
  cutout.className = behind.value;
});

picker.addEventListener('change', () => {
  load(Array.from(picker.files));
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
    if (type === 'drop') load(Array.from(event.dataTransfer.files));
  });
}

window.addEventListener('paste', (event) => {
  const files = Array.from(event.clipboardData?.files ?? []);
  if (files.length === 0) return;
  event.preventDefault();
  load(files);
});

start();
