//! Pinned downloads: a URL, its size and its SHA-256, fetched once into `cache/<sha256>`.
use crate::{Result, Store, io, unique};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;

/// [`Store::fetch_pinned`] in the store at `$JUST_WORKS_HOME` (or `~/.just-works`).
pub fn fetch_pinned(url: &str, bytes: u64, sha256: &str) -> Result<PathBuf> {
    Store::open().fetch_pinned(url, bytes, sha256)
}

pub(crate) fn fetch(store: &Store, url: &str, bytes: u64, sha256: &str) -> Result<PathBuf> {
    if sha256.len() != 64
        || !sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(format!(
            "{sha256:?} is not a SHA-256 (64 lower-case hex digits)"
        ));
    }
    let path = store.cache_path(sha256);
    // written only once checked, under its own hash: there with the right size is there
    if fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == bytes) {
        return Ok(path);
    }
    let tmp = store.tmp()?.join(format!("fetch-{}", unique()));
    let result = download(url, bytes, sha256, &tmp).and_then(|()| {
        let dir = path.parent().ok_or("no cache folder")?;
        fs::create_dir_all(dir).map_err(io(dir))?;
        fs::rename(&tmp, &path).map_err(io(&path))
    });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result?;
    store.check_budget(None)?;
    Ok(path)
}

fn download(url: &str, bytes: u64, sha256: &str, to: &std::path::Path) -> Result<()> {
    let mut source: Box<dyn Read> = if let Some(local) = url.strip_prefix("file://") {
        Box::new(fs::File::open(local).map_err(|e| format!("{url}: {e}"))?)
    } else if url.starts_with("https://") || url.starts_with("http://") {
        eprintln!("jw-store: downloading {url} ({bytes} bytes)");
        let response = ureq::get(url).call().map_err(|e| format!("{url}: {e}"))?;
        Box::new(
            response
                .into_body()
                .into_with_config()
                .limit(bytes + 1)
                .reader(),
        )
    } else {
        return Err(format!(
            "{url}: only https://, http:// and file:// downloads"
        ));
    };
    let mut out = fs::File::create(to).map_err(io(to))?;
    let mut hash = Sha256::new();
    let mut count = 0u64;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = source.read(&mut buf).map_err(|e| format!("{url}: {e}"))?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > bytes {
            return Err(format!("{url} is larger than its pinned {bytes} bytes"));
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(io(to))?;
    }
    out.sync_all().map_err(io(to))?;
    let got = crate::hex(&hash.finalize());
    if count != bytes || got != sha256 {
        return Err(format!(
            "{url} does not match its pin: {count} bytes with SHA-256 {got}, pinned {bytes} bytes with {sha256}"
        ));
    }
    Ok(())
}
