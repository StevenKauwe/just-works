import { example } from './example.js';
import { Viewer } from './viewer.js';

const $ = (id) => document.getElementById(id);
const COLORS = { error: [0.86, 0.16, 0.16], warning: [0.95, 0.6, 0.08], note: [0.2, 0.52, 0.9] };
const NAMES = {
  hole: 'Hole', island: 'Starts in mid-air', overhang: 'Overhang', bridge: 'Bridge', thin: 'Thin wall',
  'non-manifold': 'Crowded edges', flipped: 'Turned over', fit: 'Too big', bed: 'Small foot', gap: 'Close together',
};
const VERDICTS = {
  good: 'Nothing in the way of printing it as it stands.',
  warnings: 'Should print. Look at the warnings.',
  errors: 'Will not print well as it stands.',
};
const LISTED = 100;
const SETTINGS = ['layer_height', 'line_width', 'overhang', 'bridge', 'gap', 'bed_width', 'bed_depth', 'max_height'];

let viewer = null;
try {
  viewer = window.viewer = new Viewer($('view'));
} catch (error) {
  $('view').hidden = true;
  $('no-view').textContent = `The model can't be drawn (${error.message}), but it can be checked.`;
}

const worker = new Worker('./worker.js', { type: 'module' });
let asked = 0;
let file = null; // What is open: `{ number, name, blob }`.
let failed = false;
let report = null;
let chosen = -1;

const say = (text) => { $('status').textContent = text; };

function options() {
  const given = Object.fromEntries(SETTINGS.map((key) => [key, $(key).valueAsNumber]));
  return { ...given, first_layer: given.layer_height };
}

function ask() {
  if (!file || failed) return;
  if (SETTINGS.some((key) => !$(key).checkValidity())) return say('One of the settings is out of range.');
  worker.postMessage({ id: ++asked, number: file.number, file: file.blob, options: options() });
  document.body.classList.add('busy');
  say(`Checking ${file.name}…`);
}

function open(blob, name) {
  if (!blob) return;
  file = { number: (file?.number ?? 0) + 1, name, blob };
  asked++; // An answer about the file before comes too late.
  $('result').hidden = true;
  ask();
}

function choose(i) {
  chosen = chosen === i ? -1 : i;
  mark();
  if (viewer) {
    if (chosen === -1) viewer.whole();
    else {
      const f = report.findings[chosen];
      viewer.look(f.box, ['island', 'overhang', 'bridge'].includes(f.kind));
    }
  }
}

function mark() {
  [...$('findings').children].forEach((li, i) => li.firstChild.setAttribute('aria-pressed', String(i === chosen)));
  viewer?.mark(report.findings.slice(0, LISTED).map((f) => ({ ...f.box, color: COLORS[f.severity] })), chosen);
}

const element = (tag, text, className) => {
  const e = document.createElement(tag);
  if (text) e.textContent = text;
  if (className) e.className = className;
  return e;
};

function tell(ms) {
  const { mesh, findings, omitted } = report;
  chosen = -1;
  $('result').hidden = false;
  $('verdict').textContent = VERDICTS[report.verdict];
  $('verdict').className = report.verdict;
  const facts = [
    mesh.size.map((n) => n.toFixed(1)).join(' × ') + ' mm',
    `${mesh.triangles.toLocaleString()} triangles`,
    mesh.watertight ? 'watertight' : `not watertight (${mesh.open_edges.toLocaleString()} open edges)`,
    mesh.shells === 1 ? '1 shell' : `${mesh.shells.toLocaleString()} shells`,
    ...(report.pieces > 1 ? [`${report.pieces.toLocaleString()} separate pieces`] : []),
    `${report.layers.toLocaleString()} layers`,
    `${report.bed_area.toFixed(0)} mm² on the bed`,
  ];
  $('facts').replaceChildren(...facts.map((fact) => element('li', fact)));
  $('findings').replaceChildren(...findings.slice(0, LISTED).map((f, i) => {
    const li = element('li');
    const button = element('button');
    button.type = 'button';
    button.append(element('span', f.severity, `tag ${f.severity}`), element('strong', NAMES[f.kind]), element('span', f.message, 'message'));
    button.addEventListener('click', () => choose(i));
    li.append(button);
    return li;
  }));
  const more = Math.max(0, findings.length - LISTED) + omitted;
  $('more').textContent = more ? `And ${more.toLocaleString()} more.` : '';
  mark();
  say(`Checked ${file.name} in ${ms < 1000 ? `${Math.max(1, Math.round(ms))} ms` : `${(ms / 1000).toFixed(1)} s`}, on this device.`);
}

worker.addEventListener('message', ({ data }) => {
  if (data.fatal) {
    failed = true;
    document.body.classList.remove('busy');
    return say(`The checker stopped: ${data.fatal}. Reload the page to start again.`);
  }
  if (data.ready) return file ? undefined : open(new Blob([example()]), 'the example part');
  if (data.positions) {
    if (data.number === file.number) viewer?.show(data.positions);
    return;
  }
  if (data.id !== asked) return; // Something else was asked for meanwhile.
  document.body.classList.remove('busy');
  if (data.problem) {
    $('result').hidden = true;
    viewer?.mark([]);
    return say(`${file.name}: ${data.problem}.`);
  }
  report = data.report;
  tell(data.ms);
});
worker.addEventListener('error', (e) => say(`The checker did not start: ${e.message || 'unknown reason'}.`));

$('file').addEventListener('change', (e) => { open(e.target.files[0], e.target.files[0]?.name); e.target.value = ''; });
$('example').addEventListener('click', () => open(new Blob([example()]), 'the example part'));
$('whole').addEventListener('click', () => (chosen === -1 ? viewer?.whole() : choose(chosen)));
// Not on 'change': a value put back to what it was is no change, and a file may be waiting for it.
let typing;
for (const key of SETTINGS) {
  $(key).addEventListener('input', () => {
    clearTimeout(typing);
    typing = setTimeout(ask, 300);
  });
}
document.addEventListener('dragover', (e) => { e.preventDefault(); document.body.classList.add('over'); });
document.addEventListener('dragleave', (e) => { if (!e.relatedTarget) document.body.classList.remove('over'); });
document.addEventListener('drop', (e) => {
  e.preventDefault();
  document.body.classList.remove('over');
  open(e.dataTransfer.files[0], e.dataTransfer.files[0]?.name);
});
