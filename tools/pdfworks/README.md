# PDFWorks

PDFs read on the device. PDFWorks opens a PDF and gives you the text of each page, in lines with spaces between
words, and a picture of any page as a PNG that fits a box: a thumbnail for a list, or a large preview. It runs in
Rust natively and in a browser as WebAssembly, so a PDF someone picks never has to leave their machine to be read:
no server, no service, no upload.

Parsing, fonts and drawing are [hayro](https://github.com/LaurenzV/hayro) (MIT OR Apache-2.0), pure Rust with
substitutes for the 14 standard PDF fonts built in. PDFWorks adds the text layer: hayro hands it every glyph it
draws, with its Unicode and position, and PDFWorks joins them into words and lines.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea.

## In a browser

```js
import init, { Pdf } from './pkg/pdfworks_wasm.js';
await init();

const pdf = new Pdf(new Uint8Array(await file.arrayBuffer())); // throws an Error saying why it can't be read
for (let i = 0; i < pdf.pages; i++) {
  console.log(pdf.text(i));
}
const thumb = pdf.thumbnail(0, 256, 256); // page 1 as a PNG inside 256 × 256
img.src = URL.createObjectURL(new Blob([thumb.png], { type: 'image/png' }));
thumb.free();
pdf.free();
```

`just pdfworks wasm` builds `pkg/web/` (5.3 MB of WebAssembly, 2.1 MB gzipped, 1.6 MB with Brotli; most of it is
hayro's decoders and the built-in fonts). Load it only on the page that reads PDFs. `just pdfworks web` builds a demo
page into `dist/`: drop a PDF on it, see every page with its text, copy or download the text.

## On the command line

```sh
just pdfworks cli text leaflet.pdf                 # every page, a form feed between pages
just pdfworks cli text leaflet.pdf --page 2 --json
just pdfworks cli thumbnail leaflet.pdf --page 1 --width 256 --height 256 --out page-1.png --json
```

The input can be a path, store id or `@name`. `thumbnail` saves the PNG as `pdfworks.thumbnail` in the
[just-works store](../../docs/store.md); `--no-store --out FILE` only writes the file.

## In Rust

```rust
let doc = pdfworks::open(std::fs::read("leaflet.pdf")?)?;
let text = doc.text(0)?;
let thumb = doc.thumbnail(0, 256, 256)?;
std::fs::write("page-1.png", &thumb.png)?;
```

## What it does

1. Refuse anything that doesn't start like a PDF, or is over 256 MiB.
2. Parse it with hayro. An encrypted PDF that opens with the empty password (one that only restricts printing or
   copying) is decrypted; one that needs a password is refused, saying so, as is malformed or unsupported
   encryption. hayro bounds nesting and how deep it follows references, but not how far a compressed stream
   inflates: run PDFWorks in a Web Worker, where a hostile file that exhausts memory stops the Worker, not the page.
3. **Text:** run the page's drawing instructions without drawing, keeping each glyph's Unicode (the font's
   ToUnicode map, else its encoding's glyph names), where it starts and ends, and its size on the page. In drawing
   order, a glyph that leaves the previous one's baseline by more than half an em, or steps back along it, starts a
   new line; a gap of more than 0.15 em between glyphs on a line is a word space (a space in the standard fonts is
   0.25–0.28 em; kerning and tracking stay well under 0.1). Text that is drawn invisibly, such as a scan's OCR layer,
   is kept. A glyph whose font gives no Unicode is U+FFFD. Vertical and right-to-left writing come out a glyph per
   line for now.
4. **Thumbnail:** render the page as shown (its crop box and rotation) on white, scaled to fit the box, keeping its
   shape and enlarging a small page, and write an 8-bit RGB PNG. Box sides are 1 to 4096 pixels; a page with no
   finite size, or one under a pixel across in the box, is refused.

Drawing order is reading order for most PDFs that programs write, columns included. Text that a program drew out of
order comes out in that order: PDFWorks does not yet sort a page by position.

## Speed

hayro draws on one CPU core. On an Apple M2 Max (load average about 20 from other work), best of 9 on a one-page
leaflet and a two-page, two-column document: a page's text takes 0.4–0.7 ms, a 256-pixel thumbnail 2–3 ms and a
1024-pixel one 13–22 ms, fonts parsed afresh each call (`just pdfworks bench a.pdf`). Opening a GPU takes 42–83 ms,
longer than the whole job, so there is no GPU path; `thumbnail --device gpu` says so. Drawing pages on every core
is a next step (vello_cpu has threads; [IDEAS.md](../../IDEAS.md)). The WebAssembly build draws the same pixels as the
native one (`scripts/test-wasm.mjs`).

## Licences

PDFWorks is MIT OR Apache-2.0. hayro builds in two sets of data under BSD licences, PDFium's Foxit substitutes for
the standard fonts and Adobe's CMaps for Chinese, Japanese and Korean text: their notices are in
[LICENSE-third-party](LICENSE-third-party). Ship that file with a pdfworks binary or the WebAssembly;
`just pdfworks web` copies it beside the engine.
