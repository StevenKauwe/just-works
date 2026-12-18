//! Opt-in revisions of normal BrushWorks programs. Storage belongs to the CLI, not the painter.

use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use brushworks_program::{Program, TARGET, render};
use clap::{Args, Subcommand};
use image::{ExtendedColorType, ImageEncoder, RgbImage, codecs::png::PngEncoder, imageops};
use jw_store::{Artifact, Input, Options, Spec, Store};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{CliResult, TOOL};

const KIND: &str = "brushworks.studio";
const FORMAT: &str = "brushworks-studio/1";
const FILE: &str = "program.json";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_BYTES: usize = 1024 * 1024;
const THUMBNAIL: u32 = 320;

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
    /// Replay a revision and write a PNG; leaves the program as saved.
    Render {
        /// A Studio artifact ID or @name.
        revision: String,
        /// Where to write a new PNG. An existing file is never overwritten.
        #[arg(long)]
        out: PathBuf,
        /// Fit the entire canvas inside 320 px, without upscaling.
        #[arg(long)]
        thumbnail: bool,
        /// Return the exact full-render pixels in x,y,width,height.
        #[arg(long, value_parser = parse_crop, conflicts_with = "thumbnail", value_name = "X,Y,W,H")]
        crop: Option<[u32; 4]>,
        /// Print the revision, image hash and dimensions as JSON.
        #[arg(long)]
        json: bool,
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

fn revision_id(id: &str) -> bool {
    id.starts_with("brushworks.studio:") && jw_store::is_id(id)
}

fn read_document(artifact: &Artifact, id: &str) -> Result<Vec<u8>> {
    let meta = &artifact.meta;
    if meta.id != id || meta.kind != KIND || meta.params["format"].as_str() != Some(FORMAT) {
        return Err("expected a BrushWorks Studio revision".into());
    }
    let valid_inputs = match meta.inputs.as_slice() {
        [] => true,
        [input] => {
            input.role == "parent"
                && input.id.as_deref().is_some_and(revision_id)
                && input.path.is_none()
                && input.sha256.is_none()
        }
        _ => false,
    };
    if !valid_inputs {
        return Err("invalid Studio parent metadata".into());
    }
    let mut spec = Spec::new(KIND, &meta.tool_version, meta.params.clone());
    spec.inputs.clone_from(&meta.inputs);
    if spec.id()? != id {
        return Err("Studio metadata does not match its revision ID".into());
    }
    let path = artifact.dir.join(FILE);
    if !fs::symlink_metadata(&path)?.is_file() {
        return Err("expected a regular Studio program file".into());
    }
    let bytes = read(fs::File::open(path)?)?;
    if meta.params["program_sha256"].as_str() != Some(hash(&bytes).as_str()) {
        return Err("Studio program does not match its revision hash".into());
    }
    Ok(bytes)
}

fn load(store: &Store, reference: &str) -> Result<Revision> {
    let id = store.lookup(TOOL, reference)?;
    if !revision_id(&id) {
        return Err("expected a BrushWorks Studio revision ID or its @name".into());
    }
    let mut artifact = store.get(&id)?;
    let bytes = read_document(&artifact, &id)?;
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
    if let Ok(existing) = store.get(&id) {
        read_document(&existing, &id)?;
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
        read_document(&saved.artifact, &id)?;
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

fn parse_crop(value: &str) -> std::result::Result<[u32; 4], String> {
    const ERROR: &str = "expected four nonnegative integers: x,y,width,height";
    value
        .split(',')
        .map(str::parse::<u32>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| ERROR.to_owned())?
        .try_into()
        .map_err(|_| ERROR.to_owned())
}

fn preview(
    revision: &Revision,
    out: &Path,
    thumbnail: bool,
    crop: Option<[u32; 4]>,
    json: bool,
) -> CliResult {
    let [w, h] = revision.document.program.size().map(|n| n as u32);
    let rect = crop.unwrap_or([0, 0, w, h]);
    let [x, y, cw, ch] = rect;
    if x >= w || y >= h || cw == 0 || ch == 0 || cw > w - x || ch > h - y {
        return Err("crop must fit inside the canvas with positive width and height".into());
    }
    let painted = render(&revision.document.program)?;
    let full = RgbImage::from_raw(w, h, painted.rgb).ok_or("invalid CPU image dimensions")?;
    let image = if crop.is_some() {
        imageops::crop_imm(&full, x, y, cw, ch).to_image()
    } else if thumbnail && w.max(h) > THUMBNAIL {
        let longer = w.max(h);
        let scale = |n: u32| ((n * THUMBNAIL + longer / 2) / longer).max(1);
        imageops::resize(&full, scale(w), scale(h), imageops::FilterType::Triangle)
    } else {
        full
    };
    let (width, height) = image.dimensions();
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(
        image.as_raw(),
        width,
        height,
        ExtendedColorType::Rgb8,
    )?;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out)?
        .write_all(&png)?;
    if json {
        println!(
            "{}",
            json!({
                "id": revision.id, "output": out, "view": if crop.is_some() { "crop" } else if thumbnail { "thumbnail" } else { "full" },
                "rect": rect, "pixel_size": [width, height], "sha256": hash(&png),
                "program_sha256": hash(&revision.document.bytes), "renderer": TARGET,
                "tool_version": VERSION, "strokes": painted.brushstrokes, "passes": painted.passes,
            })
        );
    } else {
        println!("{}", out.display());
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
            let mut value: Value = serde_json::from_slice(&revision.document.bytes)?;
            let pass: Value = serde_json::from_slice(&read_input(&pass)?)?;
            value
                .get_mut("passes")
                .and_then(Value::as_array_mut)
                .ok_or("expected the program's passes array")?
                .push(pass);
            let document = Document::normalized(&serde_json::to_vec(&value)?)?;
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
        Command::Render {
            revision,
            out,
            thumbnail,
            crop,
            json,
        } => {
            let revision = load(&store, &revision)?;
            preview(&revision, &out, thumbnail, crop, json)
        }
    }
}
