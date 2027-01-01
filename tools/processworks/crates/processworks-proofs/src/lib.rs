//! Ties ProcessWorks' proofs to its code, so that neither can change without the other.
//!
//! - The model that the proofs are about is written from the Rust ([`models`]). Change the Rust and the model that is
//!   committed is no longer what it says: the check fails until `just processworks prove` has written the model again
//!   and the proofs hold of it.
//! - The few functions that are modelled by hand are quoted beside their models, and the quote has to be what the Rust
//!   says ([`quotes`]).
//! - `proofs/proved.json` has the digest of every file that the proof checker passed ([`Proved`]), and only the checker's
//!   pass writes it: a proof that was changed and not checked again is noticed everywhere, also where the checker itself
//!   isn't installed.
//! - Hundreds of examples are worked out by the Rust and by the model, and have to agree to the last bit.

mod cases;
pub mod checker;
pub mod strength;
pub mod translate;

use quote::ToTokens;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use translate::{Code, Result};

/// The files of `processworks/src/proved`, each after those that it uses.
pub const MODULES: &[&str] = &[
    "near", "balance", "split", "bracket", "linear", "phases", "rates", "curves", "activity",
    "cubic", "rule",
];

/// What is proved in the end: the theorems that docs/proofs.md explains.
pub const THEOREMS: &[&str] = &[
    "Classical.classical",
    "Balance.plant_balances",
    "Balance.no_atoms_made",
    "Balance.atoms_balance",
    "Balance.plant_entropy",
    "Split.one_split",
    "Phases.nothing_lost",
    "Phases.fractions_add_up",
    "Phases.same_fugacity",
    "Reactions.at_equilibrium",
    "Reactions.mass_action",
    "Curves.polynomial",
    "Curves.aly_lee",
    "Curves.exponential",
    "Curves.antoine",
    "Curves.wagner",
    "Curves.rackett",
    "Curves.density",
    "Curves.watson",
    "Curves.power",
    "Curves.offset",
    "Cubic.pressure_is_slope",
    "Cubic.code_pressure",
    "Cubic.volume_fits",
    "Cubic.fugacity_is_slope",
    "Cubic.code_fugacity",
    "Activity.activity_is_slope",
    "Activity.code_activity",
    "Dual.add_right",
    "Dual.sub_right",
    "Dual.mul_right",
    "Dual.plus_right",
    "Dual.scaled_right",
    "Dual.polynomial_right",
    "Dual.recip_right",
    "Dual.ln_right",
    "Dual.constant_right",
    "Dual.variable_right",
    "Bracket.root_found",
    "Bracket.root_near",
    "Linear.true_solution",
    "Rule.integrates",
    "Rule.gauss_passes",
    "Rule.step_passes",
    "Rule.stages_pass",
    "Rule.error_passes",
    "Rule.plain_passes",
    "Rule.order_conditions",
    "Rule.counts",
    "Rule.plain_is_steady",
];

pub fn tool() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .components()
        .fold(PathBuf::new(), |mut path, part| {
            match part {
                std::path::Component::ParentDir => drop(path.pop()),
                part => path.push(part),
            }
            path
        })
}

fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The name and the text of each of [`MODULES`].
pub fn sources() -> Result<Vec<(&'static str, String)>> {
    let source = |module: &&'static str| {
        let path = tool().join(format!("crates/processworks/src/proved/{module}.rs"));
        Ok((*module, read(&path)?))
    };
    MODULES.iter().map(source).collect()
}

/// What the proofs' generated files have to be for the code as it stands: their paths and their text.
pub fn models() -> Result<Vec<(PathBuf, String)>> {
    models_of(&sources()?)
}

/// The same for other texts of the modules.
pub fn models_of(source: &[(&str, String)]) -> Result<Vec<(PathBuf, String)>> {
    let code = Code::read(source)?;
    let mut files = Vec::new();
    for (i, module) in MODULES.iter().enumerate() {
        let name = module[..1].to_uppercase() + &module[1..];
        files.push((
            PathBuf::from(format!("src/Code/{name}.antt")),
            code.code(module)?,
        ));
        if i > 0 {
            files.push((
                PathBuf::from(format!("src/Meaning/{name}.antt")),
                code.meaning(module)?,
            ));
        }
    }
    files.push(("src/Cases.antt".into(), cases::cases(&code.names())));
    files.push(("src/Constants.antt".into(), cases::constants()));
    Ok(files)
}

/// What the checker passed, and when it did.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Proved {
    /// The commit of Rattle whose checker it was.
    pub checker: String,
    /// The axioms that each theorem rests on, beside the rules of the logic.
    pub theorems: BTreeMap<String, Vec<String>>,
    /// The SHA-256 of each file of the proofs.
    pub files: BTreeMap<String, String>,
}

impl Proved {
    pub fn path() -> PathBuf {
        tool().join("proofs/proved.json")
    }

    pub fn load() -> Result<Proved> {
        serde_json::from_str(&read(&Self::path())?).map_err(|e| format!("proved.json: {e}"))
    }
}

/// Every file of the proofs, with its text.
pub fn proofs() -> Result<BTreeMap<String, String>> {
    fn walk(folder: &Path, root: &Path, files: &mut BTreeMap<String, String>) -> Result<()> {
        let entries =
            std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                walk(&path, root, files)?;
            } else if path.extension().is_some_and(|e| e == "antt") {
                let name = path.strip_prefix(root).unwrap_or(&path).components();
                let name: Vec<_> = name.map(|c| c.as_os_str().to_string_lossy()).collect();
                files.insert(name.join("/"), read(&path)?);
            }
        }
        Ok(())
    }
    let (root, mut files) = (tool().join("proofs"), BTreeMap::new());
    walk(&root.join("src"), &root, &mut files)?;
    Ok(files)
}

pub fn digests(files: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let digest = |text: &str| {
        Sha256::digest(text.replace("\r\n", "\n"))
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    files
        .iter()
        .map(|(name, text)| (name.clone(), digest(text)))
        .collect()
}

const QUOTE: &str = "-- Modelled by hand from ";

/// The code of a function, without its comments and attributes
fn plain(signature: syn::Signature, block: syn::Block) -> String {
    format!(
        "{} {}",
        signature.to_token_stream(),
        block.to_token_stream()
    )
}

/// The functions and methods of a file that have this name
fn functions(file: syn::File, name: &str) -> Vec<String> {
    let mut found = Vec::new();
    for item in file.items {
        match item {
            syn::Item::Fn(f) if f.sig.ident == name => found.push(plain(f.sig, *f.block)),
            syn::Item::Impl(block) => {
                found.extend(block.items.into_iter().filter_map(|i| match i {
                    syn::ImplItem::Fn(f) if f.sig.ident == name => Some(plain(f.sig, f.block)),
                    _ => None,
                }))
            }
            _ => {}
        }
    }
    found
}

/// Hold the Rust that the proofs quote against the Rust that there is: how many functions are quoted.
///
/// A quote is a line `-- Modelled by hand from <file>:` and then the function, each line behind `--   `.
pub fn quotes(files: &BTreeMap<String, String>) -> Result<usize> {
    let mut count = 0;
    for (name, text) in files {
        let mut lines = text.lines().map(str::trim_start);
        while let Some(line) = lines.next() {
            let Some(path) = line.strip_prefix(QUOTE) else {
                continue;
            };
            let path = path.trim_end_matches(':');
            let quoted: Vec<_> = lines
                .by_ref()
                .map_while(|l| l.strip_prefix("--   ").or((l == "--").then_some("")))
                .collect();
            let wrong = |e: String| format!("{name}: the function quoted from {path}: {e}");
            let quoted: syn::ItemFn =
                syn::parse_str(&quoted.join("\n")).map_err(|e| wrong(e.to_string()))?;
            let source =
                syn::parse_file(&read(&tool().join("crates/processworks/src").join(path))?)
                    .map_err(|e| wrong(e.to_string()))?;
            let function = quoted.sig.ident.to_string();
            let there = functions(source, &function);
            if there.is_empty() {
                return Err(wrong(format!("there is no {function} any more")));
            }
            if !there.contains(&plain(quoted.sig, *quoted.block)) {
                return Err(wrong(format!(
                    "{function} has changed. Change the model below the quote, and the proofs that use it, to what the \
                     Rust does now, then the quote, then run `just processworks prove`"
                )));
            }
            count += 1;
        }
    }
    Ok(count)
}
