//! `jw affected`, which checks a change needs, and `jw ci`, which runs them (`just ci`). A check that passed on this
//! machine is not run again until something it depends on changes (passes.rs). The long checks load every core, so runs
//! take turns in the `check` lane of the machine's queue (docs/queue.md).

use crate::passes::{self, Passes};
use crate::tools::{self, Affected, Tool};
use crate::{Result, gate, git};
use jw_queue::Lane;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

/// Goes before every other check: it takes seconds, and most tools' checks start with a WebAssembly build.
const FORMAT: &str = "cargo fmt --all --check";

/// The git tree of the files on disk: tracked, changed and new ones, without those git ignores. They are read into an
/// index of its own, from nothing, so neither the user's index nor what it says to overlook plays a part.
pub fn tree() -> Result<String> {
    let listed = git(&[
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ])?;
    let mut paths = String::new();
    for path in listed.split('\0').filter(|p| !p.is_empty()) {
        if path.contains(char::REPLACEMENT_CHARACTER) {
            return Err(format!("{path}: the name is not UTF-8"));
        }
        match std::fs::symlink_metadata(path) {
            // A repository inside this one, whose files git doesn't list, or a folder where a file was.
            Ok(m) if m.is_dir() => {
                return Err(format!("git can't read the folder {path} as files"));
            }
            Ok(_) => {
                paths.push_str(path);
                paths.push('\0');
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{path}: {e}")),
        }
    }
    let index = std::env::temp_dir().join(format!("jw-ci-index-{}", std::process::id()));
    let _ = std::fs::remove_file(&index);
    let tree = git_given(
        &paths,
        &["update-index", "--add", "-z", "--stdin"],
        Some(&index),
    )
    .and_then(|_| git_given("", &["write-tree"], Some(&index)));
    let _ = std::fs::remove_file(&index);
    tree
}

/// Git given `input`, with `index` in place of the user's.
fn git_given(input: &str, args: &[&str], index: Option<&Path>) -> Result<String> {
    let wrong = |e: std::io::Error| format!("git {}: {e}", args[0]);
    let mut child = Command::new("git")
        .args(args)
        .envs(index.map(|i| ("GIT_INDEX_FILE", i)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(wrong)?;
    // Git may stop reading at the first path it refuses; its own message then says why.
    let sent = child
        .stdin
        .take()
        .expect("piped")
        .write_all(input.as_bytes());
    let out = child.wait_with_output().map_err(wrong)?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git {}: {}", args[0], why.trim()));
    }
    sent.map_err(wrong)?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The id git gives this text.
pub fn hash(text: &str) -> Result<String> {
    git_given(text, &["hash-object", "--stdin"], None)
}

/// What planning reads from the files on disk.
struct Workspace {
    tools: Vec<Tool>,
    crates: tools::Crates,
    lock: BTreeSet<tools::LockedPackage>,
}

impl Workspace {
    fn read() -> Result<Workspace> {
        let lock = std::fs::read_to_string("Cargo.lock").map_err(|e| format!("Cargo.lock: {e}"))?;
        let lock = tools::parse_lock(&lock)?;
        Ok(Workspace {
            tools: tools::load(Path::new("."))?,
            crates: tools::Crates::new(crate_folders()?, &lock),
            lock,
        })
    }

    /// What the difference between `from` (a commit or a tree) and `tree`, the files on disk, touches.
    fn since(&self, from: &str, tree: &str) -> Result<Affected> {
        // A moved file counts where it was as well as where it is.
        let diff = git(&[
            "diff-tree",
            "-r",
            "-z",
            "--name-only",
            "--no-renames",
            from,
            tree,
        ])?;
        let changed: Vec<String> = diff
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect();
        // With no Cargo.lock nothing was locked: every package in the new one has changed.
        let before = match git(&["show", &format!("{from}:Cargo.lock")]) {
            Ok(text) => tools::parse_lock(&text)?,
            Err(_) => BTreeSet::new(),
        };
        Ok(tools::affected(
            &self.tools,
            &self.crates,
            Some(&changed),
            &tools::lock_changes(&before, &self.lock),
        ))
    }
}

/// Each workspace crate's folder, relative to the root, by package name.
fn crate_folders() -> Result<BTreeMap<String, String>> {
    #[derive(serde::Deserialize)]
    struct Metadata {
        packages: Vec<Package>,
    }
    #[derive(serde::Deserialize)]
    struct Package {
        name: String,
        manifest_path: PathBuf,
    }
    let out = Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let meta: Metadata = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let root = Path::new(".").canonicalize().map_err(|e| e.to_string())?;
    meta.packages
        .into_iter()
        .map(|p| {
            let dir = p.manifest_path.parent().unwrap_or(&p.manifest_path);
            let rel = dir
                .strip_prefix(&root)
                .map_err(|_| format!("{} is outside the repository", dir.display()))?;
            Ok((p.name, rel.to_string_lossy().into_owned()))
        })
        .collect()
}

/// What the files on disk change since they left `base`: committed or not, and new files too. When that can't be
/// told (first push, force-push, a typo), everything, and it says so.
fn plan(base: &str) -> Result<Affected> {
    let workspace = Workspace::read()?;
    let from = git(&["merge-base", base, "HEAD"])
        .map_err(|_| format!("no commit in common with {base}"))
        .and_then(|fork| Ok((fork, tree()?)));
    match from {
        Ok((fork, tree)) => workspace.since(&fork, &tree),
        Err(why) => {
            eprintln!("jw: {why}, so every check is listed");
            Ok(Affected::all(&workspace.tools))
        }
    }
}

/// `jw affected`: the whole plan, whatever passed before.
pub fn affected(base: &str, all: bool, json: bool) -> Result {
    let a = if all {
        Affected::all(&tools::load(Path::new("."))?)
    } else {
        plan(base)?
    };
    if json {
        println!("{}", serde_json::to_string(&a).map_err(|e| e.to_string())?);
    } else {
        for check in a.checks() {
            println!("{check}");
        }
    }
    Ok(())
}

/// `just commits`: who made the commits since `base`. It takes a second and reads history, not files, so it runs first
/// and every time.
fn check_commits(base: &str) -> Result {
    let status = Command::new("just").args(["commits", base]).status();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err(format!(
            "ci failed; to run just this check again: just commits {base}"
        )),
        Err(e) => Err(format!("ci: just commits {base}: {e}")),
    }
}

/// `just ci` in `dir`, as if typed there. rustup sets these variables for this program. The commit names its own
/// compiler, and `just ci` takes a different RUST_ variable for a different setup, on which nothing has passed yet.
pub fn just_ci(dir: &Path) -> Command {
    let mut ci = Command::new("just");
    ci.arg("ci")
        .current_dir(dir)
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("RUST_RECURSION_COUNT");
    ci
}

/// A turn to run long checks. The same job is the same run on the same files: after an edit, a commit or a new main
/// there is something else to check, and another worktree is always another job.
fn turn(base: &str, fresh: bool, tree: &Result<String>) -> Result<jw_queue::Turn> {
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let commit = |name: &str| git(&["rev-parse", name]).unwrap_or_default();
    let (here, head, from) = (here.display(), commit("HEAD"), commit(base));
    let args = if fresh { " --fresh" } else { "" };
    let job = jw_queue::Job {
        tool: "just".into(),
        // Not the commit: what is there when its turn comes is what it checks.
        what: format!("ci {base}{args} in {here}"),
        key: format!("ci {base}{args} in {here}: {from} {head} {tree:?}"),
    };
    jw_queue::take(Lane::Check, job)
}

/// `jw ci`: every check a change since `base` needs, stopping at the first that fails. One that already passed, with
/// nothing it depends on changed since, is not run again, unless `fresh`. A pass is recorded on GitHub (gate.rs).
///
/// It takes its turn before the first long check it has to run, so a run with none never waits.
pub fn ci(base: &str, fresh: bool) -> Result {
    let began = Instant::now();
    check_commits(base)?;
    let mut now = tree();
    let start = gate::start(&now);
    let mut steady = true;
    let mut plan = plan(base)?.checks();
    if plan.is_empty() {
        println!("ci: nothing to check since {base}");
    } else {
        plan.insert(0, FORMAT.to_owned());
        println!("ci: to pass\n{}", plan.join("\n"));
    }
    let passes = Passes::open(&tools::load(Path::new("."))?);
    if let Err(why) = &passes {
        println!("ci: every check runs, and no pass is remembered: {why}");
    }
    let passes = passes.ok();
    let (mut ran, mut earlier, mut times) = (Vec::new(), Vec::new(), Vec::new());
    let mut held = None;
    for (i, check) in plan.iter().enumerate() {
        let passed = match (&passes, &now) {
            (Some(passes), Ok(tree)) if !fresh => earlier_pass(passes, check, tree),
            _ => None,
        };
        if let Some((_, ago)) = passed {
            println!(
                "ci: not run again: {check} (passed {ago} ago, and nothing it depends on has changed since)"
            );
            times.push(format!("not run again, passed {ago} ago  {check}"));
            earlier.push(check.as_str());
            continue;
        }
        if held.is_none() && passes::remembered(check) {
            let turn = turn(base, fresh, &now)?;
            if turn.waited {
                // The files, main, the passes and this program itself may have changed meanwhile: nothing read so far
                // counts. A new run, inside this turn, reads it all again and is the one that reports and records.
                println!("ci: its turn has come: starting over with the files as they are now");
                let again = just_ci(Path::new("."))
                    .arg(base)
                    .args(fresh.then_some("--fresh"))
                    .env(jw_queue::HELD, jw_queue::held_with(Lane::Check))
                    .status()
                    .map_err(|e| format!("just ci: {e}"))?;
                return if again.success() {
                    Ok(())
                } else {
                    Err("ci failed, as said above".into())
                };
            }
            held = Some(turn);
        }
        println!("== {check}");
        let started = Instant::now();
        let mut words = check.split(' ');
        let mut command = Command::new(words.next().unwrap_or_default());
        command.args(words);
        if held.is_some() {
            command.env(jw_queue::HELD, jw_queue::held_with(Lane::Check));
        }
        let status = command.status();
        if !status.as_ref().is_ok_and(|s| s.success()) {
            // It can fail on what it passed on before, so that pass says nothing.
            if let (Some(passes), Ok(tree)) = (&passes, &now) {
                while let Some((pass, _)) = earlier_pass(passes, check, tree) {
                    if let Err(e) = std::fs::remove_file(&pass)
                        && e.kind() != std::io::ErrorKind::NotFound
                    {
                        eprintln!("ci: remove {} by hand: {e}", pass.display());
                        break;
                    }
                }
            }
            for left in &plan[i + 1..] {
                eprintln!("ci: not run: {left}");
            }
            if let Err(e) = status {
                eprintln!("ci: {check}: {e}");
            }
            return Err(format!("ci failed; to run just this check again: {check}"));
        }
        let after = tree();
        if let (Some(passes), Ok(tree)) = (&passes, &now)
            && after.as_ref() == Ok(tree)
            && let Err(why) = passes.add(check, tree)
        {
            println!("ci: this pass is not remembered: {why}");
        }
        steady &= after == now;
        now = after;
        times.push(format!("{}s  {check}", started.elapsed().as_secs()));
        ran.push(check.as_str());
    }
    drop(held);
    if !plan.is_empty() {
        println!("ci: passed\n{}", times.join("\n"));
    }
    gate::record(&gate::Passed {
        base,
        start,
        steady,
        seconds: began.elapsed().as_secs(),
        ran,
        earlier,
    });
    Ok(())
}

/// A pass of `check` from which nothing it depends on has changed up to `tree`, the files on disk, and how long ago it
/// was. Whatever can't be read is no pass.
fn earlier_pass(passes: &Passes, check: &str, tree: &str) -> Option<(PathBuf, String)> {
    let known = passes.of(check);
    if known.is_empty() {
        return None;
    }
    let workspace = Workspace::read().ok()?;
    known.into_iter().find_map(|pass| {
        let touched = workspace.since(&pass.tree, tree).ok()?.checks();
        (!touched.iter().any(|c| c == check)).then(|| (pass.path.clone(), pass.ago()))
    })
}
