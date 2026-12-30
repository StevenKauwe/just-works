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
| Smaller JPEGs (trellis quantisation) | shipped | mozjpeg on a server did this; ImageWorks weighs each coefficient's error against its bits, with steps and scans of its own: files 16–30% smaller than before at the same score and 7–12% smaller than mozjpeg's, level with it by other metrics, at about the same speed | [ImageWorks](tools/imageworks#smaller-jpegs) | maybe: site images |
| Less ringing around letters in JPEGs | idea | On pages of text our files are still 3–14% larger than mozjpeg's by DSSIM; its documentation describes letting white overshoot past 255, where a decoder clips it | [ImageWorks](tools/imageworks#smaller-jpegs) | maybe: logos |
| Sharper colour edges in lossy WebP | idea | libwebp's sharp_yuv picks the half-resolution colour that decodes closest: on a 47 × 33 test picture of hard colour edges it scored 84 where plain averaging scored 39 | [ImageWorks](tools/imageworks) | maybe: logos and drawings |
| Automatic quality that sees letters | idea | SSIMULACRA2 gives a few black letters on white over 80 at JPEG quality 1, so `fit` with a target can return ghosts around them; PDFWorks' `shrink` adds a lowest quality and a limit on the worst 8 × 8 block, which the search itself could learn once its tests and figures are redone | [ImageWorks](tools/imageworks) | maybe: logos |
| JPEGs with colour at full resolution (4:4:4) | idea | At half the resolution thin red letters on white turn pink at any quality; a trial brought the worst 16 × 16 mean from 27 to 4 of 255 at the same target | [ImageWorks](tools/imageworks), [PDFWorks](tools/pdfworks) | maybe: logos |
| Colour conversion to sRGB (ICC) | idea | ImageWorks keeps an RGB profile and drops others; moxcms (already under image) could convert instead | [ImageWorks](tools/imageworks) | maybe |
| Saying when a JPEG was cut short | idea | ImageWorks (and CutoutWorks through it) reads a half-downloaded JPEG as far as it goes and leaves the rest blank without a word; report it, so that a caller can refuse | [ImageWorks](tools/imageworks) | maybe: uploads |
| Automatic image quality (SSIMULACRA2) | shipped | Searches for the JPEG or lossy WebP quality that just looks as close as you ask, per picture, without a service | [ImageWorks](tools/imageworks) | maybe: site images |
| Photo background removal | shipped | remove.bg or an AGPL package did this; the full BiRefNet-V2 finds the subject on an engine of our own, its weights at 4 bits on the GPU or the CPU, CutoutWorks sharpens the mask on the full-size photo and takes the old background out of the edges | [CutoutWorks](tools/cutoutworks) | maybe: site images |
| Smaller background removal download | idea | CutoutWorks' network is 182 MB: 312 million weights at 4 bits. A smaller DINOv3 with the same decoder, trained to match the large one's masks, would cut both that and the time without a GPU (512 × 512 instead of 1024 × 1024 today) | [CutoutWorks](tools/cutoutworks) | maybe: site images |
| Faster background removal | idea | CutoutWorks' network takes 1.2 s natively on an M2 Max's GPU, 3 s in Chrome, where attention runs in 32-bit floats: a 16-bit kernel on subgroups should close much of the gap. On its CPU it takes 4.5 s: Arm's matrix instructions (i8mm) do twice the products of the ones used | [CutoutWorks](tools/cutoutworks) | maybe: site images |
| OCR of photos and scans | shipped | Tesseract or a cloud OCR service did this; ocrs and rten (pure Rust) find and read the text, OCRWorks pins the weights and turns photos upright | [OCRWorks](tools/ocrworks) | no |
| OCR of small text, with confidence | idea | OCRWorks finds text on the picture shrunk to 600 × 800: detect in tiles, and give each line a score so noise can be dropped | [OCRWorks](tools/ocrworks) | no |
| OCR of accents, other alphabets and handwriting | idea | OCRWorks' networks know printable ASCII and are untested on handwriting; needs other weights with a free licence | [OCRWorks](tools/ocrworks) | no |
| PDF text extraction and page thumbnails | shipped | pdf.js or server tools did this; hayro (pure Rust) parses and draws, PDFWorks joins glyphs into words and lines | [PDFWorks](tools/pdfworks) | not yet: maybe evidence uploads |
| PDF text in reading order by position, and passwords | idea | PDFWorks keeps drawing order and refuses password-protected files; sort lines and columns by position, take a password | [PDFWorks](tools/pdfworks) | maybe |
| Smaller and faster PDF engine | idea | PDFWorks' WebAssembly is 6.6 MB (2.5 MB gzipped); measure leaving out JPEG 2000 and JBIG2, and vello_cpu's threads for a single page | [PDFWorks](tools/pdfworks) | maybe |
| PDF redaction | shipped | Paid editors or a server did this, and black boxes leave the text in the file; PDFWorks draws the pages, blacks out the pixels and writes a new PDF from them | [PDFWorks](tools/pdfworks#redaction) | maybe |
| Smaller PDFs | shipped | Acrobat, Smallpdf and iLovePDF sell this and Ghostscript (AGPL) does it on servers; PDFWorks keeps the file's objects, packs them, and gives each picture the pixels and JPEG quality it needs where it is shown | [PDFWorks](tools/pdfworks#shrinking) | maybe |
| Smaller black and white scans | idea | PDFWorks leaves 1-bit pictures alone; CCITT G4 brought a 5-page test scan to 59% of its size, and JBIG2 should do better | [PDFWorks](tools/pdfworks) | maybe |
| Shrinking CMYK, Indexed and 16-bit pictures | idea | PDFWorks leaves them alone; Indexed to PNG-filtered Flate and CMYK JPEGs judged through their profile come first | [PDFWorks](tools/pdfworks) | maybe |
| Repacking JPEGs without loss | idea | A baseline JPEG coded again as progressive with its own Huffman tables is a few percent smaller and has the same pixels; `shrink --lossless` could do it | [ImageWorks](tools/imageworks), [PDFWorks](tools/pdfworks) | maybe |
| Shrinking protected and PDF/A-1 files | idea | PDFWorks refuses both; the first needs encrypting again with the same rights, the second an old-style table | [PDFWorks](tools/pdfworks) | no |
| Smaller redacted PDFs | idea | 40 pages of text come out at 10.7 MB; try few-colour and 1-bit pictures (CCITT or JBIG2) for pages without photos | [PDFWorks](tools/pdfworks) | maybe |
| Redacting words inside pictures and scans | idea | PDFWorks refuses until someone has looked; OCRWorks could find the phrase in the drawn page | [PDFWorks](tools/pdfworks), [OCRWorks](tools/ocrworks) | maybe |
| Redacting a phrase that crosses a page break | idea | PDFWorks looks at one page at a time | [PDFWorks](tools/pdfworks) | maybe |
| Redacted PDFs that keep links, tags and sharp text | idea | Every page becomes a picture, which screen readers and forms lose by; rebuild tags and links from what shows, or keep the pages nobody boxed, without letting anything hidden through | [PDFWorks](tools/pdfworks) | maybe |
| PDF redaction on more than four browser threads | idea | Text pages slow down past four, probably on the allocator's one lock; profile it, then try an allocator with a cache per thread | [PDFWorks](tools/pdfworks) | no |
| Full-text search index for a static site | shipped | Algolia or a search server did this; SearchWorks builds one index file at publish and searches it on the reader's device | [SearchWorks](tools/searchworks) | no |
| Search index straight from a folder of HTML | idea | SearchWorks takes pages as JSON; read a built site's HTML with a real parser (html5ever), leaving out menus and footers | [SearchWorks](tools/searchworks) | no |
| Word forms and synonyms in search | idea | SearchWorks matches the start of a word, so "baking" doesn't find "bake"; Snowball stemmers by language, and a synonym list | [SearchWorks](tools/searchworks) | no |
| Search over many thousands of pages | idea | SearchWorks loads its whole index, 1.8 MB gzipped at 1,000 pages; Pagefind already fetches only the parts a query needs (about 0.15 MB), so use that, and split SearchWorks' file only for something Pagefind can't do | [SearchWorks](tools/searchworks) | no |
| Spell and grammar checking | rejected | Harper already does this for English: Apache-2.0, Rust, and WebAssembly in the browser (`harper.js`), with no server. Use it; look again only for other languages, which it doesn't cover | | maybe: portal editing, with Harper |
| Logos and drawings to SVG (tracing) | idea | Vectorizer.AI does this on servers. Open Vectorizer (MIT, Rust, runs in the browser) already places edges below a pixel from antialiasing, and [vtracer](https://github.com/visioncortex/vtracer) 1.1 (MIT) has a mode without gaps. Measure both on known drawings before building one: by its own account the first is single-threaded, capped at 2048 px in the browser and has no gradients | | maybe: logos |
| Document conversion (DOCX, Markdown, HTML) | idea | pandoc or a conversion API | | maybe: intake |
| Signing and verifying files (Ed25519, minisign) | idea | Receipts and proofs without a signing service | | maybe |
| Geocoding and maps offline (vector tiles, geohash) | idea | Map tiles and lookups without a map API key | | maybe: business locations |
| Charts and layout (SVG) | idea | Server-side chart rendering | | maybe |
| Data validation (JSON Schema) | idea | The same validator in the browser and the server | | maybe: forms |
| Compression (zstd, brotli) | idea | Smaller uploads and exports | | maybe |
| Translation | idea | Translation API; small on-device models | | maybe |
| Video transcoding and trimming | idea | ffmpeg on a server; WebCodecs plus Rust | | maybe |
| CAD kernel (solids, booleans, STL/3MF/STEP) | idea | Parametric modelling in the browser | [ROADMAP](ROADMAP.md) | no |
| 3D print check | shipped | Slicers and Python scripts did this on a desktop; MeshWorks reads STL and 3MF, cuts the part into layers and says what starts in mid-air, hangs too far, bridges too long or is too thin, on the device | [MeshWorks](tools/meshworks) | no |
| 3D model repair | idea | MeshWorks reports holes, turned triangles and crowded edges but leaves the file alone; filling flat holes and turning triangles round come first | [MeshWorks](tools/meshworks) | no |
| Slender parts of a 3D print | idea | Tall, thin fingers and posts wobble or snap though every layer is held; MeshWorks could weigh the height of each piece against its narrowest width | [MeshWorks](tools/meshworks) | no |
| Best way up for a 3D print | idea | Try the faces a part can rest on and rank them by what MeshWorks finds and the area on the bed | [MeshWorks](tools/meshworks) | no |
| 3MF export with the findings in colour | idea | So that a slicer or viewer shows where MeshWorks found something | [MeshWorks](tools/meshworks) | no |
| Supports for a 3D print | idea | MeshWorks knows what hangs over nothing; draw the least that holds it, or count the plastic a slicer's would take | [MeshWorks](tools/meshworks) | no |
| Bending, clips and shrinkage of a 3D print | shipped | Engineers' simulation packages do this on a desktop; StrainWorks bends an STL or 3MF, checks a clip and measures shrinkage, on the device | [StrainWorks](tools/strainworks) | no |
| Layer strength of a 3D print | idea | StrainWorks compares the pull across the layers with one figure; which way up to print a part so that its layers hold best comes first | [StrainWorks](tools/strainworks) | no |
| Warping of a 3D print | idea | Cool the part layer by layer in StrainWorks' solver and see which corners lift off the bed | [StrainWorks](tools/strainworks) | no |
