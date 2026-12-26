// OCRWorks demo page: reads the text in a picture in the browser. The engine runs in worker.js. Nothing is uploaded.

const drop = document.getElementById('drop');
const picker = document.getElementById('picker');
const status = document.getElementById('status');
const summary = document.getElementById('summary');
const copy = document.getElementById('copy');
const result = document.getElementById('result');
const picture = document.getElementById('picture');
const text = document.getElementById('text');

// Why a picture can't be read and what to do, by the kind the worker names. `most` is the engine's limits.
const PROBLEMS = {
  'not-image': () => 'it is not a JPEG, PNG or WebP picture. Save it as one of those, or take a screenshot of it, and choose that.',
  damaged: () => 'the picture is damaged, incomplete or of a rare kind. Open it in another app, save it as a new JPEG or PNG, and choose that.',
  bytes: (most) => `the file is too large. The most is ${Math.floor(most.bytes / 1e6)} MB. Save a smaller copy and choose that.`,
  size: (most) => `the picture has too many pixels. The most is ${most.pixels / 1e6} million, and ${most.side.toLocaleString('en')} on a side. Crop it or save a smaller copy, and choose that.`,
  empty: () => 'the file is empty. Choose another copy of it.',
  unopened: () => 'the file could not be opened. It may be a folder, or have been moved or changed. Choose it again.',
};

let run = 0; // Raised on every new file. Answers for an older file are dropped.
let file = null;
let leftOut = ''; // Says that files given together with `file` were not read.
let most = null; // The engine's limits, once it has loaded.
let down = '';

const name = () => file?.name || 'this picture';

function say(message, problem = false) {
  status.textContent = message;
  status.classList.toggle('problem', problem);
}

const reading = () => say(`Reading ${name()}…`);

// The picture as shown, with each line's box on it.
function draw(bitmap, page) {
  const scale = Math.min(1, 1600 / Math.max(page.width, page.height));
  picture.width = Math.max(1, Math.round(page.width * scale));
  picture.height = Math.max(1, Math.round(page.height * scale));
  const context = picture.getContext('2d');
  context.drawImage(bitmap, 0, 0, picture.width, picture.height);
  bitmap.close();
  context.strokeStyle = '#0b62d6';
  context.lineWidth = Math.max(1, picture.width / 500);
  for (const { bbox } of page.lines) {
    context.strokeRect(bbox.x * scale, bbox.y * scale, bbox.width * scale, bbox.height * scale);
  }
}

function fail(detail) {
  console.error(detail);
  down = most
    ? `The text reader stopped while reading ${name()}. Reload the page and try a smaller picture.`
    : 'The text reader could not load. Check your connection and reload the page to try again.';
  say(down, true);
}

const worker = new Worker('./worker.js', { type: 'module' });
worker.addEventListener('error', (event) => fail(event.message || 'the worker failed'));
worker.addEventListener('message', async ({ data }) => {
  if (data.fatal) return fail(data.fatal);
  if (data.ready) {
    most = data.ready;
    if (file) reading();
    return;
  }
  if (data.id !== run) return;
  if (data.problem) {
    console.error(data.detail);
    const why = PROBLEMS[data.problem]?.(most) ?? 'the text reader could not make sense of it. Try another picture.';
    return say(`Could not read ${name()}: ${why}${leftOut}`, true);
  }
  // Browsers turn a photo upright by its EXIF orientation, as the engine does. Nothing is shown before the picture is
  // ready, so the one on the page is always the one the text is from.
  const bitmap = await createImageBitmap(file, { imageOrientation: 'from-image' }).catch((error) => {
    console.error(error);
    return null;
  });
  if (data.id !== run) return bitmap?.close();
  const { page, ms } = data;
  if (bitmap) draw(bitmap, page);
  picture.hidden = !bitmap;
  text.textContent = page.text;
  text.hidden = copy.hidden = page.text === '';
  result.hidden = picture.hidden && text.hidden;
  const count = `${page.lines.length} ${page.lines.length === 1 ? 'line' : 'lines'}`;
  const threads = `${page.device.threads} ${page.device.threads === 1 ? 'thread' : 'threads'}`;
  summary.textContent = `${count} · ${page.width} × ${page.height} · ${(ms / 1000).toFixed(2)} s · CPU, ${threads}`;
  const found = page.text
    ? `Done: ${count} in ${name()}.`
    : `No text found in ${name()}. If its text is small, crop the picture closer to it and try again.`;
  say(`${found}${bitmap ? '' : ' This browser could not show the picture.'}${leftOut}`, !bitmap);
});

// Reads one of the files given: the first of a kind it can read, else the first, to say what is wrong with it.
function load(files) {
  if (files.length === 0) return;
  if (down) return say(down, true);
  const kinds = picker.accept.split(',');
  file = files.find(({ type }) => kinds.includes(type)) ?? files[0];
  const others = files.length - 1;
  leftOut = others === 0 ? '' : ` ${others} other ${others === 1 ? 'file was' : 'files were'} left out: OCRWorks reads one picture at a time.`;
  // What is about to be hidden can't keep the focus.
  if ([copy, text].includes(document.activeElement)) picker.focus();
  result.hidden = true;
  copy.hidden = true;
  summary.textContent = '';
  if (most) reading();
  else say('Loading the text reader (about 14 MB, once)…');
  worker.postMessage({ id: ++run, file });
}

copy.addEventListener('click', async () => {
  say(''); // So that copying again is a change, and is announced again.
  try {
    await navigator.clipboard.writeText(text.textContent); // No clipboard at all on a page served over plain HTTP.
    say('Copied the text.');
  } catch {
    say('This browser did not allow copying. Select the text and copy it instead.', true);
  }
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
