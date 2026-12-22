// The WebAssembly build against the native command line: the same index file, byte for byte, and the same results.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const { Index } = createRequire(import.meta.url)("../pkg/node/searchworks_wasm.js");
const pages = resolve(import.meta.dirname, "../crates/searchworks/tests/data/pages.json");
const target = process.env.CARGO_TARGET_DIR || resolve(import.meta.dirname, "../../../target");
const cli = (...args) => execFileSync(join(target, "release/searchworks"), args, { encoding: "utf8" });

const dir = mkdtempSync(join(tmpdir(), "searchworks-"));
try {
  const file = join(dir, "search.idx");
  cli("build", pages, "--no-store", "--out", file, "--json");
  const built = Index.build(JSON.parse(readFileSync(pages, "utf8")));
  assert.deepEqual(Buffer.from(built.toBytes()), readFileSync(file));

  const index = new Index(readFileSync(file));
  for (const query of ["bread", "bake honey", "CREME", "lentl", "тепло", "東京", "o", "nowhere", ""]) {
    const got = index.search(query);
    const want = JSON.parse(cli("search", file, query, "--json"));
    // The two builds take logarithms their own way, so scores may differ in the last digits.
    for (const [i, hit] of got.hits.entries()) {
      assert.ok(Math.abs(hit.score - want.hits[i].score) < 1e-5 * hit.score, `${query}: ${hit.score}`);
      hit.score = want.hits[i].score;
    }
    assert.deepEqual(got, want, query);
    console.log(`${JSON.stringify(query)}: ${got.total} found`);
  }
  assert.equal(index.search("bread", 1).hits.length, 1);
  assert.throws(() => new Index(new Uint8Array([1, 2, 3])), /not a searchworks index/);
  assert.throws(() => Index.build([{ url: "/" }]), /missing field/);
} finally {
  rmSync(dir, { recursive: true, force: true });
}
