# PDFWorks

PDFs read and redacted on the device. PDFWorks opens a PDF and gives you the text of each page, in lines with spaces
between words, and a picture of any page as a PNG that fits a box: a thumbnail for a list, or a large preview. Give it
boxes or phrases to black out and it makes a new PDF that doesn't hold what was there
([Redaction](#redaction)). It runs in Rust natively and in a browser as WebAssembly, so a PDF someone picks never has
to leave their machine: no server, no service, no upload.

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

Redacting, also free to copy:

```js
import init, { Pdf } from './pkg/pdfworks_wasm.js';
await init();

const pdf = new Pdf(new Uint8Array(await file.arrayBuffer()));
const made = pdf.redact({
  find: ['magenta kite'],                                     // every place this shows, on every page
  boxes: [{ page: 0, x: 72, y: 90, width: 200, height: 24 }], // points (1/72 inch) from the page's top left
}); // throws an Error, and makes no file, if it can't do all of it
console.log(made.report.found_on);
link.href = URL.createObjectURL(new Blob([made.pdf], { type: 'application/pdf' }));
link.download = 'redacted.pdf';
made.free();
pdf.free();
```

`just pdfworks wasm` builds `pkg/web/` (6.0 MB of WebAssembly, 2.3 MB gzipped, 1.8 MB with Brotli; most of
it is hayro's decoders and the built-in fonts). Load it only on the page that works with PDFs, in a Web Worker so the
page stays responsive. `just pdfworks threads` builds `pkg-threaded/`, which redacts several pages at once on a
cross-origin-isolated page: call `await initThreadPool(4)` once after `init()`. Use four threads, not every core
([Speed](#speed)). `just pdfworks web` builds a demo page into `dist/`: drop a PDF on it, see every page with its text,
copy or download the text, type phrases or drag boxes, and download the redacted PDF.

## On the command line

```sh
just pdfworks cli text leaflet.pdf                 # every page, a form feed between pages
just pdfworks cli text leaflet.pdf --page 2 --json
just pdfworks cli thumbnail leaflet.pdf --page 1 --width 256 --height 256 --out page-1.png --json
just pdfworks cli redact leaflet.pdf --find "magenta kite" --box 1:72,90,200,24 --out redacted.pdf
```

The input can be a path, store id or `@name`. `--box` is PAGE:X,Y,WIDTH,HEIGHT in points from the top left, pages
counted from 1; both options can be given many times. `thumbnail` saves the PNG as `pdfworks.thumbnail`, and `redact`
the PDF as `pdfworks.redacted`, in the [just-works store](../../docs/store.md), which records how many phrases were
given and never what they were; `--no-store --out FILE` only writes the file.

## In Rust

```rust
let doc = pdfworks::open(std::fs::read("leaflet.pdf")?)?;
let text = doc.text(0)?;
let thumb = doc.thumbnail(0, 256, 256)?;
std::fs::write("page-1.png", &thumb.png)?;

let what = pdfworks::Redaction { find: vec!["magenta kite".into()], ..Default::default() };
std::fs::write("redacted.pdf", &doc.redact(&what)?.pdf)?;
```

## Redaction

Drawing a black box over text in a PDF leaves the text in the file. Cutting it out of the original is hard to get
right, because a PDF can hold the same words in many places: hidden text, form values, notes, bookmarks, metadata,
attached files, earlier versions. So PDFWorks doesn't edit the original at all:

1. **Find** each phrase on each page, whatever its case, accents, spaces, hyphens and line breaks, and box it. The
   letters are read as drawn, by position and colour by colour, and a letter with a shadow or other copies is read as
   one letter, however they were mixed when they were drawn.
2. **Draw** every page as it shows, at 200 dots per inch (`dpi`, 72 to 600), and paint the boxes black in the pixels.
3. **Write a new PDF** from those pixels, with invisible text over them so it can still be searched and copied. That
   text holds only letters that can be seen in the finished picture, and no word that touches a box.
4. **Check:** open the new PDF, search it the same way, and fail unless it has every page and none of the phrases.

Nothing else from the original is passed to the part that writes the file, so nothing else can be left in it.

It makes no file, and says why, when there is nothing to redact, when a phrase isn't found, when a box misses its page,
when an option is misspelt, or when a phrase was given and some page has something PDFWorks can't read words in: a
picture, a drawing, a pattern, or letters whose font doesn't say what they are. Look at those pages, box what should
go, then say so with `reviewed: true` (`--reviewed`).

**Look at the result before you share it.** What redaction doesn't do:

- **Pages become pictures.** Every page, not only the ones with boxes. Links, form fields, bookmarks and the tags
  screen readers use are gone, lines are no longer sharp at any zoom, and the file can be much larger.
- **Words in pictures aren't found.** Nor are words in drawings and patterns; that is what `reviewed` is about. In a
  scan, words are found only through its hidden text, if it has any, and that text is only as good as whatever read it.
- **Letters that look like plain bars or boxes** may not be reported as a drawing.
- **A font can lie.** If it says its letters are other letters, a phrase in it isn't found. Box it.
- **A phrase that runs from one page to the next isn't found.** Give its two halves.
- **Some shadows hide a phrase.** When each letter is drawn together with its copy, in the same colour, the phrase is
  missed if the copy is more than 0.75 of the font size away, has another size or slant, or isn't the same way off for
  each letter. Box it.
- **It can take too much.** Spaces are ignored, so "art is" is also found in "part is". Two doubled letters in a row
  look like a word and its copy, so "51" is also found in "5511".
- **A box covers what you box.** One that cuts through a letter leaves the rest of the letter in the picture.
- **A box shows how long the words were**, which can be a clue to what they said.
- **Some text is only in the picture.** A scan's hidden text, and text drawn as outlines, with a pattern or by a font
  made of drawings, isn't in the new file's searchable text. `report.pages[].words_left_out` counts it.
- **Notes and fields with no drawn appearance** don't show in the new file (`not_drawn`).
- It takes no password, and it can't take back copies of the original.

`crates/pdfworks/tests/redact.rs` hides words in all the places named above, then unpacks every stream of the
result and looks for them in each encoding the input used, reads the text again, and compares the pages before and
after. `just pdfworks browser` does the same through the page in Chromium. pdf.js and Apple's PDFKit read the results;
Acrobat, Safari and Firefox are untested.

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

For text and thumbnails, hayro draws on one CPU core. On an Apple M2 Max (load average about 20 from other work),
best of 9 on a one-page leaflet and a two-page, two-column document: a page's text takes 0.4–0.7 ms, a 256-pixel
thumbnail 2–3 ms and a 1024-pixel one 13–22 ms, fonts parsed afresh each call (`just pdfworks bench a.pdf`). Opening
a GPU takes 42–83 ms, longer than the whole job, so there is no GPU path; `thumbnail --device gpu` says so. The
WebAssembly build draws the same pixels as the native one (`scripts/test-wasm.mjs`).

Redaction draws one page per CPU core, and has no GPU path as hayro has none. Same machine, load average 8 to 23,
best of 9 natively and of 3 in Chromium:

| Redacting | Native, 1 thread | Native, 12 | Browser, 1 thread | Browser, 4 | Browser, 12 | New file |
|---|---|---|---|---|---|---|
| 40 pages of text | 1.6 s | 0.25 s | 2.6 s | 1.0 s | 6.4 s | 10.7 MB |
| 5 pages of photos | 0.41 s | 0.09 s | 0.80 s | 0.26 s | 0.21 s | 8.4 MB |

Finding a phrase in the 40 pages takes 0.26 s in all on 12 threads, and 1.8 s on one.

In the browser, text pages get slower again past four threads. The likely reason is that WebAssembly's memory
allocator has a single lock and drawing text allocates a lot; we haven't proved it.

## Licences

PDFWorks is MIT OR Apache-2.0. hayro builds in two sets of data under BSD licences, PDFium's Foxit substitutes for
the standard fonts and Adobe's CMaps for Chinese, Japanese and Korean text. Redaction adds Unicode's tables (Unicode
License v3) and jpeg-encoder, and this software is based in part on the work of the Independent JPEG Group. The
notices are in [LICENSE-third-party](LICENSE-third-party). Ship that file with a pdfworks binary or the WebAssembly;
`just pdfworks web` copies it beside the engine.
