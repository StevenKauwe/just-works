//! Text into words, and words into the terms they are found by.
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// A word where it stands in a text.
pub struct Word {
    /// Its bytes in the text.
    pub start: usize,
    pub end: usize,
    /// What it is indexed and looked up as (see [`fold`]).
    pub term: String,
}

/// The words of `text`, by Unicode's word boundaries (UAX #29). Chinese and Japanese kanji come out one character
/// each, as the standard has it.
pub fn words(text: &str) -> impl Iterator<Item = Word> {
    text.unicode_word_indices().filter_map(|(start, word)| {
        let term = fold(word);
        (!term.is_empty()).then(|| Word {
            start,
            end: start + word.len(),
            term,
        })
    })
}

/// A word without what readers leave out or type differently: case, compatibility forms (ﬁ, ²), the accents of Latin,
/// Greek and Cyrillic (U+0300 to U+036F; other scripts' marks tell words apart and stay), and apostrophes.
fn fold(word: &str) -> String {
    word.nfkd()
        .flat_map(char::to_lowercase)
        .filter(|c| !matches!(c, '\u{300}'..='\u{36f}' | '\'' | '\u{2019}'))
        .collect()
}

/// Whether `a` and `b` are the same but for one letter missing, extra or wrong, or two neighbours swapped.
pub fn one_slip(a: &[char], b: &str) -> bool {
    // A character is 1 to 4 bytes: skip most words without looking inside them.
    if b.len() + 1 < a.len() || b.len() > 4 * (a.len() + 1) {
        return false;
    }
    let b: Vec<char> = b.chars().collect();
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[start..], &b[start..]);
    let end = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    match (&a[..a.len() - end], &b[..b.len() - end]) {
        ([] | [_], [] | [_]) => true,
        ([a, b], [c, d]) => a == d && b == c,
        _ => false,
    }
}
