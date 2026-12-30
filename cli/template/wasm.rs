//! __tool__ in JavaScript (see the __tool__ crate).

use wasm_bindgen::prelude::*;

/// The text without spaces and tabs at the ends of its lines.
#[wasm_bindgen]
pub fn tidy(text: &str) -> String {
    __ident__::tidy(text)
}
