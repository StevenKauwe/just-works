//! Pronunciations people write, in IPA or in misaki's own symbols, to the phonemes Kokoro reads.
//!
//! misaki writes the English diphthongs and affricates as one symbol each (`eɪ` is `A`, `dʒ` is
//! `ʤ`) and uses `ɹ` and `ɡ`; IPA from a dictionary uses the two-letter forms, `r` and `g`. Both
//! are accepted, so `/kəˈkɔroʊ/` and `/kəkˈɔɹO/` say the same thing.

use crate::kokoro::phoneme_id;

/// Longest first: `oʊ` must win over `o`.
const REPLACE: &[(&str, &str)] = &[
    ("t͡ʃ", "ʧ"),
    ("d͡ʒ", "ʤ"),
    ("tʃ", "ʧ"),
    ("dʒ", "ʤ"),
    ("eɪ", "A"),
    ("aɪ", "I"),
    ("aʊ", "W"),
    ("ɔɪ", "Y"),
    ("oʊ", "O"),
    ("əʊ", "O"),
    ("ɚ", "əɹ"),
    ("ɝ", "ɜɹ"),
    ("ɜː", "ɜ"),
    ("ɑː", "ɑ"),
    ("iː", "i"),
    ("uː", "u"),
    ("ɔː", "ɔ"),
    ("ɐ", "ə"),
    ("ɫ", "l"),
    ("ɾ", "T"),
    ("ʔ", "t"),
    ("r", "ɹ"),
    ("g", "ɡ"),
    ("e", "A"),
    ("o", "O"),
    ("a", "ɑ"),
    ("x", "k"),
    ("ç", "h"),
    ("'", "ˈ"),
    ("ː", ""),
    ("\u{361}", ""),
    ("\u{35c}", ""),
    (".", ""),
    ("‿", ""),
];

/// Kokoro phonemes for a written pronunciation. Characters Kokoro has no id for are reported, not
/// silently dropped: `Err` lists them.
pub fn to_phonemes(written: &str) -> Result<String, String> {
    let mut s = written.trim().to_string();
    for (from, to) in REPLACE {
        s = s.replace(from, to);
    }
    let unknown: String = s.chars().filter(|&c| phoneme_id(c).is_none()).collect();
    if unknown.is_empty() {
        Ok(s)
    } else {
        Err(unknown)
    }
}

#[cfg(test)]
mod tests {
    use super::to_phonemes;

    #[test]
    fn ipa_and_misaki_agree() {
        assert_eq!(to_phonemes("kəˈkɔroʊ").unwrap(), "kəˈkɔɹO");
        assert_eq!(to_phonemes("kəkˈɔɹO").unwrap(), "kəkˈɔɹO");
        assert_eq!(to_phonemes("ˈdʒʌdʒ").unwrap(), "ˈʤʌʤ");
        assert_eq!(to_phonemes("ˈbʌtɚ").unwrap(), "ˈbʌtəɹ");
        assert_eq!(to_phonemes("haɪ").unwrap(), "hI");
        assert_eq!(to_phonemes("ⓧ").unwrap_err(), "ⓧ");
    }
}
