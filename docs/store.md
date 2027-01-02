# The store

Every tool's command line saves what it makes in one local store, `$JUST_WORKS_HOME` (default `~/.just-works`),
through the shared crate [`jw-store`](../shared/jw-store). Libraries and WebAssembly bindings never touch it.

```
artifacts/<id>/      one result: its files and artifact.json (what made it, from what, when)
names/<tool>/<name>  a name a tool gave a result (the file holds its id)
cache/<sha256>       pinned downloads (models), fetched once
work/<id>/           a result being made in parts, kept if it stops so the next attempt carries on
config.toml          budget = "20GB", warn_at = "15GB", ttl = "30d" (optional)
```

## Ids and provenance

An id is `<tool>.<kind>:<16 hex>`, such as `priorworks.model:3f9c0a12b7e45d60`: the start of the SHA-256 of the
kind, the version of the code that makes it, its parameters (canonical JSON) and the content of every input. So
the same command on the same inputs finds the result it made before instead of making it again (`"reused": true`
with `--json`). The version is the command line's, in its `Cargo.toml`: a change to the bytes a tool writes, or to those
of a tool it is built on, needs a new one, or the store keeps handing out the old result. A result is written into a
folder in the store and renamed into place whole, so a failed or interrupted command leaves nothing half made. A result
that takes long and is made in parts (a film's frames) is made in `work/<id>` instead (`Store::put_resumable`,
`Save::resumable_folder`): if it stops, what it finished stays there and the same command carries on from it. One
command at a time makes an id there, and `jw store gc` removes work nobody has touched for a week.

`artifact.json` holds `id`, `tool`, `kind`, `created`, `inputs` (each with a `role` and either another result's
`id` or a file's `path` and `sha256`), `params`, `tool_version`, `protected`, `expires`, `bytes` and `used` (when
it was last made, read or exported).

## On the command line

A verb that makes something saves it and prints its id (`--json`: one object with `id`, `reused` and the verb's
report). Its options are the same in every tool:

| option | |
|---|---|
| `--out PATH` | also write the result as a plain file (a folder, for a result of several files) |
| `--no-store` | leave the store alone: write `--out` only |
| `--name NAME` | name it: `@NAME` refers to it (a name in use moves to it) |
| `--keep` | protect it: never collected to make room |
| `--ttl 7d` | let it expire: `jw store gc` removes it after that |

Every file argument also takes an id or `@name` (the tool's own names first, then any other tool's unique one).

Every tool has the same verbs for its own results: `list`, `show <ref>` (with what it was made from, which may be
other tools' results), `export <ref> <file|dir>`, `rm <ref>`, `name <ref> <name>` and `keep <ref>`. A tool lists
and manages only its own kinds; it makes another tool's kind only through that tool's library.

| tool | verb | kind |
|---|---|---|
| BrushWorks | `render` | `brushworks.render` (render.png; passes/, reveal/ when asked) |
| CueWorks | `analyze`, `render` | `cueworks.timing` (timing.json), `cueworks.frames` (the frames) |
| CutoutWorks | `cut` | `cutoutworks.cutout` (cutout.png, .webp or .jpg), `cutoutworks.mask` (mask.png) |
| InverseDesignWorks | `run` | `inversedesignworks.run` (result.json, workbook.xlsx), with a `priorworks.model` per outcome |
| MeshWorks | `check` | `meshworks.report` (report.json) |
| PDFWorks | `thumbnail`, `searchable`, `redact`, `shrink`, `compare` | `pdfworks.thumbnail` (the PNG), `pdfworks.searchable`, `pdfworks.redacted`, `pdfworks.shrunk` (the PDF), `pdfworks.comparison` (report.json, marked.pdf) |
| PriorWorks | `convert`, `fit` | `priorworks.weights` (weights.tirs), `priorworks.model` (model.tirs) |
| ProcessWorks | `run`, `sweep`, `optimize`, `simulate` | `processworks.run`, `processworks.sweep`, `processworks.optimum`, `processworks.simulation` (result.json) |
| SpeechWorks | `transcribe` | `speechworks.transcript` (transcript.json) |
| StrainWorks | `bend`, `shrink`, `gauge`, `bars` | `strainworks.bend` (report.json, bent.stl), `strainworks.model` (model.stl, gauge.stl or bars.stl) |

`jw store list|du|gc|config` covers the whole store: every tool's results, the space by kind, collection, and the
settings (`jw store config budget 50GB`).

## Space

After every save, a store over `warn_at` warns on standard error; one over `budget` removes unprotected results,
expired ones first and then the least recently used, until it is within budget. A result that is kept or named is
never removed, nor anything it was made from. `jw store gc` also removes every expired result. Pinned downloads and
unfinished work count toward the total but are never collected to make room (`jw store gc` removes week-old work).

## Pinned downloads

`jw_store::fetch_pinned(url, bytes, sha256)` returns `cache/<sha256>`: downloaded once (HTTPS with rustls, or a
`file://` URL), checked by size and SHA-256, and renamed into place only when it matches.
