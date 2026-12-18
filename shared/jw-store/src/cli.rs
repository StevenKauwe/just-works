//! What every tool's command line shares, so that all of them look the same: the options of a verb that makes
//! something ([`Save`]), and the verbs that manage what it made ([`Verb`]).
use crate::{Artifact, Options, Result, Spec, Store, copy_all, human};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where a verb's result goes: into the store (by default), also to a plain file, or only there.
#[derive(clap::Args, Clone, Debug, Default)]
pub struct Save {
    /// Also write the result to this file (a folder, for a result of several files).
    #[arg(long, value_name = "PATH")]
    pub out: Option<PathBuf>,
    /// Leave the store alone: write the result to --out only.
    #[arg(long, requires = "out", conflicts_with_all = ["name", "keep", "ttl"])]
    pub no_store: bool,
    /// Name the result in the store, so that @NAME refers to it (a name in use moves to it).
    #[arg(long)]
    pub name: Option<String>,
    /// Protect the result: never collected to make room.
    #[arg(long)]
    pub keep: bool,
    /// Let the result expire after this long (e.g. 7d, 12h); `jw store gc` removes it then.
    #[arg(long, value_parser = humantime::parse_duration, value_name = "DURATION")]
    pub ttl: Option<Duration>,
}

/// A result made (or found made): its id in the store unless `--no-store`, and the path to read it at.
#[derive(Clone, Debug)]
pub struct Saved {
    pub id: Option<String>,
    pub path: PathBuf,
    /// Found in the store, so nothing was made: the verb has no fresh report to give.
    pub reused: bool,
    /// The artifact, when in the store.
    pub artifact: Option<Artifact>,
}

impl Saved {
    /// Print what was made on standard output: its id, or with `--json` one object holding `id` (null with
    /// `--no-store`), `reused` and, for a result made just now, the verb's own report.
    pub fn print(&self, json: bool, report: Value) {
        if json {
            let mut v = if self.reused { json!({}) } else { report };
            if let Value::Object(m) = &mut v {
                m.insert("id".into(), self.id.clone().into());
                m.insert("reused".into(), self.reused.into());
            }
            println!("{v}");
        } else if let Some(id) = &self.id {
            println!("{id}");
        }
    }
}

impl Save {
    fn options(&self) -> Options {
        Options {
            name: self.name.clone(),
            keep: self.keep,
            ttl: self.ttl,
        }
    }

    /// A result that is one file: `make` writes it at the path it is given (in a new artifact as `file`, or at
    /// `--out` with `--no-store`).
    pub fn file(
        &self,
        spec: Spec,
        file: &str,
        make: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Saved> {
        self.save(spec, make, |dir| dir.join(file), false)
    }

    /// A result that is a folder of files: `make` fills the folder it is given.
    pub fn folder(&self, spec: Spec, make: impl FnOnce(&Path) -> Result<()>) -> Result<Saved> {
        self.save(spec, make, Path::to_path_buf, false)
    }

    /// A folder of files that takes long to make, in parts: `make` is given the same folder until it succeeds,
    /// holding what a stopped attempt left there (in the store, `work/<id>`; with `--no-store`, `--out`), and
    /// keeps what is done ([`Store::put_resumable`]).
    pub fn resumable_folder(
        &self,
        spec: Spec,
        make: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Saved> {
        self.save(spec, make, Path::to_path_buf, true)
    }

    fn save(
        &self,
        spec: Spec,
        make: impl FnOnce(&Path) -> Result<()>,
        at: impl Fn(&Path) -> PathBuf,
        resumable: bool,
    ) -> Result<Saved> {
        if self.no_store {
            let out = self.out.clone().ok_or("--no-store needs --out")?;
            make(&out)?;
            return Ok(Saved {
                id: None,
                path: out,
                reused: false,
                artifact: None,
            });
        }
        let store = Store::open();
        let saved = if resumable {
            store.put_resumable(spec, &self.options(), |dir| make(&at(dir)))?
        } else {
            store.put(spec, &self.options(), |dir| make(&at(dir)))?
        };
        let path = at(&saved.artifact.dir);
        if let Some(out) = &self.out {
            copy_all(&path, out)?;
        }
        Ok(Saved {
            id: Some(saved.artifact.meta.id.clone()),
            path,
            reused: saved.reused,
            artifact: Some(saved.artifact),
        })
    }

    /// Save into the store with this command's name, protection and time to live; for a verb whose result
    /// `file` and `folder` do not fit. `--out` is the caller's to honour; never called with `--no-store`.
    pub fn put(&self, spec: Spec, make: impl FnOnce(&Path) -> Result<()>) -> Result<crate::Saved> {
        Store::open().put(spec, &self.options(), make)
    }
}

/// The verbs every tool's command line has for its results in the store.
#[derive(clap::Subcommand, Clone, Debug)]
pub enum Verb {
    /// List this tool's results in the store.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show a result: its files, parameters, and what it was made from (which may be other tools' results).
    Show {
        /// An id or @name.
        reference: String,
        #[arg(long)]
        json: bool,
    },
    /// Copy a result out of the store: its one file to a file, or its files into a folder.
    Export { reference: String, to: PathBuf },
    /// Delete a result and its names.
    Rm { reference: String },
    /// Name a result, so that @NAME refers to it (a name in use moves to it).
    Name { reference: String, name: String },
    /// Protect a result: never collected to make room.
    Keep { reference: String },
}

impl Verb {
    /// Run the verb for `tool`. A tool manages only its own kinds; it may show and export any result.
    pub fn run(self, tool: &str) -> Result<()> {
        let store = Store::open();
        let own = |reference: &str| -> Result<Artifact> {
            let a = store.get(&store.lookup(tool, reference)?)?;
            if a.meta.tool != tool {
                return Err(format!(
                    "{} is a {} result: manage it with `{}`",
                    a.meta.id, a.meta.tool, a.meta.tool
                ));
            }
            Ok(a)
        };
        match self {
            Verb::List { json } => {
                let names = store.names()?;
                let mine: Vec<Artifact> = store
                    .list()?
                    .into_iter()
                    .filter(|a| a.meta.tool == tool)
                    .collect();
                let named = |id: &str| -> Vec<String> {
                    names
                        .iter()
                        .filter(|n| n.2 == id)
                        .map(|n| format!("@{}", n.1))
                        .collect()
                };
                if json {
                    let rows: Vec<Value> = mine
                        .iter()
                        .map(|a| {
                            json!({ "id": a.meta.id, "names": named(&a.meta.id), "bytes": a.meta.bytes, "created": a.meta.created,
                                    "used": a.meta.used, "protected": a.meta.protected, "expires": a.meta.expires })
                        })
                        .collect();
                    println!("{}", Value::from(rows));
                } else {
                    for a in &mine {
                        let mut flags = named(&a.meta.id);
                        if a.meta.protected {
                            flags.push("kept".into());
                        }
                        if let Some(e) = &a.meta.expires {
                            flags.push(format!("expires {e}"));
                        }
                        println!(
                            "{:<44} {:>8}  {}  {}",
                            a.meta.id,
                            human(a.meta.bytes),
                            &a.meta.created[..19],
                            flags.join(" ")
                        );
                    }
                }
            }
            Verb::Show { reference, json } => {
                let a = store.get(&store.lookup(tool, &reference)?)?;
                let names: Vec<String> = store
                    .names()?
                    .into_iter()
                    .filter(|n| n.2 == a.meta.id)
                    .map(|n| format!("@{}", n.1))
                    .collect();
                let inputs: Vec<Value> = a
                    .meta
                    .inputs
                    .iter()
                    .map(|i| {
                        let mut v = serde_json::to_value(i).unwrap_or_default();
                        if let Some(id) = &i.id {
                            v["present"] = store.get(id).is_ok().into();
                        }
                        v
                    })
                    .collect();
                if json {
                    let mut v = serde_json::to_value(&a.meta).map_err(|e| e.to_string())?;
                    v["inputs"] = inputs.into();
                    v["names"] = names.into();
                    v["path"] = a.path().to_string_lossy().into();
                    v["files"] = a.entries().into();
                    println!("{v}");
                } else {
                    let m = &a.meta;
                    println!("{}  {}", m.id, names.join(" "));
                    println!("  made      {} by {} {}", m.created, m.tool, m.tool_version);
                    println!("  params    {}", m.params);
                    for (i, v) in m.inputs.iter().zip(&inputs) {
                        let what = match (&i.id, &i.path) {
                            (Some(id), _) if v["present"] == true => id.clone(),
                            (Some(id), _) => format!("{id} (no longer in the store)"),
                            (None, Some(p)) => format!(
                                "{} (sha256 {})",
                                p.display(),
                                i.sha256.as_deref().unwrap_or("?")
                            ),
                            _ => "?".into(),
                        };
                        println!("  input     {}: {what}", i.role);
                    }
                    println!(
                        "  files     {} ({})",
                        a.entries().join(", "),
                        human(m.bytes)
                    );
                    println!("  at        {}", a.path().display());
                    println!(
                        "  kept      {}{}",
                        if m.protected { "yes" } else { "no" },
                        m.expires
                            .as_ref()
                            .map(|e| format!(", expires {e}"))
                            .unwrap_or_default()
                    );
                }
            }
            Verb::Export { reference, to } => {
                let a = store.resolve(tool, &reference)?;
                let from = a.path();
                let into = if from.is_file() && to.is_dir() {
                    to.join(from.file_name().unwrap_or_default())
                } else {
                    to.clone()
                };
                if from.is_dir() {
                    for e in a.entries() {
                        copy_all(&a.dir.join(&e), &into.join(&e))?;
                    }
                } else {
                    copy_all(&from, &into)?;
                }
                eprintln!("{}: {}", a.meta.id, into.display());
            }
            Verb::Rm { reference } => {
                let a = own(&reference)?;
                store.remove(&a.meta.id)?;
                eprintln!("removed {}", a.meta.id);
            }
            Verb::Name { reference, name } => {
                let a = own(&reference)?;
                store.set_name(&a.meta.id, &name)?;
                eprintln!("@{name}: {}", a.meta.id);
            }
            Verb::Keep { reference } => {
                let a = own(&reference)?;
                store.protect(&a.meta.id)?;
                eprintln!("kept {}", a.meta.id);
            }
        }
        Ok(())
    }
}
