// OCRWorks demo page: reads the text in a picture in the browser. The engine runs in worker.js. Nothing is uploaded.

const drop = document.getElementById('drop');
const picker = document.getElementById('picker');
const status = document.getElementById('status');
const summary = document.getElementById('summary');
const copy = document.getElementById('copy');
const result = document.getElementById('result');
const picture = document.getElementById('picture');
const text = document.getElementById('text');

let run = 0; // Raised on every new file. Answers for an older file are dropped.
let file = null;
let loaded = false;
let down = '';

function say(message, problem = false) {
  status.textContent = message;
  status.classList.toggle('problem', problem);
}

const reading = () => say(`Reading ${file.name || 'the picture'}…`);

// The picture as shown (browsers turn a photo upright by its EXIF orientation, as the engine does), with each line's
// box on it.
async function draw(page, id) {
  const bitmap = await createImageBitmap(file, { imageOrientation: 'from-image' });
  if (id !== run) return;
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

function fail(message) {
  console.error(message);
  down = `The text reader stopped: ${message}. Reload the page to try again.`;
  say(down, true);
}

const worker = new Worker('./worker.js', { type: 'module' });
worker.addEventListener('error', (event) => fail(event.message || 'the worker failed'));
worker.addEventListener('message', async ({ data }) => {
  if (data.fatal) return fail(data.fatal);
  if (data.ready) {
    loaded = true;
    if (file) reading();
    return;
  }
  if (data.id !== run) return;
  if (data.error) return say(`Could not read this picture: ${data.error}`, true);
  const { page, ms } = data;
  const count = `${page.lines.length} ${page.lines.length === 1 ? 'line' : 'lines'}`;
  text.textContent = page.text || 'No text found.';
  copy.hidden = page.text === '';
  const threads = `${page.device.threads} ${page.device.threads === 1 ? 'thread' : 'threads'}`;
  summary.textContent = `${count} · ${page.width} × ${page.height} · ${(ms / 1000).toFixed(2)} s · CPU, ${threads}`;
  result.hidden = false;
  say(page.text ? `Done: ${count}.` : 'No text found.');
  try {
    await draw(page, data.id);
  } catch (error) {
    if (data.id === run) say(`Read the text, but this browser could not draw the picture: ${error.message}`, true);
  }
});

async function load(next) {
  if (!next) return;
  if (down) return say(down, true);
  const id = ++run;
  file = next;
  result.hidden = true;
  copy.hidden = true;
  summary.textContent = '';
  if (loaded) reading();
  else say('Loading the text reader (about 14 MB, once)…');
  try {
    const bytes = await next.arrayBuffer();
    if (id === run) worker.postMessage({ id, bytes }, [bytes]);
  } catch (error) {
    if (id === run) say(`Could not open this file: ${error.message}`, true);
  }
}

copy.addEventListener('click', async () => {
  try {
    await navigator.clipboard.writeText(text.textContent); // No clipboard at all on a page served over plain HTTP.
    say('Copied the text.');
  } catch {
    say('This browser did not allow copying. Select the text and copy it instead.', true);
  }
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
