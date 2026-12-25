# Ideas

Capabilities that used to need a server-side library or a paid service, rebuilt here as library tools that run in
the browser (Rust to WebAssembly) and natively. One line each: what, where it stands, why, links, and whether the
platform (MyCityWebsite) uses it. Status: idea, in progress, shipped, rejected.

| Capability | Status | Reason | Links | Platform uses it? |
|---|---|---|---|---|
| Oil painting of frames and photos | shipped | Stylised art without a GPU service | [BrushWorks](tools/brushworks) | no |
| Music videos from songs | shipped | Beat, section and word timing drive a Rust film | [CueWorks](tools/cueworks) | no |
| Tabular prediction (TabICL) | shipped | Prediction without a hosted model | [PriorWorks](tools/priorworks) | no |
| Inverse design over workbooks | shipped | Search for inputs that meet goals, on TabICL | [InverseDesignWorks](tools/inversedesignworks) | no |
| Speech to text and text to speech | shipped | Moonshine and Kokoro on the device, no speech API | [SpeechWorks](tools/speechworks) | yes: dictation (still pinned to the old speechworks repository) |
| Photo metadata removal (GPS, camera, XMP, IPTC, trailers) | shipped | Uploads leaked where photos were taken; exiftool or a paid service did this on a server, after the upload | [PhotoWorks](tools/photoworks) | proposed: Materials uploads |
| Photo resize and web encoding (JPEG, PNG, WebP) | shipped | sharp, libvips, Cloudinary or imgix did this on a server; a tool of its own, not PhotoWorks, so PhotoWorks stays lossless and 50 KB | [ImageWorks](tools/imageworks) | not yet: the platform keeps originals and has nowhere to store a web copy |
| AVIF encoding | idea | ravif is BSD but slow in WebAssembly; measure first | [ImageWorks](tools/imageworks) | maybe: site images |
| Smaller JPEGs (trellis quantisation) | idea | mozjpeg's files are about 10% smaller than ours at the same score, and on large photos smaller than any WebP encoder we tried; the automatic quality search would keep its benefit | [ImageWorks](tools/imageworks) | maybe: site images |
| Sharper colour edges in lossy WebP | idea | libwebp's sharp_yuv picks the half-resolution colour that decodes closest: on a 47 × 33 test picture of hard colour edges it scored 84 where plain averaging scored 39 | [ImageWorks](tools/imageworks) | maybe: logos and drawings |
| Colour conversion to sRGB (ICC) | idea | ImageWorks keeps an RGB profile and drops others; moxcms (already under image) could convert instead | [ImageWorks](tools/imageworks) | maybe |
| Saying when a JPEG was cut short | idea | ImageWorks (and CutoutWorks through it) reads a half-downloaded JPEG as far as it goes and leaves the rest blank without a word; report it, so that a caller can refuse | [ImageWorks](tools/imageworks) | maybe: uploads |
| Automatic image quality (SSIMULACRA2) | shipped | Searches for the JPEG or lossy WebP quality that just looks as close as you ask, per picture, without a service | [ImageWorks](tools/imageworks) | maybe: site images |
| Photo background removal | shipped | remove.bg or an AGPL package did this; BiRefNet_lite (MIT) finds the subject, CutoutWorks sharpens the mask on the full-size photo and takes the old background out of the edges | [CutoutWorks](tools/cutoutworks) | maybe: site images |
| Background removal on the GPU | idea | CutoutWorks takes 0.6 s on 8 cores of an M2 Max and 5 s on one browser thread. By one profile, rten's steps are 0.41 s of it (convolutions 0.14, matrix products 0.11, sums 0.05) and nearly all the rest is the deformable convolutions: all of it suits wgpu, so write the network's 20-odd kinds of step there and measure against the CPU path | [CutoutWorks](tools/cutoutworks) | maybe: site images |
| Background removal of thin things | idea | CutoutWorks' network sees 512 × 512, so spokes and loose hair vanish. The same network at 1024 is closer but took over 4 s and 8 GB as exported; try it with CutoutWorks' own deformable convolutions, or a second look cropped to the subject | [CutoutWorks](tools/cutoutworks) | maybe: site images |
| Smaller background removal download | idea | CutoutWorks' network is 98 MB at 16 bits; 8-bit weights would halve it, if the mask holds | [CutoutWorks](tools/cutoutworks) | maybe: site images |
| OCR of photos and scans | shipped | Tesseract or a cloud OCR service did this; ocrs and rten (pure Rust) find and read the text, OCRWorks pins the weights and turns photos upright | [OCRWorks](tools/ocrworks) | no |
| OCR of small text, with confidence | idea | OCRWorks finds text on the picture shrunk to 600 × 800: detect in tiles, and give each line a score so noise can be dropped | [OCRWorks](tools/ocrworks) | no |
| OCR of accents, other alphabets and handwriting | idea | OCRWorks' networks know printable ASCII and are untested on handwriting; needs other weights with a free licence | [OCRWorks](tools/ocrworks) | no |
| PDF text extraction and page thumbnails | shipped | pdf.js or server tools did this; hayro (pure Rust) parses and draws, PDFWorks joins glyphs into words and lines | [PDFWorks](tools/pdfworks) | not yet: maybe evidence uploads |
| PDF text in reading order by position, and passwords | idea | PDFWorks keeps drawing order and refuses password-protected files; sort lines and columns by position, take a password | [PDFWorks](tools/pdfworks) | maybe |
| Smaller and faster PDF engine | idea | PDFWorks' WebAssembly is 6.0 MB (2.3 MB gzipped); measure leaving out JPEG 2000 and JBIG2, and vello_cpu's threads for a single page | [PDFWorks](tools/pdfworks) | maybe |
| PDF redaction | shipped | Paid editors or a server did this, and black boxes leave the text in the file; PDFWorks draws the pages, blacks out the pixels and writes a new PDF from them | [PDFWorks](tools/pdfworks#redaction) | maybe |
| Smaller redacted PDFs | idea | 40 pages of text come out at 10.7 MB; try few-colour and 1-bit pictures (CCITT or JBIG2) for pages without photos | [PDFWorks](tools/pdfworks) | maybe |
| Redacting words inside pictures and scans | idea | PDFWorks refuses until someone has looked; OCRWorks could find the phrase in the drawn page | [PDFWorks](tools/pdfworks), [OCRWorks](tools/ocrworks) | maybe |
| Redacting a phrase that crosses a page break | idea | PDFWorks looks at one page at a time | [PDFWorks](tools/pdfworks) | maybe |
| Redacted PDFs that keep links, tags and sharp text | idea | Every page becomes a picture, which screen readers and forms lose by; rebuild tags and links from what shows, or keep the pages nobody boxed, without letting anything hidden through | [PDFWorks](tools/pdfworks) | maybe |
| PDF redaction on more than four browser threads | idea | Text pages slow down past four, probably on the allocator's one lock; profile it, then try an allocator with a cache per thread | [PDFWorks](tools/pdfworks) | no |
| Full-text search index for a static site | shipped | Algolia or a search server did this; SearchWorks builds one index file at publish and searches it on the reader's device | [SearchWorks](tools/searchworks) | no |
| Search index straight from a folder of HTML | idea | SearchWorks takes pages as JSON; read a built site's HTML with a real parser (html5ever), leaving out menus and footers | [SearchWorks](tools/searchworks) | no |
| Word forms and synonyms in search | idea | SearchWorks matches the start of a word, so "baking" doesn't find "bake"; Snowball stemmers by language, and a synonym list | [SearchWorks](tools/searchworks) | no |
| Search over many thousands of pages | idea | SearchWorks loads its whole index, 1.8 MB gzipped at 1,000 pages; Pagefind already fetches only the parts a query needs (about 0.15 MB), so use that, and split SearchWorks' file only for something Pagefind can't do | [SearchWorks](tools/searchworks) | no |
| Spell and grammar checking | idea | Grammarly-like checks with a local dictionary | | maybe: portal editing |
| Document conversion (DOCX, Markdown, HTML) | idea | pandoc or a conversion API | | maybe: intake |
| Signing and verifying files (Ed25519, minisign) | idea | Receipts and proofs without a signing service | | maybe |
| Geocoding and maps offline (vector tiles, geohash) | idea | Map tiles and lookups without a map API key | | maybe: business locations |
| Charts and layout (SVG) | idea | Server-side chart rendering | | maybe |
| Data validation (JSON Schema) | idea | The same validator in the browser and the server | | maybe: forms |
| Compression (zstd, brotli) | idea | Smaller uploads and exports | | maybe |
| Translation | idea | Translation API; small on-device models | | maybe |
| Video transcoding and trimming | idea | ffmpeg on a server; WebCodecs plus Rust | | maybe |
| CAD kernel (solids, booleans, STL/3MF/STEP) | idea | Parametric modelling in the browser | [ROADMAP](ROADMAP.md) | no |
