// The model on a canvas, with the places the findings are at painted on it and boxed. WebGL2 and nothing else.

const PAINTED = 48; // Boxes the shader paints; every finding given still gets its outline.

const SOLID_VERTEX = `#version 300 es
uniform mat4 view;
in vec3 at;
out vec3 place;
void main() { place = at; gl_Position = view * vec4(at, 1.0); }`;

const SOLID_FRAGMENT = `#version 300 es
precision highp float;
uniform vec3 eye, base;
uniform vec3 low[${PAINTED}], high[${PAINTED}];
uniform vec4 paint[${PAINTED}];
uniform int boxes;
in vec3 place;
out vec4 color;
void main() {
  vec3 facing = normalize(cross(dFdx(place), dFdy(place)));
  vec3 toEye = normalize(eye - place);
  if (dot(facing, toEye) < 0.0) facing = -facing;
  vec3 c = base;
  for (int i = boxes - 1; i >= 0; i--) {
    if (all(greaterThanEqual(place, low[i])) && all(lessThanEqual(place, high[i]))) c = mix(c, paint[i].rgb, paint[i].a);
  }
  float light = 0.45 + 0.35 * abs(dot(facing, toEye)) + 0.2 * max(0.0, dot(facing, normalize(vec3(-0.4, -0.6, 1.0))));
  color = vec4(c * light, 1.0);
}`;

const LINE_VERTEX = `#version 300 es
uniform mat4 view;
in vec3 at;
in vec4 ink;
out vec4 shade;
void main() { shade = ink; gl_Position = view * vec4(at, 1.0); }`;

const LINE_FRAGMENT = `#version 300 es
precision mediump float;
uniform float strength;
in vec4 shade;
out vec4 color;
void main() { color = vec4(shade.rgb, 1.0) * (shade.a * strength); }`;

const sub = (a, b) => a.map((c, k) => c - b[k]);
const dot = (a, b) => a.reduce((sum, c, k) => sum + c * b[k], 0);
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const unit = (a) => { const long = Math.hypot(...a) || 1; return a.map((c) => c / long); };
const clamp = (n, low, high) => Math.min(high, Math.max(low, n));

export class Viewer {
  constructor(canvas) {
    this.canvas = canvas;
    const gl = canvas.getContext('webgl2', { antialias: true, alpha: true });
    if (!gl) throw new Error('this browser has no WebGL 2');
    this.gl = gl;
    this.solid = this.program(SOLID_VERTEX, SOLID_FRAGMENT);
    this.line = this.program(LINE_VERTEX, LINE_FRAGMENT);
    this.buffers = { model: gl.createBuffer(), lines: gl.createBuffer() };
    this.count = 0;
    this.lines = 0;
    this.marks = [];
    this.turn = [-0.6, 0.35];
    this.listen();
    new ResizeObserver(() => this.draw()).observe(canvas);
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

  /** Show a model: its corners. */
  show(positions) {
    const { gl } = this;
    const box = { min: [Infinity, Infinity, Infinity], max: [-Infinity, -Infinity, -Infinity] };
    positions.forEach((c, i) => {
      if (c < box.min[i % 3]) box.min[i % 3] = c;
      if (c > box.max[i % 3]) box.max[i % 3] = c;
    });
    this.box = box;
    this.center = box.min.map((c, k) => (c + box.max[k]) / 2);
    this.radius = Math.hypot(...sub(box.max, box.min)) / 2 || 1;
    this.target = this.center;
    this.far = this.radius * 2.7;
    this.turn = [-0.6, 0.35];
    // Around the middle, so that a part far from the origin is drawn as finely as any other.
    const [x, y, z] = this.center;
    for (let i = 0; i < positions.length; i += 3) {
      positions[i] -= x;
      positions[i + 1] -= y;
      positions[i + 2] -= z;
    }
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffers.model);
    gl.bufferData(gl.ARRAY_BUFFER, positions, gl.STATIC_DRAW);
    this.count = positions.length / 3;
    this.mark([]);
  }

  /** Mark places: `[{min, max, color: [r, g, b]}]`, the most important first; `chosen` is one of them, or -1. */
  mark(marks, chosen = -1) {
    if (!this.box) return;
    this.marks = marks;
    this.chosen = chosen;
    const { gl, center } = this;
    const points = [];
    const segment = (a, b, ink) => points.push(...sub(a, center), ...ink, ...sub(b, center), ...ink);
    // The bed: a grid under the part, 10 mm apart, or more for a big one.
    const step = 10 ** Math.max(0, Math.ceil(Math.log10(this.radius / 80))) * 10;
    const [low, high] = [this.box.min, this.box.max];
    const from = [0, 1].map((k) => (Math.floor(low[k] / step) - 1) * step);
    const to = [0, 1].map((k) => (Math.ceil(high[k] / step) + 1) * step);
    const grey = [0.5, 0.5, 0.5, 0.35];
    for (let x = from[0]; x <= to[0] + step / 2; x += step) segment([x, from[1], low[2]], [x, to[1], low[2]], grey);
    for (let y = from[1]; y <= to[1] + step / 2; y += step) segment([from[0], y, low[2]], [to[0], y, low[2]], grey);
    this.bed = points.length / 7;
    const gap = this.radius * 0.004;
    marks.forEach(({ min, max, color }, i) => {
      const ink = [...color, chosen === -1 || chosen === i ? 1 : 0.35];
      const corner = (n) => [0, 1, 2].map((k) => ((n >> k) & 1 ? max[k] + gap : min[k] - gap));
      for (let n = 0; n < 8; n++) {
        for (const bit of [1, 2, 4]) if (!(n & bit)) segment(corner(n), corner(n | bit), ink);
      }
    });
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffers.lines);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(points), gl.DYNAMIC_DRAW);
    this.lines = points.length / 7;
    this.draw();
  }

  /** Turn to a marked place: what hangs is seen from below. */
  look({ min, max }, below) {
    this.target = min.map((c, k) => (c + max[k]) / 2);
    const size = Math.hypot(...sub(max, min));
    this.far = clamp(size * 2.2, this.radius * 0.8, this.radius * 2.7);
    this.turn = [this.turn[0], below ? -0.45 : 0.35];
    this.draw();
  }

  whole() {
    if (!this.box) return;
    this.target = this.center;
    this.far = this.radius * 2.7;
    this.turn = [-0.6, 0.35];
    this.draw();
  }

  orbit(x, y) {
    this.turn = [this.turn[0] - x, clamp(this.turn[1] + y, -1.5, 1.5)];
    this.draw();
  }

  zoom(by) {
    if (!this.box) return;
    this.far = clamp(this.far * by, this.radius * 0.05, this.radius * 8);
    this.draw();
  }

  listen() {
    const { canvas } = this;
    const fingers = new Map();
    const spread = () => { const [a, b] = [...fingers.values()]; return Math.hypot(a[0] - b[0], a[1] - b[1]); };
    canvas.addEventListener('pointerdown', (e) => {
      canvas.setPointerCapture(e.pointerId);
      fingers.set(e.pointerId, [e.clientX, e.clientY]);
    });
    canvas.addEventListener('pointermove', (e) => {
      const was = fingers.get(e.pointerId);
      if (!was) return;
      const before = fingers.size === 2 ? spread() : 0;
      fingers.set(e.pointerId, [e.clientX, e.clientY]);
      if (fingers.size === 2) this.zoom(before / (spread() || 1));
      else this.orbit((e.clientX - was[0]) * 0.01, (e.clientY - was[1]) * 0.01);
    });
    for (const end of ['pointerup', 'pointercancel']) canvas.addEventListener(end, (e) => fingers.delete(e.pointerId));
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
    canvas.addEventListener('webglcontextlost', (e) => e.preventDefault());
  }

  /** Draw at the next frame, once however often it is asked. */
  draw() {
    this.asked ??= requestAnimationFrame(() => { this.asked = null; this.paint(); });
  }

  paint() {
    const { gl, canvas } = this;
    const sharp = Math.min(window.devicePixelRatio || 1, 2);
    const [w, h] = [Math.round(canvas.clientWidth * sharp), Math.round(canvas.clientHeight * sharp)];
    if (canvas.width !== w || canvas.height !== h) [canvas.width, canvas.height] = [w, h];
    gl.viewport(0, 0, w, h);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    if (!this.count || !w || !h) return;

    const [yaw, pitch] = this.turn;
    const target = sub(this.target, this.center);
    const back = [Math.sin(yaw) * Math.cos(pitch), -Math.cos(yaw) * Math.cos(pitch), Math.sin(pitch)];
    // On a narrow canvas, step back so that the part still fits.
    const far = this.far * Math.max(1, h / w);
    const eye = target.map((c, k) => c + back[k] * far);
    const right = unit(cross([0, 0, 1], back));
    const up = cross(back, right);
    const [near, end] = [Math.max(far - this.radius * 3, far * 0.02), far + this.radius * 4];
    const lens = 1 / Math.tan(0.4);
    const row = (axis, scale) => [...axis.map((c) => c * scale), -dot(axis, eye) * scale];
    const [rx, ry, rz] = [row(right, (lens * h) / w), row(up, lens), row(back, 1)];
    const [a, b] = [(near + end) / (near - end), (2 * near * end) / (near - end)];
    const view = new Float32Array([0, 1, 2, 3].flatMap((k) => [rx[k], ry[k], a * rz[k] + (k === 3 ? b : 0), -rz[k]]));

    gl.enable(gl.DEPTH_TEST);
    gl.disable(gl.BLEND);
    gl.useProgram(this.solid);
    const at = (program, name) => gl.getUniformLocation(program, name);
    gl.uniformMatrix4fv(at(this.solid, 'view'), false, view);
    gl.uniform3fv(at(this.solid, 'eye'), eye);
    gl.uniform3fv(at(this.solid, 'base'), [0.72, 0.75, 0.78]);
    const painted = this.marks.slice(0, PAINTED);
    const pad = Math.max(0.06, this.radius * 0.002);
    gl.uniform1i(at(this.solid, 'boxes'), painted.length);
    if (painted.length) {
      gl.uniform3fv(at(this.solid, 'low'), painted.flatMap((m) => sub(m.min, this.center).map((c) => c - pad)));
      gl.uniform3fv(at(this.solid, 'high'), painted.flatMap((m) => sub(m.max, this.center).map((c) => c + pad)));
      gl.uniform4fv(at(this.solid, 'paint'),
        painted.flatMap((m, i) => [...m.color, this.chosen === -1 || this.chosen === i ? 0.95 : 0.3]));
    }
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffers.model);
    const place = gl.getAttribLocation(this.solid, 'at');
    gl.enableVertexAttribArray(place);
    gl.vertexAttribPointer(place, 3, gl.FLOAT, false, 0, 0);
    gl.enable(gl.POLYGON_OFFSET_FILL);
    gl.polygonOffset(1, 1);
    gl.drawArrays(gl.TRIANGLES, 0, this.count);
    gl.disable(gl.POLYGON_OFFSET_FILL);
    gl.disableVertexAttribArray(place);

    gl.useProgram(this.line);
    gl.uniformMatrix4fv(at(this.line, 'view'), false, view);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffers.lines);
    const [corner, ink] = ['at', 'ink'].map((name) => gl.getAttribLocation(this.line, name));
    gl.enableVertexAttribArray(corner);
    gl.enableVertexAttribArray(ink);
    gl.vertexAttribPointer(corner, 3, gl.FLOAT, false, 28, 0);
    gl.vertexAttribPointer(ink, 4, gl.FLOAT, false, 28, 12);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.uniform1f(at(this.line, 'strength'), 1);
    gl.drawArrays(gl.LINES, 0, this.lines);
    // What the part hides shows through, faintly.
    gl.disable(gl.DEPTH_TEST);
    gl.uniform1f(at(this.line, 'strength'), 0.3);
    gl.drawArrays(gl.LINES, this.bed, this.lines - this.bed);
    gl.disableVertexAttribArray(corner);
    gl.disableVertexAttribArray(ink);
  }
}
