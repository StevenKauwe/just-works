// The part on a canvas: bent as far as asked, coloured by strain, with where it is held and pushed painted on it.
// WebGL2 and nothing else.

const PLACES = 12; // Places the shader paints.

const SOLID_VERTEX = `#version 300 es
uniform mat4 view;
uniform float amount;
in vec3 at, move;
in float share;
out vec3 rest, place;
out float strain;
void main() {
  rest = at;
  place = at + move * amount;
  strain = share;
  gl_Position = view * vec4(place, 1.0);
}`;

const SOLID_FRAGMENT = `#version 300 es
precision highp float;
uniform vec3 eye;
uniform vec3 low[${PLACES}], high[${PLACES}], ink[${PLACES}];
uniform vec4 ball[${PLACES}];
uniform int places;
uniform float amount, painted;
in vec3 rest, place;
in float strain;
out vec4 color;
void main() {
  vec3 facing = normalize(cross(dFdx(place), dFdy(place)));
  vec3 toEye = normalize(eye - place);
  if (dot(facing, toEye) < 0.0) facing = -facing;
  float s = strain * amount * painted;
  vec3 c = mix(vec3(0.72, 0.75, 0.78), vec3(0.98, 0.80, 0.26), smoothstep(0.08, 0.55, s));
  c = mix(c, vec3(0.88, 0.22, 0.14), smoothstep(0.55, 1.0, s));
  c = mix(c, vec3(0.42, 0.04, 0.16), smoothstep(1.0, 2.0, s));
  for (int i = 0; i < places; i++) {
    float edge = distance(rest, ball[i].xyz) - ball[i].w;
    if (edge < 0.0 && all(greaterThanEqual(rest, low[i])) && all(lessThanEqual(rest, high[i]))) {
      bool rim = ball[i].w < 1e8 && edge > -0.16 * ball[i].w;
      c = mix(c, ink[i], rim ? 0.95 : 0.55);
    }
  }
  float light = 0.45 + 0.35 * abs(dot(facing, toEye)) + 0.2 * max(0.0, dot(facing, normalize(vec3(-0.4, -0.6, 1.0))));
  color = vec4(c * light, 1.0);
}`;

const LINE_VERTEX = `#version 300 es
uniform mat4 view;
uniform vec3 shift;
in vec3 at;
in vec4 ink;
out vec4 shade;
void main() { shade = ink; gl_Position = view * vec4(at + shift, 1.0); }`;

const LINE_FRAGMENT = `#version 300 es
precision mediump float;
uniform float strength;
in vec4 shade;
out vec4 color;
void main() { color = vec4(shade.rgb, 1.0) * (shade.a * strength); }`;

const add = (a, b, by = 1) => a.map((c, k) => c + by * b[k]);
const sub = (a, b) => add(a, b, -1);
const dot = (a, b) => a.reduce((sum, c, k) => sum + c * b[k], 0);
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const unit = (a) => { const long = Math.hypot(...a) || 1; return a.map((c) => c / long); };
const clamp = (n, low, high) => Math.min(high, Math.max(low, n));
const LENS = 1 / Math.tan(0.4);

export class Viewer {
  /** `onpick({ at, facing })` is called with the place clicked and which way the surface there faces. */
  constructor(canvas, onpick) {
    this.canvas = canvas;
    this.onpick = onpick;
    const gl = canvas.getContext('webgl2', { antialias: true, alpha: true });
    if (!gl) throw new Error('this browser has no WebGL 2');
    this.gl = gl;
    this.numbers = Object.fromEntries(['at', 'move', 'share', 'bed', 'arrow'].map((name) => [name, new Float32Array()]));
    this.load();
    this.counts = { solid: 0, bed: 0, arrow: 0 };
    this.places = [];
    this.amount = 0;
    this.painted = 1;
    this.follow = [0, 0, 0];
    this.turn = [-0.5, 0.75];
    this.listen();
    new ResizeObserver(() => this.draw()).observe(canvas);
  }

  /** Everything the GPU holds, at the start and again when the browser took it away. */
  load() {
    this.solid = this.program(SOLID_VERTEX, SOLID_FRAGMENT);
    this.line = this.program(LINE_VERTEX, LINE_FRAGMENT);
    this.buffers = {};
    for (const [name, numbers] of Object.entries(this.numbers)) {
      this.buffers[name] = this.gl.createBuffer();
      this.fill(name, numbers);
    }
  }

  program(vertex, fragment) {
    const { gl } = this;
    const program = gl.createProgram();
    for (const [kind, source] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
      const shader = gl.createShader(kind);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(shader));
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program));
    return program;
  }

  fill(name, numbers) {
    const { gl } = this;
    this.numbers[name] = numbers;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffers[name]);
    gl.bufferData(gl.ARRAY_BUFFER, numbers, gl.DYNAMIC_DRAW);
  }

  /** Show a new model at rest: its corners and its bounds. */
  open(positions, bounds) {
    this.box = { low: bounds.slice(0, 3), high: bounds.slice(3) };
    this.center = add(this.box.low, this.box.high).map((c) => c / 2);
    this.radius = Math.hypot(...sub(this.box.high, this.box.low)) / 2 || 1;
    this.model = this.centered(positions);
    this.unbend();
    this.bed();
    this.whole();
  }

  // Around the middle, so that a part far from the origin is drawn as finely as any other.
  centered(positions) {
    for (let i = 0; i < positions.length; i++) positions[i] -= this.center[i % 3];
    return positions;
  }

  /** Back to the model at rest. */
  unbend() {
    if (!this.model) return;
    this.follow = [0, 0, 0];
    this.shape(this.model, new Float32Array(this.model.length), new Float32Array(this.model.length / 3));
  }

  /** Show it bent: the corners at rest, how each moves, its strain as a share of what the plastic takes once, and how
   * far the pushed place goes, for the arrow to go with it. */
  bend(positions, moves, share, follow) {
    this.follow = follow;
    this.shape(this.centered(positions), moves, share);
  }

  shape(at, move, share) {
    this.fill('at', at);
    this.fill('move', move);
    this.fill('share', share);
    this.counts.solid = share.length;
    this.draw();
  }

  /** Bend it so far: 1 is all the way, more is drawn larger than life. `strain` is how much of the colour to show. */
  pose(amount, strain = 1) {
    this.amount = amount;
    this.painted = amount ? strain / amount : 0;
    this.draw();
  }

  /** Paint places: `[{ low, high, ball: [x, y, z, radius], ink }]`, and draw an arrow `{ from, toward, ink }`. */
  mark(places, arrow) {
    if (!this.box) return;
    this.places = places.slice(0, PLACES);
    const points = [];
    if (arrow) {
      const long = this.radius * 0.55;
      const way = unit(arrow.toward);
      const side = unit(cross(way, Math.abs(way[2]) < 0.9 ? [0, 0, 1] : [1, 0, 0]));
      const other = cross(way, side);
      const tip = sub(arrow.from, this.center);
      const [tail, neck] = [add(tip, way, -long), add(tip, way, -long * 0.32)];
      const corner = (p) => points.push(...p, ...arrow.ink, 1);
      const ring = (middle, r, i) => {
        const a = (i / 16) * Math.PI * 2;
        return add(add(middle, side, r * Math.cos(a)), other, r * Math.sin(a));
      };
      const [thin, wide] = [long * 0.035, long * 0.11];
      for (let i = 0; i < 16; i++) {
        for (const p of [ring(tail, thin, i), ring(tail, thin, i + 1), ring(neck, thin, i + 1)]) corner(p);
        for (const p of [ring(tail, thin, i), ring(neck, thin, i + 1), ring(neck, thin, i)]) corner(p);
        for (const p of [ring(neck, wide, i), ring(neck, wide, i + 1), tip]) corner(p);
        for (const p of [ring(neck, wide, i + 1), ring(neck, wide, i), neck]) corner(p);
      }
    }
    this.counts.arrow = points.length / 7;
    this.fill('arrow', new Float32Array(points));
    this.draw();
  }

  /** A grid under the part, 10 mm apart, or more for a big one. */
  bed() {
    const points = [];
    const { low, high } = this.box;
    const step = 10 ** Math.max(0, Math.ceil(Math.log10(this.radius / 80))) * 10;
    const from = [0, 1].map((k) => (Math.floor(low[k] / step) - 1) * step);
    const to = [0, 1].map((k) => (Math.ceil(high[k] / step) + 1) * step);
    const segment = (...ends) => { for (const e of ends) points.push(...sub(e, this.center), 0.5, 0.5, 0.5, 0.35); };
    for (let x = from[0]; x <= to[0] + step / 2; x += step) segment([x, from[1], low[2]], [x, to[1], low[2]]);
    for (let y = from[1]; y <= to[1] + step / 2; y += step) segment([from[0], y, low[2]], [to[0], y, low[2]]);
    this.counts.bed = points.length / 7;
    this.fill('bed', new Float32Array(points));
  }

  whole() {
    if (!this.box) return;
    this.far = this.radius * 2.8;
    this.turn = [-0.5, 0.75];
    this.draw();
  }

  orbit(x, y) {
    this.turn = [this.turn[0] - x, clamp(this.turn[1] + y, -1.5, 1.5)];
    this.draw();
  }

  zoom(by) {
    if (!this.box) return;
    this.far = clamp(this.far * by, this.radius * 0.2, this.radius * 8);
    this.draw();
  }

  listen() {
    const { canvas } = this;
    const fingers = new Map();
    let click = null; // Where a press began, while it may still be a click.
    const spread = () => { const [a, b] = [...fingers.values()]; return Math.hypot(a[0] - b[0], a[1] - b[1]); };
    canvas.addEventListener('pointerdown', (e) => {
      canvas.setPointerCapture(e.pointerId);
      fingers.set(e.pointerId, [e.clientX, e.clientY]);
      click = fingers.size === 1 && e.button === 0 ? [e.clientX, e.clientY] : null;
    });
    canvas.addEventListener('pointermove', (e) => {
      const was = fingers.get(e.pointerId);
      if (!was) return;
      if (click && Math.hypot(e.clientX - click[0], e.clientY - click[1]) < 5) return;
      click = null;
      const before = fingers.size === 2 ? spread() : 0;
      fingers.set(e.pointerId, [e.clientX, e.clientY]);
      if (fingers.size === 2) this.zoom(before / (spread() || 1));
      else this.orbit((e.clientX - was[0]) * 0.01, (e.clientY - was[1]) * 0.01);
    });
    canvas.addEventListener('pointerup', (e) => {
      fingers.delete(e.pointerId);
      const hit = click && this.pick(e.clientX, e.clientY);
      click = null;
      if (hit) this.onpick?.(hit);
    });
    canvas.addEventListener('pointercancel', (e) => { fingers.delete(e.pointerId); click = null; });
    canvas.addEventListener('wheel', (e) => {
      e.preventDefault();
      this.zoom(Math.exp(clamp(e.deltaY, -100, 100) * 0.002));
    }, { passive: false });
    canvas.addEventListener('keydown', (e) => {
      const act = {
        ArrowLeft: () => this.orbit(-0.1, 0), ArrowRight: () => this.orbit(0.1, 0),
        ArrowUp: () => this.orbit(0, 0.1), ArrowDown: () => this.orbit(0, -0.1),
        '+': () => this.zoom(0.85), '=': () => this.zoom(0.85), '-': () => this.zoom(1.18), 0: () => this.whole(),
      }[e.key];
      if (act) { e.preventDefault(); act(); }
    });
    canvas.addEventListener('webglcontextlost', (e) => e.preventDefault()); // So that it is given back.
    canvas.addEventListener('webglcontextrestored', () => { this.load(); this.draw(); });
  }

  /** Where the eye is, and its right, up and back. */
  camera() {
    const [w, h] = [this.canvas.clientWidth, this.canvas.clientHeight];
    const [yaw, pitch] = this.turn;
    const back = [Math.sin(yaw) * Math.cos(pitch), -Math.cos(yaw) * Math.cos(pitch), Math.sin(pitch)];
    const right = unit(cross([0, 0, 1], back));
    // On a narrow canvas, step back so that the part still fits.
    const far = this.far * Math.max(1, h / w);
    return { back, right, up: cross(back, right), far, eye: back.map((c) => c * far) };
  }

  /** The nearest place on the model at rest under a point of the window. */
  pick(clientX, clientY) {
    if (!this.model) return null;
    const { canvas, model } = this;
    const { back, right, up, eye } = this.camera();
    const frame = canvas.getBoundingClientRect();
    const x = ((clientX - frame.left) / frame.width) * 2 - 1;
    const y = 1 - ((clientY - frame.top) / frame.height) * 2;
    const ray = unit(add(add(back.map((c) => -c), right, (x * frame.width) / frame.height / LENS), up, y / LENS));
    let best = null;
    for (let i = 0; i < model.length; i += 9) {
      const a = [model[i], model[i + 1], model[i + 2]];
      const ab = [model[i + 3] - a[0], model[i + 4] - a[1], model[i + 5] - a[2]];
      const ac = [model[i + 6] - a[0], model[i + 7] - a[1], model[i + 8] - a[2]];
      const p = cross(ray, ac);
      const d = dot(ab, p);
      if (Math.abs(d) < 1e-12) continue;
      const s = sub(eye, a);
      const u = dot(s, p) / d;
      if (u < 0 || u > 1) continue;
      const q = cross(s, ab);
      const v = dot(ray, q) / d;
      const far = dot(ac, q) / d;
      if (v < 0 || u + v > 1 || far <= 0 || far >= (best?.far ?? Infinity)) continue;
      best = { far, facing: unit(cross(ab, ac)) };
    }
    return best && { at: add(add(eye, ray, best.far), this.center), facing: best.facing };
  }

  /** Draw at the next frame, once however often it is asked. */
  draw() {
    this.asked ??= requestAnimationFrame(() => { this.asked = null; this.paint(); });
  }

  paint() {
    const { gl, canvas, counts } = this;
    const sharp = Math.min(window.devicePixelRatio || 1, 2);
    const [w, h] = [Math.round(canvas.clientWidth * sharp), Math.round(canvas.clientHeight * sharp)];
    if (canvas.width !== w || canvas.height !== h) [canvas.width, canvas.height] = [w, h];
    gl.viewport(0, 0, w, h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    if (!counts.solid || !w || !h || gl.isContextLost()) return;

    const { back, right, up, far, eye } = this.camera();
    const [near, end] = [Math.max(far - this.radius * 4, far * 0.02), far + this.radius * 5];
    const row = (axis, scale) => [...axis.map((c) => c * scale), -dot(axis, eye) * scale];
    const [rx, ry, rz] = [row(right, (LENS * h) / w), row(up, LENS), row(back, 1)];
    const [a, b] = [(near + end) / (near - end), (2 * near * end) / (near - end)];
    const view = new Float32Array([0, 1, 2, 3].flatMap((k) => [rx[k], ry[k], a * rz[k] + (k === 3 ? b : 0), -rz[k]]));

    gl.enable(gl.DEPTH_TEST);
    gl.disable(gl.BLEND);
    gl.useProgram(this.solid);
    const at = (name) => gl.getUniformLocation(this.solid, name);
    gl.uniformMatrix4fv(at('view'), false, view);
    gl.uniform3fv(at('eye'), eye);
    gl.uniform1f(at('amount'), this.amount);
    gl.uniform1f(at('painted'), this.painted);
    gl.uniform1i(at('places'), this.places.length);
    if (this.places.length) {
      const pad = Math.max(0.05, this.radius * 0.004);
      const all = (of) => this.places.flatMap(of);
      gl.uniform3fv(at('low'), all((p) => sub(p.low, this.center).map((c) => c - pad)));
      gl.uniform3fv(at('high'), all((p) => sub(p.high, this.center).map((c) => c + pad)));
      gl.uniform4fv(at('ball'), all((p) => (p.ball ? [...sub(p.ball.slice(0, 3), this.center), p.ball[3]] : [0, 0, 0, 1e9])));
      gl.uniform3fv(at('ink'), all((p) => p.ink));
    }
    this.run(this.solid, gl.TRIANGLES, counts.solid, [['at', 'at', 3], ['move', 'move', 3], ['share', 'share', 1]]);

    gl.useProgram(this.line);
    gl.uniformMatrix4fv(gl.getUniformLocation(this.line, 'view'), false, view);
    const strength = gl.getUniformLocation(this.line, 'strength');
    const lines = (name) => [[name, 'at', 3, 28, 0], [name, 'ink', 4, 28, 12]];
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.uniform1f(strength, 1);
    const shift = gl.getUniformLocation(this.line, 'shift');
    gl.uniform3f(shift, 0, 0, 0);
    this.run(this.line, gl.LINES, counts.bed, lines('bed'));
    gl.uniform3fv(shift, this.follow.map((c) => c * this.amount));
    this.run(this.line, gl.TRIANGLES, counts.arrow, lines('arrow'));
    // What the part hides of the arrow shows through, faintly.
    gl.disable(gl.DEPTH_TEST);
    gl.uniform1f(strength, 0.25);
    this.run(this.line, gl.TRIANGLES, counts.arrow, lines('arrow'));
  }

  run(program, kind, count, inputs) {
    const { gl } = this;
    if (!count) return;
    const places = inputs.map(([buffer, name, size, step = 0, from = 0]) => {
      const place = gl.getAttribLocation(program, name);
      gl.bindBuffer(gl.ARRAY_BUFFER, this.buffers[buffer]);
      gl.enableVertexAttribArray(place);
      gl.vertexAttribPointer(place, size, gl.FLOAT, false, step, from);
      return place;
    });
    gl.drawArrays(kind, 0, count);
    places.forEach((place) => gl.disableVertexAttribArray(place));
  }
}
