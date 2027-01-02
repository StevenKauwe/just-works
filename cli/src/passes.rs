//! The passes `just ci` remembers: which git tree a check passed on, in `jw-ci/` in the clone's git folder, so its
//! worktrees share them. Each is an empty file, `jw-ci/<check>/<setup>-<tree>`, last written when the check passed:
//! two runs at once can neither damage nor lose one, and a file by any other name is no pass.
//!
//! What a check depends on is not written down here: `jw affected` says it (tools.rs), by the difference between that
//! tree and the files on disk.

use crate::tools::Tool;
use crate::{Result, git};
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// How many passes of a check are kept, the newest: some for each worktree in use.
const KEEP: usize = 10;

/// The checks worth remembering are the long ones, a tool's and the CLI's. The others (formatting, `just privacy`,
/// `just deps`) take seconds, so they don't wait for a turn either (ci.rs), and read more than `jw affected` lists them
/// for: every file, or the crate registry.
pub fn remembered(check: &str) -> bool {
    check == "just check-cli" || (check.starts_with("just ") && check.ends_with(" check"))
}

pub struct Passes {
    dir: PathBuf,
    setup: String,
}

pub struct Pass {
    pub path: PathBuf,
    pub tree: String,
    at: SystemTime,
}

impl Pass {
    pub fn ago(&self) -> String {
        ago(self.at)
    }
}

/// How long ago that was, for people: `5m`, `2h05m`, `3d`.
pub fn ago(at: SystemTime) -> String {
    let minutes = at.elapsed().unwrap_or_default().as_secs() / 60;
    match minutes {
        0..60 => format!("{minutes}m"),
        60..1440 => format!("{}h{:02}m", minutes / 60, minutes % 60),
        _ => format!("{}d", minutes / 1440),
    }
}

impl Passes {
    pub fn open(tools: &[Tool]) -> Result<Passes> {
        let git_dir = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
        Ok(Passes {
            dir: Path::new(&git_dir).join("jw-ci"),
            setup: setup(tools)?,
        })
    }

    fn folder(&self, check: &str) -> PathBuf {
        self.dir.join(check.replace(' ', "-"))
    }

    /// The passes of `check` on this setup, newest first.
    pub fn of(&self, check: &str) -> Vec<Pass> {
        let mut passes = Vec::new();
        if !remembered(check) {
            return passes;
        }
        for entry in std::fs::read_dir(self.folder(check)).into_iter().flatten() {
            let Ok(entry) = entry else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some((setup, tree)) = name.split_once('-') else {
                continue;
            };
            let is_id = tree.len() >= 40 && tree.bytes().all(|b| b.is_ascii_hexdigit());
            let Ok(at) = entry.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            if setup == self.setup && is_id {
                passes.push(Pass {
                    path: entry.path(),
                    tree: tree.to_owned(),
                    at,
                });
            }
        }
        passes.sort_by_key(|p| std::cmp::Reverse(p.at));
        passes
    }

    /// Remember that `check` just passed on `tree`, and forget its oldest passes.
    pub fn add(&self, check: &str, tree: &str) -> Result {
        if !remembered(check) {
            return Ok(());
        }
        let folder = self.folder(check);
        std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::File::create(folder.join(format!("{}-{tree}", self.setup))))
            .and_then(|file| file.set_modified(SystemTime::now()))
            .map_err(|e| format!("{}: {e}", folder.display()))?;
        let mut all: Vec<_> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        all.sort();
        for (_, old) in all.iter().rev().skip(KEEP) {
            // Another run may have removed it first.
            let _ = std::fs::remove_file(old);
        }
        Ok(())
    }
}

/// Variables that change what a check builds or runs, by how their names begin: cargo's, rustc's, the C compiler's and
/// linker's, those of the programs checks run, the tools' own test switches, and the language and time zone.
const VARIABLES: [&str; 28] = [
    "CARGO",
    "RUST",
    "CC",
    "CXX",
    "CFLAGS",
    "CPPFLAGS",
    "LDFLAGS",
    "AR",
    "TARGET_",
    "HOST_",
    "SDKROOT",
    "DEVELOPER_DIR",
    "MACOSX_",
    "PKG_CONFIG",
    "NODE_",
    "NPM_",
    "npm_",
    "PYTHON",
    "WGPU_",
    "JUST_",
    "JW_",
    "SPEECHWORKS_",
    "BROWSERTABICL_",
    "OIL_",
    "WAVO_",
    "LANG",
    "LC_",
    "TZ",
];

/// Of those, the ones that say nothing about a check: what `cargo run` sets for this program itself, which differs from
/// worktree to worktree, and which lanes of the queue this runs in.
const OWN_VARIABLES: [&str; 3] = ["CARGO_MANIFEST_", "CARGO_PKG_", jw_queue::HELD];

/// What besides the repository's files decides whether a check passes, as one id: the system and processor, the
/// versions of the programs checks run, the variables above, and cargo's settings outside the repository. A pass
/// counts only where all of it is the same.
fn setup(tools: &[Tool]) -> Result<String> {
    let mut all = String::new();
    let mut said = |program: &str, args: &[&str]| {
        // A program that isn't there, or doesn't know --version, says so the same way each time.
        let out = Command::new(program).args(args).output();
        let _ = match out {
            Ok(o) => writeln!(
                all,
                "{program}: {:?} {:?}",
                o.stdout.escape_ascii().to_string(),
                o.stderr.escape_ascii().to_string()
            ),
            Err(e) => writeln!(all, "{program}: {e}"),
        };
    };
    said("uname", &["-mrs"]);
    said("rustc", &["-vV"]);
    let always = ["cc", "just", "node", "wasm-bindgen"];
    let own = tools.iter().flat_map(|t| &t.programs).map(String::as_str);
    for program in always.into_iter().chain(own).collect::<BTreeSet<_>>() {
        said(program, &["--version"]);
    }
    let variables: BTreeSet<_> = std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v))
        .filter(|(k, _)| VARIABLES.iter().any(|p| k.starts_with(p)))
        .filter(|(k, _)| !OWN_VARIABLES.iter().any(|p| k.starts_with(p)))
        .collect();
    let _ = writeln!(all, "{variables:?}");
    // Cargo reads its settings in every folder above, and in its own.
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let above = here.ancestors().skip(1).map(|dir| dir.join(".cargo"));
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from);
    let folders: BTreeSet<PathBuf> = above.chain(home).collect();
    for file in ["config.toml", "config"] {
        for path in folders.iter().map(|f| f.join(file)) {
            if let Ok(text) = std::fs::read(&path) {
                let _ = writeln!(all, "{} {}", path.display(), text.escape_ascii());
            }
        }
    }
    crate::ci::hash(&all)
}
