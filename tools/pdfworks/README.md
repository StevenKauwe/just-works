# PDFWorks

PDFs read, made searchable, shrunk, redacted and compared on the device. PDFWorks opens a PDF and gives you the text of each page, in lines with
spaces between words, and a picture of any page as a PNG that fits a box: a thumbnail for a list, or a large preview.
Give it a scan and the words on it can be searched, selected and copied ([Searchable scans](#searchable-scans)).
Give it boxes or phrases to black out and it makes a new PDF that doesn't hold what was there
([Redaction](#redaction)). Ask it for a smaller file and you get the same PDF in fewer bytes
([Shrinking](#shrinking)). Give it a newer version and it says what is different and shows you where
([Comparing](#comparing)). It runs in Rust natively and in a browser as WebAssembly, so a PDF someone picks never has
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

A scan made searchable, with [OCRWorks](../ocrworks) reading it. Any other reader that says where each word is will do:

```js
import initPdf, { Pdf } from './pkg/pdfworks_wasm.js';
import initReader, { Engine } from './reader/ocrworks_wasm.js';
const bytes = async (url) => new Uint8Array(await (await fetch(url)).arrayBuffer());
await Promise.all([initPdf(), initReader()]);
const engine = new Engine(await bytes('reader/text-detection.onnx'), await bytes('reader/text-recognition.onnx'));

const pdf = new Pdf(new Uint8Array(await file.arrayBuffer()));
const read = [];
for (const page of pdf.unread()) { // throws an Error if the file can't be changed: signed, protected, damaged
  const { width, height, rgba } = pdf.scan(page);
  read.push({ page, ...engine.readRgba(width, height, rgba) });
}
const made = pdf.searchable(read);
for (const [i, page] of made.report.pages.entries()) console.log(i + 1, page.outcome, page.words);
link.href = URL.createObjectURL(new Blob([made.pdf], { type: 'application/pdf' }));
link.download = 'searchable.pdf';
made.free();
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

A smaller PDF:

```js
import init, { Pdf } from './pkg/pdfworks_wasm.js';
await init();

const pdf = new Pdf(new Uint8Array(await file.arrayBuffer()));
const small = pdf.shrink(); // or { dpi: 150, target: 70 }, or { lossless: true }; throws an Error if it won't
console.log(small.report.bytes_in, small.report.bytes_out);
link.href = URL.createObjectURL(new Blob([small.pdf], { type: 'application/pdf' }));
link.download = 'smaller.pdf';
small.free();
pdf.free();
```

What is different in a newer version:

```js
import init, { Pdf } from './pkg/pdfworks_wasm.js';
await init();

const pdf = new Pdf(new Uint8Array(await file.arrayBuffer()));
const newer = new Pdf(new Uint8Array(await newerFile.arrayBuffer()));
const found = pdf.compare(newer);
console.log(found.report.verdict); // 'identical', 'same', 'none_found' or 'different'
for (const { kind, part, old, new: now } of found.report.changes) {
  console.log(kind, part, old?.text, now?.text, now?.boxes); // boxes: page, and points from its top left
}
for (const { new: inNewer, page, what } of found.report.not_compared) console.warn(inNewer, page, what);
if (found.pdf) link.href = URL.createObjectURL(new Blob([found.pdf], { type: 'application/pdf' }));
link.download = 'compared.pdf';
found.free();
newer.free();
pdf.free();
```

`just pdfworks wasm` builds `pkg/web/` (7.3 MB of WebAssembly, 2.9 MB gzipped; most of it is
hayro's decoders and the built-in fonts). Load it only on the page that works with PDFs, in a Web Worker so the page
stays responsive. `just pdfworks threads` builds `pkg-threaded/`, which redacts or compares several pages, and shrinks several
pictures, at once on a cross-origin-isolated page: call `await initThreadPool(4)` once after `init()`. Use four
threads, not every core ([Speed](#speed)). `just pdfworks web` builds a demo page into `dist/`: drop a PDF on it, see
every page with its text, copy or download the text, make a scan searchable, make it smaller, type phrases or drag boxes, compare it with a
newer version, and download the new PDF. OCRWorks and its networks (`dist/reader/`, 12 MB) are only fetched to read a scan.

## On the command line

```sh
just pdfworks cli text leaflet.pdf                 # every page, a form feed between pages
just pdfworks cli text leaflet.pdf --page 2 --json
just pdfworks cli thumbnail leaflet.pdf --page 1 --width 256 --height 256 --out page-1.png --json
just pdfworks cli searchable scan.pdf --out searchable.pdf --json        # reads it with OCRWorks (fetches 10 MB once)
just pdfworks cli redact leaflet.pdf --find "magenta kite" --box 1:72,90,200,24 --out redacted.pdf
just pdfworks cli shrink leaflet.pdf --out smaller.pdf                   # --dpi 150 --target high, or --lossless
just pdfworks cli compare leaflet.pdf leaflet-2.pdf --out compared       # a folder: report.json and marked.pdf
```

The input can be a path, store id or `@name`. `--box` is PAGE:X,Y,WIDTH,HEIGHT in points from the top left, pages
counted from 1; both options can be given many times. `thumbnail` saves the PNG as `pdfworks.thumbnail`, and `redact`
the PDF as `pdfworks.redacted`, `shrink` as `pdfworks.shrunk`, `searchable` as `pdfworks.searchable`, and `compare` a folder as `pdfworks.comparison`, in the [just-works store](../../docs/store.md),
which records how many phrases were given and never what they were; `--no-store --out FILE` only writes the file.

## In Rust

```rust
let doc = pdfworks::open(std::fs::read("leaflet.pdf")?)?;
let text = doc.text(0)?;
let thumb = doc.thumbnail(0, 256, 256)?;
std::fs::write("page-1.png", &thumb.png)?;

let what = pdfworks::Redaction { find: vec!["magenta kite".into()], ..Default::default() };
std::fs::write("redacted.pdf", &doc.redact(&what)?.pdf)?;

std::fs::write("smaller.pdf", &doc.shrink(&pdfworks::Shrinking::default())?.pdf)?;

for page in doc.unread()? {
    let scan = doc.scan(page)?; // RGBA for a reader; what it found goes to doc.searchable(&[PageWords { .. }])?.pdf
}

let newer = pdfworks::open(std::fs::read("leaflet-2.pdf")?)?;
let found = doc.compare(&newer)?;
if let Some(pdf) = doc.marked(&newer, &found)? {
    std::fs::write("compared.pdf", pdf)?;
}
```

## Searchable scans

A scanned PDF is pictures of pages: nothing in it can be searched, selected or copied. `searchable` adds the words, where
they are printed, invisible. PDFWorks doesn't read them itself. It says which pages need it, draws those for a reader
and takes back words with their corners, so its WebAssembly is hardly larger for it (7,521,137 bytes before, 7,645,137
after). The command line and the demo page read with [OCRWorks](../ocrworks).

- **Your file is kept, to the byte.** The new file begins with the old one. At its end come a small font, the words, and
  the dictionary of each page that got some, once more. Pictures aren't coded again, and links, bookmarks, form fields,
  attached files and metadata aren't touched. A dense page takes some 16 KB.
- **Only pages that need it.** What became of each page is in the report:

| `outcome` | |
|---|---|
| `added` | Words were read on it and are there now: how many, how sure the reader was, and how many words it was less than 97% sure of |
| `text` | Left alone: its text is real. Words in any picture on it are not searchable (see `pictures_not_read`) |
| `hidden` | Left alone: it has hidden text, as a scan that was made searchable before does. How good that is wasn't checked |
| `empty` | Left alone: it is blank, or has nothing but rules and boxes |
| `already` | It was read, and all that was found is there as text |
| `nothing` | It was read and nothing was found: **it is not searchable** |
| `unread` | It needs reading, and no words were given for it: **it is not searchable** |
| `too_large` | It asks for too much memory to be drawn: **it is not searchable** |

- **Pictures nobody read are reported.** When a page is left alone and its pictures cover 3% of it or more, as a receipt
  above a typed line does, `pictures_not_read` is true, and the command line and the demo page say so. A small logo doesn't
  set it off. On a page with hidden text only pictures with no text on them count.
- **Scans with some real text**, such as a stamp or a page number put on later, are read too when pictures cover more than
  half of the page. Words that are there as text already are left out and counted (`already`), so nothing is found twice.
  Run it again on its own result and nothing changes.
- **On the printed words**, on pages that are turned, cropped, shifted or scaled (`UserUnit`), and on scans that lie
  sideways or upside down. Each word keeps its own two ends. Lines up to 5° off level are written level, in small steps
  that follow the tilt, as viewers break a line that isn't level after every word or two.
- **Checked.** The new file is read back before you get it: every page must have the size, text and looks it had, pixel
  for pixel at 96 dots per inch, and its new words. If not, you get an error and no file.

### How well it works

69 made-up scans with 61,414 words, the ones [OCRWorks](../ocrworks#how-it-compares) is measured with (150 to 300 dots
per inch, grey and black and white, 8 to 12 points, tilted, noisy, photographed, accented), as one PDF, read back by
programs that share no code with ours:

| | Words found, in order | Words that are right |
|---|---|---|
| OCRWorks alone, before any PDF | 99.31% | 99.30% |
| The PDF, read by PDFium (Chrome) | 99.30% | 99.30% |
| The PDF, read by pdf.js (Firefox) | 99.30% | 99.30% |

So a word is lost by misreading, not on its way. The worst kinds are accented text (98.0%) and 1-bit scans at 150 dots per
inch. A word begins and ends within 0.5 points of the printed one (median; 0.95 for 95 in 100) and sits within 0.7 points
of its height (1.6). The file grew by 1.1 MB, from 93.2 MB. qpdf finds nothing wrong with it. Lines also come out whole,
in order and with their spaces in Apple's PDFKit, pypdf and pdfminer.six, which we tried on pages that are turned, cropped,
scaled and tilted.

| Making one page searchable | Time |
|---|---|
| Native, a dense page of 1,323 words (200 dpi) | 1.9 s |
| Native, 10 such pages | 16 s |

An Apple M2 Max with a load average of 8, the whole command, best of 2. Nearly all of it is reading. It took 1.3 GB of memory for one page and
1.7 GB for ten. In a browser a page is read on one thread, which takes [several times as long](../ocrworks#speed); the
demo page reads up to four pages at once. There is no GPU path for the reason [OCRWorks](../ocrworks) gives.

### What it doesn't do

- **It can misread,** and a wrong word isn't found. OCRWorks knows the Latin alphabet, and no handwriting. It is nearly
  always sure of itself: in 22,300 words of our test scans, those it was less than 97% sure of were 2% of all and held 60%
  of its mistakes. The other 40% carry no warning.
- **It doesn't repair old hidden text.** A page that has some is left alone, however bad that is.
- **Text on a page that isn't mostly picture hides its pictures' words.** A letter with a photo of a sign on it has real
  text, so the sign isn't read; the report says so if it is 3% of the page or larger. Words drawn as shapes, or in a font
  that doesn't say what its letters are, aren't read or reported on such a page.
- **Words on a page in the wrong order stay so.** They go in as the reader gives them. OCRWorks follows columns; see what
  it says about tables.
- **Refused:** a signed PDF, as any change breaks the signature; a protected one, even if it opens without a password;
  one whose list of its objects isn't exactly where the file says (counted from its header, whatever comes before), or
  that says a thing twice about a page. Open such a file in another program and save it anew first.
- **The file only grows.** To make it smaller too, `shrink` the result: it keeps the words.
- **Tags for screen readers aren't added,** and whether a PDF/A still conforms isn't checked.
- **Viewers differ.** With lines more than 5° off level, pdf.js gives each word a line of its own, and a very long word can do that to the next one from 4°. On a page that hangs to
  the right by 1° to 2°, PDFium gives a space where a line ends, and pypdf can mix the words of two lines. PDFium reads the
  words of a page that is upside down, with nothing to turn it, from last to first. Acrobat, Safari and Firefox are untested.

`crates/pdfworks/tests/searchable.rs` has 96 layouts of a page with words at known places, tilts from -4.9° to 4.9°,
mixed and hostile files, and broken readers. `just pdfworks browser` reads a scan through the page in Chromium.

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

## Shrinking

`shrink` makes the same PDF in fewer bytes: the same pages, text, fonts, links, form fields, bookmarks, attached files
and tags. It writes the file's objects anew instead of drawing the pages, so text stays text and lines stay sharp.

1. **Pack.** Objects nothing refers to go, with every earlier revision of the file. Streams that are the same become
   one. What is stored plainly or in an old coding is deflated, and the rest of the objects go into compressed object
   streams.
2. **Pictures.** Follow every page, form, pattern, soft mask and note to find the largest size each picture is shown at,
   and drop the pixels beyond `dpi` there (200 unless you say; 72 to 1200). Then find the lowest JPEG quality at which
   that picture still looks the same: [ImageWorks](../imageworks) scores it against the pixels it was made from
   (SSIMULACRA2, `target` 80 of 100 unless you say). That score is too kind to a few letters on white, so two limits
   stand beside it: at target 80 no JPEG is made below quality 71, and none of its 8 × 8 blocks may be off by more than
   20 of 255 (root mean square). Our test photos stay within both. Otherwise the picture is stored without loss or keeps
   the bytes it had. Flat art that is smaller without loss is kept exact. A picture is replaced only if the new one is
   at least 10% smaller; its soft mask is shrunk with it; its colour profile stays. `lossless` skips this step.
   A picture of [one bit to the pixel](#black-and-white-scans) keeps every bit instead, `lossless` or not.
3. **Check.** Read the new file back and compare it with the original: every object and how they are joined, every
   stream's unpacked bytes, every bit of a 1-bit picture, and each page's size, text and looks. Both are drawn at 96 dots per
   inch, and no square of 16 × 16 pixels may differ by more than 12 of 255 in its mean colour. The largest difference in
   the files below was 4.1, and `report.furthest` tells yours. If anything is off, every picture is put back as it was
   and the file is checked again; `report.put_back` counts them. If it is still off you get an error and no file.

When the result isn't at least 1% smaller you get the original back, byte for byte, and `report.unchanged` says so. The
file never gets larger.

**Shrinking is not redaction.** Hidden text, what lies under a black box, metadata and attached files stay. Old
revisions and unused objects go, but nothing promises that. To take something out, [redact](#redaction).

### Black and white scans

A picture of one bit to the pixel (a black and white scan, a fax, a stencil, a 1-bit mask) is coded again as JBIG2 or
Deflate, whichever is smaller, and only if that is smaller than what is there. **No pixel changes.** Shapes are drawn
once and placed many times only where they are the same to the last pixel; one that merely looks alike is never put in
another's place, which is how some scanners have swapped digits. Each new picture is read back by hayro's strict
decoder, which shares no code with our encoder, before it goes in, and every bit is compared again in the finished file.

The bits are kept as the file holds them, so `Decode` arrays, colour tables, stencils and `BlackIs1` need no change.
Faxes of all three kinds (Group 3 in one and two dimensions, Group 4) and JBIG2 with shared shapes are read; shared
shapes go once no picture needs them. `report.exact` counts what was coded again this way.

Made-up pages at 300 dots per inch (`just pdfworks scans FOLDER` writes them), in bytes:

| | Deflate | CCITT Group 4 | PDFWorks | Share of Deflate |
|---|---|---|---|---|
| Text as a program draws it, 1 page | 99,524 | 64,969 | **6,617** | 7% |
| The same, crooked, soft and grainy as from a scanner | 121,426 | 73,293 | **53,574** | 44% |
| A drawing of thin lines and circles | 17,952 | 10,089 | **2,416** | 13% |
| A halftone, 1600 × 1200 | 5,363 | 271,196 | **3,912** | 73% |
| A blank page | 3,945 | 416 | **72** | 2% |
| Noise, 1000 × 1000 | **125,046** | 263,167 | 134,638 (so it stays as it is) | 100% |

The scanned pages are simulated; we haven't measured real ones. Group 4 is what the `fax` crate makes. PDFWorks doesn't
write it: with what a PDF has to say beside it, it was at most some 20 bytes smaller, on a few pictures under 100 pixels
across. Coding a page takes 40 to 80 ms on one core of an Apple M2 Max, reading it back included (load average 18). The
whole command takes 0.6 s for five scanned pages on every core and 2.1 s on one, most of it drawing the check (load
average 35 to 70, from other work).

PDFium in Chromium and Apple's Quartz draw these files, and ones with a `Decode` array, colour tables, a spot colour,
stencils and masks, pixel for pixel as they drew the originals. So do MuPDF, Ghostscript, Poppler and PDFium at 72 dots
per inch for every picture coded again in 140 other made-up files and in 379 public test PDFs, from the source packages
of ocrmypdf, pikepdf, pymupdf, pypdf, img2pdf and pdfminer.six (the first three pages of each), and pdf.js for the 140
and 13 of the public ones (the first page). Acrobat is untested.

Some of those public files, whole, in bytes: `shrink --lossless` beside Ghostscript's `pdfwrite` with downsampling off,
Deflate for colour and grey, and Group 4 for 1-bit pictures, which is its default:

| | Original | PDFWorks | Ghostscript |
|---|---|---|---|
| ccitt.pdf (ocrmypdf) | 103,856 | **71,991** | 101,803 |
| epson.pdf | 79,979 | **62,331** | 81,335 |
| ccitt-endofline-true.pdf | 62,634 | **14,326** | 24,221 |
| test_4670.pdf | 26,662 | **19,521** | 28,617 |
| hugemono.pdf | 11,779 | **3,270** | 13,276 |
| SF424_page2.pdf | 124,781 | 66,959 | **15,633** (we haven't looked into why) |

Next to other encoders (jbig2enc-rust from its own page, the others from general knowledge). Of these only Ghostscript
was run beside it:

| | Without loss | Shares like shapes | In a browser | Licence |
|---|---|---|---|---|
| **PDFWorks** | always | only the same to the pixel, in one picture | yes | MIT OR Apache-2.0 |
| [jbig2enc](https://github.com/agl/jbig2enc) | generic mode; symbol mode puts like shapes in each other's place | across pages | no | Apache-2.0 |
| [jbig2enc-rust](https://crates.io/crates/jbig2enc-rust) | a choice of modes | across pages, with small differences coded | not said | MIT AND Apache-2.0 |
| Ghostscript | Group 4 | no | no | AGPL or commercial |

The two that share shapes across pages should make long documents smaller than PDFWorks does.

A small file can claim a huge picture. So a JBIG2 picture's own size is compared with the PDF's before any room is made
for it, and what is drawn inside may take 16 MB beside four times the page's own bits, and a bounded amount of work.
Shapes are only looked for in pictures of up to a million runs of black: a letter page of text has some 110,000 at 300
dots per inch.

### How small, how close, how fast

The share of the original's size, and in brackets the lowest score of the first six pages against the original's
(SSIMULACRA2, drawn by PDFium at 150 dots per inch; 70 is hard to notice, 90 the same side by side). The files are made
up: museum photos in the public domain, generated scans, slides and reports, and plain text. Measured before ImageWorks
made its [JPEGs smaller](../imageworks#smaller-jpegs).

| | Original | PDFWorks | `--dpi 150 --target high` | `--lossless` | Ghostscript's printer pictures* | Ghostscript's ebook pictures* | Apple Quartz |
|---|---|---|---|---|---|---|---|
| 5 pages of photos | 15.2 MB | **12%** (83) | 7% (76) | 100% | 26% (90) | 4% (69) | 11% (63) |
| 9-page report with photos | 1.9 MB | **23%** (86) | 14% (74) | 99% | 99% (100) | 9% (73) | 25% (39) |
| Slides | 12.3 MB | **8%** (79) | 5% (69) | 99% | 16% (90) | 3% (64) | 15% (64) |
| Pictures with soft masks | 11.9 MB | **3%** (86) | 2% (83) | 98% | 11% (95) | 2% (75) | 12% (73) |
| Colour scan, 4 pages | 13.8 MB | **25%** (82) | 11% (76) | 100% | 100% (100) | 5% (64) | 19% (61) |
| Grey scan, 5 pages | 15.2 MB | **25%** (84) | 10% (77) | 100% | 100% (100) | 6% (69) | 23% (70) |
| 158 pages of text | 0.5 MB | **87%** (100) | 87% (100) | 87% | 87% (100) | 87% (100) | 188% (57) |
| CMYK photo | 2.3 MB | 100% (left alone) | 100% | 100% | 100% (100) | 10% (95) | 27% (68) |

\* Stand-ins, as Ghostscript wasn't at hand: its documented picture settings (300 and 150 dots per inch, bicubic, JPEG
quality from its presets) redone with Pillow, then our own packing. A real run will differ. Apple Quartz is the "Reduce
File Size" filter of macOS.

| Shrinking | Native, 1 thread | Native, 12 | WebAssembly, 1 thread | WebAssembly, 4 |
|---|---|---|---|---|
| 5 pages of photos | 2.0 s | 0.45 s | 5.0 s | 0.9 s |
| 9-page report with photos | 0.47 s | 0.12 s | 1.1 s | 0.3 s |
| Slides | 1.8 s | 0.44 s | 5.7 s | 1.5 s |
| Pictures with soft masks | 1.5 s | 0.52 s | 3.8 s | 1.2 s |
| Colour scan, 4 pages | 5.9 s | 1.0 s | 17.8 s | 2.6 s |
| Grey scan, 5 pages | 2.4 s | 0.45 s | 6.2 s | 1.3 s |
| 158 pages of text | 1.7 s | 0.30 s | 2.8 s | 2.3 s |

An Apple M2 Max, load average 9 to 20, the whole command natively (best of 3) and the WebAssembly in Node (best of 2).
It is the threaded build that has SIMD, so photos can gain more than four times from its four threads. Text gains
little from threads in WebAssembly, as in [Speed](#speed).

There is no GPU path (`--device gpu` says so): unpacking and Huffman coding don't suit one, hayro draws the check on the
CPU, and no step stood out enough to move by itself.

### What it doesn't do

- **Kinds it leaves alone**, and counts in `report.left_alone`: 1-bit pictures in colour, over 2,000 megapixels, or
  coded as a fax or JBIG2 inside another coding; damaged ones, whose looks are up to each reader; JBIG2 that asks for
  far more memory or work than its size needs (then no page is drawn for the check either, and only 1-bit pictures are
  coded again); CMYK, Indexed, Lab, spot colours, JPEG 2000, 16-bit and other depths, a Decode array, a colour-key or stencil mask, a
  profile that doesn't match its picture, pictures over 50 megapixels, damaged ones, and filters it doesn't know.
  Pictures drawn inside the page's own instructions (inline) aren't looked at or counted.
- **1-bit pictures keep their resolution**, however small they are shown: fewer pixels would be a loss, and grey ones
  larger.
- **A picture of more than 600 million pixels** (a large sheet scanned at a high resolution) takes too much memory to
  draw. A file with one is packed without loss, only 1-bit pictures in it are coded again, and the check compares
  every byte and bit instead of drawing the pages.
- **A picture keeps its pixels, and may still be coded again,** when some place it is shown can't be followed (a form
  nothing draws), or when its soft mask has another size, a matte colour, or another picture. Every picture does when a
  font made of drawings has glyphs that could show one.
- **Refused:** a signed PDF, as any change breaks the signature; a protected one, even if it opens without a password,
  as the copy would lose its protection; PDF/A-1, which allows no object streams; one that says a thing twice, as
  readers differ on which counts; and one with a stream that unpacks to more than 256 MiB, 4 GiB of streams in all, or
  2 GiB of drawing instructions counted as often as they are drawn.
- **PDF/A-2 to 4** are shrunk and `report.pdf_a` names the part. Whether the new file still conforms isn't checked.
- **"Fast web view"** (a file ordered so that page 1 shows while the rest arrives) is lost.
- **It needs a reader of PDF 1.5 or later** (2003).
- **JPEGs lose a little each time.** Shrink from the original, not from a shrunk copy.

`crates/pdfworks/tests/shrink.rs` holds files made to go wrong for each of these, among them pictures in eighteen kinds
of place, bombs, circles and lying lengths. pdf.js, PDFium and Apple's PDFKit read the same text, links, form fields,
bookmarks, attached files and tags from the files above before and after; Acrobat is untested.

## Comparing

`compare` says what is different in a newer version of a PDF. It compares whole documents, not page 3 with page 3, so a
paragraph pushed to the next page, a line broken elsewhere or another page size is no difference.

1. **Words** are compared over the whole document in the order they are drawn. Ligatures are taken apart, and a word
   broken by a hyphen at the end of a line is put together. Text that was taken out, put in or replaced is given with
   its page and boxes on both sides, and eight words or more that turn up elsewhere are `moved`.
2. **Headers, footers and page numbers** are found by their repeating near the edge of the pages and compared on their
   own, page by page: the text on the pages says which page is which now, and each line has to be there as often as it
   was, in the same place. One that lands on other pages because the text got longer is no difference; one that says
   something else is a single difference for all its pages. A number is a page number only if it goes up with the pages,
   on three of them or more.
3. **How each letter looks** is compared too: its outline, size, direction and colour, what is around it, and whether it
   can be seen at all. So a word that was struck through, covered, turned white, or drawn as another letter than the file
   claims is `restyled`.
4. **Everything else that shows** (pictures, stamps, signatures, drawings, rules) is found in the drawn pages as what is
   left beside the words. Each is matched with its like, and drawn again at twice the resolution if they aren't the
   same pixels. If it stands among other words or elsewhere on the page than before, it is `moved`.
5. **The marked PDF** puts each page that differs beside its counterpart, in grey, with the differences boxed in colour
   and their words still searchable.

**A false "no difference" is the worst this can do,** so it is never said alone:

| `verdict` | |
|---|---|
| `identical` | The two files are the same, byte for byte |
| `same` | Every word was read, everything that shows was compared, and nothing differs |
| `none_found` | Nothing differs, but `only_seen` or `not_compared` isn't empty |
| `different` | See `changes` |

`only_seen` lists pages with something that can hold words PDFWorks doesn't read (scans and other pictures, drawings,
letters whose font doesn't say what they are). Those were compared by how they look. `not_compared` lists what wasn't
compared at all, and why.

How much two drawings of the same thing differ was measured, and the limits stand above that. Letters of five fonts from
5 to 30 points, moved by parts of a pixel, came to at most 41 of 255 in the mean colour of a quarter of a letter at 5
points and 24 at 12, against limits of 48 and about 25. In a photo, a drawing and scans moved the same way, at most one
pixel in any 16 × 16 was off by more than 16 of 255; three that are off by more than 24 are a difference, or a change of
2.5 in the mean colour. A dot of one point on a scan is found, and so is a shift in colour of 2%.

### What it doesn't do

- **It doesn't read scans.** It sees that two are different and where, not which word.
- **A picture saved again is a difference** when it was compressed strongly (JPEG quality 75 and below in our tests),
  resized or redrawn. It can't tell that from a change somebody made.
- **Text is compared in the order it is drawn.** Two programs that lay out the same page in another order give
  differences that aren't there. Right-to-left text is compared well but shown with its letters reversed.
- **Where words stand** is only checked against the lines around them. A whole column or page that shifts isn't
  reported. When the text around a picture is laid out anew, where the picture stands is listed in `not_compared`.
- **Headers and footers of text laid out anew** can't always be held against one page. If a header is now on pages where
  either answer is possible, `not_compared` says so. A line that is there only once is compared as text, so in a document
  of two or three pages that is laid out anew it can count as moved.
- **The font of a page number** is only compared if the other document has the same number.
- **Another font for most of the words is one difference**, and can hide a single letter that was redrawn among them.
- **A hyphen at the end of a line is taken for a broken word,** so "re-sign" broken there equals "resign". A word broken
  without a hyphen is a difference.
- **Page numbers in Roman numerals** aren't known as numbers.
- **Very faint marks,** within 3 of 255 of the paper's colour, and ones of a few pixels that are nearly so, aren't seen.
- **What doesn't show isn't compared,** apart from hidden text: links, form values without a drawn appearance, bookmarks,
  attached files, metadata, layers that are off.
- **A page that is too large, or a picture that asks for too much memory,** is drawn coarsely or not at all, and
  `not_compared` says so. Text is still compared.
- It takes no password.

`crates/pdfworks/tests/compare.rs` makes random edits to made-up documents and checks that each is reported and nothing
else is, and has cases for each of the above. 19 PDFs that come with macOS or are test files here, in ten languages,
were compared with their own `shrink --lossless` copy, which has other bytes and the same looks: no differences in any.

| Comparing | Native, 1 thread | Native, 12 | WebAssembly, 1 thread | WebAssembly, 4 |
|---|---|---|---|---|
| 150 pages of dense text, 60 words changed and a paragraph put in early on | 18 s | 3.0 s | 29 s | 25 s |
| The same with 150 pages that have no word in common | 20 s | 3.2 s | | |
| 5 scanned pages, one with a box drawn on it | 0.9 s | 0.34 s | 1.5 s | 0.7 s |

An Apple M2 Max, load average 5 to 7, one run each, making the marked PDF included. Nearly all of it is drawing pages and
looking at letters, some 60 ms for a page of 3,900; comparing 400,000 words that have nothing in common takes 0.4 s. Text
gains little from threads in WebAssembly, as in [Speed](#speed). Two documents of 1,000 pages with nothing in common took
35 s natively, 2.4 GB of memory, and made a marked PDF of 426 MB. There is no GPU path, as hayro has none
(`--device gpu` says so).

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

PDFWorks is MIT OR Apache-2.0. hayro builds in two sets of data under BSD licences, PDFium's Foxit substitutes for the
standard fonts and Adobe's CMaps for Chinese, Japanese and Korean text. Redaction adds Unicode's tables (Unicode
License v3) and jpeg-encoder, shrinking adds ImageWorks with the constants of ssimulacra2 (BSD-2-Clause), and this
software is based in part on the work of the Independent JPEG Group. The notices are in
[LICENSE-third-party](LICENSE-third-party). Ship that file with a pdfworks binary or the WebAssembly; `just pdfworks
web` copies it beside the engine.