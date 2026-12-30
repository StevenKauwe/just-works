//! The tags of an XML file, one at a time, in bounded memory. A general reader gathers a whole comment or run of text
//! before handing it over, which a small ZIP can make gigabytes long; a 3MF says all that matters here in its tags,
//! so everything between them is passed over.
use crate::Error;
use std::io::BufRead;

/// The longest one tag may be, in bytes.
const MAX_TAG: usize = 1 << 20;

pub(crate) struct Tags<R> {
    from: R,
    tag: Vec<u8>,
}

/// An opening tag, a closing one, or one that is both (`<a/>`).
pub(crate) struct Tag<'a> {
    /// The name as written, prefix and all.
    pub name: &'a str,
    pub opens: bool,
    pub closes: bool,
    rest: &'a str,
}

fn damaged(why: impl ToString) -> Error {
    Error::Damaged(format!("its XML: {}", why.to_string()))
}

impl<R: BufRead> Tags<R> {
    pub fn new(from: R) -> Tags<R> {
        Tags {
            from,
            tag: Vec::new(),
        }
    }

    /// The next tag, or None at the end of the file.
    pub fn next(&mut self) -> Result<Option<Tag<'_>>, Error> {
        loop {
            if !self.pass(b"<")? {
                return Ok(None);
            }
            self.tag.clear();
            let mut quote = None;
            let end = loop {
                let have = self.from.fill_buf().map_err(damaged)?;
                if have.is_empty() {
                    return Err(damaged("it ends in the middle of a tag"));
                }
                let mut used = 0;
                let mut end = None;
                for &b in have {
                    used += 1;
                    match (quote, b) {
                        (None, b'>') => {
                            end = Some(Vec::new());
                            break;
                        }
                        (None, b'"' | b'\'') => quote = Some(b),
                        (Some(q), b) if q == b => quote = None,
                        _ => {}
                    }
                    self.tag.push(b);
                    // What is no tag is passed over without keeping it.
                    let skip: Option<&[u8]> = match self.tag.as_slice() {
                        b"!--" => Some(b"-->"),
                        b"![CDATA[" => Some(b"]]>"),
                        b"?" => Some(b"?>"),
                        _ => None,
                    };
                    if let Some(skip) = skip {
                        end = Some(skip.to_vec());
                        break;
                    }
                }
                self.from.consume(used);
                if let Some(end) = end {
                    break end;
                }
                if self.tag.len() > MAX_TAG {
                    return Err(damaged("a tag without an end"));
                }
            };
            if !end.is_empty() {
                if !self.pass(&end)? {
                    return Err(damaged("a comment without an end"));
                }
                continue;
            }
            break;
        }
        let tag = std::str::from_utf8(&self.tag).map_err(damaged)?;
        if tag.starts_with('!') {
            return Err(damaged("a document type, which 3MF does not allow"));
        }
        let (tag, closing) = match tag.strip_prefix('/') {
            Some(tag) => (tag, true),
            None => (tag, false),
        };
        let (tag, empty) = match tag.strip_suffix('/') {
            Some(tag) => (tag, true),
            None => (tag, false),
        };
        let (name, rest) = tag
            .split_once(|c: char| c.is_ascii_whitespace())
            .unwrap_or((tag, ""));
        Ok(Some(Tag {
            name,
            opens: !closing,
            closes: closing || empty,
            rest,
        }))
    }

    /// Go past the next place that says `mark`. False if there is none.
    fn pass(&mut self, mark: &[u8]) -> Result<bool, Error> {
        let last = mark[mark.len() - 1];
        // The end of what is passed, as long as the mark.
        let mut tail: Vec<u8> = Vec::new();
        loop {
            let have = self.from.fill_buf().map_err(damaged)?;
            if have.is_empty() {
                return Ok(false);
            }
            let found = have.iter().position(|&b| b == last).map(|i| i + 1);
            let used = found.unwrap_or(have.len());
            tail.extend(&have[used.saturating_sub(mark.len())..used]);
            tail.drain(..tail.len().saturating_sub(mark.len()));
            self.from.consume(used);
            if found.is_some() && tail == mark {
                return Ok(true);
            }
        }
    }
}

impl<'a> Tag<'a> {
    /// The attributes: names as written, and values with their entities still in them.
    pub fn attributes(&self) -> impl Iterator<Item = (&'a str, &'a str)> + use<'a> {
        let mut rest = self.rest;
        std::iter::from_fn(move || {
            let (name, after) = rest.split_once('=')?;
            let after = after.trim_ascii_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (value, after) = after[1..].split_once(quote)?;
            rest = after;
            Some((name.trim_ascii(), value))
        })
    }
}

/// The name without its prefix.
pub(crate) fn local(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, name)| name)
}

/// A value with the five entities XML has of its own put back.
pub(crate) fn plain(value: &str) -> String {
    [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(value.to_string(), |v, (from, to)| v.replace(from, to))
}
