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
| Photo resize and web encoding (JPEG, PNG, lossless WebP) | shipped | sharp, libvips, Cloudinary or imgix did this on a server; a tool of its own, not PhotoWorks, so PhotoWorks stays lossless and 50 KB | [ImageWorks](tools/imageworks) | not yet: the platform keeps originals and has nowhere to store a web copy |
| Lossy WebP and AVIF encoding | idea | ImageWorks' next formats: webp-lossy (pure Rust, new) and ravif (BSD, slow in WebAssembly); measure first | [ImageWorks](tools/imageworks) | maybe: site images |
| Colour conversion to sRGB (ICC) | idea | ImageWorks keeps an RGB profile and drops others; moxcms (already under image) could convert instead | [ImageWorks](tools/imageworks) | maybe |
| Image compression analysis (perceptual quality, SSIM) | idea | Choose an encode quality per photo without a service | | maybe |
| OCR of photos and scans | shipped | Tesseract or a cloud OCR service did this; ocrs and rten (pure Rust) find and read the text, OCRWorks pins the weights and turns photos upright | [OCRWorks](tools/ocrworks) | no |
| Faster OCR in the browser | idea | OCRWorks' WebAssembly reads on one core; build it with threads (`scripts/wasm-threaded.sh`) and measure | [OCRWorks](tools/ocrworks) | no |
| OCR of small text, with confidence | idea | OCRWorks finds text on the picture shrunk to 600 × 800: detect in tiles, and give each line a score so noise can be dropped | [OCRWorks](tools/ocrworks) | no |
| OCR of accents, other alphabets and handwriting | idea | OCRWorks' networks know printable ASCII and are untested on handwriting; needs other weights with a free licence | [OCRWorks](tools/ocrworks) | no |
| PDF text extraction and page thumbnails | shipped | pdf.js or server tools did this; hayro (pure Rust) parses and draws, PDFWorks joins glyphs into words and lines | [PDFWorks](tools/pdfworks) | not yet: maybe evidence uploads |
| PDF text in reading order by position, and passwords | idea | PDFWorks keeps drawing order and refuses password-protected files; sort lines and columns by position, take a password | [PDFWorks](tools/pdfworks) | maybe |
| Smaller and faster PDF engine | idea | PDFWorks' WebAssembly is 5.3 MB (2.1 MB gzipped) and draws on one core; measure leaving out JPEG 2000 and JBIG2, and vello_cpu's threads natively | [PDFWorks](tools/pdfworks) | maybe |
| PDF redaction | idea | Remove text and metadata for real, not with black boxes | | maybe |
| Full-text search index for a static site | idea | Algolia or a search server; build the index at publish, query in WASM | | maybe: customer sites |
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
