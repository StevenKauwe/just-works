# BrushWorks Studio

Use `brushworks studio` to develop a painting a pass at a time. It uses the existing
CPU painter and the same JSON as `brushworks render`. No server or Python runtime.

With the repository checkout, invoke the same CLI as `just brushworks brushworks studio`.
An installed `brushworks` works the same way.

## Start, paint, look

```sh
brushworks studio start - --name study <<'JSON'
{"format":"brushworks-program/1","canvas":{"width":560,"height":400,"ground":"#625a4d"},"passes":[]}
JSON

brushworks studio apply @study - --name study <<'JSON'
{"name":"warm plane","items":[{"stroke":{"seed":1207,"tool":"flat","path":[[82,235],[424,165]],"width":122,"color":"#baa275","load":0.75}}]}
JSON

brushworks studio render @study --thumbnail --out preview.png --json
```

`studio start` reads a whole [BrushWorks program](program-format.md). Start with no
passes or start from a painting you already have. `studio apply` appends **one native
pass**, with its name and items; it can use the painting’s palette, brushes and regions.
The input can also be a JSON file. The tool validates the resulting program before it
creates a revision. Each stroke or generator carries its own seed. Studio does not pick
marks, fix a painting, or judge the result.

Without `--thumbnail` or `--crop`, Studio writes the full image. Thumbnails never upscale. Use `--crop 40,70,100,80` for the exact pixels at x=40, y=70, width=100,
height=80. This crops the full native render, not a new composition. Output must be a
new file. The JSON receipt includes the revision ID, rectangle, dimensions and PNG
SHA-256. Open that output before choosing the next marks.

## Revisit an earlier decision

```sh
brushworks studio branch @study less-bright-edge --name alternative --json
brushworks studio render @alternative --out alternative.png
```

Start, apply and branch print a `brushworks.studio:<id>` ID, or a receipt with
`--json`. Keep exact IDs when comparing versions. Moving an `@name` changes only
the pointer; applying to an earlier ID never rewrites its painting. A branch starts
with the same picture: apply another pass to the branch to change it.

Revisions are [jw-store](../../../docs/store.md) artifacts with a complete `program.json`,
its hash, and the prior artifact as a provenance input. You can use the usual
`brushworks list`, `show`, `export`, `name` and `keep` commands. A name or `--keep`
also protects that revision’s inputs under the normal store policy. A saved revision
does not need its parent file to render. Studio checks the recorded program hash
before reading it into the painter. Inputs and complete program snapshots are each
limited to 1 MiB; the standard program limits still apply.
The provisional Python revision directory is not read or migrated.

Replaying with the same CPU build gives the same pixels. The program stays readable
after a rebuild, but check the PNG hash rather than assuming byte identity across
builds or platforms. Studio renders the rest pose of an animated document; the
ordinary renderer still owns animation.

For brush choices, read the [painting and revision guide](paintings-as-code.md). Choose
what should read first, preview the broad shapes, then try the smallest correction
that serves the picture. The Studio workflow originated in standalone Brushwork PR #18
(6a0817b). No private studies or sample pixels ship with this tool.

Run the across-process tests with `just brushworks studio-check`.
