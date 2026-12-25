# SheetWorks

Workbooks as the way in. People keep their data in spreadsheets laid out their own way: a title row above the
header, columns named however their office names them, times typed as `9:00 AM` in one row and stored as a fraction
of a day in the next, a "CANCELLED" note in place of a status column. SheetWorks reads such a sheet with a
**plugin**, a small JSON mapping someone reviews once, and gives back typed rows. It then plans the exact cells to
write so that new values show up in the same workbook, in columns the plugin adds beside the person's own.

It does not open or save `.xlsx` files. Whatever holds the workbook (a spreadsheet engine in the browser, a
command-line tool, a script) reads the cells into a small JSON document and applies the planned writes. That keeps
SheetWorks one pure function, the same natively and in WebAssembly, byte for byte.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works.

## The pieces

- **Cells** (`sheetworks.cells/1`): every sheet's name and its rows of cells, each `null`, a bool, a number or text.
  Dates and times come as whatever the reader gives: a spreadsheet serial number or text. A whole number past 2^53
  is refused rather than rounded: send it as text. `date_system` is `"1900"` (the default) or `"1904"`, from the
  workbook's own setting, and says how date serials count. SheetWorks keeps its own record of the cells it
  wrote in a hidden sheet, `_sheetworks` (`sheet`, `cell`, and the value as JSON), so a cell that still holds the
  engine's value is never mistaken for a person's edit, and the record travels with the file. No table reads it.
- **Plugin** (`sheetworks.plugin/1`): for each table, which sheet (by name or pattern), how to find the header row,
  which columns mean which fields and how to parse each one, which rows to skip, the key, and:
  - **knobs**: an assumption made visible. A knob has a rule (`if` a condition, `then` one value, `else` another)
    and a sentence saying what it assumes. Its column shows the guess; a person who disagrees types over it. A blank
    cell, one equal to the guess, or one still holding the guess SheetWorks wrote reads back as `assumed` (so a
    guess follows its rule when the data changes); anything else a person typed reads back as `set`, and a value
    that does not parse as `invalid`, kept as it is and named in the problems. Overlays only ever write `assumed`
    knobs.
  - **results**: columns that show what a program or an agent decided (a venue, a start time). A value SheetWorks
    wrote reads back as `written`; one a person typed reads back as `pinned`, a decision to keep.
  - **script** (optional): Starlark for what a mapping can't say. It defines `transform(row)`, gets a row's parsed
    fields and returns fields to add or replace. Starlark has no files, network, clock, randomness, `load`, `while`
    or recursion, so a script is a pure function of its rows.
- **Extract** (`sheetworks.extract/1`): the rows with their fields, the cell each came from, every cell under a header as the workbook has it (`source`, so nothing unmapped is
  lost), knob values and states,
  result values and states, the rows skipped, and every cell that could not be read, named by its address (`'Events 2027'!D7`).
- **Writes** (`sheetworks.writes/1`): updates in (`{entity, key, field, value}`), cells out, including the record
  sheet's rows for them; `hide` names the sheets to keep hidden (create one that is missing). Missing knob and result
  columns are added after the sheet's last column with their labels, each sheet's new columns shared out so two
  tables never claim one. An update is refused and named, never guessed at, when its row's key is empty or on more
  than one row, or when another update wants a different value in the same cell. Values are written in the form the column
  reads back, so a written value reads back as itself.

Parsers and formatters come in pairs: `text`, `integer`, `number`, `bool`, `days` (canonical `MTWRFSU`, from `MWF`,
`TTh` and the like), `time` (from a fraction of a day, a serial, `9:00 AM` or an ISO time; written as
`9:00 AM`) and `date` (from a serial in the workbook's date system, ISO or `M/D/YYYY`; written as `M/D/YYYY`).

## On the command line

From the root of this repository:

```sh
examples=tools/sheetworks/examples
just sheetworks cli check $examples/events.plugin.json
just sheetworks cli run --plugin $examples/events.plugin.json --cells $examples/events.cells.json --json
just sheetworks cli overlay --plugin $examples/events.plugin.json --cells $examples/events.cells.json
just sheetworks cli plan --plugin $examples/events.plugin.json --cells $examples/events.cells.json --updates updates.json
```

`run` saves the extract in the just-works store as `sheetworks.extract`, and `plan` and `overlay` save the writes as
`sheetworks.writes` ([docs/store.md](../../docs/store.md)). `overlay` plans the writes for every assumed knob, which
is what a first import shows. `check` exits 1 and lists every problem when a plugin is wrong.

## In a browser

```js
import init, { check, run, overlay, plan } from './pkg/web/sheetworks_wasm.js';
await init();

const problems = JSON.parse(check(pluginJson));   // [] when the plugin is sound
const extract = JSON.parse(run(pluginJson, cellsJson));
const writes = JSON.parse(plan(pluginJson, cellsJson, JSON.stringify(updates)));
```

`just sheetworks wasm` builds `pkg/web/`. A script has no step limit of its own, so a page that runs plugins it did
not write runs them in a Web Worker it can stop.

## In Rust

```rust
let extract = sheetworks::run(&plugin_json, &workbook)?;
let writes = sheetworks::write::plan(&plugin_json, &workbook, &updates)?;
```

## The example

`examples/` holds a made-up event list: a title row above the header, a cancelled event the plugin skips, a
start time typed as "about nine" that comes back as a problem at `'Events 2027'!D7`, a `needs_venue` knob driven by a
script, and venue and start-time result columns. `crates/sheetworks/tests/end_to_end.rs` runs it through a whole
round: import, a person types over a knob and pins a start time, a planner's answer is written back.
