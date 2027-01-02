//! pdfworks for JavaScript: `new Pdf(bytes)`, then each page's `text(i)` and `thumbnail(i, width, height)`,
//! `redact({boxes, find})` for a new PDF without them, `shrink()` for a smaller one, `compare(newer)` for what is
//! different in another, and `unread()`, `scan(i)` and `searchable(read)` to put the words of scanned pages on them.
use js_sys::{JSON, Uint8Array};
use pdfworks::{Choice, PageWords, Ran, Redaction, Shrinking};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::str::FromStr;
use wasm_bindgen::prelude::*;
#[cfg(feature = "wasm-threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// A PDF, read once (see pdfworks::open). Throws an Error saying why it can't be read.
#[wasm_bindgen]
pub struct Pdf(pdfworks::Document);

#[wasm_bindgen]
impl Pdf {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>) -> Result<Pdf, JsError> {
        Ok(Pdf(pdfworks::open(bytes)?))
    }

    /// How many pages it has.
    #[wasm_bindgen(getter)]
    pub fn pages(&self) -> u32 {
        self.0.pages() as u32
    }

    /// Page `index` (0-based) as shown: `[width, height]` in points.
    pub fn size(&self, index: u32) -> Result<Vec<f32>, JsError> {
        let (w, h) = self.0.size(index as usize)?;
        Ok(vec![w, h])
    }

    /// The text of page `index` (0-based), lines and word spaces in drawing order.
    pub fn text(&self, index: u32) -> Result<String, JsError> {
        Ok(self.0.text(index as usize)?)
    }

    /// Page `index` (0-based) as a PNG fitting `max_width`×`max_height`. `device` is "auto" (the default), "cpu" or
    /// "gpu".
    pub fn thumbnail(
        &self,
        index: u32,
        max_width: u32,
        max_height: u32,
        device: Option<String>,
    ) -> Result<Thumbnail, JsError> {
        let ran = pdfworks::device(choice(device)?).map_err(|e| JsError::new(&e))?;
        let thumb = self.0.thumbnail(index as usize, max_width, max_height)?;
        Ok(Thumbnail(thumb, ran))
    }

    /// A new PDF without what `what` names (see pdfworks::Redaction): `{boxes: [{page, x, y, width, height}], find:
    /// ["phrase"], reviewed: false, dpi: 200}`, each with a default; pages are 0-based and boxes in points from the
    /// top left corner of the page as shown. Throws an Error, and returns no file, when it can't be sure. A name it
    /// doesn't know is an Error too, so a misspelt option can't leave something in.
    pub fn redact(&self, what: JsValue, device: Option<String>) -> Result<NewPdf, JsError> {
        let ran = pdfworks::redaction_device(choice(device)?).map_err(|e| JsError::new(&e))?;
        let what: Redaction = from_js(&what)?
            .ok_or_else(|| JsError::new("redact takes an object: {boxes, find, reviewed, dpi}"))?;
        let new = self.0.redact(&what)?;
        NewPdf::new(new.pdf, &new.report, &ran)
    }

    /// The same PDF in fewer bytes (see pdfworks::Shrinking): `{dpi: 200, target: 80, lossless: false}`, or nothing for
    /// these. When it can't be made at least 1% smaller, you get the original back and `report.unchanged` is true.
    /// Throws an Error, and returns no file, for a PDF that is signed or protected. This is not redaction: hidden
    /// content may stay.
    pub fn shrink(&self, options: JsValue, device: Option<String>) -> Result<NewPdf, JsError> {
        let ran = pdfworks::shrinking_device(choice(device)?).map_err(|e| JsError::new(&e))?;
        let options: Shrinking = from_js(&options)?.unwrap_or_default();
        let new = self.0.shrink(&options)?;
        NewPdf::new(new.pdf, &new.report, &ran)
    }

    /// The pages (0-based) whose words are only in a picture or drawing: give `scan(i)` of each to a reader (OCR), and
    /// what it read to `searchable`. Throws an Error if the file can't be added to: protected, signed or damaged.
    pub fn unread(&self) -> Result<Vec<u32>, JsError> {
        Ok(self.0.unread()?.into_iter().map(|i| i as u32).collect())
    }

    /// Page `index` (0-based) as pixels for a reader, as sharp as the scan on it.
    pub fn scan(&self, index: u32) -> Result<Scan, JsError> {
        let scan = self.0.scan(index as usize)?;
        Ok(Scan {
            width: scan.width,
            height: scan.height,
            rgba: Uint8Array::from(&scan.rgba[..]),
        })
    }

    /// The same PDF with these words added where they are printed, invisible (see pdfworks::Document::searchable):
    /// `[{page, width, height, lines: [{words: [{text, confidence, corners}]}]}]`, which is what OCRWorks' `readRgba`
    /// returns for a `scan(page)`, with its `page`. Every byte of the original stays. Look at `report.pages[i].outcome`:
    /// a page on which nothing was read is not searchable.
    pub fn searchable(&self, read: JsValue, device: Option<String>) -> Result<NewPdf, JsError> {
        let ran = pdfworks::searching_device(choice(device)?).map_err(|e| JsError::new(&e))?;
        let read: Vec<PageWords> = from_js(&read)?.unwrap_or_default();
        let new = self.0.searchable(&read)?;
        NewPdf::new(new.pdf, &new.report, &ran)
    }

    /// What is different in `newer`, a later version of this PDF (see pdfworks::Comparison), and a PDF that shows it.
    /// Both stay open.
    pub fn compare(&self, newer: &Pdf, device: Option<String>) -> Result<Compared, JsError> {
        let ran = pdfworks::comparing_device(choice(device)?).map_err(|e| JsError::new(&e))?;
        let found = self.0.compare(&newer.0)?;
        Ok(Compared {
            pdf: self.0.marked(&newer.0, &found)?,
            report: to_js(&found)?,
            device: to_js(&ran)?,
        })
    }
}

fn choice(device: Option<String>) -> Result<Choice, JsError> {
    Choice::from_str(device.as_deref().unwrap_or("auto")).map_err(|e| JsError::new(&e))
}

/// What an object says, or None if there is none.
fn from_js<T: DeserializeOwned>(value: &JsValue) -> Result<Option<T>, JsError> {
    if value.is_undefined() || value.is_null() {
        return Ok(None);
    }
    let json = JSON::stringify(value)
        .ok()
        .and_then(|json| json.as_string());
    let json = json.ok_or_else(|| JsError::new("this takes a plain object"))?;
    Ok(Some(serde_json::from_str(&json)?))
}

/// A plain object.
fn to_js(value: &impl Serialize) -> Result<JsValue, JsError> {
    JSON::parse(&serde_json::to_string(value)?).map_err(|_| JsError::new("not JSON"))
}

/// A redacted, smaller or searchable PDF.
#[wasm_bindgen]
pub struct NewPdf {
    pdf: Vec<u8>,
    report: JsValue,
    device: JsValue,
}

impl NewPdf {
    fn new(pdf: Vec<u8>, report: &impl Serialize, ran: &Ran) -> Result<NewPdf, JsError> {
        Ok(NewPdf {
            pdf,
            report: to_js(report)?,
            device: to_js(ran)?,
        })
    }
}

#[wasm_bindgen]
impl NewPdf {
    /// The PDF file.
    #[wasm_bindgen(getter)]
    pub fn pdf(&self) -> Vec<u8> {
        self.pdf.clone()
    }
    /// What was done. Redacting (see pdfworks::Report): `{found_on: [pages], pages: [{dpi, boxes, words,
    /// words_left_out, unsearchable, not_drawn}]}`. Shrinking (see pdfworks::ShrinkReport): `{bytes_in, bytes_out,
    /// unchanged, pages, pictures, recoded, exact, resized, small_already, left_alone: {kind: count}, put_back, copies,
    /// missing, pdf_a, furthest}`. Making searchable (see pdfworks::SearchableReport): `{bytes_in, bytes_out, unchanged,
    /// pages: [{outcome: "added" | "text" | "hidden" | "empty" | "already" | "nothing" | "unread" | "too_large", words,
    /// already, confidence, unsure, pictures_not_read, not_drawn}]}`.
    #[wasm_bindgen(getter)]
    pub fn report(&self) -> JsValue {
        self.report.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn device(&self) -> JsValue {
        self.device.clone()
    }
}

/// A page for a reader, as a canvas's `getImageData` gives pixels.
#[wasm_bindgen]
pub struct Scan {
    #[wasm_bindgen(readonly)]
    pub width: u32,
    #[wasm_bindgen(readonly)]
    pub height: u32,
    rgba: Uint8Array,
}

#[wasm_bindgen]
impl Scan {
    /// Red, green, blue and alpha of each pixel, from the top left. The same array each time.
    #[wasm_bindgen(getter)]
    pub fn rgba(&self) -> Uint8Array {
        self.rgba.clone()
    }
}

#[wasm_bindgen]
pub struct Thumbnail(pdfworks::Thumbnail, Ran);

#[wasm_bindgen]
impl Thumbnail {
    /// The PNG file.
    #[wasm_bindgen(getter)]
    pub fn png(&self) -> Vec<u8> {
        self.0.png.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.0.width
    }
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.0.height
    }
    #[wasm_bindgen(getter)]
    pub fn device(&self) -> Result<JsValue, JsError> {
        to_js(&self.1)
    }
}

/// What is different between two PDFs.
#[wasm_bindgen]
pub struct Compared {
    pdf: Option<Vec<u8>>,
    report: JsValue,
    device: JsValue,
}

#[wasm_bindgen]
impl Compared {
    /// See pdfworks::Comparison: `{verdict: "identical" | "same" | "none_found" | "different", pages: [old, new], words:
    /// [old, new], changes: [{kind, part, looks, old: {text, boxes: [{page, x, y, width, height}]}, new}], only_seen:
    /// [{new, page, what}], not_compared}`. Pages are 0-based, and boxes in points from the top left corner.
    #[wasm_bindgen(getter)]
    pub fn report(&self) -> JsValue {
        self.report.clone()
    }
    /// Pictures of the pages that differ, old beside new, with what is different marked. Undefined if nothing is.
    #[wasm_bindgen(getter)]
    pub fn pdf(&self) -> Option<Vec<u8>> {
        self.pdf.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn device(&self) -> JsValue {
        self.device.clone()
    }
}
