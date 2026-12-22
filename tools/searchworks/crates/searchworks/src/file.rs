//! The index as a file.
//!
//! Numbers are LEB128 (7 bits a byte, low bits first, at most 32 bits); a string is its length in bytes, then UTF-8.
//!
//! ```text
//! "searchworks" and the format's version, a byte
//! the number of pages, then each page's url, title and text
//! the number of terms, then for each term, in order:
//!     how many bytes it shares with the start of the term before, then the rest of it as a string
//!     the number of pages that have it, then for each, in order:
//!         how many pages were skipped since the one before; how often in the title; how often in the text
//! ```
use crate::{Index, Page, Posting, Term};
use std::fmt;

const MAGIC: &[u8] = b"searchworks";
const VERSION: u8 = 1;

/// Why bytes are not an index that can be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// They don't start like an index.
    NotAnIndex,
    /// The index is in another version of the format: build it again with the searchworks that reads it.
    Version(u8),
    /// The index is cut short or altered: what is wrong.
    Damaged(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotAnIndex => write!(f, "not a searchworks index"),
            Error::Version(v) => write!(
                f,
                "the index is in version {v} of the format and this searchworks reads version {VERSION}: build it again"
            ),
            Error::Damaged(what) => write!(f, "the index is damaged: {what}"),
        }
    }
}

impl std::error::Error for Error {}

impl Index {
    /// The index as a file, for [`Index::from_bytes`]. The same pages always give the same bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.push(VERSION);
        number(&mut out, self.pages.len());
        for page in &self.pages {
            for text in [&page.url, &page.title, &page.text] {
                string(&mut out, text);
            }
        }
        number(&mut out, self.terms.len());
        let mut before = "";
        for term in &self.terms {
            let shared: usize = before
                .chars()
                .zip(term.text.chars())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.len_utf8())
                .sum();
            number(&mut out, shared);
            string(&mut out, &term.text[shared..]);
            before = &term.text;
            number(&mut out, term.postings.len());
            let mut next = 0;
            for posting in &term.postings {
                number(&mut out, (posting.page - next) as usize);
                number(&mut out, posting.title as usize);
                number(&mut out, posting.text as usize);
                next = posting.page + 1;
            }
        }
        out
    }

    /// Read an index that [`Index::to_bytes`] made. Every number in it is checked, so a damaged or hostile file is an
    /// error, not a crash.
    pub fn from_bytes(bytes: &[u8]) -> Result<Index, Error> {
        let rest = bytes.strip_prefix(MAGIC).ok_or(Error::NotAnIndex)?;
        let (&version, rest) = rest.split_first().ok_or(Error::Damaged("it stops early"))?;
        if version != VERSION {
            return Err(Error::Version(version));
        }
        let mut file = Reader(rest);
        // Nothing is allocated by a count alone: a false one runs out of bytes first.
        let mut pages = Vec::new();
        for _ in 0..file.number()? {
            pages.push(Page {
                url: file.string()?.into(),
                title: file.string()?.into(),
                text: file.string()?.into(),
            });
        }
        let mut terms: Vec<Term> = Vec::new();
        for _ in 0..file.number()? {
            let before = terms.last().map_or("", |t| t.text.as_str());
            let shared = file.number()? as usize;
            let shared = before
                .get(..shared)
                .ok_or(Error::Damaged("a word shares more than the one before has"))?;
            let text = [shared, file.string()?].concat();
            if text.as_str() <= before {
                return Err(Error::Damaged("its words are out of order"));
            }
            let mut postings = Vec::new();
            let mut next = 0_u32;
            for _ in 0..file.number()? {
                let page = next
                    .checked_add(file.number()?)
                    .filter(|&page| (page as usize) < pages.len())
                    .ok_or(Error::Damaged("a word is on a page that isn't there"))?;
                let (title, text) = (file.number()?, file.number()?);
                if title == 0 && text == 0 {
                    return Err(Error::Damaged("a word is on a page no times"));
                }
                postings.push(Posting { page, title, text });
                next = page + 1;
            }
            terms.push(Term { text, postings });
        }
        if !file.0.is_empty() {
            return Err(Error::Damaged("it goes on after its end"));
        }
        Ok(Index::assemble(pages, terms))
    }
}

fn number(out: &mut Vec<u8>, mut n: usize) {
    while n > 0x7f {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn string(out: &mut Vec<u8>, text: &str) {
    number(out, text.len());
    out.extend_from_slice(text.as_bytes());
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (taken, rest) = self
            .0
            .split_at_checked(n)
            .ok_or(Error::Damaged("it stops early"))?;
        self.0 = rest;
        Ok(taken)
    }

    fn number(&mut self) -> Result<u32, Error> {
        let mut n = 0_u64;
        for shift in [0, 7, 14, 21, 28] {
            let byte = self.take(1)?[0];
            n |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return u32::try_from(n).map_err(|_| Error::Damaged("a number is too large"));
            }
        }
        Err(Error::Damaged("a number is too large"))
    }

    fn string(&mut self) -> Result<&'a str, Error> {
        let length = self.number()? as usize;
        std::str::from_utf8(self.take(length)?).map_err(|_| Error::Damaged("its text is not UTF-8"))
    }
}
