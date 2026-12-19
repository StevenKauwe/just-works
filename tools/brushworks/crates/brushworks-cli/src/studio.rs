//! Opt-in revisions of normal BrushWorks programs. Storage belongs to the CLI, not the painter.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use brushworks_program::Program;
use clap::{Args, Subcommand};
use jw_store::{Input, Options, Spec, Store};
use serde_json::{
    json,
    value::{RawValue, to_raw_value},
};
use sha2::{Digest, Sha256};

use crate::{CliResult, TOOL};

const KIND: &str = "brushworks.studio";
const FORMAT: &str = "brushworks-studio/1";
const FILE: &str = "program.json";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_BYTES: usize = 1024 * 1024;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Args)]
pub(super) struct SaveRevision {
    /// Set or move a jw-store @name to the new revision.
    #[arg(long)]
    name: Option<String>,
    /// Protect this revision and its inputs from store collection.
    #[arg(long)]
    keep: bool,
    /// Print an ID, provenance, and program hash as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
pub(super) enum Command {
    /// Start with a BrushWorks program, which can have no passes yet.
    Start {
        /// A brushworks-program/1 JSON file, or - for stdin.
        program: PathBuf,
        #[command(flatten)]
        save: SaveRevision,
    },
    /// Append one native program pass without changing the parent.
    Apply {
        /// A Studio artifact ID or @name.
        parent: String,
        /// A single pass object, with a name and items, as JSON; - reads stdin.
        pass: PathBuf,
        #[command(flatten)]
        save: SaveRevision,
    },
    /// Record an alternative from an existing revision, without painting any new marks.
    Branch {
        /// A Studio artifact ID or @name.
        parent: String,
        label: String,
        #[command(flatten)]
        save: SaveRevision,
    },
}

struct Document {
    program: Program,
    bytes: Vec<u8>,
}

impl Document {
    fn normalized(input: &[u8]) -> Result<Self> {
        let program = Program::from_json(std::str::from_utf8(input)?)?;
        let bytes = serde_json::to_vec(&program)?;
        if bytes.len() > MAX_BYTES {
            return Err("the complete Studio program exceeds 1 MiB".into());
        }
        Ok(Self { program, bytes })
    }

    fn append_pass(&self, pass: &[u8]) -> Result<Self> {
        // Keep the new pass raw until the program parser can report repeated fields.
        // A Value would discard earlier occurrences before that validator saw them.
        let mut fields: BTreeMap<String, Box<RawValue>> = serde_json::from_slice(&self.bytes)?;
        let raw = fields
            .get_mut("passes")
            .ok_or("expected the program's passes array")?;
        let mut passes: Vec<&RawValue> = serde_json::from_str(raw.get())?;
        passes.push(serde_json::from_slice(pass)?);
        *raw = to_raw_value(&passes)?;
        Self::normalized(&serde_json::to_vec(&fields)?)
    }
}

struct Revision {
    id: String,
    document: Document,
}

fn read(mut source: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source
        .by_ref()
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err("Studio JSON input exceeds 1 MiB".into());
    }
    Ok(bytes)
}

fn read_input(path: &Path) -> Result<Vec<u8>> {
    if path == Path::new("-") {
        read(io::stdin().lock())
    } else {
        read(fs::File::open(path)?)
    }
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn load(store: &Store, reference: &str) -> Result<Revision> {
    let id = store.lookup(TOOL, reference)?;
    let mut artifact = store.get(&id)?;
    if artifact.meta.kind != KIND {
        return Err("expected a BrushWorks Studio revision ID or its @name".into());
    }
    let bytes = read(fs::File::open(artifact.path())?)?;
    let program = Program::from_json(std::str::from_utf8(&bytes)?)?;
    store.touch(&mut artifact)?;
    Ok(Revision {
        id,
        document: Document { program, bytes },
    })
}

fn save(
    store: &Store,
    document: &Document,
    parent: Option<&str>,
    label: Option<&str>,
    flags: SaveRevision,
) -> CliResult {
    let sha = hash(&document.bytes);
    let mut spec = Spec::new(
        KIND,
        VERSION,
        json!({ "format": FORMAT, "program_sha256": sha, "branch": label }),
    );
    if let Some(id) = parent {
        spec = spec.input(Input::artifact("parent", id));
    }
    let id = spec.id()?;
    let opts = Options {
        name: flags.name,
        keep: flags.keep,
        ttl: None,
    };
    let saved = store.put(spec, &opts, |dir| {
        fs::write(dir.join(FILE), &document.bytes).map_err(|e| e.to_string())
    })?;
    if flags.json {
        println!(
            "{}",
            json!({
                "id": id, "parent": parent, "branch": label, "program_sha256": sha,
                "canvas": document.program.size(), "passes": document.program.pass_count(),
                "reused": saved.reused,
            })
        );
    } else {
        println!("{id}");
    }
    Ok(())
}

pub(super) fn run(command: Command) -> CliResult {
    let store = Store::open();
    match command {
        Command::Start {
            program,
            save: flags,
        } => {
            let document = Document::normalized(&read_input(&program)?)?;
            save(&store, &document, None, None, flags)
        }
        Command::Apply {
            parent,
            pass,
            save: flags,
        } => {
            let revision = load(&store, &parent)?;
            let document = revision.document.append_pass(&read_input(&pass)?)?;
            save(&store, &document, Some(&revision.id), None, flags)
        }
        Command::Branch {
            parent,
            label,
            save: flags,
        } => {
            if label.trim().is_empty()
                || label.chars().count() > 80
                || label.chars().any(char::is_control)
            {
                return Err("a branch label must contain 1 to 80 visible characters".into());
            }
            let revision = load(&store, &parent)?;
            save(
                &store,
                &revision.document,
                Some(&revision.id),
                Some(&label),
                flags,
            )
        }
    }
}
