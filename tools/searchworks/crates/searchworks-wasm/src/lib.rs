//! searchworks for JavaScript: `new Index(bytes)`, then `search(query, limit)` as the reader types.
use serde::Serialize;
use wasm_bindgen::prelude::*;

/// A searchable set of pages (see searchworks::Index).
#[wasm_bindgen]
pub struct Index(searchworks::Index);

#[wasm_bindgen]
impl Index {
    /// Read an index file. Throws an Error saying why it can't be read.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8]) -> Result<Index, JsError> {
        Ok(Index(searchworks::Index::from_bytes(bytes)?))
    }

    /// Index pages here: an array of `{url, title, text}`, the text without markup.
    pub fn build(pages: JsValue) -> Result<Index, JsError> {
        Ok(Index(searchworks::Index::build(
            serde_wasm_bindgen::from_value(pages)?,
        )))
    }

    /// The index as a file, for `new Index(bytes)`.
    #[wasm_bindgen(js_name = toBytes)]
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.to_bytes()
    }

    /// The best `limit` pages (10 by default) that match every word of `query`: `{total, hits: [{url, title, score,
    /// snippet: [{text, hit}]}]}`. Put the snippet's parts on the page as text, never as HTML.
    pub fn search(&self, query: &str, limit: Option<u32>) -> Result<JsValue, JsError> {
        let results = self.0.search(query, limit.unwrap_or(10) as usize);
        Ok(results.serialize(&serde_wasm_bindgen::Serializer::json_compatible())?)
    }
}
