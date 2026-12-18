//! English text to Kokoro phonemes: a port of misaki's `en.G2P` (Apache-2.0), the G2P Kokoro was
//! trained with. Words come from misaki's gold and silver dictionaries (plus your own lexicon),
//! with its rules for suffixes, capitals, numbers, currency and the weak forms of small words.
//! A light part-of-speech guess from the neighbouring words stands in for spaCy and picks
//! between heteronyms (*to record* / *a record*). Words in no dictionary go to misaki's small
//! BART model, or are spelled out if it is not loaded.
//!
//! Inline control, as misaki has it:
//! - `[Kokoro](/kˈOkəɹO/)` says the bracketed text with exactly those phonemes (IPA works too).
//! - `[word](+2)` / `[word](-1)` raises or lowers its stress (`-2` removes it, `0.5`/`-0.5` too).

mod bart;
pub mod ipa;
pub mod numbers;

use std::collections::HashMap;

pub use bart::Bart;

use crate::{Error, Result};

/// One spoken word (or punctuation mark) and how it will be said.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub phonemes: String,
    /// Whitespace followed it in the text.
    pub whitespace: bool,
    pub source: Source,
}

/// Where a word's phonemes came from: anything but `Given`, `Lexicon` or `Punctuation` is worth
/// listening to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Written inline as `[word](/phonemes/)`.
    Given,
    /// Your lexicon.
    User,
    /// misaki's dictionaries, directly or through its suffix, number and case rules.
    Lexicon,
    /// Guessed by the fallback model.
    Guessed,
    /// Spelled letter by letter: no dictionary has it and no fallback model is loaded.
    Spelled,
    Punctuation,
}

impl Word {
    /// Punctuation Kokoro hears (`.,!?;:—…` and quotes) has itself as phonemes.
    pub fn is_punctuation(&self) -> bool {
        self.source == Source::Punctuation
    }
}

/// The phoneme string Kokoro reads for `words`: words with their spacing.
pub fn phoneme_string(words: &[Word]) -> String {
    let mut out = String::new();
    for w in words {
        out.push_str(&w.phonemes);
        if w.whitespace && !w.phonemes.is_empty() {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

#[derive(Clone, Debug)]
enum Entry {
    One(String),
    /// By part-of-speech tag; `DEFAULT` is always there. `None` values mean "use DEFAULT".
    Tagged(Vec<(String, Option<String>)>),
}

pub struct G2p {
    gold: HashMap<String, Entry>,
    silver: HashMap<String, Entry>,
    user: HashMap<String, String>,
    fallback: Option<Bart>,
}

const PUNCTS: &str = ";:,.!?—…\"“”";
const NON_QUOTE_PUNCTS: &str = ";:,.!?—…";
const VOWELS: &str = "AIOQWYaiuæɑɒɔəɛɜɪʊʌᵻ";
const CONSONANTS: &str = "bdfhjklmnpstvwzðŋɡɹɾʃʒʤʧθ";
const US_TAUS: &str = "AIOWYiuæɑəɛɪɹʊʌ";
const DIPHTHONGS: &str = "AIOQWYʤʧ";
const PRIMARY: char = 'ˈ';
const SECONDARY: char = 'ˌ';
const CAP_STRESSES: (f32, f32) = (0.5, 2.0);

fn parse_entries(json: &[u8]) -> Result<HashMap<String, Entry>> {
    let raw: HashMap<String, serde_json::Value> =
        serde_json::from_slice(json).map_err(|e| Error::Weights(format!("lexicon: {e}")))?;
    let mut map = HashMap::with_capacity(raw.len() * 2);
    for (k, v) in raw {
        let entry = match v {
            serde_json::Value::String(s) => Entry::One(s),
            serde_json::Value::Object(o) => Entry::Tagged(
                o.into_iter()
                    .map(|(tag, v)| (tag, v.as_str().map(str::to_string)))
                    .collect(),
            ),
            _ => return Err(Error::Weights(format!("lexicon entry {k} is not a string"))),
        };
        map.insert(k, entry);
    }
    // misaki's grow_dictionary: `word` also answers `Word`, and `Word` also answers `word`.
    let mut grown = HashMap::new();
    for (k, v) in &map {
        if k.chars().count() < 2 {
            continue;
        }
        let lower = k.to_lowercase();
        let cap = capitalize(&lower);
        if *k == lower {
            if *k != cap {
                grown.insert(cap, v.clone());
            }
        } else if *k == cap {
            grown.insert(lower, v.clone());
        }
    }
    for (k, v) in grown {
        map.entry(k).or_insert(v);
    }
    Ok(map)
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
        None => String::new(),
    }
}

fn is_lower(s: &str) -> bool {
    s.to_lowercase() == s
}

fn is_upper(s: &str) -> bool {
    s.to_uppercase() == s
}

fn is_alpha(s: &str) -> bool {
    !s.is_empty() && s.chars().all(char::is_alphabetic)
}

fn lexicon_char(c: char) -> bool {
    c == '\'' || c == '-' || c.is_ascii_alphabetic()
}

/// misaki's `apply_stress`.
fn apply_stress(ps: &str, stress: Option<f32>) -> String {
    let Some(stress) = stress else {
        return ps.to_string();
    };
    let has = |c: char| ps.contains(c);
    let has_vowel = ps.chars().any(|c| VOWELS.contains(c));
    if stress < -1.0 {
        ps.replace([PRIMARY, SECONDARY], "")
    } else if stress == -1.0 || ((stress == 0.0 || stress == -0.5) && has(PRIMARY)) {
        ps.replace(SECONDARY, "")
            .replace(PRIMARY, &SECONDARY.to_string())
    } else if [0.0, 0.5, 1.0].contains(&stress) && !has(PRIMARY) && !has(SECONDARY) {
        if !has_vowel {
            return ps.to_string();
        }
        restress(&format!("{SECONDARY}{ps}"))
    } else if stress >= 1.0 && !has(PRIMARY) && has(SECONDARY) {
        ps.replace(SECONDARY, &PRIMARY.to_string())
    } else if stress > 1.0 && !has(PRIMARY) && !has(SECONDARY) {
        if !has_vowel {
            return ps.to_string();
        }
        restress(&format!("{PRIMARY}{ps}"))
    } else {
        ps.to_string()
    }
}

/// Move each stress mark to just before the vowel it belongs to.
fn restress(ps: &str) -> String {
    let chars: Vec<char> = ps.chars().collect();
    let mut keyed: Vec<(f32, char)> = chars
        .iter()
        .enumerate()
        .map(|(i, &c)| (i as f32, c))
        .collect();
    for (i, &c) in chars.iter().enumerate() {
        if (c == PRIMARY || c == SECONDARY)
            && let Some(j) = (i..chars.len()).find(|&j| VOWELS.contains(chars[j]))
        {
            keyed[i].0 = j as f32 - 0.5;
        }
    }
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
    keyed.into_iter().map(|(_, c)| c).collect()
}

fn stress_weight(ps: &str) -> usize {
    ps.chars()
        .map(|c| if DIPHTHONGS.contains(c) { 2 } else { 1 })
        .sum()
}

#[derive(Clone, Copy, Default)]
struct Ctx {
    /// Whether the next word starts with a vowel sound; `None` before punctuation or the end.
    future_vowel: Option<bool>,
    future_to: bool,
}

/// misaki's `-s`, `-ed`, `-ing` endings.
fn suffix_s(stem: &str) -> Option<String> {
    let last = stem.chars().last()?;
    Some(if "ptkfθ".contains(last) {
        format!("{stem}s")
    } else if "szʃʒʧʤ".contains(last) {
        format!("{stem}ᵻz")
    } else {
        format!("{stem}z")
    })
}

fn suffix_ed(stem: &str) -> Option<String> {
    let chars: Vec<char> = stem.chars().collect();
    let last = *chars.last()?;
    Some(if "pkfθʃsʧ".contains(last) {
        format!("{stem}t")
    } else if last == 'd' {
        format!("{stem}ᵻd")
    } else if last != 't' {
        format!("{stem}d")
    } else if chars.len() < 2 {
        format!("{stem}ɪd")
    } else if US_TAUS.contains(chars[chars.len() - 2]) {
        format!("{}ɾᵻd", chars[..chars.len() - 1].iter().collect::<String>())
    } else {
        format!("{stem}ᵻd")
    })
}

fn suffix_ing(stem: &str) -> Option<String> {
    let chars: Vec<char> = stem.chars().collect();
    if chars.is_empty() {
        return None;
    }
    Some(
        if chars.len() > 1
            && chars[chars.len() - 1] == 't'
            && US_TAUS.contains(chars[chars.len() - 2])
        {
            format!("{}ɾɪŋ", chars[..chars.len() - 1].iter().collect::<String>())
        } else {
            format!("{stem}ɪŋ")
        },
    )
}

fn parent_tag(tag: &str) -> &str {
    if tag.starts_with("VB") {
        "VERB"
    } else if tag.starts_with("NN") {
        "NOUN"
    } else if tag.starts_with("RB") || tag.starts_with("ADV") {
        "ADV"
    } else if tag.starts_with("JJ") || tag.starts_with("ADJ") {
        "ADJ"
    } else {
        tag
    }
}

type Found = Option<(String, Source)>;

impl G2p {
    /// From misaki's `us_gold.json` and `us_silver.json`.
    pub fn new(gold: &[u8], silver: &[u8]) -> Result<Self> {
        Ok(Self {
            gold: parse_entries(gold)?,
            silver: parse_entries(silver)?,
            user: HashMap::new(),
            fallback: None,
        })
    }

    /// Guess unknown words with misaki's BART model instead of spelling them out.
    pub fn with_fallback(mut self, bart: Bart) -> Self {
        self.fallback = Some(bart);
        self
    }

    /// Your pronunciations, which win over the dictionaries. Keys match case-sensitively first,
    /// then lower-cased; values are IPA or misaki phonemes.
    pub fn add_word(&mut self, word: &str, pronunciation: &str) -> Result<()> {
        let ps = ipa::to_phonemes(pronunciation).map_err(|bad| {
            Error::Input(format!(
                "the pronunciation of {word:?} has symbols Kokoro cannot say: {bad:?}"
            ))
        })?;
        self.user.insert(word.to_string(), ps);
        Ok(())
    }

    /// A lexicon file: one `word pronunciation` per line, the pronunciation in IPA or misaki
    /// phonemes, optionally between slashes (`Kokoro /kəˈkɔɹoʊ/`). Blank lines and lines starting
    /// with `#` are skipped. Returns how many words it added.
    pub fn add_lexicon(&mut self, text: &str) -> Result<usize> {
        let mut added = 0;
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (word, said) = line.split_once(char::is_whitespace).ok_or_else(|| {
                Error::Input(format!(
                    "lexicon line {}: expected `word pronunciation`",
                    n + 1
                ))
            })?;
            let said = said.trim();
            let said = said
                .strip_prefix('/')
                .and_then(|s| s.strip_suffix('/'))
                .unwrap_or(said);
            self.add_word(word, said)
                .map_err(|e| Error::Input(format!("lexicon line {}: {e}", n + 1)))?;
            added += 1;
        }
        Ok(added)
    }

    /// Text to words with phonemes.
    pub fn phonemize(&self, text: &str) -> Vec<Word> {
        let mut toks = tokenize(text);
        tag(&mut toks);
        let groups = group(toks);
        let mut ctx = Ctx::default();
        let mut words: Vec<Word> = Vec::new();
        for g in groups.into_iter().rev() {
            let w = self.resolve_group(g, &mut ctx);
            words.push(w);
        }
        words.reverse();
        for w in &mut words {
            // Kokoro v1.0 was trained with misaki's flap as `T` and glottal stop as `t`.
            w.phonemes = w.phonemes.replace('ɾ', "T").replace('ʔ', "t");
        }
        words
    }

    fn resolve_group(&self, mut g: Vec<Tok>, ctx: &mut Ctx) -> Word {
        let whitespace = g.last().is_some_and(|t| t.ws);
        let text: String = g
            .iter()
            .enumerate()
            .map(|(i, t)| {
                if t.ws && i + 1 < g.len() {
                    format!("{} ", t.text)
                } else {
                    t.text.clone()
                }
            })
            .collect();
        if g.len() == 1 {
            let t = &mut g[0];
            if t.phonemes.is_none() {
                if let Some((ps, src)) = self.word(t, ctx) {
                    t.phonemes = Some(ps);
                    t.source = src;
                } else {
                    let (ps, src) = self.guess(&t.text);
                    t.phonemes = Some(ps);
                    t.source = src;
                }
            }
            let ps = t.phonemes.clone().unwrap_or_default();
            *ctx = next_ctx(*ctx, &ps, &t.text, t.tag);
            return Word {
                text,
                phonemes: ps,
                whitespace,
                source: t.source,
            };
        }
        // Several pieces with no space between them ("well-known", "iPhone15"): the longest
        // known run from the left, then the rest, as misaki does.
        let (mut left, mut right) = (0, g.len());
        let mut fallback = false;
        while left < right {
            let merged = merge(&g[left..right]);
            let found = if g[left..right].iter().any(|t| t.phonemes.is_some()) {
                None
            } else {
                self.word(&merged, ctx)
            };
            if let Some((ps, src)) = found {
                g[left].phonemes = Some(ps.clone());
                g[left].source = src;
                for t in &mut g[left + 1..right] {
                    t.phonemes = Some(String::new());
                }
                *ctx = next_ctx(*ctx, &ps, &merged.text, merged.tag);
                right = left;
                left = 0;
            } else if left + 1 < right {
                left += 1;
            } else {
                right -= 1;
                let t = &mut g[right];
                if t.phonemes.is_none() {
                    if t.text.chars().all(|c| "',-._‘’/".contains(c)) {
                        t.phonemes = Some(String::new());
                    } else {
                        fallback = true;
                        break;
                    }
                }
                left = 0;
            }
        }
        if fallback {
            let merged = merge(&g);
            let (ps, src) = self.guess(&merged.text);
            *ctx = next_ctx(*ctx, &ps, &merged.text, merged.tag);
            return Word {
                text,
                phonemes: ps,
                whitespace,
                source: src,
            };
        }
        resolve_stress(&mut g);
        let mut ps = String::new();
        for t in &g {
            let p = t.phonemes.as_deref().unwrap_or("");
            if t.prespace && !ps.is_empty() && !ps.ends_with(' ') && !p.is_empty() {
                ps.push(' ');
            }
            ps.push_str(p);
        }
        let source = g
            .iter()
            .filter(|t| t.phonemes.as_deref().is_some_and(|p| !p.is_empty()))
            .map(|t| t.source)
            .max_by_key(|s| match s {
                Source::Spelled => 4,
                Source::Guessed => 3,
                Source::Lexicon => 2,
                Source::User => 1,
                _ => 0,
            })
            .unwrap_or(Source::Lexicon);
        Word {
            text,
            phonemes: ps,
            whitespace,
            source,
        }
    }

    /// An unknown word: the fallback model's guess, or its letters.
    fn guess(&self, text: &str) -> (String, Source) {
        let letters: String = text
            .chars()
            .filter(|c| c.is_alphabetic() || *c == '\'')
            .collect();
        if letters.is_empty() {
            return (String::new(), Source::Lexicon);
        }
        if let Some(bart) = &self.fallback {
            let ps = bart.phonemize(&letters);
            if !ps.is_empty() {
                return (ps, Source::Guessed);
            }
        }
        match self.spell(&letters) {
            Some(ps) => (ps, Source::Spelled),
            None => (String::new(), Source::Spelled),
        }
    }

    fn gold_str(&self, key: &str) -> Option<String> {
        match self.gold.get(key)? {
            Entry::One(s) => Some(s.clone()),
            Entry::Tagged(v) => v
                .iter()
                .find(|(t, _)| t == "DEFAULT")
                .and_then(|(_, p)| p.clone()),
        }
    }

    fn gold_tag(&self, key: &str, tag: &str) -> Option<String> {
        match self.gold.get(key)? {
            Entry::Tagged(v) => v
                .iter()
                .find(|(t, _)| t == tag)
                .and_then(|(_, p)| p.clone()),
            Entry::One(s) => Some(s.clone()),
        }
    }

    /// Letter names: `FBI` → `ˌɛfbˌiˈI`.
    fn spell(&self, word: &str) -> Option<String> {
        let mut ps = String::new();
        for c in word.chars().filter(|c| c.is_alphabetic()) {
            ps.push_str(&self.gold_str(&c.to_uppercase().to_string())?);
        }
        let ps = apply_stress(&ps, Some(0.0));
        Some(match ps.rfind(SECONDARY) {
            Some(i) => format!("{}{PRIMARY}{}", &ps[..i], &ps[i + SECONDARY.len_utf8()..]),
            None => ps,
        })
    }

    fn special(&self, word: &str, tag: &str, stress: Option<f32>, ctx: &Ctx) -> Found {
        let lex = |ps: String| Some((ps, Source::Lexicon));
        match word {
            "a" | "A" => {
                return lex(if tag == "DT" {
                    "ɐ".into()
                } else {
                    "ˈA".into()
                });
            }
            "am" | "Am" | "AM" => {
                if tag.starts_with("NN") {
                    return self.spell(word).map(|p| (p, Source::Lexicon));
                }
                if ctx.future_vowel.is_none() || word != "am" || stress.is_some_and(|s| s > 0.0) {
                    return lex(self.gold_str("am")?);
                }
                return lex("ɐm".into());
            }
            "an" | "An" => return lex("ɐn".into()),
            "AN" if !tag.starts_with("NN") => return lex("ɐn".into()),
            "I" if tag == "PRP" => return lex(format!("{SECONDARY}I")),
            "by" | "By" | "BY" if parent_tag(tag) == "ADV" => return lex("bˈI".into()),
            "to" | "To" => {
                return lex(match ctx.future_vowel {
                    None => self.gold_str("to")?,
                    Some(false) => "tə".into(),
                    Some(true) => "tʊ".into(),
                });
            }
            "in" | "In" => {
                let s = if ctx.future_vowel.is_none() || tag != "IN" {
                    PRIMARY.to_string()
                } else {
                    String::new()
                };
                return lex(format!("{s}ɪn"));
            }
            "the" | "The" => {
                return lex(if ctx.future_vowel == Some(true) {
                    "ði".into()
                } else {
                    "ðə".into()
                });
            }
            "used" | "Used" | "USED" => {
                let tagged = if (tag == "VBD" || tag == "JJ") && ctx.future_to {
                    "VBD"
                } else {
                    "DEFAULT"
                };
                return lex(self.gold_tag("used", tagged)?);
            }
            _ => {}
        }
        if let Some(name) = match word {
            "%" => Some("percent"),
            "&" => Some("and"),
            "+" => Some("plus"),
            "@" => Some("at"),
            _ => None,
        } {
            return self.lookup(name, "", None, Some(ctx));
        }
        if tag == "IN" && matches!(word.to_lowercase().as_str(), "vs" | "vs.") {
            return self.lookup("versus", "", None, Some(ctx));
        }
        let parts: Vec<&str> = word.trim_matches('.').split('.').collect();
        if parts.len() > 1
            && parts.iter().all(|p| is_alpha(p))
            && parts.iter().map(|p| p.chars().count()).max().unwrap_or(0) < 3
        {
            return self.spell(word).map(|p| (p, Source::Lexicon));
        }
        None
    }

    fn is_known(&self, word: &str) -> bool {
        if self.gold.contains_key(word) || self.silver.contains_key(word) {
            return true;
        }
        if !is_alpha(word) || !word.chars().all(lexicon_char) {
            return false;
        }
        if word.chars().count() == 1 {
            return true;
        }
        if is_upper(word) && self.gold.contains_key(&word.to_lowercase()) {
            return true;
        }
        let rest: String = word.chars().skip(1).collect();
        is_upper(&rest)
    }

    fn lookup(&self, word: &str, tag: &str, stress: Option<f32>, ctx: Option<&Ctx>) -> Found {
        let mut word = word.to_string();
        let mut nnp = false;
        if is_upper(&word) && !self.gold.contains_key(&word) {
            word = word.to_lowercase();
            nnp = tag == "NNP";
        }
        let mut entry = self.gold.get(&word);
        if entry.is_none() && !nnp {
            entry = self.silver.get(&word);
        }
        let ps = match entry {
            Some(Entry::One(s)) => Some(s.clone()),
            Some(Entry::Tagged(v)) => {
                let get = |t: &str| v.iter().find(|(k, _)| k == t).map(|(_, p)| p.clone());
                let chosen =
                    if ctx.is_some_and(|c| c.future_vowel.is_none()) && get("None").is_some() {
                        get("None")
                    } else if get(tag).is_some() {
                        get(tag)
                    } else {
                        get(parent_tag(tag))
                    };
                chosen.flatten().or_else(|| get("DEFAULT").flatten())
            }
            None => None,
        };
        match ps {
            Some(ps) if !(nnp && !ps.contains(PRIMARY)) => {
                Some((apply_stress(&ps, stress), Source::Lexicon))
            }
            _ => self.spell(&word).map(|p| (p, Source::Lexicon)),
        }
    }

    fn stem_s(&self, word: &str, tag: &str, stress: Option<f32>, ctx: &Ctx) -> Found {
        let n = word.chars().count();
        if n < 3 || !word.ends_with('s') {
            return None;
        }
        let stem = if !word.ends_with("ss") && self.is_known(&word[..word.len() - 1]) {
            word[..word.len() - 1].to_string()
        } else if (word.ends_with("'s")
            || (n > 4 && word.ends_with("es") && !word.ends_with("ies")))
            && self.is_known(&word[..word.len() - 2])
        {
            word[..word.len() - 2].to_string()
        } else if n > 4
            && word.ends_with("ies")
            && self.is_known(&format!("{}y", &word[..word.len() - 3]))
        {
            format!("{}y", &word[..word.len() - 3])
        } else {
            return None;
        };
        let (ps, src) = self.lookup(&stem, tag, stress, Some(ctx))?;
        Some((suffix_s(&ps)?, src))
    }

    fn stem_ed(&self, word: &str, tag: &str, stress: Option<f32>, ctx: &Ctx) -> Found {
        let n = word.chars().count();
        if n < 4 || !word.ends_with('d') {
            return None;
        }
        let stem = if !word.ends_with("dd") && self.is_known(&word[..word.len() - 1]) {
            &word[..word.len() - 1]
        } else if n > 4
            && word.ends_with("ed")
            && !word.ends_with("eed")
            && self.is_known(&word[..word.len() - 2])
        {
            &word[..word.len() - 2]
        } else {
            return None;
        };
        let (ps, src) = self.lookup(stem, tag, stress, Some(ctx))?;
        Some((suffix_ed(&ps)?, src))
    }

    fn stem_ing(&self, word: &str, tag: &str, stress: Option<f32>, ctx: &Ctx) -> Found {
        let n = word.chars().count();
        if n < 5 || !word.ends_with("ing") {
            return None;
        }
        let base = &word[..word.len() - 3];
        let doubled = {
            let b: Vec<char> = base.chars().collect();
            b.len() >= 2
                && ((b[b.len() - 1] == b[b.len() - 2]
                    && "bcdgklmnprstvxz".contains(b[b.len() - 1]))
                    || base.ends_with("ck"))
        };
        let stem = if n > 5 && self.is_known(base) {
            base.to_string()
        } else if self.is_known(&format!("{base}e")) {
            format!("{base}e")
        } else if n > 5 && doubled && self.is_known(&base[..base.len() - 1]) {
            base[..base.len() - 1].to_string()
        } else {
            return None;
        };
        let (ps, src) = self.lookup(&stem, tag, stress, Some(ctx))?;
        Some((suffix_ing(&ps)?, src))
    }

    fn get_word(&self, word: &str, tag: &str, stress: Option<f32>, ctx: &Ctx) -> Found {
        if let Some(found) = self.special(word, tag, stress, ctx) {
            return Some(found);
        }
        let mut word = word.to_string();
        let wl = word.to_lowercase();
        let rest: String = word.chars().skip(1).collect();
        if word.chars().count() > 1
            && is_alpha(&word.replace('\'', ""))
            && word != wl
            && (tag != "NNP" || word.chars().count() > 7)
            && !self.gold.contains_key(&word)
            && !self.silver.contains_key(&word)
            && (is_upper(&word) || is_lower(&rest))
            && (self.gold.contains_key(&wl)
                || self.silver.contains_key(&wl)
                || self.stem_s(&wl, tag, stress, ctx).is_some()
                || self.stem_ed(&wl, tag, stress, ctx).is_some()
                || self.stem_ing(&wl, tag, stress, ctx).is_some())
        {
            word = wl;
        }
        if self.is_known(&word) {
            return self.lookup(&word, tag, stress, Some(ctx));
        }
        if let Some(stem) = word.strip_suffix("s'")
            && self.is_known(&format!("{stem}'s"))
        {
            return self.lookup(&format!("{stem}'s"), tag, stress, Some(ctx));
        }
        if let Some(stem) = word.strip_suffix('\'')
            && self.is_known(stem)
        {
            return self.lookup(stem, tag, stress, Some(ctx));
        }
        self.stem_s(&word, tag, stress, ctx)
            .or_else(|| self.stem_ed(&word, tag, stress, ctx))
            .or_else(|| self.stem_ing(&word, tag, Some(stress.unwrap_or(0.5)), ctx))
    }

    /// misaki's `Lexicon.__call__` for one token, plus your lexicon first.
    fn word(&self, t: &Tok, ctx: &Ctx) -> Found {
        let word = t
            .alias
            .clone()
            .unwrap_or_else(|| t.text.replace(['‘', '’'], "'"));
        if let Some(ps) = self
            .user
            .get(&word)
            .or_else(|| self.user.get(&word.to_lowercase()))
        {
            return Some((ps.clone(), Source::User));
        }
        if t.tag == "CD" {
            return self
                .number(&word, t.currency)
                .map(|(ps, src)| (apply_stress(&ps, t.stress), src));
        }
        let stress = if is_lower(&word) {
            None
        } else if is_upper(&word) {
            Some(CAP_STRESSES.1)
        } else {
            Some(CAP_STRESSES.0)
        };
        if let Some((ps, src)) = self.get_word(&word, t.tag, stress, ctx) {
            return Some((
                apply_stress(&self.append_currency(&ps, t.currency), t.stress),
                src,
            ));
        }
        None
    }

    fn append_currency(&self, ps: &str, currency: Option<char>) -> String {
        match currency.and_then(currency_words) {
            Some((unit, _)) => match self.stem_s(&format!("{unit}s"), "", None, &Ctx::default()) {
                Some((u, _)) => format!("{ps} {u}"),
                None => ps.to_string(),
            },
            None => ps.to_string(),
        }
    }

    fn say(&self, words: &[String]) -> Option<String> {
        let mut out = Vec::new();
        for w in words {
            let stress = if w == "point" { Some(-2.0) } else { None };
            out.push(self.lookup(w, "", stress, None)?.0);
        }
        Some(out.join(" "))
    }

    /// Numbers: `1,234`, `3.14`, `1990s`, `21st`, `$5.50`, `-4`.
    fn number(&self, word: &str, currency: Option<char>) -> Found {
        let lexicon = |ps: String| Some((ps, Source::Lexicon));
        let body_end = word
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_ascii_digit())
            .map(|(i, _)| i + 1)?;
        let (body, suffix) = word.split_at(body_end);
        let suffix = suffix.to_lowercase();
        let (negative, body) = match body.strip_prefix('-') {
            Some(b) => (true, b),
            None => (false, body),
        };
        let mut words: Vec<String> = Vec::new();
        if negative {
            words.push("minus".into());
        }
        let plain = body.replace(',', "");
        let ordinal = ["st", "nd", "rd", "th"].contains(&suffix.as_str());
        if let Some((unit, sub)) = currency.and_then(currency_words) {
            let mut parts = plain.splitn(2, '.');
            let whole: u64 = parts.next().unwrap_or("").parse().unwrap_or(0);
            let cents: u64 = parts
                .next()
                .map(|c| format!("{c:0<2}")[..2].parse().unwrap_or(0))
                .unwrap_or(0);
            let mut said = Vec::new();
            if whole > 0 || cents == 0 {
                said.push(self.say(&numbers::cardinal(whole))?);
                said.push(self.unit(unit, whole)?);
            }
            if cents > 0 {
                if !said.is_empty() {
                    said.push(self.lookup("and", "", None, None)?.0);
                }
                said.push(self.say(&numbers::cardinal(cents))?);
                said.push(self.unit(sub, cents)?);
            }
            return lexicon(said.join(" "));
        }
        if ordinal && plain.chars().all(|c| c.is_ascii_digit()) {
            words.extend(numbers::ordinal(plain.parse().ok()?));
        } else if plain.chars().all(|c| c.is_ascii_digit())
            && body.len() == 4
            && (1100..2100).contains(&plain.parse::<u64>().ok()?)
        {
            words.extend(numbers::year(plain.parse().ok()?));
        } else if plain.chars().all(|c| c.is_ascii_digit()) {
            if plain.len() > 1 && plain.starts_with('0') {
                words.extend(numbers::digits(&plain));
            } else {
                words.extend(numbers::cardinal(plain.parse().ok()?));
            }
        } else if let Some((whole, frac)) = plain.split_once('.') {
            if !whole.is_empty() {
                words.extend(numbers::cardinal(whole.parse().ok()?));
            }
            words.push("point".into());
            words.extend(numbers::digits(frac));
        } else {
            return None;
        }
        let ps = self.say(&words)?;
        lexicon(match suffix.as_str() {
            "s" | "'s" => {
                // "1990s": the last word in its plural, "nineteen nineties".
                let (head, last) = ps.rsplit_once(' ').unwrap_or(("", &ps));
                let last = if let Some(stem) = last.strip_suffix('i') {
                    format!("{stem}iz")
                } else {
                    suffix_s(last)?
                };
                if head.is_empty() {
                    last
                } else {
                    format!("{head} {last}")
                }
            }
            _ => ps,
        })
    }

    fn unit(&self, unit: &str, n: u64) -> Option<String> {
        if n == 1 || unit == "pence" {
            Some(self.lookup(unit, "", None, None)?.0)
        } else {
            Some(
                self.stem_s(&format!("{unit}s"), "", None, &Ctx::default())?
                    .0,
            )
        }
    }
}

fn currency_words(c: char) -> Option<(&'static str, &'static str)> {
    match c {
        '$' => Some(("dollar", "cent")),
        '£' => Some(("pound", "pence")),
        '€' => Some(("euro", "cent")),
        _ => None,
    }
}

fn next_ctx(ctx: Ctx, ps: &str, text: &str, tag: &str) -> Ctx {
    let mut vowel = ctx.future_vowel;
    if let Some(c) = ps
        .chars()
        .find(|&c| VOWELS.contains(c) || CONSONANTS.contains(c) || NON_QUOTE_PUNCTS.contains(c))
    {
        vowel = if NON_QUOTE_PUNCTS.contains(c) {
            None
        } else {
            Some(VOWELS.contains(c))
        };
    }
    Ctx {
        future_vowel: vowel,
        future_to: matches!(text, "to" | "To") || (text == "TO" && (tag == "TO" || tag == "IN")),
    }
}

/// misaki's `resolve_tokens`: in a word made of pieces, keep the stronger stresses only.
fn resolve_stress(g: &mut [Tok]) {
    let text: String = g.iter().map(|t| t.text.as_str()).collect();
    let kinds: std::collections::HashSet<u8> = text
        .chars()
        .filter(|c| !"',-._‘’/".contains(*c))
        .map(|c| {
            if c.is_alphabetic() {
                0
            } else if c.is_ascii_digit() {
                1
            } else {
                2
            }
        })
        .collect();
    let prespace = text.contains('/') || kinds.len() > 1;
    for (i, t) in g.iter_mut().enumerate() {
        if t.phonemes.is_none() {
            t.phonemes = Some(String::new());
        } else if i > 0 {
            t.prespace = prespace;
        }
    }
    if prespace {
        return;
    }
    let mut idx: Vec<(bool, usize, usize)> = g
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let p = t.phonemes.as_deref()?;
            (!p.is_empty()).then(|| (p.contains(PRIMARY), stress_weight(p), i))
        })
        .collect();
    if idx.len() == 2 && g[idx[0].2].text.chars().count() == 1 {
        let i = idx[1].2;
        let p = g[i].phonemes.clone().unwrap_or_default();
        g[i].phonemes = Some(apply_stress(&p, Some(-0.5)));
        return;
    }
    if idx.len() < 2 || idx.iter().filter(|x| x.0).count() <= idx.len().div_ceil(2) {
        return;
    }
    idx.sort();
    for &(_, _, i) in idx.iter().take(idx.len() / 2) {
        let p = g[i].phonemes.clone().unwrap_or_default();
        g[i].phonemes = Some(apply_stress(&p, Some(-0.5)));
    }
}

// ---------------------------------------------------------------- tokens

#[derive(Clone, Debug)]
struct Tok {
    text: String,
    tag: &'static str,
    ws: bool,
    phonemes: Option<String>,
    source: Source,
    stress: Option<f32>,
    currency: Option<char>,
    alias: Option<String>,
    prespace: bool,
    punct: bool,
}

impl Tok {
    fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tag: "",
            ws: false,
            phonemes: None,
            source: Source::Lexicon,
            stress: None,
            currency: None,
            alias: None,
            prespace: false,
            punct: false,
        }
    }

    fn punct(text: impl Into<String>, ps: impl Into<String>) -> Self {
        let mut t = Self::new(text);
        t.phonemes = Some(ps.into());
        t.source = Source::Punctuation;
        t.punct = true;
        t
    }
}

fn merge(toks: &[Tok]) -> Tok {
    let mut t = Tok::new(toks.iter().map(|t| t.text.as_str()).collect::<String>());
    t.tag = toks
        .iter()
        .max_by_key(|t| {
            t.text
                .chars()
                .map(|c| if c.is_lowercase() { 1 } else { 2 })
                .sum::<usize>()
        })
        .map_or("", |t| t.tag);
    t.ws = toks.last().is_some_and(|t| t.ws);
    t.currency = toks.iter().find_map(|t| t.currency);
    let stresses: Vec<f32> = toks.iter().filter_map(|t| t.stress).collect();
    if stresses.len() == 1 {
        t.stress = Some(stresses[0]);
    }
    t
}

/// Abbreviations read out as words, with their dots.
const ALIASES: &[(&str, &str)] = &[
    ("e.g.", "for example"),
    ("i.e.", "that is"),
    ("vs.", "versus"),
    ("approx.", "approximately"),
    ("Ave.", "Avenue"),
    ("Blvd.", "Boulevard"),
    ("Prof.", "Professor"),
    ("Sr.", "Senior"),
    ("Jr.", "Junior"),
    ("Mt.", "Mount"),
    ("Dept.", "Department"),
    ("Inc.", "Incorporated"),
    ("Ltd.", "Limited"),
    ("Co.", "Company"),
    ("Corp.", "Corporation"),
];

/// Abbreviations whose dot does not end a sentence: misaki's dictionary ones and the aliases.
pub fn is_abbreviation(word_with_dot: &str) -> bool {
    matches!(
        word_with_dot,
        "Dr." | "Esq." | "Etc." | "Mr." | "Mrs." | "Ms." | "No." | "etc." | "St."
    ) || ALIASES.iter().any(|(a, _)| *a == word_with_dot)
}

/// Split text into tokens, reading `[text](/phonemes/)` and `[text](stress)` markup.
fn tokenize(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|i| open + i) else {
            break;
        };
        let Some(end) = rest[close + 2..].find(')').map(|i| close + 2 + i) else {
            break;
        };
        plain(&rest[..open], &mut out);
        let inner = &rest[open + 1..close];
        let feature = rest[close + 2..end].trim();
        let ws_after = rest[end + 1..].starts_with(char::is_whitespace);
        if let Some(ps) = feature.strip_prefix('/').map(|f| f.trim_end_matches('/')) {
            let mut t = Tok::new(inner);
            match ipa::to_phonemes(ps) {
                Ok(p) => t.phonemes = Some(p),
                Err(_) => t.phonemes = Some(ps.to_string()),
            }
            t.source = Source::Given;
            t.ws = ws_after;
            if let Some(prev) = out.last_mut() {
                prev.ws = prev.ws || rest[..open].ends_with(char::is_whitespace);
            }
            out.push(t);
        } else if let Ok(stress) = feature.parse::<f32>() {
            let start = out.len();
            plain(inner, &mut out);
            for t in &mut out[start..] {
                t.stress = Some(stress);
            }
            if let Some(t) = out.last_mut() {
                t.ws = ws_after;
            }
        } else {
            plain(&rest[open..=end], &mut out);
        }
        rest = &rest[end + 1..];
    }
    plain(rest, &mut out);
    out
}

fn plain(text: &str, out: &mut Vec<Tok>) {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let mut quote_open = true;
    let push = |out: &mut Vec<Tok>, t: Tok| out.push(t);
    while i < n {
        let c = chars[i];
        if c.is_whitespace() {
            if let Some(t) = out.last_mut() {
                t.ws = true;
            }
            i += 1;
            continue;
        }
        let prev_space = i == 0 || chars[i - 1].is_whitespace();
        let digit_at = |j: usize| j < n && chars[j].is_ascii_digit();
        if c.is_ascii_digit() || ((c == '-' || c == '.') && prev_space && digit_at(i + 1)) {
            let start = i;
            i += 1;
            while i < n
                && (chars[i].is_ascii_digit()
                    || ((chars[i] == ',' || chars[i] == '.') && digit_at(i + 1)))
            {
                i += 1;
            }
            // Clock times: 3:30 is "three thirty", 3:05 "three oh five".
            if i + 2 < n + 1
                && i < n
                && chars[i] == ':'
                && digit_at(i + 1)
                && digit_at(i + 2)
                && !digit_at(i + 3)
            {
                let hour: String = chars[start..i].iter().collect();
                let minutes: String = chars[i + 1..i + 3].iter().collect();
                i += 3;
                let mut h = Tok::new(hour);
                h.tag = "CD";
                h.ws = true;
                push(out, h);
                if minutes != "00" {
                    if minutes.starts_with('0') {
                        let mut oh = Tok::new("oh");
                        oh.ws = true;
                        push(out, oh);
                    }
                    let mut m = Tok::new(minutes.trim_start_matches('0').to_string());
                    m.tag = "CD";
                    push(out, m);
                }
                continue;
            }
            let mut end = i;
            for suffix in ["st", "nd", "rd", "th", "'s", "s"] {
                let s: Vec<char> = suffix.chars().collect();
                if chars[i..].starts_with(&s)
                    && !(i + s.len() < n && chars[i + s.len()].is_alphanumeric())
                {
                    end = i + s.len();
                    break;
                }
            }
            let mut t = Tok::new(chars[start..end].iter().collect::<String>());
            t.tag = "CD";
            if let Some(prev) = out.last_mut()
                && !prev.ws
                && currency_words(prev.text.chars().next().unwrap_or(' ')).is_some()
                && prev.text.chars().count() == 1
            {
                t.currency = prev.text.chars().next();
                out.pop();
            }
            i = end;
            push(out, t);
            if i < n && chars[i] == '%' {
                if let Some(t) = out.last_mut() {
                    t.ws = true;
                }
                push(out, Tok::new("%"));
                i += 1;
            }
            continue;
        }
        if c.is_alphabetic() {
            let start = i;
            while i < n
                && (chars[i].is_alphabetic()
                    || ((chars[i] == '\'' || chars[i] == '’')
                        && i + 1 < n
                        && chars[i + 1].is_alphabetic()))
            {
                i += 1;
            }
            // Dotted abbreviations: U.S., e.g., Mr.
            let mut end = i;
            let mut j = i;
            while j + 1 < n && chars[j] == '.' && chars[j + 1].is_alphabetic() {
                let mut k = j + 1;
                while k < n && chars[k].is_alphabetic() {
                    k += 1;
                }
                if k - (j + 1) > 2 {
                    break;
                }
                j = k;
                end = k;
            }
            let word: String = chars[start..end].iter().collect();
            let with_dot = format!("{word}.");
            if end < n
                && chars[end] == '.'
                && (end > i || is_abbreviation(&with_dot))
                && (end + 1 == n || !chars[end + 1].is_alphabetic())
            {
                end += 1;
            }
            i = end;
            let word: String = chars[start..end].iter().collect();
            if let Some((_, alias)) = ALIASES.iter().find(|(a, _)| *a == word) {
                let words: Vec<&str> = alias.split(' ').collect();
                for (k, w) in words.iter().enumerate() {
                    let mut t = Tok::new(*w);
                    t.ws = k + 1 < words.len();
                    push(out, t);
                }
                continue;
            }
            for (k, piece) in split_case(&word).into_iter().enumerate() {
                let mut t = Tok::new(piece);
                t.prespace = k > 0;
                push(out, t);
            }
            continue;
        }
        i += 1;
        match c {
            '"' => {
                let p = if quote_open { "“" } else { "”" };
                quote_open = !quote_open;
                push(out, Tok::punct(c.to_string(), p));
            }
            '“' | '”' => push(out, Tok::punct(c.to_string(), c.to_string())),
            '(' | '[' | '{' => push(out, Tok::punct(c.to_string(), "(")),
            ')' | ']' | '}' => push(out, Tok::punct(c.to_string(), ")")),
            '-' | '–' | '—' => {
                let spaced = prev_space || i >= n || chars[i].is_whitespace();
                if c == '—' || spaced || (i < n && chars[i] == '-') {
                    while i < n && chars[i] == '-' {
                        i += 1;
                    }
                    push(out, Tok::punct(c.to_string(), "—"));
                } else {
                    push(out, Tok::new(c.to_string()));
                }
            }
            '.' if i + 1 < n && chars[i] == '.' && chars[i + 1] == '.' => {
                i += 2;
                push(out, Tok::punct("...", "…"));
            }
            c if PUNCTS.contains(c) => push(out, Tok::punct(c.to_string(), c.to_string())),
            '$' | '£' | '€' | '%' | '&' | '+' | '@' | '\'' | '’' | '/' | '_' => {
                push(out, Tok::new(c.to_string()))
            }
            _ => {}
        }
    }
}

/// `iPhone` → `i`, `Phone`; `HTMLParser` → `HTML`, `Parser`.
fn split_case(word: &str) -> Vec<String> {
    let c: Vec<char> = word.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..c.len() {
        let lower_upper = c[i - 1].is_lowercase() && c[i].is_uppercase();
        let acronym_end = c[i - 1].is_uppercase()
            && c[i].is_uppercase()
            && i + 1 < c.len()
            && c[i + 1].is_lowercase();
        if lower_upper || acronym_end {
            out.push(c[start..i].iter().collect());
            start = i;
        }
    }
    out.push(c[start..].iter().collect());
    out
}

/// Pieces with nothing between them form one word; punctuation stands alone.
fn group(toks: Vec<Tok>) -> Vec<Vec<Tok>> {
    let mut groups: Vec<Vec<Tok>> = Vec::new();
    for t in toks {
        let join = !t.punct
            && t.source != Source::Given
            && groups.last().is_some_and(|g| {
                let last = g.last().expect("groups are never empty");
                !last.ws && !last.punct && last.source != Source::Given && last.tag != "CD"
                    || (!last.ws && last.tag == "CD" && t.tag != "CD" && t.text != "%")
            });
        if join {
            groups.last_mut().expect("checked").push(t);
        } else {
            groups.push(vec![t]);
        }
    }
    groups
}

// ---------------------------------------------------------------- part of speech

const DETERMINERS: &[&str] = &[
    "a", "an", "the", "this", "that", "these", "those", "my", "your", "his", "her", "its", "our",
    "their", "some", "any", "no", "every", "each", "many", "few", "several", "of", "for", "with",
    "from", "about", "into", "on", "in", "at", "own", "whose", "another", "such", "first", "last",
];
const VERB_CUES: &[&str] = &[
    "to",
    "will",
    "would",
    "shall",
    "should",
    "can",
    "could",
    "may",
    "might",
    "must",
    "do",
    "does",
    "did",
    "don't",
    "doesn't",
    "didn't",
    "won't",
    "wouldn't",
    "can't",
    "cannot",
    "couldn't",
    "shouldn't",
    "i",
    "you",
    "we",
    "they",
    "he",
    "she",
    "it",
    "who",
    "please",
    "let's",
    "not",
    "never",
    "always",
    "often",
    "usually",
    "sometimes",
    "also",
    "just",
    "and",
];
const PARTICIPLE_CUES: &[&str] = &[
    "have", "has", "had", "having", "was", "were", "been", "be", "being", "is", "are", "'ve",
    "get", "got", "gets",
];
const SUBJECTS: &[&str] = &["i", "you", "we", "they", "he", "she", "it", "who"];
const PAST_CUES: &[&str] = &[
    "yesterday",
    "ago",
    "last",
    "earlier",
    "already",
    "once",
    "before",
    "then",
];
const ADJ_CUES: &[&str] = &[
    "is", "are", "was", "were", "be", "very", "so", "too", "more", "most", "quite", "rather",
    "less", "least", "seem", "seems", "look", "looks", "become", "becomes",
];

/// A part-of-speech guess for each word from its neighbours: enough to choose between
/// heteronyms and misaki's weak and strong forms, standing in for spaCy's tagger.
fn tag(toks: &mut [Tok]) {
    let words: Vec<Option<String>> = toks
        .iter()
        .map(|t| (!t.punct).then(|| t.text.to_lowercase()))
        .collect();
    for i in 0..toks.len() {
        if toks[i].punct || !toks[i].tag.is_empty() {
            continue;
        }
        let w = words[i].clone().unwrap_or_default();
        let prev = i
            .checked_sub(1)
            .and_then(|j| words[j].as_deref())
            .unwrap_or("");
        let next = words.get(i + 1).and_then(|w| w.as_deref());
        let text = toks[i].text.as_str();
        toks[i].tag = match w.as_str() {
            "a" | "an" | "the" if next.is_some() => "DT",
            "to" => "TO",
            "i" if text == "I" => "PRP",
            "in" | "on" | "at" | "of" | "for" | "with" | "by" | "from" | "vs" | "vs." => {
                if next.is_none() { "RB" } else { "IN" }
            }
            "$" | "£" | "€" => "$",
            _ if text.chars().count() > 1 && is_upper(text) && is_alpha(text) => "NNP",
            "read" | "reread" | "wound" if PARTICIPLE_CUES.contains(&prev) => "VBN",
            "wound" if SUBJECTS.contains(&prev) => "VBD",
            "read" | "reread"
                if SUBJECTS.contains(&prev)
                    && words[i + 1..]
                        .iter()
                        .take_while(|w| w.is_some())
                        .take(8)
                        .flatten()
                        .any(|w| PAST_CUES.contains(&w.as_str())) =>
            {
                "VBD"
            }
            "used" if next == Some("to") => "VBD",
            _ if PARTICIPLE_CUES.contains(&prev) && ADJ_CUES.contains(&prev) && next.is_none() => {
                "JJ"
            }
            _ if VERB_CUES.contains(&prev) => "VB",
            _ if DETERMINERS.contains(&prev) => {
                if next.is_some_and(|n| !DETERMINERS.contains(&n) && !VERB_CUES.contains(&n)) {
                    "JJ"
                } else {
                    "NN"
                }
            }
            _ if ADJ_CUES.contains(&prev) => "JJ",
            _ => "",
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stress_rules() {
        assert_eq!(apply_stress("hˈɛlO", Some(-1.0)), "hˌɛlO");
        assert_eq!(apply_stress("kæt", Some(2.0)), "kˈæt");
        assert_eq!(apply_stress("kˈæt", Some(-2.0)), "kæt");
    }

    #[test]
    fn tokens() {
        let t =
            tokenize("Mr. Smith paid $5.50 at 3:05, e.g. iPhone [Kokoro](/kˈOkəɹO/) well-known.");
        let texts: Vec<&str> = t.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Mr.", "Smith", "paid", "5.50", "at", "3", "oh", "5", ",", "for", "example", "i",
                "Phone", "Kokoro", "well", "-", "known", "."
            ]
        );
        assert_eq!(t[3].currency, Some('$'));
        assert_eq!(t[13].phonemes.as_deref(), Some("kˈOkəɹO"));
    }

    #[test]
    fn lexicon_file() {
        let mut g = G2p::new(b"{}", b"{}").unwrap();
        let text = "# names\nKokoro /kəˈkɔɹoʊ/\n\nnginx  ˈɛnʤɪnˈɛks\n";
        assert_eq!(g.add_lexicon(text).unwrap(), 2);
        assert_eq!(g.phonemize("Kokoro")[0].phonemes, "kəˈkɔɹO");
        assert_eq!(g.phonemize("nginx")[0].source, Source::User);
        let bad = g.add_lexicon("ok ˈOkA\nlonely\n").unwrap_err().to_string();
        assert!(bad.contains("line 2"), "{bad}");
        assert!(g.add_lexicon("x ⓧ").is_err());
    }

    #[test]
    fn case_split() {
        assert_eq!(split_case("HTMLParser"), ["HTML", "Parser"]);
        assert_eq!(split_case("iPhone"), ["i", "Phone"]);
        assert_eq!(split_case("Word"), ["Word"]);
    }
}
