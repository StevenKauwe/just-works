# BrushWorks Studio

Use `brushworks studio` to develop a painting a pass at a time. It uses the existing
CPU painter and the same JSON as `brushworks render`. No server or Python runtime.

With the repository checkout, invoke the same CLI as `just brushworks cli studio`.
An installed `brushworks` works the same way.

## Start, paint, look

```sh
brushworks studio start - --name study <<'JSON'
{"format":"brushworks-program/1","canvas":{"width":560,"height":400,"ground":"#625a4d"},"passes":[]}
JSON

brushworks studio apply @study - --name study <<'JSON'
{"name":"warm plane","items":[{"stroke":{"seed":1207,"tool":"flat","path":[[82,235],[424,165]],"width":122,"color":"#baa275","load":0.75}}]}
JSON

brushworks render @study --thumbnail --out preview.png
```

`studio start` reads a whole [BrushWorks program](program-format.md). Start with no
passes or start from a painting you already have. `studio apply` appends **one native
pass**, with its name and items; it can use the painting’s palette, brushes and regions.
The input can also be a JSON file. Repeated top-level fields such as `passes` and
repeated fields in a pass are errors. The tool validates the resulting program before
it creates a revision. Each stroke or generator carries its own seed. Studio does not pick
marks, fix a painting, or judge the result.

Studio has no painter of its own: the ordinary `brushworks render` takes a revision's ID or
`@name` like any program. `--thumbnail` fits the image inside 320 px and never enlarges it;
`--crop 40,70,140,150` writes the exact pixels from (40,70) to (140,150) of the full render,
not a new composition. The receipt gives the image size and the painting's hash. Open the
PNG before choosing the next marks.

## Revisit an earlier decision

```sh
brushworks studio branch @study less-bright-edge --name alternative --json
brushworks render @alternative --out alternative.png
```

Start, apply and branch print a `brushworks.studio:<id>` ID, or a receipt with
`--json`. Keep exact IDs when comparing versions. Moving an `@name` changes only
the pointer; applying to an earlier ID never rewrites its painting. A branch starts
with the same picture: apply another pass to the branch to change it.

Revisions are [jw-store](../../../docs/store.md) artifacts with a complete `program.json`,
its hash, and the prior artifact as a provenance input. You can use the usual
`brushworks list`, `show`, `export`, `name` and `keep` commands. A name or `--keep`
also protects that revision’s inputs under the normal store policy. A saved revision
does not need its parent file to render. Before replay or reuse, BrushWorks checks
the revision ID against the recorded version, parameters and parent, then checks
the program bytes against the recorded hash. On a mismatch, restore the intact
revision, including its metadata. Studio keeps the saved revision unchanged.
The first render after upgrading recomputes any Studio result cached without
these checks. Later renders can reuse the verified result.
Inputs and complete program snapshots are each limited to 1 MiB; the standard
program limits still apply.

Replaying with the same CPU build gives the same pixels. The program stays readable
after a rebuild, but check the PNG hash rather than assuming byte identity across
builds or platforms.

For brush choices, read the [painting and revision guide](paintings-as-code.md). Choose
what should read first, preview the broad shapes, then try the smallest correction
that serves the picture. The Studio workflow originated in standalone Brushwork PR #18
(6a0817b). No private studies or sample pixels ship with this tool.

Run the across-process tests with `just brushworks studio-check`.
