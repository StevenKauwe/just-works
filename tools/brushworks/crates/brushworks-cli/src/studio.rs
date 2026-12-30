//! Opt-in revisions of normal BrushWorks programs. Storage belongs to the CLI, not the painter.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use brushworks_program::Program;
use clap::{Args, Subcommand};
use jw_store::{Artifact, Input, Options, Spec, Store};
use serde_json::{
    json,
    value::{RawValue, to_raw_value},
};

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

pub(super) fn is_revision(id: &str) -> bool {
    id.split_once(':').is_some_and(|(kind, _)| kind == KIND)
}

fn verified_snapshot(artifact: &Artifact, id: &str) -> Result<Vec<u8>> {
    let meta = &artifact.meta;
    // Rebuild the store ID with the recording version. Studio has at most one
    // parent reference. Never read a path supplied by a manifest or require
    // the parent to still exist.
    let parent_ok = match meta.inputs.as_slice() {
        [] => true,
        [parent] => {
            parent.role == "parent"
                && parent
                    .id
                    .as_deref()
                    .is_some_and(|p| is_revision(p) && jw_store::is_id(p))
                && parent.path.is_none()
                && parent.sha256.is_none()
        }
        _ => false,
    };
    let mut spec = Spec::new(KIND, &meta.tool_version, meta.params.clone());
    spec.inputs.clone_from(&meta.inputs);
    if meta.id != id
        || meta.tool != TOOL
        || meta.kind != KIND
        || meta.params["format"].as_str() != Some(FORMAT)
        || !parent_ok
        || spec.id()? != id
    {
        return Err(format!("invalid metadata for BrushWorks Studio revision {id}").into());
    }
    let path = artifact.dir.join(FILE);
    let bytes = read(fs::File::open(path).map_err(|error| format!("{id} {FILE}: {error}"))?)?;
    let actual = jw_store::sha256_hex(&bytes);
    if meta.params["program_sha256"].as_str() != Some(actual.as_str()) {
        return Err(format!("Studio program does not match its revision hash ({id})").into());
    }
    Ok(bytes)
}

fn read_document(artifact: &Artifact, id: &str) -> Result<Document> {
    let bytes = verified_snapshot(artifact, id)?;
    let program = Program::from_json(std::str::from_utf8(&bytes)?)?;
    Ok(Document { program, bytes })
}

/// Studio revisions are also accepted by the ordinary program verbs.
pub(super) fn artifact_program(artifact: &Artifact, id: &str) -> Result<Option<Program>> {
    if is_revision(id) || artifact.meta.kind == KIND {
        Ok(Some(read_document(artifact, id)?.program))
    } else {
        Ok(None)
    }
}

fn check_reuse(artifact: &Artifact, id: &str, expected: &[u8]) -> Result<()> {
    if verified_snapshot(artifact, id)?.as_slice() != expected {
        return Err(format!("stored Studio revision {id} differs from the program to save").into());
    }
    Ok(())
}

fn load(store: &Store, reference: &str) -> Result<Revision> {
    let id = store.lookup(TOOL, reference)?;
    let mut artifact = store.get(&id)?;
    if artifact.meta.kind != KIND {
        return Err("expected a BrushWorks Studio revision ID or its @name".into());
    }
    let document = read_document(&artifact, &id)?;
    store.touch(&mut artifact)?;
    Ok(Revision { id, document })
}

fn save(
    store: &Store,
    document: &Document,
    parent: Option<&str>,
    label: Option<&str>,
    flags: SaveRevision,
) -> CliResult {
    let sha = jw_store::sha256_hex(&document.bytes);
    let mut spec = Spec::new(
        KIND,
        VERSION,
        json!({ "format": FORMAT, "program_sha256": sha, "branch": label }),
    );
    if let Some(id) = parent {
        spec = spec.input(Input::artifact("parent", id));
    }
    let id = spec.id()?;
    // Do not move an alias or protect an already stored copy that cannot replay.
    if let Ok(existing) = store.get(&id) {
        check_reuse(&existing, &id, &document.bytes)?;
    }
    let opts = Options {
        name: flags.name,
        keep: flags.keep,
        ttl: None,
    };
    let saved = store.put(spec, &opts, |dir| {
        fs::write(dir.join(FILE), &document.bytes).map_err(|e| e.to_string())
    })?;
    if saved.reused {
        check_reuse(&saved.artifact, &id, &document.bytes)?;
    }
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
