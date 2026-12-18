// The browser build under Node: the module loads outside a worker (start() leaves the page alone) and reads a
// workbook. Run after `just inversedesignworks wasm`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { initSync, read_workbook } from "../pkg/inversedesignworks_wasm.js";

initSync({ module: readFileSync(new URL("../pkg/inversedesignworks_wasm_bg.wasm", import.meta.url)) });

test("read_workbook gives sheets, records and inferred columns", () => {
  const csv = readFileSync(new URL("../examples/campaigns.csv", import.meta.url));
  const book = JSON.parse(read_workbook(csv, 0));
  assert.deepEqual(book.sheets, ["Sheet1"]);
  assert.equal(book.dataset.headers[5], "new_customers");
  assert.equal(book.dataset.rows.length, 40);
  assert.equal(book.columns[4].kind, "Category");
  assert.throws(() => read_workbook(csv, 2), /no sheet 2/);
});
