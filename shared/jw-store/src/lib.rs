//! jw-store: the local artifact store every just-works command line saves its results in (docs/store.md).
//!
//! The store is a folder, `$JUST_WORKS_HOME` (default `~/.just-works`):
//!
//! - `artifacts/<id>/`: one result's files and its `artifact.json` (what made it, from what, when);
//! - `names/<tool>/<name>`: a name a tool gave a result, holding its id;
//! - `cache/<sha256>`: pinned downloads ([`Store::fetch_pinned`]);
//! - `work/<id>/`: a result being made that can be picked up again after a stop ([`Store::put_resumable`]);
//! - `config.toml`: the size budget, the size to warn at and the default time to live ([`Config`]).
//!
//! An id is `<tool>.<kind>:<16 hex>`, a hash of the kind, the tool's version, the parameters and every input's
//! content, so making the same thing twice finds the first one instead. Only command lines use this crate: a
//! tool's library never touches the store.

pub mod cli;
mod config;
mod fetch;

pub use config::{Config, parse_size};
pub use fetch::fetch_pinned;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Every error is a sentence for the person at the command line.
pub type Result<T> = std::result::Result<T, String>;

/// How long `jw store gc` keeps resumable work that nobody touches.
const WORK_KEPT: Duration = Duration::from_secs(7 * 24 * 3600);

/// The metadata file in every artifact's folder.
pub const META: &str = "artifact.json";

/// What `artifact.json` holds.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Meta {
    pub id: String,
    /// The tool whose kind this is (`priorworks` for `priorworks.model`).
    pub tool: String,
    /// The whole kind, `<tool>.<kind>`.
    pub kind: String,
    /// When it was made (RFC 3339).
    pub created: String,
    /// What it was made from.
    pub inputs: Vec<Input>,
    pub params: Value,
    pub tool_version: String,
    /// Never collected.
    pub protected: bool,
    /// Collected by `jw store gc` after this time (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<String>,
    /// The size of its files.
    pub bytes: u64,
    /// When it was last made, read or exported (RFC 3339): the least recently used go first when over budget.
    pub used: String,
}

/// One thing an artifact was made from: another artifact (`id`), or a file or folder (`path` and the SHA-256 of
/// its content). `role` says what it was for (`weights`, `train`, `audio` ...).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Input {
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

impl Input {
    /// An artifact in the store.
    pub fn artifact(role: &str, id: &str) -> Input {
        Input {
            role: role.into(),
            id: Some(id.into()),
            path: None,
            sha256: None,
        }
    }

    /// A file or folder; its content is hashed when the result is saved.
    pub fn file(role: &str, path: &Path) -> Input {
        let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        Input {
            role: role.into(),
            id: None,
            path: Some(path),
            sha256: None,
        }
    }

    /// A file whose content the caller has already hashed (for content it read in another form, such as the
    /// parts a parts list names).
    pub fn hashed(role: &str, path: &Path, sha256: &str) -> Input {
        Input {
            sha256: Some(sha256.into()),
            ..Input::file(role, path)
        }
    }

    /// What identifies its content: the artifact's id, or the SHA-256.
    fn content(&mut self) -> Result<String> {
        if let Some(id) = &self.id {
            return Ok(id.clone());
        }
        if self.sha256.is_none() {
            let path = self
                .path
                .as_ref()
                .ok_or("an input is neither an artifact nor a path")?;
            self.sha256 = Some(sha256_path(path)?);
        }
        Ok(self.sha256.clone().unwrap_or_default())
    }
}

/// What a result is about to be made from: its kind, the version of the code that makes it, its parameters and
/// its inputs. Its id follows from these alone.
#[derive(Clone, Debug)]
pub struct Spec {
    pub kind: String,
    pub tool_version: String,
    pub params: Value,
    pub inputs: Vec<Input>,
}

impl Spec {
    /// `kind` is `<tool>.<kind>`, such as `priorworks.model`.
    pub fn new(kind: &str, tool_version: &str, params: Value) -> Spec {
        Spec {
            kind: kind.into(),
            tool_version: tool_version.into(),
            params,
            inputs: Vec::new(),
        }
    }

    pub fn input(mut self, input: Input) -> Spec {
        self.inputs.push(input);
        self
    }

    /// The tool the kind belongs to.
    pub fn tool(&self) -> &str {
        tool_of(&self.kind)
    }

    /// The id: `<kind>:` and the first 16 hex digits of the SHA-256 of the kind, version, parameters (canonical
    /// JSON) and every input's role and content. Hashes any file input not hashed yet.
    pub fn id(&mut self) -> Result<String> {
        let kind = self.kind.as_str();
        if !valid_kind(kind) {
            return Err(format!(
                "{kind:?} is not a kind (<tool>.<kind>, lower case)"
            ));
        }
        let mut inputs = Vec::new();
        for i in &mut self.inputs {
            inputs.push(Value::from(vec![i.role.clone(), i.content()?]));
        }
        let all = serde_json::json!({
            "kind": self.kind, "tool_version": self.tool_version, "params": canonical(&self.params), "inputs": inputs,
        });
        let hash = sha256_hex(canonical(&all).to_string().as_bytes());
        Ok(format!("{}:{}", self.kind, &hash[..16]))
    }
}

/// The value with every object's keys in order, whatever order the JSON was built in.
fn canonical(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let sorted: BTreeMap<&String, Value> =
                m.iter().map(|(k, v)| (k, canonical(v))).collect();
            let mut out = serde_json::Map::new();
            for (k, v) in sorted {
                out.insert(k.clone(), v);
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

/// The SHA-256 of `bytes`, as 64 lower-case hex digits.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn tool_of(kind: &str) -> &str {
    kind.split('.').next().unwrap_or(kind)
}

fn valid_kind(kind: &str) -> bool {
    let word = |w: &str| {
        !w.is_empty()
            && w.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    matches!(kind.split_once('.'), Some((tool, what)) if word(tool) && word(what))
}

/// Whether `s` is an artifact id (`<tool>.<kind>:<16 hex>`) rather than a path.
pub fn is_id(s: &str) -> bool {
    matches!(s.rsplit_once(':'), Some((kind, hash)) if valid_kind(kind) && hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// The SHA-256 of a file's content, or of a folder's: every file's path (relative, `/`-separated) and
/// content hash, in order.
pub fn sha256_path(path: &Path) -> Result<String> {
    if path.is_dir() {
        let mut files = Vec::new();
        walk(path, Path::new(""), &mut files)?;
        files.sort();
        let mut h = Sha256::new();
        for rel in files {
            h.update(rel.to_string_lossy().replace('\\', "/").as_bytes());
            h.update([0]);
            h.update(sha256_path(&path.join(&rel))?.as_bytes());
            h.update(b"\n");
        }
        return Ok(hex(&h.finalize()));
    }
    let mut f = fs::File::open(path).map_err(io(path))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(io(path))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

/// Every file under `dir`, relative to the starting folder.
fn walk(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir.join(rel)).map_err(io(dir))? {
        let entry = entry.map_err(io(dir))?;
        let rel = rel.join(entry.file_name());
        if entry.file_type().map_err(io(dir))?.is_dir() {
            walk(dir, &rel, out)?;
        } else {
            out.push(rel);
        }
    }
    Ok(())
}

fn size_of(path: &Path) -> u64 {
    let mut files = Vec::new();
    if path.is_dir() {
        let _ = walk(path, Path::new(""), &mut files);
        files
            .iter()
            .filter_map(|f| fs::metadata(path.join(f)).ok())
            .map(|m| m.len())
            .sum()
    } else {
        fs::metadata(path).map_or(0, |m| m.len())
    }
}

/// Copy a file, or a folder's files, to `to` (made if missing).
pub fn copy_all(from: &Path, to: &Path) -> Result<()> {
    if from.is_dir() {
        fs::create_dir_all(to).map_err(io(to))?;
        for entry in fs::read_dir(from).map_err(io(from))? {
            let entry = entry.map_err(io(from))?;
            copy_all(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = to.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(io(parent))?;
        }
        fs::copy(from, to)
            .map(|_| ())
            .map_err(|e| format!("{} to {}: {e}", from.display(), to.display()))
    }
}

fn now() -> SystemTime {
    SystemTime::now()
}

fn stamp(t: SystemTime) -> String {
    humantime::format_rfc3339_micros(t).to_string()
}

fn parse_stamp(s: &str) -> Result<SystemTime> {
    humantime::parse_rfc3339(s).map_err(|e| format!("{s:?}: {e}"))
}

/// Write a small file whole or not at all: beside it first, then renamed over it.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or("no folder")?;
    fs::create_dir_all(dir).map_err(io(dir))?;
    let tmp = dir.join(format!(
        ".{}.{}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        unique()
    ));
    fs::write(&tmp, bytes).map_err(io(&tmp))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// A name no other call in this process or another one uses at the same moment.
fn unique() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let nanos = now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{}-{nanos}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

/// A result in the store.
#[derive(Clone, Debug)]
pub struct Artifact {
    pub meta: Meta,
    /// Its folder, `artifacts/<id>`.
    pub dir: PathBuf,
}

impl Artifact {
    /// Its files and folders (not `artifact.json`), by name, in order.
    pub fn entries(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.dir)
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.retain(|n| n != META);
        names.sort();
        names
    }

    /// What a command reads when given this artifact: its one file, or else its folder.
    pub fn path(&self) -> PathBuf {
        match self.entries().as_slice() {
            [one] if self.dir.join(one).is_file() => self.dir.join(one),
            _ => self.dir.clone(),
        }
    }

    fn expired(&self, at: SystemTime) -> bool {
        self.meta
            .expires
            .as_deref()
            .and_then(|e| parse_stamp(e).ok())
            .is_some_and(|e| e <= at)
    }
}

/// How a new result is kept: a name, protection from collection, and a time to live.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub name: Option<String>,
    pub keep: bool,
    pub ttl: Option<Duration>,
}

/// A result saved, or found already made.
#[derive(Clone, Debug)]
pub struct Saved {
    pub artifact: Artifact,
    /// It was there already, so nothing was made.
    pub reused: bool,
}

/// What the store holds, in bytes.
#[derive(Clone, Debug, Serialize)]
pub struct Usage {
    pub artifacts: u64,
    pub cache: u64,
    /// Results being made, or stopped half way and waiting to be picked up again (`work/`).
    pub work: u64,
    pub total: u64,
    pub budget: u64,
    pub warn_at: u64,
    /// Bytes by kind.
    pub kinds: BTreeMap<String, u64>,
}

/// A folder holding the store.
#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// The store at `$JUST_WORKS_HOME`, or `~/.just-works`. Nothing is created until something is saved.
    pub fn open() -> Store {
        let root = match std::env::var_os("JUST_WORKS_HOME").filter(|v| !v.is_empty()) {
            Some(home) => PathBuf::from(home),
            None => {
                let home = std::env::var_os("HOME")
                    .or_else(|| std::env::var_os("USERPROFILE"))
                    .unwrap_or_default();
                PathBuf::from(home).join(".just-works")
            }
        };
        Store::at(&root)
    }

    pub fn at(root: &Path) -> Store {
        Store {
            root: root.to_path_buf(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn artifacts(&self) -> PathBuf {
        self.root.join("artifacts")
    }

    fn tmp(&self) -> Result<PathBuf> {
        let dir = self.root.join("tmp");
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        Ok(dir)
    }

    fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    fn work_lock(&self, id: &str) -> PathBuf {
        self.work().join(format!("{id}.lock"))
    }

    /// `work/<id>`, and the lock that says this process is making it (let go when the file is dropped, or when
    /// the process ends however it ends).
    fn hold_work(&self, id: &str) -> Result<(PathBuf, fs::File)> {
        fs::create_dir_all(self.work()).map_err(io(&self.work()))?;
        let path = self.work_lock(id);
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(io(&path))?;
        match lock.try_lock() {
            Ok(()) => Ok((self.work().join(id), lock)),
            Err(fs::TryLockError::WouldBlock) => {
                Err(format!("{id} is being made by another command right now"))
            }
            Err(fs::TryLockError::Error(e)) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// Where a pinned download with this SHA-256 lives.
    pub fn cache_path(&self, sha256: &str) -> PathBuf {
        self.root.join("cache").join(sha256)
    }

    pub fn config(&self) -> Result<Config> {
        Config::read(&self.root.join("config.toml"))
    }

    /// Set one setting of `config.toml` (`budget`, `warn_at` or `ttl`).
    pub fn set_config(&self, key: &str, value: &str) -> Result<Config> {
        let mut c = self.config()?;
        c.set(key, value)?;
        write_atomic(&self.root.join("config.toml"), c.to_toml()?.as_bytes())?;
        Ok(c)
    }

    /// The artifact with this id.
    pub fn get(&self, id: &str) -> Result<Artifact> {
        let dir = self.artifacts().join(id);
        let text = fs::read_to_string(dir.join(META))
            .map_err(|_| format!("no artifact {id} in {}", self.root.display()))?;
        let meta: Meta = serde_json::from_str(&text)
            .map_err(|e| format!("{}: {e}", dir.join(META).display()))?;
        Ok(Artifact { meta, dir })
    }

    fn write_meta(&self, a: &Artifact) -> Result<()> {
        let text = serde_json::to_string_pretty(&a.meta).map_err(|e| e.to_string())?;
        write_atomic(&a.dir.join(META), text.as_bytes())
    }

    /// Note that it was used now.
    pub fn touch(&self, a: &mut Artifact) -> Result<()> {
        a.meta.used = stamp(now());
        self.write_meta(a)
    }

    /// The id a reference means: an id, or `@name` (the tool's own names first, then any other tool's).
    pub fn lookup(&self, tool: &str, reference: &str) -> Result<String> {
        if let Some(name) = reference.strip_prefix('@') {
            if !valid_name(name) {
                return Err(format!(
                    "{reference:?} is not a name (letters, digits, '.', '_' and '-')"
                ));
            }
            let own = self.root.join("names").join(tool).join(name);
            if let Ok(id) = fs::read_to_string(&own) {
                return Ok(id.trim().to_string());
            }
            let found: Vec<(String, String, String)> = self
                .names()?
                .into_iter()
                .filter(|(_, n, _)| n == name)
                .collect();
            return match found.as_slice() {
                [(_, _, id)] => Ok(id.clone()),
                [] => Err(format!("no artifact is named {name}")),
                many => Err(format!(
                    "{name} names more than one artifact: {}",
                    many.iter()
                        .map(|(t, _, id)| format!("{id} ({t})"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            };
        }
        if is_id(reference) {
            return Ok(reference.to_string());
        }
        Err(format!(
            "{reference:?} is not an artifact id (<tool>.<kind>:<16 hex>) or @name"
        ))
    }

    /// The artifact a reference means, noted as used.
    pub fn resolve(&self, tool: &str, reference: &str) -> Result<Artifact> {
        let mut a = self.get(&self.lookup(tool, reference)?)?;
        self.touch(&mut a)?;
        Ok(a)
    }

    /// A command's file argument: an artifact id or `@name` (its file, or its folder), or a plain path. Returns
    /// the path to read and the input to record. A plain path never touches the store.
    pub fn input(&self, tool: &str, role: &str, arg: &str) -> Result<(PathBuf, Input)> {
        if arg.starts_with('@') || is_id(arg) {
            let a = self.resolve(tool, arg)?;
            Ok((a.path(), Input::artifact(role, &a.meta.id)))
        } else {
            Ok((PathBuf::from(arg), Input::file(role, Path::new(arg))))
        }
    }

    /// Every artifact in the store, oldest first.
    pub fn list(&self) -> Result<Vec<Artifact>> {
        let dir = self.artifacts();
        let Ok(entries) = fs::read_dir(&dir) else {
            return Ok(Vec::new());
        };
        let mut all = Vec::new();
        for e in entries.filter_map(|e| e.ok()) {
            let id = e.file_name().to_string_lossy().into_owned();
            if is_id(&id) {
                all.push(self.get(&id)?);
            }
        }
        all.sort_by(|a, b| (&a.meta.created, &a.meta.id).cmp(&(&b.meta.created, &b.meta.id)));
        Ok(all)
    }

    /// Every name: (tool, name, id).
    pub fn names(&self) -> Result<Vec<(String, String, String)>> {
        let mut out = Vec::new();
        let Ok(tools) = fs::read_dir(self.root.join("names")) else {
            return Ok(out);
        };
        for t in tools.filter_map(|e| e.ok()) {
            let tool = t.file_name().to_string_lossy().into_owned();
            for n in fs::read_dir(t.path())
                .map_err(io(&t.path()))?
                .filter_map(|e| e.ok())
            {
                let name = n.file_name().to_string_lossy().into_owned();
                if valid_name(&name) {
                    let id = fs::read_to_string(n.path()).map_err(io(&n.path()))?;
                    out.push((tool.clone(), name, id.trim().to_string()));
                }
            }
        }
        out.sort();
        Ok(out)
    }

    /// Give an artifact a name under its tool; a name already in use moves to it.
    pub fn set_name(&self, id: &str, name: &str) -> Result<()> {
        if !valid_name(name) {
            return Err(format!(
                "{name:?} is not a name (letters, digits, '.', '_' and '-', not starting with '.')"
            ));
        }
        let a = self.get(id)?;
        write_atomic(
            &self.root.join("names").join(&a.meta.tool).join(name),
            format!("{id}\n").as_bytes(),
        )
    }

    /// Protect an artifact from collection.
    pub fn protect(&self, id: &str) -> Result<()> {
        let mut a = self.get(id)?;
        a.meta.protected = true;
        self.write_meta(&a)
    }

    /// Delete an artifact and every name of it.
    pub fn remove(&self, id: &str) -> Result<()> {
        let a = self.get(id)?;
        for (tool, name, named) in self.names()? {
            if named == id {
                let path = self.root.join("names").join(tool).join(name);
                fs::remove_file(&path).map_err(io(&path))?;
            }
        }
        // moved aside first, so that an interrupted delete never leaves a half artifact under its id
        let gone = self.tmp()?.join(format!("rm-{}", unique()));
        fs::rename(&a.dir, &gone).map_err(io(&a.dir))?;
        fs::remove_dir_all(&gone).map_err(io(&gone))
    }

    /// Save a result. If an artifact with the spec's id is there already, `make` is not called and that one is
    /// returned (made the same way from the same inputs, it is the same thing). Otherwise `make` writes the
    /// result's files into an empty folder, which becomes `artifacts/<id>` whole, or not at all if `make` fails.
    /// Then the store is kept within its budget.
    pub fn put(
        &self,
        spec: Spec,
        opts: &Options,
        make: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Saved> {
        self.save(spec, opts, false, make)
    }

    /// [`Store::put`] for a result that takes long to make and is made in parts (like a film's frames): `make`
    /// is given the same folder, `work/<id>`, until it succeeds, holding whatever a stopped attempt left there,
    /// and carries on from it. One command at a time makes a given id; `jw store gc` removes work nobody has
    /// touched for a week.
    pub fn put_resumable(
        &self,
        spec: Spec,
        opts: &Options,
        make: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Saved> {
        self.save(spec, opts, true, make)
    }

    fn save(
        &self,
        mut spec: Spec,
        opts: &Options,
        resumable: bool,
        make: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Saved> {
        let id = spec.id()?;
        if let Some(name) = &opts.name
            && !valid_name(name)
        {
            return Err(format!(
                "{name:?} is not a name (letters, digits, '.', '_' and '-', not starting with '.')"
            ));
        }
        let config = self.config()?;
        let ttl = opts.ttl.or(config.ttl()?);
        let (mut artifact, reused) = match self.get(&id) {
            Ok(a) => (a, true),
            Err(_) => {
                let (tmp, held) = if resumable {
                    let (dir, lock) = self.hold_work(&id)?;
                    (dir, Some(lock))
                } else {
                    (self.tmp()?.join(format!("new-{}", unique())), None)
                };
                fs::create_dir_all(&tmp).map_err(io(&tmp))?;
                let made = make(&tmp).and_then(|()| {
                    let t = stamp(now());
                    let meta = Meta {
                        id: id.clone(),
                        tool: spec.tool().to_string(),
                        kind: spec.kind.clone(),
                        created: t.clone(),
                        inputs: spec.inputs.clone(),
                        params: spec.params.clone(),
                        tool_version: spec.tool_version.clone(),
                        protected: opts.keep,
                        expires: ttl.map(|d| stamp(now() + d)),
                        bytes: size_of(&tmp),
                        used: t,
                    };
                    let a = Artifact {
                        meta,
                        dir: tmp.clone(),
                    };
                    self.write_meta(&a)
                });
                if let Err(e) = made {
                    // resumable work stays for the next attempt
                    if held.is_none() {
                        let _ = fs::remove_dir_all(&tmp);
                    }
                    return Err(e);
                }
                let dest = self.artifacts().join(&id);
                fs::create_dir_all(self.artifacts()).map_err(io(&self.artifacts()))?;
                let result = match fs::rename(&tmp, &dest) {
                    Ok(()) => (self.get(&id)?, false),
                    // made at the same moment by another command: keep theirs
                    Err(_) if dest.join(META).is_file() => {
                        let _ = fs::remove_dir_all(&tmp);
                        (self.get(&id)?, true)
                    }
                    Err(e) => {
                        if held.is_none() {
                            let _ = fs::remove_dir_all(&tmp);
                        }
                        return Err(format!("{}: {e}", dest.display()));
                    }
                };
                if held.is_some() {
                    let _ = fs::remove_file(self.work_lock(&id));
                }
                drop(held);
                result
            }
        };
        if reused {
            artifact.meta.protected |= opts.keep;
            if let Some(d) = opts.ttl {
                artifact.meta.expires = Some(stamp(now() + d));
            }
            self.touch(&mut artifact)?;
        }
        if let Some(name) = &opts.name {
            self.set_name(&id, name)?;
        }
        self.check_budget(Some(&id))?;
        Ok(Saved { artifact, reused })
    }

    /// The bytes the store holds.
    pub fn usage(&self) -> Result<Usage> {
        let config = self.config()?;
        let mut kinds = BTreeMap::new();
        let mut artifacts = 0;
        for a in self.list()? {
            artifacts += a.meta.bytes;
            *kinds.entry(a.meta.kind.clone()).or_insert(0) += a.meta.bytes;
        }
        let cache = size_of(&self.root.join("cache"));
        let work = size_of(&self.work());
        Ok(Usage {
            artifacts,
            cache,
            work,
            total: artifacts + cache + work,
            budget: config.budget()?,
            warn_at: config.warn_at()?,
            kinds,
        })
    }

    /// After a save: warn when the store is over `warn_at`; when over `budget`, collect until it is not.
    pub fn check_budget(&self, spare: Option<&str>) -> Result<()> {
        let u = self.usage()?;
        if u.total <= u.warn_at && u.total <= u.budget {
            return Ok(());
        }
        if u.total > u.budget {
            let removed = self.collect(false, spare)?;
            if !removed.is_empty() {
                eprintln!(
                    "jw-store: over the budget, so removed {} unprotected artifact(s): {}",
                    removed.len(),
                    removed.join(", ")
                );
            }
        }
        let u = self.usage()?;
        if u.total > u.warn_at {
            eprintln!(
                "jw-store: warning: the store at {} holds {} (warn at {}, budget {}); `jw store du` shows what, `jw store gc` collects",
                self.root.display(),
                human(u.total),
                human(u.warn_at),
                human(u.budget)
            );
        }
        Ok(())
    }

    /// `jw store gc`: every expired artifact, then the least recently used, until the store is within budget.
    pub fn gc(&self) -> Result<Vec<String>> {
        // leftovers of commands that stopped half way
        if let Ok(entries) = fs::read_dir(self.root.join("tmp")) {
            for e in entries.filter_map(|e| e.ok()) {
                let old = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|m| now().duration_since(m).ok());
                if old.is_some_and(|d| d > Duration::from_secs(3600)) {
                    let p = e.path();
                    let _ = if p.is_dir() {
                        fs::remove_dir_all(&p)
                    } else {
                        fs::remove_file(&p)
                    };
                }
            }
        }
        // resumable work nobody has touched for a week, and nobody is making now
        if let Ok(entries) = fs::read_dir(self.work()) {
            for e in entries.filter_map(|e| e.ok()) {
                let id = e.file_name().to_string_lossy().into_owned();
                if !is_id(&id) {
                    continue;
                }
                let old = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|m| now().duration_since(m).ok());
                if old.is_some_and(|d| d > WORK_KEPT)
                    && let Ok((dir, _held)) = self.hold_work(&id)
                {
                    let _ = fs::remove_dir_all(&dir);
                    let _ = fs::remove_file(self.work_lock(&id));
                }
            }
        }
        self.collect(true, None)
    }

    /// Remove collectable artifacts: expired ones first (all of them if `expired`, else only while over
    /// budget), then the least recently used while over budget. Never a protected or named one, nor anything
    /// one of those was made from, nor `spare`.
    fn collect(&self, expired: bool, spare: Option<&str>) -> Result<Vec<String>> {
        let all = self.list()?;
        let by_id: BTreeMap<&str, &Artifact> =
            all.iter().map(|a| (a.meta.id.as_str(), a)).collect();
        let mut kept: BTreeSet<String> = self.names()?.into_iter().map(|(_, _, id)| id).collect();
        kept.extend(
            all.iter()
                .filter(|a| a.meta.protected)
                .map(|a| a.meta.id.clone()),
        );
        kept.extend(spare.map(str::to_string));
        // and what they were made from, all the way down
        let mut todo: Vec<String> = kept.iter().cloned().collect();
        while let Some(id) = todo.pop() {
            if let Some(a) = by_id.get(id.as_str()) {
                for i in a.meta.inputs.iter().filter_map(|i| i.id.as_ref()) {
                    if kept.insert(i.clone()) {
                        todo.push(i.clone());
                    }
                }
            }
        }
        let t = now();
        let mut candidates: Vec<&Artifact> =
            all.iter().filter(|a| !kept.contains(&a.meta.id)).collect();
        candidates.sort_by_key(|a| (!a.expired(t), a.meta.used.clone()));
        let budget = self.config()?.budget()?;
        let mut total = self.usage()?.total;
        let mut removed = Vec::new();
        for a in candidates {
            if !((expired && a.expired(t)) || total > budget) {
                continue;
            }
            self.remove(&a.meta.id)?;
            total = total.saturating_sub(a.meta.bytes);
            removed.push(a.meta.id.clone());
        }
        Ok(removed)
    }

    /// A pinned download, fetched once into `cache/<sha256>` and checked by size and SHA-256.
    pub fn fetch_pinned(&self, url: &str, bytes: u64, sha256: &str) -> Result<PathBuf> {
        fetch::fetch(self, url, bytes, sha256)
    }
}

/// Bytes for people: 1.5 GB, 320 MB, 12 kB.
pub fn human(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.0} kB", b / 1e3),
        1_000_000..1_000_000_000 => format!("{:.0} MB", b / 1e6),
        _ => format!("{:.1} GB", b / 1e9),
    }
}

#[cfg(test)]
mod tests;
