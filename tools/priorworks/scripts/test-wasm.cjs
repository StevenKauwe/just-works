// Run the WebAssembly build under Node against the reference's numbers.
//
// With the generated fixtures (fixtures/, scripts/dump_*.py) it uses the full-precision weights and tables there.
// Without them (as in CI) it uses the small committed data: the tiny model in tests/data (read straight from its
// PyTorch checkpoint, exact comparison) and the real 16-bit weights in models/ on a small table. Build first
// with `just priorworks wasm` and `just priorworks weights` (`just priorworks check` does both).
//
// Usage: node scripts/test-wasm.cjs [simd|relaxed|scalar]     (which build of the engine; default simd)
const fs = require("fs"), path = require("path");
const build = process.argv[2] || "simd";
if (!["simd", "relaxed", "scalar"].includes(build)) { console.error(`unknown build ${build}: simd, relaxed or scalar`); process.exit(2); }
const { Weights, combineProba, defaultTemperature, toBundle, calibrate, memoryBytes } = require(`../pkg/node-${build}/priorworks_wasm.js`);
console.log(`engine build: ${build}`);
const root = path.join(__dirname, "..");
const fx = path.join(root, "fixtures"), small = path.join(root, "crates", "priorworks", "tests", "data");
const full = fs.existsSync(path.join(fx, "classifier-v2.tirs"));
function bundle(file) {
  const b = fs.readFileSync(file), n = Number(b.readBigUInt64LE(8)), out = {};
  for (const line of b.subarray(16, 16 + n).toString().trim().split("\n")) {
    const [name, dtype, off, len] = line.split(" ");
    const raw = b.buffer.slice(b.byteOffset + +off, b.byteOffset + +off + +len);
    out[name] = dtype === "float64" ? new Float64Array(raw) : dtype === "int32" ? new Int32Array(raw) : new Uint8Array(raw);
  }
  return out;
}
function fail(msg) { console.error(msg); process.exit(1); }
function worstOf(a, b) { let w = 0; for (let i = 0; i < a.length; i++) w = Math.max(w, Math.abs(a[i] - b[i])); return w; }
// the web page's copy of the weights: parts listed in a .json beside them
function halfWeights(kind) {
  const dir = path.join(root, "models"), list = JSON.parse(fs.readFileSync(path.join(dir, `${kind}-v2-half.json`), "utf8"));
  const bytes = Buffer.concat(list.parts.map(p => fs.readFileSync(path.join(dir, p.file))));
  if (bytes.length !== list.bytes) fail(`models/${kind}: parts add up to ${bytes.length} bytes, the list says ${list.bytes}`);
  return bytes;
}

// Fit and predict a table fixture, compare with the reference within `tol`, then check that fitting one member
// at a time and combining (what a pool of browser workers does) gives exactly the same numbers.
function classify(weights, label, file, members, tol, kv = "f32") {
  const d = bundle(file);
  const rows = d.y_train.length, features = d.x_train.length / rows;
  const labels = [...new Set(d.y_train)].sort((a, b) => a - b);
  const y = Uint32Array.from(d.y_train, v => labels.indexOf(v));
  let t = Date.now();
  const fitted = weights.fitClassifier(d.x_train, y, rows, features, members, kv);
  const fitMs = Date.now() - t;
  const n = d.x_test.length / features;
  t = Date.now();
  const proba = weights.predictProba(fitted, d.x_test, n);
  const worst = worstOf(proba, d.proba);
  console.log(`${label}: ${rows} x ${features}, ${members} members: fit ${fitMs} ms, predict ${n} rows ${Date.now() - t} ms, worst probability difference from the reference ${worst.toExponential(2)} (allowed ${tol})`);
  if (!(worst < tol)) fail("MISMATCH");
  const sums = new Float64Array(proba.length);
  for (let m = 0; m < members; m++) {
    const part = weights.predictSums(weights.fitClassifierMember(d.x_train, y, rows, features, members, m, kv, ""), d.x_test, n);
    for (let i = 0; i < sums.length; i++) sums[i] += part[i];
  }
  const apart = worstOf(combineProba(sums, proba.length / n, members, defaultTemperature()), proba);
  console.log(`${label}: one member at a time, combined: differs from the whole-ensemble path by ${apart} (must be 0)`);
  if (apart !== 0) fail("MISMATCH between the one-member and whole-ensemble paths");
}

function regress(weights, label, file, members, tol, kv) {
  const d = bundle(file);
  const rows = d.y_train.length, features = d.x_train.length / rows, n = d.x_test.length / features;
  const out = weights.predictRegression(weights.fitRegressor(d.x_train, d.y_train, rows, features, members, kv), d.x_test, n);
  if (out.length !== 4 * n) fail(`${label}: expected four regression fields per row`);
  const [loRef, upperFloor, upperCeiling] = [0.05, 0.9, 0.9995].map(a => d.alphas.indexOf(a));
  if ([loRef, upperFloor, upperCeiling].includes(-1)) fail(`${label}: missing reference quantiles`);
  const errors = [0, 0, 0];
  for (let row = 0; row < n; row++) {
    const fields = out.subarray(4 * row, 4 * row + 4);
    const [, median, low, high] = fields;
    const qs = d.quantiles.subarray(row * d.alphas.length, (row + 1) * d.alphas.length);
    const ref = [d.mean[row], d.median[row], qs[loRef]];
    for (let j = 0; j < ref.length; j++) errors[j] = Math.max(errors[j], Math.abs(fields[j] - ref[j]));
    // Fixtures have p90 and p99.95, not p95. The site harness checks the exported p95 against the CLI.
    if (!fields.every(Number.isFinite) || !(low <= median && median <= high && qs[upperFloor] - tol <= high && high <= qs[upperCeiling] + tol)) {
      fail(`${label}: regression interval at row ${row + 1} is non-finite, out of order, or outside the reference bracket`);
    }
  }
  console.log(`${label}: worst reference difference in mean, median, q05: ${errors.map(e => e.toExponential(2)).join(", ")} (allowed ${tol})`);
  if (!errors.every(e => e < tol)) fail(`${label}: MISMATCH against the regression reference`);
  if (members > 1) {
    const sums = new Float64Array(out.length);
    for (let m = 0; m < members; m++) {
      const fit = weights.fitRegressorMember(d.x_train, d.y_train, rows, features, members, m, kv, "");
      const part = weights.predictRegression(fit, d.x_test, n);
      if (part.length !== out.length) fail(`${label}: member ${m} has the wrong regression shape`);
      for (let i = 0; i < sums.length; i++) sums[i] += part[i];
    }
    const apart = worstOf(sums.map(v => v * (1 / members)), out);
    console.log(`${label}: ${members} split members vs whole ensemble on all four fields: ${apart} (must be 0)`);
    if (apart !== 0) fail(`${label}: MISMATCH between split and whole regression ensembles`);
  }
}

// Always keep a fast, non-degenerate split-ensemble witness, even when full fixtures are also present.
const tinyReg = new Weights(fs.readFileSync(path.join(small, "tiny-reg.ckpt")));
if (!tinyReg.isRegression) fail("the tiny regression checkpoint was not recognised as one");
regress(tinyReg, "tiny-reg-a (4 members)", path.join(small, "tiny-reg-a.tirs"), 4, 1e-4, "f32");

if (full) {
  let t = Date.now();
  const weights = new Weights(fs.readFileSync(path.join(fx, "classifier-v2.tirs")));
  console.log(`weights loaded in ${Date.now() - t} ms`);
  classify(weights, "table-b", path.join(fx, "table-b.tirs"), 3, 2e-4);
  classify(weights, "table-a", path.join(fx, "table-a.tirs"), 8, 2e-4);
  // Half-size weights (16-bit floats): made here from the full file, loaded, and compared with the reference.
  const fullBytes = fs.readFileSync(path.join(fx, "classifier-v2.tirs"));
  const half = toBundle(fullBytes, true);
  const onDisk = path.join(fx, "classifier-v2-half.tirs");
  const same = fs.existsSync(onDisk) ? Buffer.compare(Buffer.from(half), fs.readFileSync(onDisk)) === 0 : null;
  console.log(`half-size weights: ${(fullBytes.length / 1e6).toFixed(1)} MB -> ${(half.length / 1e6).toFixed(1)} MB${same === null ? "" : same ? " (identical to fixtures/classifier-v2-half.tirs)" : " (DIFFERS from fixtures/classifier-v2-half.tirs)"}`);
  if (same === false) fail("MISMATCH");
  classify(new Weights(half), "table-a, half weights, 16-bit fitted model", path.join(fx, "table-a.tirs"), 8, 2e-3, "i16");
  const ck = path.join(root, "ref", "ckpt", "tabicl-regressor-v2-20260212.ckpt");
  if (fs.existsSync(ck)) {
    t = Date.now();
    const reg = new Weights(fs.readFileSync(ck));
    console.log(`regression checkpoint converted and loaded in ${Date.now() - t} ms; isRegression = ${reg.isRegression}`);
    regress(reg, "reg-b (16-bit cache)", path.join(fx, "reg-b.tirs"), 1, 2e-2, "i16");
  }
} else {
  console.log("fixtures/ not generated: using the small committed data (tests/data, models/)");
  // the tiny model, from its PyTorch checkpoint, at full precision: only rounding separates it from the reference
  const tiny = new Weights(fs.readFileSync(path.join(small, "tiny-clf.ckpt")));
  classify(tiny, "tiny-table", path.join(small, "tiny-table.tirs"), 8, 1e-5);
  classify(tiny, "tiny-many (14 classes)", path.join(small, "tiny-many.tirs"), 2, 1e-5);
  regress(tinyReg, "tiny-reg-b", path.join(small, "tiny-reg-b.tirs"), 1, 1e-4, "f32");
  // the real model at 16 bits against the reference's full-precision answers (see tests/reference.rs for why 5e-3)
  classify(new Weights(halfWeights("classifier")), "table-b, 16-bit weights", path.join(small, "table-b.tirs"), 3, 5e-3);
  regress(new Weights(halfWeights("regressor")), "reg-b, 16-bit weights", path.join(small, "reg-b.tirs"), 1, 0.04, "f32");
}
console.log(`engine memory ${(memoryBytes() / 1e6).toFixed(0)} MB; inner-loop speed here: ${(Math.max(...Array.from({ length: 16 }, () => calibrate(25))) / 1e9).toFixed(2)} billion multiply-adds a second (best of 16 short bursts)`);
