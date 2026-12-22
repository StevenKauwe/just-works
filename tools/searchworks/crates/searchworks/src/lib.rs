//! searchworks: full-text search for a static site, with no server. Build one index file from the site's pages when
//! you publish it, serve it beside them, and search it on the reader's device, natively or in WebAssembly.
//!
//! ```
//! use searchworks::{Index, Page};
//!
//! let index = Index::build(vec![Page {
//!     url: "/pears".into(),
//!     title: "Baked pears".into(),
//!     text: "Halve the pears and bake them with honey.".into(),
//! }]);
//! let file = index.to_bytes(); // serve this
//!
//! let index = Index::from_bytes(&file)?;
//! let results = index.search("bake pear", 10);
//! assert_eq!(results.hits[0].url, "/pears");
//! # Ok::<(), searchworks::Error>(())
//! ```

mod file;
mod snippet;
#[cfg(test)]
mod tests;
mod words;

pub use file::Error;
pub use snippet::Part;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// The most different words of a query that are looked up; any after them are ignored.
pub const MAX_QUERY_WORDS: usize = 16;

// Ranking is BM25 with its usual constants, for the title and the text each by itself and then added up, as Lucene
// does it. The weights below are plain choices, not tuned on a collection.
const K1: f32 = 1.2;
const B: f32 = 0.75;
/// What a match in the title scores, against one in the text.
const TITLE: f32 = 5.0;
/// What a word scores when the page only has a longer word that starts with it, against the word itself.
const PREFIX: f32 = 0.5;
/// What a word scores when the page only has one that is a typing slip away.
const SLIP: f32 = 0.4;
/// A slip in a shorter word than this turns it into some other word too easily.
const SLIP_CHARS: usize = 4;

/// A page to be found: plain text, without markup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// Where the page is. Given back with a result, not searched.
    pub url: String,
    pub title: String,
    pub text: String,
}

/// How often a page has a word.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Posting {
    page: u32,
    title: u32,
    text: u32,
}

/// A word, as [`words::words`] folds it, and the pages that have it, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Term {
    text: String,
    postings: Vec<Posting>,
}

/// A searchable set of pages.
#[derive(Debug, Clone, PartialEq)]
pub struct Index {
    pages: Vec<Page>,
    /// In order of their text.
    terms: Vec<Term>,
    /// How long each page's title and text are, against the average.
    lengths: Vec<Lengths>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Lengths {
    title: f32,
    text: f32,
}

/// What [`Index::search`] found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Results {
    /// How many pages match, of which `hits` are the best.
    pub total: usize,
    pub hits: Vec<Hit>,
}

/// A page that matches.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hit {
    pub url: String,
    pub title: String,
    /// Higher is better. Comparable within one search only.
    pub score: f32,
    /// The stretch of the page's text that shows the most of the query, in parts to put together: the ones that
    /// match are marked.
    pub snippet: Vec<Part>,
}

impl Index {
    /// Index `pages`.
    pub fn build(pages: Vec<Page>) -> Index {
        let mut found: BTreeMap<String, Vec<Posting>> = BTreeMap::new();
        for (page, content) in (0..).zip(&pages) {
            for (text, in_title) in [(&content.title, true), (&content.text, false)] {
                for word in words::words(text) {
                    let postings = found.entry(word.term).or_default();
                    let (title, text) = (u32::from(in_title), u32::from(!in_title));
                    match postings.last_mut() {
                        Some(last) if last.page == page => {
                            last.title += title;
                            last.text += text;
                        }
                        _ => postings.push(Posting { page, title, text }),
                    }
                }
            }
        }
        let terms = found
            .into_iter()
            .map(|(text, postings)| Term { text, postings })
            .collect();
        Index::assemble(pages, terms)
    }

    fn assemble(pages: Vec<Page>, terms: Vec<Term>) -> Index {
        let mut lengths = vec![Lengths::default(); pages.len()];
        for posting in terms.iter().flat_map(|t| &t.postings) {
            let length = &mut lengths[posting.page as usize];
            length.title += posting.title as f32;
            length.text += posting.text as f32;
        }
        let count = pages.len() as f32;
        let title = lengths.iter().map(|l| l.title).sum::<f32>() / count;
        let text = lengths.iter().map(|l| l.text).sum::<f32>() / count;
        for length in &mut lengths {
            // An average of 0 means no page has the field, and then nothing matches in it either.
            length.title /= title.max(f32::MIN_POSITIVE);
            length.text /= text.max(f32::MIN_POSITIVE);
        }
        Index {
            pages,
            terms,
            lengths,
        }
    }

    /// The pages, in the order they were given.
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// How many different words the pages have.
    pub fn words(&self) -> usize {
        self.terms.len()
    }

    /// The best `limit` pages that match every word of `query`, best first; pages that score the same keep their
    /// order.
    ///
    /// Case, accents and apostrophes make no difference. A word also matches longer words that start with it (so a
    /// search works while it is being typed), and when that finds nothing, words one typing slip away: a letter
    /// missing, extra or wrong, or two swapped. A query without a word in it finds nothing.
    pub fn search(&self, query: &str, limit: usize) -> Results {
        let mut asked: Vec<String> = Vec::new();
        for word in words::words(query) {
            if asked.len() == MAX_QUERY_WORDS {
                break;
            }
            if !asked.contains(&word.term) {
                asked.push(word.term);
            }
        }

        let mut scores = vec![0.0_f32; self.pages.len()];
        let mut matched = vec![0_usize; self.pages.len()];
        // Every term that matches, and which of the words asked for it does, a bit each.
        let mut marks: HashMap<&str, u32> = HashMap::new();
        for (i, word) in asked.iter().enumerate() {
            // A page's score for the word is its best term's, so many weak matches don't add up to a strong one.
            let mut best = vec![0.0_f32; self.pages.len()];
            for (term, quality) in self.matching(word) {
                *marks.entry(&term.text).or_default() |= 1 << i;
                for posting in &term.postings {
                    let page = posting.page as usize;
                    let score = quality * frequency(posting, self.lengths[page]);
                    best[page] = best[page].max(score);
                }
            }
            // How rare the word is, counting every page it matches in any way.
            let with = best.iter().filter(|&&b| b > 0.0).count() as f32;
            let rarity = (1.0 + (self.pages.len() as f32 - with + 0.5) / (with + 0.5)).ln();
            for (page, best) in best.into_iter().enumerate() {
                if best > 0.0 {
                    scores[page] += rarity * best;
                    matched[page] += 1;
                }
            }
        }

        let mut order: Vec<usize> = (0..self.pages.len())
            .filter(|&page| !asked.is_empty() && matched[page] == asked.len())
            .collect();
        order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        Results {
            total: order.len(),
            hits: order
                .into_iter()
                .take(limit)
                .map(|page| {
                    let Page { url, title, text } = &self.pages[page];
                    Hit {
                        url: url.clone(),
                        title: title.clone(),
                        score: scores[page],
                        snippet: snippet::snippet(text, &marks),
                    }
                })
                .collect(),
        }
    }

    /// The terms a query's word matches, and how well.
    fn matching(&self, word: &str) -> Vec<(&Term, f32)> {
        let from = self.terms.partition_point(|t| t.text.as_str() < word);
        let found: Vec<_> = self.terms[from..]
            .iter()
            .take_while(|t| t.text.starts_with(word))
            .map(|t| (t, if t.text == word { 1.0 } else { PREFIX }))
            .collect();
        if !found.is_empty() || word.chars().count() < SLIP_CHARS {
            return found;
        }
        let word: Vec<char> = word.chars().collect();
        self.terms
            .iter()
            .filter(|t| words::one_slip(&word, &t.text))
            .map(|t| (t, SLIP))
            .collect()
    }
}

/// How much a page has of a word: BM25's term frequency, where more of it helps less and less and a long field needs
/// more.
fn frequency(posting: &Posting, lengths: Lengths) -> f32 {
    let field = |count: u32, length: f32| {
        let count = count as f32;
        count * (K1 + 1.0) / (count + K1 * (1.0 - B + B * length))
    };
    TITLE * field(posting.title, lengths.title) + field(posting.text, lengths.text)
}
