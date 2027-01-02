//! pdfworks: the text of each page of a PDF, page thumbnails, redaction, shrinking, comparing and searchable scans, natively
//! and in WebAssembly.
//!
//! [`open`] reads a PDF once (decrypting it when it opens without a password); a [`Document`] then gives its page
//! count, each page's [`Document::text`], a PNG [`Document::thumbnail`] that fits a box, a new PDF with boxes or
//! phrases really gone ([`Document::redact`]), the same PDF in fewer bytes ([`Document::shrink`]), what is different in
//! another one ([`Document::compare`]), and a scan with its words under it, to search and copy
//! ([`Document::searchable`]). Parsing, fonts and rendering are
//! [hayro](https://github.com/LaurenzV/hayro), pure Rust with the 14 standard PDF fonts built in.
//!
//! ```no_run
//! let doc = pdfworks::open(std::fs::read("leaflet.pdf")?)?;
//! for page in 0..doc.pages() {
//!     println!("{}", doc.text(page)?);
//! }
//! let thumb = doc.thumbnail(0, 256, 256)?;
//! std::fs::write("page-1.png", &thumb.png)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod compare;
mod graph;
mod output;
mod pixels;
mod redact;
mod searchable;
mod shrink;
#[cfg(test)]
mod tests;
mod text;

pub use compare::{Change, Comparison, Kind, Note, Part, Side, Verdict};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
pub use jw_device::{Choice, Ran};
pub use redact::{Area, DPI, PageReport, Redacted, Redaction, Report};
pub use searchable::{
    Outcome, PageWords, ReadLine, ReadWord, Scan, Searchable, SearchablePage, SearchableReport,
};
pub use shrink::{Options as Shrinking, Report as ShrinkReport, Shrunk};
use std::collections::BTreeSet;
use std::fmt;
use std::sync::OnceLock;
pub use text::Unsearchable;

/// The largest thumbnail side, in pixels.
pub const MAX_SIDE: u32 = 4096;
/// The largest file [`open`] reads: 256 MiB.
pub const MAX_BYTES: usize = 256 << 20;

/// Why the thumbnail runs on the CPU (see [`device`]).
pub const CPU_WHY: &str = "measured: a page renders in 2–3 ms as a 256-pixel thumbnail and 13–22 ms at 1024 pixels on one core, less than opening a GPU (42–83 ms)";

/// What runs the heavy work for a [`Choice`]: always one CPU core (hayro's renderer, vello_cpu, runs on one thread
/// here). `gpu` is refused with the reason.
pub fn device(choice: Choice) -> Result<Ran, String> {
    match choice {
        Choice::Gpu => Err(format!("pdfworks has no GPU path: {CPU_WHY}")),
        Choice::Cpu => Ok(Ran::cpu(1, "asked for")),
        Choice::Auto => Ok(Ran::cpu(1, CPU_WHY)),
    }
}

/// Why redaction runs on the CPU (see [`redaction_device`]).
pub const REDACT_CPU_WHY: &str =
    "hayro draws pages on the CPU; pages are redacted on every core at once";

/// What runs [`Document::redact`] for a [`Choice`]: every CPU core, a page each. `gpu` is refused with the reason.
pub fn redaction_device(choice: Choice) -> Result<Ran, String> {
    every_core(choice, REDACT_CPU_WHY)
}

/// Why shrinking runs on the CPU (see [`shrinking_device`]).
pub const SHRINK_CPU_WHY: &str =
    "unpacking, coding and drawing for the check are all done on the CPU, on every core at once";

/// What runs [`Document::shrink`] for a [`Choice`]: every CPU core. `gpu` is refused with the reason.
pub fn shrinking_device(choice: Choice) -> Result<Ran, String> {
    every_core(choice, SHRINK_CPU_WHY)
}

/// Why comparing runs on the CPU (see [`comparing_device`]).
pub const COMPARE_CPU_WHY: &str =
    "hayro reads and draws pages on the CPU; they are compared on every core at once";

/// What runs [`Document::compare`] for a [`Choice`]: every CPU core. `gpu` is refused with the reason.
pub fn comparing_device(choice: Choice) -> Result<Ran, String> {
    every_core(choice, COMPARE_CPU_WHY)
}

/// Why adding words runs on the CPU (see [`searching_device`]).
pub const SEARCH_CPU_WHY: &str =
    "hayro reads and draws pages on the CPU; they are checked on every core at once";

/// What runs [`Document::searchable`] for a [`Choice`]: every CPU core. `gpu` is refused with the reason. What reads
/// the pages is a program of its own, with a choice of its own.
pub fn searching_device(choice: Choice) -> Result<Ran, String> {
    every_core(choice, SEARCH_CPU_WHY)
}

/// A target for [`Shrinking`] by its name (medium, high, very-high or visually-lossless) or as a score from 0 to 100.
pub fn target(name: &str) -> Result<f64, String> {
    match imageworks::Quality::target(name)? {
        imageworks::Quality::Target(score) => Ok(score),
        imageworks::Quality::Fixed(_) => Err("a target is a score".into()),
    }
}

fn every_core(choice: Choice, why: &str) -> Result<Ran, String> {
    let threads = rayon::current_num_threads();
    match choice {
        Choice::Gpu => Err(format!("pdfworks has no GPU path: {why}")),
        Choice::Cpu => Ok(Ran::cpu(threads, "asked for")),
        Choice::Auto => Ok(Ran::cpu(threads, why)),
    }
}

/// Why a PDF or a page can't be read, redacted or shrunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The bytes don't start like a PDF (`%PDF-` in the first 1024 bytes).
    NotPdf,
    /// The file is larger than [`MAX_BYTES`].
    TooLarge(usize),
    /// The PDF is encrypted with a password it doesn't open without.
    Encrypted,
    /// The PDF's encryption is malformed or uses an algorithm hayro doesn't support.
    Encryption(String),
    /// The PDF could not be parsed.
    Broken,
    /// There is no page at this index (0-based); the document has `pages`.
    NoPage { index: usize, pages: usize },
    /// Page `index` (0-based) has no finite, positive size.
    PageSize { index: usize },
    /// Page `index` (0-based) is so thin that it is under a pixel across in the box.
    Thin { index: usize },
    /// A thumbnail box side outside 1..=[`MAX_SIDE`].
    Box(u32, u32),
    /// Encoding a picture or the new PDF failed.
    Encode(String),
    /// A redaction with no boxes and nothing to find.
    NothingToRedact,
    /// A resolution outside [`DPI`].
    Dpi(u32),
    /// Box `.0` (0-based) of a redaction is empty or not on its page.
    Area(usize),
    /// Phrase `.0` (0-based) has no letters, digits or signs.
    EmptyPhrase(usize),
    /// Phrase `.0` (0-based) is nowhere in the document's text.
    NotFound(usize),
    /// These pages (0-based) have something that can show words a text search can't read.
    Unsearchable(Vec<(usize, BTreeSet<Unsearchable>)>),
    /// The PDF is encrypted, though it opens without a password: a new file would lose its protection.
    Protected,
    /// The PDF is signed, and any change breaks a signature.
    Signed,
    /// The PDF says it is a PDF/A-1, which can't hold the object streams a small file needs.
    PdfA1,
    /// Something in the PDF is said twice or can't be read, so what it means isn't sure.
    Unsure,
    /// Something in the PDF unpacks to more than shrinking allows.
    Unpacks,
    /// The PDF's own list of its objects isn't where the end of the file says, so nothing can be added to it.
    NoIndex,
    /// The words read on page `index` (0-based) can't be used, and why.
    Words { index: usize, why: &'static str },
    /// A shrinking option out of range, and what it can be.
    Shrinking(&'static str),
    /// The new PDF, read back, isn't what it should be. It is not returned.
    Unproven,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotPdf => write!(f, "not a PDF"),
            Error::TooLarge(n) => write!(f, "the PDF is {n} bytes; the limit is {MAX_BYTES}"),
            Error::Encrypted => write!(f, "the PDF is encrypted and needs a password"),
            Error::Encryption(why) => write!(f, "the PDF's encryption can't be read: {why}"),
            Error::Broken => write!(f, "the PDF could not be read"),
            Error::NoPage { index, pages } => {
                write!(f, "no page {} (the PDF has {pages})", index + 1)
            }
            Error::PageSize { index } => write!(f, "page {} has no usable size", index + 1),
            Error::Thin { index } => {
                write!(f, "page {} is under a pixel across in this box", index + 1)
            }
            Error::Box(w, h) => write!(
                f,
                "the thumbnail box {w}×{h} must have sides from 1 to {MAX_SIDE}"
            ),
            Error::Encode(e) => write!(f, "encoding failed: {e}"),
            Error::NothingToRedact => write!(f, "nothing to redact: give a box or a phrase"),
            Error::Dpi(dpi) => write!(
                f,
                "{dpi} pixels to the inch is outside {} to {}",
                DPI.start(),
                DPI.end()
            ),
            Error::Area(i) => write!(f, "box {} is empty or not on its page", i + 1),
            Error::EmptyPhrase(i) => write!(f, "phrase {} has nothing to look for", i + 1),
            Error::NotFound(i) => write!(
                f,
                "phrase {} is nowhere in the text, so nothing was redacted: check its spelling, or draw boxes",
                i + 1
            ),
            Error::Unsearchable(pages) => {
                write!(f, "a text search can't read everything here: ")?;
                for (n, (page, what)) in pages.iter().enumerate() {
                    let what: Vec<_> = what.iter().map(|w| w.to_string()).collect();
                    let comma = if n > 0 { "; " } else { "" };
                    write!(f, "{comma}page {} has {}", page + 1, what.join(", "))?;
                }
                write!(
                    f,
                    ". Look at these pages, draw boxes over what must go, and say they are reviewed"
                )
            }
            Error::Protected => write!(
                f,
                "the PDF is protected against changes, and a new copy would lose that: save an unprotected copy first"
            ),
            Error::Signed => write!(f, "the PDF is signed, and any change breaks a signature"),
            Error::PdfA1 => write!(
                f,
                "the PDF is an archive copy (PDF/A-1), and a smaller one would no longer be"
            ),
            Error::Unsure => write!(
                f,
                "the PDF says something twice, or in a way that can't be read, and other programs may show it differently"
            ),
            Error::Unpacks => write!(
                f,
                "the PDF unpacks to far more than its size: it may be made to fill memory"
            ),
            Error::NoIndex => write!(
                f,
                "the PDF is damaged: its list of what is in it isn't where it says. Open it in another program and save it anew first"
            ),
            Error::Words { index, why } => {
                write!(
                    f,
                    "the words read on page {} can't be used: {why}",
                    index + 1
                )
            }
            Error::Shrinking(why) => write!(f, "{why}"),
            Error::Unproven => write!(
                f,
                "the new PDF did not pass its own check, so it is not returned"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// A PDF, read once.
pub struct Document {
    pdf: Pdf,
    /// What [`shrink::drawn_together`] says, once it was asked: it goes through the whole file.
    together: OnceLock<Result<Option<usize>, Error>>,
}

/// A page rendered to fit a box: a PNG of `width`×`height` pixels, on white.
#[derive(Debug)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

/// Read a PDF. An encrypted PDF that opens with the empty password (most "protected" PDFs, which only restrict
/// printing or copying) is decrypted; one that needs a password is [`Error::Encrypted`].
pub fn open(bytes: Vec<u8>) -> Result<Document, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::TooLarge(bytes.len()));
    }
    let head = &bytes[..bytes.len().min(1024)];
    if !head.windows(5).any(|w| w == b"%PDF-") {
        return Err(Error::NotPdf);
    }
    match Pdf::new(bytes) {
        Ok(pdf) => Ok(Document {
            pdf,
            together: OnceLock::new(),
        }),
        Err(LoadPdfError::Decryption(DecryptionError::PasswordProtected)) => Err(Error::Encrypted),
        Err(LoadPdfError::Decryption(e)) => Err(Error::Encryption(e.to_string())),
        Err(LoadPdfError::Invalid) => Err(Error::Broken),
    }
}

impl Document {
    /// How many pages the document has.
    pub fn pages(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Page `index` (0-based) as shown, rotation applied: (width, height) in points (1/72 inch).
    pub fn size(&self, index: usize) -> Result<(f32, f32), Error> {
        let (w, h) = self.page(index)?.render_dimensions();
        if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
            Ok((w, h))
        } else {
            Err(Error::PageSize { index })
        }
    }

    /// The text of page `index` (0-based), in the order the page draws it: a line break where the next glyph
    /// starts a new line, a space where it leaves a gap of a word space or more. Invisible text (a scan's OCR
    /// layer) is included. A glyph whose font gives no Unicode for it is U+FFFD.
    pub fn text(&self, index: usize) -> Result<String, Error> {
        let drawn = text::read(self.page(index)?, self.pdf.xref(), Affine::IDENTITY);
        Ok(text::join(&drawn.glyphs))
    }

    /// Page `index` (0-based) rendered on white to fit inside `max_width`×`max_height` pixels, keeping its shape,
    /// as an 8-bit RGB PNG. Small pages are enlarged to fill the box.
    pub fn thumbnail(
        &self,
        index: usize,
        max_width: u32,
        max_height: u32,
    ) -> Result<Thumbnail, Error> {
        if !(1..=MAX_SIDE).contains(&max_width) || !(1..=MAX_SIDE).contains(&max_height) {
            return Err(Error::Box(max_width, max_height));
        }
        let (w, h) = self.size(index)?;
        let page = self.page(index)?;
        let scale = (max_width as f32 / w).min(max_height as f32 / h);
        // hayro truncates `side * scale` to whole pixels, so the result never leaves the box.
        if w * scale < 1.0 || h * scale < 1.0 {
            return Err(Error::Thin { index });
        }
        let pixmap = hayro::render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        // On an opaque white background premultiplied RGBA is plain RGBA: drop the alpha.
        let rgb: Vec<u8> = pixmap
            .data_as_u8_slice()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let failed = |e: png::EncodingError| Error::Encode(e.to_string());
        let mut writer = encoder.write_header().map_err(failed)?;
        writer.write_image_data(&rgb).map_err(failed)?;
        writer.finish().map_err(failed)?;
        Ok(Thumbnail { width, height, png })
    }

    fn page(&self, index: usize) -> Result<&hayro::hayro_syntax::page::Page<'_>, Error> {
        let pages = self.pdf.pages();
        pages.get(index).ok_or(Error::NoPage {
            index,
            pages: pages.len(),
        })
    }
}
