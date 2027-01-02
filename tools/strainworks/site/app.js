import { example, exampleCase } from './example.js';
import { Viewer } from './viewer.js';

const $ = (id) => document.getElementById(id);
const HOLD = [0.13, 0.42, 0.82];
const PUSH = [0.52, 0.27, 0.76];
const AXES = 'xyz';
const ENDS = {
  'z=min': 'the bottom', 'z=max': 'the top', 'x=min': 'the left end', 'x=max': 'the right end',
  'y=min': 'the front end', 'y=max': 'the back end',
};
const WAYS = {
  '0,0,-1': 'down', '0,0,1': 'up', '-1,0,0': 'left', '1,0,0': 'right', '0,-1,0': 'to the front', '0,1,0': 'to the back',
};
const VERDICTS = {
  'springs-back': 'It holds, and springs back every time.',
  once: 'It survives a few times, but may not come all the way back.',
  'too-much': 'Too much: it is likely to stay bent or crack.',
};

/** The engine in a Worker of its own: `ask(question, details)` gives a promise of the answer. Once it has stopped, every
 *  question still open and every later one fails with an error that says so, and has `stopped`. */
function engine() {
  const worker = new Worker('./worker.js', { type: 'module' });
  const waiting = new Map();
  let last = 0;
  let stopped = null;
  const fail = (text) => {
    stopped ??= Object.assign(new Error(`The solver stopped: ${text}. Reload the page to start again`), { stopped: true });
    for (const { no } of waiting.values()) no(stopped);
    waiting.clear();
  };
  worker.addEventListener('message', ({ data }) => {
    if (data.fatal) return fail(data.fatal);
    const { done, no } = waiting.get(data.id) ?? {};
    waiting.delete(data.id);
    if (data.problem) no?.(new Error(data.problem));
    else done?.(data.answer);
  });
  worker.addEventListener('error', (e) => fail(e.message || 'it did not start'));
  return (ask, details = {}) => new Promise((done, no) => {
    if (stopped) return no(stopped);
    waiting.set(++last, { done, no });
    worker.postMessage({ id: last, ask, ...details });
  });
}

const say = (text) => { $('status').textContent = text; };
// Two of them, so that a clip is checked at once while a part is still bending.
const parts = engine();
const sums = engine();

const element = (tag, text) => Object.assign(document.createElement(tag), { textContent: text });
const list = (id, facts) => $(id).replaceChildren(...facts.filter(Boolean).flatMap(([what, value]) => [element('dt', what), element('dd', value)]));
const notes = (id, all) => $(id).replaceChildren(...all.map((note) => element('li', note)));
const round = (n, digits = 3) => Number(n.toPrecision(digits)).toLocaleString('en', { maximumFractionDigits: 6 });
const percent = (n) => `${round(n * 100, 2)}%`;
const verdict = (id, which, text = VERDICTS[which]) => {
  $(id).textContent = text;
  $(id).className = `verdict ${which}`;
};
const save = (bytes, name) => {
  const link = document.createElement('a');
  link.href = URL.createObjectURL(new Blob([bytes], { type: 'model/stl' }));
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 10_000);
};
/** Save what the engine makes, or say in `id` why it can't. */
const download = async (ask, name, id) => {
  try {
    save(await sums(ask), name);
  } catch (error) {
    $(id).textContent = `${error.message}.`;
  }
};

// ---- Push on a part

let viewer = null;
try {
  viewer = window.viewer = new Viewer($('view'), pick);
} catch (error) {
  $('view').hidden = true;
  $('no-view').textContent = `The part can't be drawn (${error.message}), but its ends can still be held and pushed.`;
}

let file = null; // What is open: `{ number, name, blob, bounds }`.
let spots = { hold: [], push: null, facing: [0, 0, 1] }; // The places clicked.
let clicking = 'push';
let larger = 1; // How much larger than life the bend is drawn.
let asked = 0;
let known = []; // The plastics that come with the page, each with the `value` it has in the lists.
let own = null; // Your own, when there is one: `own` in the lists.
let setAside = null; // The plastic chosen for the part, while the example is open with its own.
/** The one chosen in a list, as the engine takes it: a name, or your own figures. */
const plastic = (id) => ($(id).value === 'own' ? own : $(id).value);
/** The figures of the one chosen for the part. */
const figures = () => ($('material').value === 'own' ? own : known.find((m) => m.value === $('material').value));

const options = (id, all) => $(id).replaceChildren(...Object.entries(all).map(([value, text]) => Object.assign(element('option', text), { value })));
options('hold', { ...ENDS, spots: 'where I click' });
options('push', { ...ENDS, spots: 'where I click' });
options('toward', { into: 'into the surface', ...WAYS });

function busy(on) {
  document.body.classList.toggle('busy', on);
  $('go').disabled = $('warp').disabled = on;
}

const near = (at) => `near=${[...at, $('radius').valueAsNumber].map((n) => n.toFixed(3)).join(',')}`;
const holds = () => ($('hold').value === 'spots' ? spots.hold.map(near) : [$('hold').value]);
const pushes = () => ($('push').value === 'spots' ? spots.push && near(spots.push) : $('push').value);

function toward() {
  if ($('toward').value !== 'into') return $('toward').value.split(',').map(Number);
  const { value } = $('push');
  if (value === 'spots') return spots.facing.map((c) => -c);
  return [...AXES].map((axis) => (value === `${axis}=min` ? 1 : value === `${axis}=max` ? -1 : 0));
}

/** Paint where it is held and pushed. */
function mark() {
  if (!viewer || !file?.bounds) return;
  const [low, high] = [file.bounds.slice(0, 3), file.bounds.slice(3)];
  const radius = $('radius').valueAsNumber || 0;
  const place = (region, at, ink) => {
    if (region === 'spots') return { low, high, ball: [...at, radius], ink };
    const [k, end] = [AXES.indexOf(region[0]), region.endsWith('min') ? low : high];
    return { low: low.map((c, i) => (i === k ? end[k] : c)), high: high.map((c, i) => (i === k ? end[k] : c)), ink };
  };
  const [hold, push] = [$('hold').value, $('push').value];
  const places = hold === 'spots' ? spots.hold.map((at) => place(hold, at, HOLD)) : [place(hold, null, HOLD)];
  let arrow = null;
  if (push !== 'spots' || spots.push) {
    const p = place(push, spots.push, PUSH);
    places.push(p);
    arrow = { from: spots.push && push === 'spots' ? spots.push : p.low.map((c, k) => (c + p.high[k]) / 2), toward: toward(), ink: PUSH };
  }
  viewer.mark(places, arrow);
}

/** The case is not the one that was worked out any more. */
function changed() {
  asked++;
  busy(false);
  $('result').hidden = $('pose').hidden = true;
  stop();
  viewer?.unbend();
  list('ways-facts', []);
  $('ways-status').textContent = '';
  mark();
  scaling();
  if (file?.bounds) say('Press “Push it” to see what happens.');
}

function pick({ at, facing }) {
  if (clicking === 'push') {
    spots.push = at;
    spots.facing = facing;
    $('push').value = 'spots';
    $('toward').value = 'into';
  } else {
    if ($('hold').value !== 'spots') spots.hold = [];
    $('hold').value = 'spots';
    const radius = $('radius').valueAsNumber;
    const there = spots.hold.findIndex((spot) => Math.hypot(...spot.map((c, k) => c - at[k])) < radius);
    if (there === -1) spots.hold.push(at);
    else spots.hold.splice(there, 1); // Clicked again: let go.
  }
  changed();
}

function clicks(what) {
  clicking = what;
  for (const each of ['hold', 'push']) $(`click-${each}`).setAttribute('aria-pressed', String(each === what));
}

async function open(blob, name, start) {
  if (!blob) return;
  const mine = (file = { number: (file?.number ?? 0) + 1, name, blob });
  changed();
  $('name').textContent = '';
  say(`Reading ${name}…`);
  let answer;
  try {
    answer = await parts('open', { file: mine });
  } catch (error) {
    if (file === mine) {
      file = null;
      scaling();
      say(`${name}: ${error.message}.`);
    }
    return;
  }
  if (file !== mine) return; // Another was opened meanwhile.
  file.bounds = [...answer.bounds];
  const size = [0, 1, 2].map((k) => file.bounds[k + 3] - file.bounds[k]);
  $('name').textContent = `${name}: ${size.map((n) => n.toFixed(1)).join(' × ')} mm`;
  spots = { hold: [], push: start?.spot ?? null, facing: [0, 0, 1] };
  $('hold').value = start?.hold ?? 'z=min';
  $('push').value = start ? 'spots' : 'z=max';
  $('toward').value = start ? String(start.toward) : 'into';
  $('radius').value = start?.radius ?? round(Math.max(Math.hypot(...size) * 0.05, 0.5), 2);
  if (start) {
    setAside ??= $('material').value;
    $('material').value = start.material;
    $('much').value = start.newtons;
    $('unit').value = 'newtons';
  } else if (setAside) {
    $('material').value = setAside;
    setAside = null;
  }
  viewer?.open(answer.positions, file.bounds);
  changed();
  if (start) await go();
}

/** What is asked, or null after saying what is missing. */
function question() {
  const missing = (text) => { say(text); return null; };
  if (!file?.bounds) return missing('Choose a model first.');
  const [hold, push] = [holds(), pushes()];
  if (!hold.length) return missing('Click on the part where it is held.');
  if (!push) return missing('Click on the part where it is pushed.');
  const much = $('much').valueAsNumber;
  const by = { newtons: { newtons: much }, kilograms: { newtons: much * 9.80665 }, mm: { mm: much } }[$('unit').value];
  return { material: plastic('material'), hold, push, toward: toward(), fill: fill(), ...by };
}
const fill = () => ({ infill: $('infill').valueAsNumber / 100, pattern: $('pattern').value, walls: $('walls').valueAsNumber, skins: $('skins').valueAsNumber, layer: $('layer').valueAsNumber });

async function go() {
  const options = question();
  if (!options) return;
  const id = ++asked;
  busy(true);
  say('Bending it…');
  try {
    const bent = await parts('bend', { file, options });
    if (id === asked) tell(bent);
  } catch (error) {
    if (id === asked) say(`${error.message}.`);
  }
  if (id === asked) busy(false);
}

async function warp() {
  if (!file?.bounds) return say('Choose a model first.');
  if (!$('case').reportValidity()) return;
  changed();
  const id = asked;
  busy(true);
  say('Letting it curl…');
  try {
    const curled = await parts('warp', { file, options: { material: plastic('material'), fill: fill() } });
    if (id === asked) tellWarp(curled);
  } catch (error) {
    if (id === asked) say(`${error.message}.`);
  }
  if (id === asked) busy(false);
}

/** Where a place on the underside is, as seen from the front. */
function side([x, y]) {
  const at = (v, k, low, high) => {
    const share = (v - file.bounds[k]) / (file.bounds[k + 3] - file.bounds[k]);
    return share < 0.33 ? low : share > 0.67 ? high : '';
  };
  return [at(y, 1, 'front', 'back'), at(x, 0, 'left', 'right')].filter(Boolean).join(' ') || 'middle';
}

function tellWarp({ report, positions, moves, share, ms }) {
  $('result').hidden = false;
  $('ways').hidden = true;
  viewer?.mark([], null); // Nothing is held or pushed.
  verdict('verdict', '', `Off the bed, its underside rises up to ${report.rises.toFixed(2)} mm.`);
  const places = new Map();
  for (const { at, rises } of report.corners) places.set(side(at), Math.max(rises, places.get(side(at)) ?? 0));
  list('facts', [...places].map(([where, rises]) => [where[0].toUpperCase() + where.slice(1), `${rises.toFixed(2)} mm`]));
  notes('notes', [...report.notes, 'This is once you take it off the bed. A corner can still come loose while it prints, most of all on a thick part: that depends on how well it sticks.']);
  draw({ positions, moves, share }, report.rises, [0, 0, 0], 'curled', ['Curl', 'flat on the table', 'rises most']);
  solved(report, ms);
}

function solved(report, ms) {
  const on = report.device.kind === 'gpu' ? 'the GPU' : 'the CPU';
  say(`${report.cells.toLocaleString('en')} boxes solved on ${on} in ${round(ms / 1000, 2)} s.`);
  play();
}

/** Show it moved, larger than life by a round number when it moves little. */
function draw({ positions, moves, share }, farthest, arrow, how, [name, least, most]) {
  larger = 1;
  const size = Math.hypot(...[0, 1, 2].map((k) => file.bounds[k + 3] - file.bounds[k]));
  for (const by of [2, 5, 10, 20, 50, 100, 200, 500, 1000]) if (by * farthest <= size * 0.12) larger = by;
  $('larger').textContent = larger > 1 ? `True to size (now ${how} ${larger}× as far)` : 'True to size';
  $('true-size').checked = larger === 1;
  $('true-size').disabled = larger === 1;
  $('amount-name').textContent = name;
  $('least').textContent = least;
  $('most').textContent = most;
  $('pose').hidden = false;
  viewer?.bend(positions, moves, share, arrow);
}

const STANDS = { x: 'on its left or right end', y: 'on its front or back', z: 'as it lies now' };
async function wayUp() {
  const options = question();
  if (!options) return;
  const id = asked;
  busy(true);
  $('ways-status').textContent = 'Trying it three ways…';
  try {
    const ways = await parts('ways', { file, options });
    if (id !== asked) return;
    list('ways-facts', ways.map(({ up, report }) => [`Printed ${STANDS[up]}`, `takes ${round(report.margin, 2)}× this push`]));
    const gain = ways[0].report.margin / ways[2].report.margin;
    $('ways-status').textContent = gain < 1.1 ? 'It matters little: print it whichever way is easiest.' : `Strongest ${STANDS[ways[0].up]}: ${round(gain, 2)} times the weakest.`;
  } catch (error) {
    if (id === asked) $('ways-status').textContent = `${error.message}.`;
  }
  if (id === asked) busy(false);
}

function tell({ report, positions, moves, share, ms }) {
  $('result').hidden = $('ways').hidden = false;
  verdict('verdict', report.verdict);
  const worst = report.layers.strain / report.layers.once > report.stretched.strain / report.stretched.once ? 'layers' : 'stretched';
  const { strain, once } = report[worst];
  list('facts', [
    ['Push', `${round(report.force)} N (${round(report.force / 9.80665)} kg)`],
    ['It moves', `${round(report.moved)} mm there, ${round(report.farthest)} mm at most`],
    ['Stiffness', `${round(report.stiffness)} N/mm`],
    ['Most strain', `${percent(strain)}${worst === 'layers' ? ' across the layers' : ''}, of the ${percent(once)} it takes once`],
    ['Starts to give at', `about ${round(report.margin, 2)} times this push`],
    report.breaks && ['Breaks at', `about ${round(report.breaks.force, 2)} N, bent ${round(report.breaks.moved, 2)} mm`],
    report.doubt && ['Solver error', `about ${percent(report.doubt.stiffness)} in stiffness, ${percent(report.doubt.strain)} in strain`],
  ]);
  notes('notes', report.notes);
  const way = toward();
  const arrow = way.map((c) => (c / Math.hypot(...way)) * report.moved);
  draw({ positions, moves, share }, report.farthest, arrow, 'bent', ['Push', 'at rest', 'gives way']);
  solved(report, ms);
}

function pose() {
  const amount = $('amount').valueAsNumber;
  viewer?.pose(amount * ($('true-size').checked ? 1 : larger), amount);
}

let playing = 0;
function stop() {
  cancelAnimationFrame(playing);
  playing = 0;
}
function play() {
  stop();
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) {
    $('amount').value = 1;
    return pose();
  }
  const from = performance.now();
  const step = (now) => {
    const t = Math.min(Math.max(now - from, 0) / 1200, 1);
    $('amount').value = t * t * (3 - 2 * t);
    pose();
    playing = t < 1 ? requestAnimationFrame(step) : 0;
  };
  playing = requestAnimationFrame(step);
}

const openExample = () => open(new Blob([example()]), 'Example hook', exampleCase);
$('case').addEventListener('submit', (e) => { e.preventDefault(); go(); });
$('file').addEventListener('change', (e) => { open(e.target.files[0], e.target.files[0]?.name); e.target.value = ''; });
$('example').addEventListener('click', openExample);
$('ways').addEventListener('click', wayUp);
$('warp').addEventListener('click', warp);
$('whole').addEventListener('click', () => viewer?.whole());
$('click-hold').addEventListener('click', () => clicks('hold'));
$('click-push').addEventListener('click', () => clicks('push'));
for (const id of ['material', 'hold', 'push', 'toward', 'much', 'unit', 'radius', 'infill', 'pattern', 'walls', 'skins', 'layer']) $(id).addEventListener('input', changed);
$('material').addEventListener('input', () => { setAside = null; });
for (const id of ['hold', 'push']) $(id).addEventListener('input', () => { if ($(id).value === 'spots') clicks(id); });
$('amount').addEventListener('input', () => { stop(); pose(); });
$('true-size').addEventListener('input', pose);
$('play').addEventListener('click', play);
document.addEventListener('dragover', (e) => { e.preventDefault(); document.body.classList.add('over'); });
document.addEventListener('dragleave', (e) => { if (!e.relatedTarget) document.body.classList.remove('over'); });
document.addEventListener('drop', (e) => {
  e.preventDefault();
  document.body.classList.remove('over');
  open(e.dataTransfer.files[0], e.dataTransfer.files[0]?.name);
});

// ---- Check a clip

const NUMBERS = ['length', 'thickness', 'thickness_at_hook', 'width', 'catch', 'lead', 'back', 'arms'];

function readClip() {
  const clip = { printed: $('printed').value };
  for (const key of NUMBERS) if ($(key).value !== '') clip[key] = $(key).valueAsNumber;
  return clip;
}

/** The arm lying along x with its hook up, and the edge it catches on, to scale. */
function drawClip(c) {
  const thin = c.thickness_at_hook ?? c.thickness;
  const run = (angle) => (angle >= 90 ? 0 : c.catch / Math.tan((angle * Math.PI) / 180));
  const [back, lead, flat] = [run(c.back), run(c.lead), c.catch * 0.4];
  const wide = c.length + back + flat + lead;
  const wall = Math.max(c.thickness, c.length * 0.12);
  const top = -c.catch;
  const [w, h] = [wall + wide, Math.max(c.catch + c.thickness, wide * 0.3)];
  const dot = w / 60;
  const arm = [[0, 0], [c.length, 0], [c.length + back, top], [c.length + back + flat, top], [wide, 0], [wide, thin], [0, c.thickness]];
  const lid = [[c.length * 0.62, -dot * 0.4], [c.length - dot * 0.3, -dot * 0.4], [c.length - dot * 0.3 + back, top - dot * 0.4], [c.length - dot * 0.3 + back, top - c.thickness * 1.5], [c.length * 0.62, top - c.thickness * 1.5]];
  const points = (all) => all.map((p) => p.join(',')).join(' ');
  const line = (x1, y1, x2, y2) => `<line x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}"/>`;
  const text = (x, y, what, anchor = 'middle') => `<text x="${x}" y="${y}" text-anchor="${anchor}" font-size="${dot * 1.5}" stroke="none">${what}</text>`;
  const under = c.thickness + dot * 2.5;
  const tick = dot * 0.6;
  $('drawing').setAttribute('viewBox', [-wall - dot * 2, top - c.thickness * 1.5 - dot * 3, w + dot * 10, h + c.thickness * 1.5 + dot * 9].join(' '));
  $('drawing').innerHTML = `<g stroke-width="${dot * 0.12}">
    <rect class="plastic" x="${-wall}" y="${-c.thickness}" width="${wall}" height="${c.thickness * 3}"/>
    <polygon class="plastic" points="${points(arm)}"/><polygon class="lid" points="${points(lid)}"/>
    ${line(0, under, c.length, under)}${line(0, under - tick, 0, under + tick)}${line(c.length, under - tick, c.length, under + tick)}
    ${text(c.length / 2, under + dot * 2, `length ${round(c.length)}`)}
    ${line(wide + dot, 0, wide + dot, top)}${line(wide + dot - tick, 0, wide + dot + tick, 0)}${line(wide + dot - tick, top, wide + dot + tick, top)}
    ${text(wide + dot * 2, top / 2 + dot * 0.5, `catch ${round(c.catch)}`, 'start')}</g>`;
}

let clipAsked = 0;
async function checkClip() {
  const id = ++clipAsked;
  const clear = (text) => {
    $('clip-verdict').className = 'verdict';
    $('clip-verdict').textContent = text;
    list('clip-facts', []);
    notes('clip-notes', []);
  };
  if (NUMBERS.some((key) => !$(key).checkValidity())) return clear('One of the sizes is missing or out of range.');
  const clip = readClip();
  if (!(clip.length > 0 && clip.thickness > 0 && clip.catch > 0)) return clear('Every size needs to be more than nothing.');
  drawClip(clip);
  let snap;
  try {
    snap = await sums('snap', { clip, material: plastic('clip-material') });
  } catch (error) {
    if (id === clipAsked) clear(`${error.message}.`);
    return;
  }
  if (id !== clipAsked) return;
  verdict('clip-verdict', snap.verdict);
  const down = (n) => (Math.floor(n * 100) / 100).toFixed(2);
  list('clip-facts', [
    ['Push in', snap.push_in === null ? 'it won’t go in: the front is too steep' : `${round(snap.push_in)} N (${round(snap.push_in / 9.80665, 2)} kg)`],
    ['Pull out', snap.pull_out === null ? 'it holds: bend the arms aside to open it' : `${round(snap.pull_out)} N (${round(snap.pull_out / 9.80665, 2)} kg)`],
    ['Strain', `${percent(snap.strain)}, springs back up to ${percent(snap.often)}`],
    snap.verdict !== 'springs-back' && ['To spring back', `thickness ${down(snap.thickest)} mm or less, or length ${(Math.ceil(snap.shortest * 10) / 10).toFixed(1)} mm or more, or catch ${down(snap.most_catch)} mm or less`],
  ]);
  notes('clip-notes', snap.notes);
}
let typing;
const soon = (act) => () => { clearTimeout(typing); typing = setTimeout(act, 150); };
$('clip-form').addEventListener('input', soon(checkClip));

// ---- Fix the size

let measured = null; // The shrinkage worked out from the ring, if it was.

function shrink() {
  if (measured?.along != null) return { along: measured.along, across: measured.across ?? 0 };
  return figures()?.shrink ?? { along: 0, across: 0 };
}

function scaling() {
  $('scaled').disabled = !file?.bounds;
  const { along, across } = shrink();
  const from = measured?.along != null ? 'from your measurements' : `an estimate for ${figures()?.name}; measure for a better one`;
  $('scaled-by').textContent = file?.bounds
    ? `${file.name}, larger by ${percent(1 / (1 - along) - 1)} along the bed and ${percent(1 / (1 - across) - 1)} in height (${from}).`
    : 'Open a model under “Push on a part” first.';
}

let sizeAsked = 0;
async function measure() {
  const id = ++sizeAsked;
  const sizes = [['outside', 100], ['inside', 80], ['height', 40]]
    .filter(([what]) => $(what).value !== '')
    .map(([what, drawn]) => ({ what, drawn, measured: $(what).valueAsNumber }));
  const show = (found, text) => {
    measured = found;
    $('size-status').textContent = text;
    list('size-facts', !found ? [] : [
      found.along !== null && ['Shrinkage in the slicer', `${((1 - found.along) * 100).toFixed(2)}%`],
      found.across !== null && ['The same in height', `${((1 - found.across) * 100).toFixed(2)}%`],
      found.spread !== null && ['Contour compensation', `${(-found.spread).toFixed(3)} mm`],
      found.spread !== null && ['Hole compensation', `${found.spread.toFixed(3)} mm`],
    ]);
    notes('size-notes', found?.notes ?? []);
    scaling();
  };
  if (!sizes.length) return show(null, 'Both outside and inside are needed to tell shrinkage from walls that come out too thick.');
  try {
    const found = await sums('shrinkage', { sizes });
    if (id === sizeAsked) show(found, '');
  } catch (error) {
    if (id === sizeAsked) show(null, `${error.message}.`);
  }
}
for (const id of ['outside', 'inside', 'height']) $(id).addEventListener('input', soon(measure));
$('gauge').addEventListener('click', () => download('gauge', 'test-ring.stl', 'size-status'));
$('scaled').addEventListener('click', async () => {
  try {
    save(await sums('scaled', { file, ...shrink() }), `${file.name.replace(/\.\w+$/, '')}-scaled.stl`);
  } catch (error) {
    $('scaled-by').textContent = `${error.message}.`;
  }
});

// ---- Your plastic

const OWN = 'strainworks-plastic';
const USUAL = { material: 'pla', 'clip-material': 'petg', 'own-material': 'pla' }; // What each list starts on.

/** Keep your own plastic in this browser, or with null nothing. Whether it could be: storage may be full or blocked. */
function keep(plastic) {
  try {
    localStorage.removeItem(OWN); // First, so that an older one never comes back in its place.
    if (plastic) localStorage.setItem(OWN, JSON.stringify(plastic));
    return true;
  } catch {
    return false;
  }
}

/** Put `plastic`, or with null none, in the lists as your own, and show its figures. */
function setOwn(plastic) {
  own = plastic;
  for (const select of document.querySelectorAll('.materials')) {
    const { value } = select;
    const all = own && select.id !== 'own-material' ? [{ ...own, value: 'own' }, ...known] : known;
    select.replaceChildren(...all.map((m) => Object.assign(element('option', m.name), { value: m.value, title: m.source })));
    select.value = all.some((m) => m.value === value) ? value : USUAL[select.id];
  }
  list('own-facts', !own ? [] : [
    ['Stiffness', `${round(own.young.along)} MPa along the layers, ${round(own.young.across)} across`],
    ['Springs back to', `${percent(own.strain_often.along)} along, ${percent(own.strain_often.across)} across`],
    own.curl != null && ['Curl', `each layer shrinks ${round(own.curl * 100, 2)}% more per mm up`],
    ['Takes once', `${percent(own.strain_once.along)} along, ${percent(own.strain_once.across)} across`],
  ]);
  $('own-remove').hidden = !own;
}

const tellOwn = (text) => { $('own-status').textContent = text; };
const inUse = (kept) => tellOwn(`In use as “${own.name}”${kept ? ', and kept in this browser.' : ' until this page is closed or reloaded: this browser would not keep it.'}`);

/** What was measured on a bar, or null; `missing` is told of one that is only half filled in. */
function bar(which, missing) {
  const [kg, sag, breaks] = ['kg', 'sag', 'breaks'].map((what) => $(`${which}-${what}`).valueAsNumber);
  const no = Number.isNaN;
  if (no(kg) && no(sag) && no(breaks)) return null;
  const left = [no(kg) && 'the weight', no(sag) && 'how far it sinks'].filter(Boolean);
  if (left.length) missing.push(`${which === 'lying' ? 'Lying' : 'Standing'} bar: fill in ${left.join(' and ')} too, or clear its other figures.`);
  return { kg, sag, breaks: no(breaks) ? null : breaks };
}

let ownAsked = 0;
async function useOwn() {
  const id = ++ownAsked;
  const refuse = (text) => tellOwn(own ? `${text} “${own.name}” stays as it was.` : text);
  if (document.querySelector('#own input:invalid')) return refuse('One of the figures is not a number, or is less than 0.');
  const missing = [];
  const [lying, standing] = [bar('lying', missing), bar('standing', missing)];
  const rises = $('rises').valueAsNumber;
  if (missing.length) return refuse(missing.join(' '));
  if (!lying && !standing && Number.isNaN(rises)) return refuse('Fill in a weight and how far a bar sinks, for one bar at least, or how far the ends rise.');
  try {
    let material = $('own-material').value;
    if (lying || standing) material = await sums('measured', { material, lying, standing });
    if (!Number.isNaN(rises)) material = await sums('curled', { material, rises });
    if (id !== ownAsked) return;
    setOwn(material);
    setAside = null;
    $('material').value = $('clip-material').value = 'own';
    changed();
    checkClip();
    inUse(keep(material));
  } catch (error) {
    if (id === ownAsked) refuse(`${error.message}.`);
  }
}

/** Forget your own plastic. What was worked out with it goes too; what was worked out with another stays. */
function removeOwn() {
  ownAsked++;
  const [part, clip] = ['material', 'clip-material'].map((id) => $(id).value === 'own');
  keep(null);
  setOwn(null);
  if (setAside === 'own') setAside = USUAL.material;
  if (part) changed();
  if (clip) checkClip();
  tellOwn('Removed. The lists have only the plastics that come with the page.');
  $('own-material').focus(); // The button that had it is gone.
}

/** Start with the plastic kept in this browser, if the engine still takes it. */
async function findOwn() {
  let kept = null;
  try { kept = localStorage.getItem(OWN); } catch { /* Nothing may be kept here. */ }
  if (kept === null) return setOwn(null);
  try {
    setOwn(await sums('material', { material: JSON.parse(kept) }));
    $('material').value = $('clip-material').value = 'own';
    inUse(true);
  } catch (error) {
    setOwn(null);
    if (error.stopped) return tellOwn(`${error.message}.`); // That says nothing about what is kept.
    keep(null);
    tellOwn('The plastic kept in this browser could not be used any more, so it was removed.');
  }
}
$('bars').addEventListener('click', () => download('bars', 'test-bars.stl', 'own-status'));
$('own-use').addEventListener('click', useOwn);
$('own-remove').addEventListener('click', removeOwn);

// ---- The page

const TABS = ['bend', 'clip', 'size', 'own'];
function tab(name) {
  for (const each of TABS) {
    $(each).hidden = each !== name;
    $(`tab-${each}`).setAttribute('aria-selected', String(each === name));
    $(`tab-${each}`).tabIndex = each === name ? 0 : -1;
  }
}
TABS.forEach((name, i) => {
  $(`tab-${name}`).addEventListener('click', () => tab(name));
  $(`tab-${name}`).addEventListener('keydown', (e) => {
    const by = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (!by) return;
    const next = TABS[(i + by + TABS.length) % TABS.length];
    tab(next);
    $(`tab-${next}`).focus();
  });
});

try {
  known = (await sums('materials')).map((m) => ({ ...m, value: m.name.toLowerCase() }));
  await findOwn();
} catch (error) {
  say(`${error.message}.`);
}
checkClip();
if (!file) openExample();
