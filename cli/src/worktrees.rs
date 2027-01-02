//! `jw worktrees`: this clone's worktrees, which of them are finished, and with `--apply` their removal. Finished means
//! that no work would be lost and nobody seems to be at work there; whatever can't be read keeps a worktree. Git has the
//! last word: it removes without `--force` and `-D`. Nothing shows a session that has only read files so far.

use crate::{Result, gate, git, passes};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Folders and files git ignores here that a build or a download makes again, besides `pkg` and `pkg-*`. Any other
/// ignored file keeps its worktree: nothing else has it.
const OUTPUT: [&str; 8] = [
    "target",
    "_site",
    "dist",
    "node_modules",
    "models",
    "test-results",
    "__pycache__",
    ".DS_Store",
];

/// What git leaves in a worktree's git folder while it is in the middle of something.
const UNDER_WAY: [&str; 6] = [
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "BISECT_LOG",
    "rebase-merge",
    "rebase-apply",
];

/// A worktree as `git worktree list` has it.
pub struct Worktree {
    pub path: PathBuf,
    /// None when no branch is checked out.
    branch: Option<String>,
    locked: bool,
    gone: bool,
}

/// Every worktree of the clone `dir` is in, the main checkout first.
pub fn all(dir: &Path) -> Result<Vec<Worktree>> {
    let text = git_in(dir, &["worktree", "list", "--porcelain", "-z"])?;
    let worktrees = text.split("\0\0").filter_map(|record| {
        let of = |name: &str| {
            let mut lines = record
                .split('\0')
                .map(|l| l.split_once(' ').unwrap_or((l, "")));
            lines.find(|(key, _)| *key == name).map(|(_, value)| value)
        };
        Some(Worktree {
            path: of("worktree")?.into(),
            branch: of("branch").map(|b| b.strip_prefix("refs/heads/").unwrap_or(b).to_owned()),
            locked: of("locked").is_some(),
            gone: of("prunable").is_some(),
        })
    });
    Ok(worktrees.collect())
}

/// Git in `dir`, without the index refresh that `git status` would otherwise write there.
fn git_in(dir: &Path, args: &[&str]) -> Result<String> {
    let dir = dir.to_str().ok_or("its path is not UTF-8")?;
    git(&[&["--no-optional-locks", "-C", dir], args].concat())
}

#[derive(Serialize)]
struct Row {
    path: PathBuf,
    branch: Option<String>,
    finished: bool,
    /// Why it is kept: empty when it is finished.
    keep: Vec<String>,
    /// What its build output takes on disk.
    build_bytes: u64,
    /// When something was last committed, checked out or built there, in seconds since 1970.
    last_used: Option<u64>,
    removed: bool,
    /// What git refused.
    problem: Option<String>,
}

/// List the worktrees and, with `apply`, remove the finished ones.
pub fn worktrees(apply: bool, json: bool) -> Result {
    let fetch = [
        "fetch",
        "--quiet",
        "--no-write-fetch-head",
        "origin",
        "main",
    ];
    let main = git(&fetch).and_then(|_| git(&["rev-parse", "refs/remotes/origin/main"]));
    if let Err(why) = &main {
        eprintln!("jw: main couldn't be fetched, so no worktree counts as finished: {why}");
    }
    let main = main.ok();
    let mut rows = Vec::new();
    for (i, w) in all(Path::new("."))?.into_iter().enumerate() {
        let (keep, output) = look(&w, i == 0, main.as_deref());
        let (build_bytes, built) = size(&output);
        let last_used = head_log(&w.path).max(built);
        if !json {
            print(&w, &keep, build_bytes, last_used);
        }
        rows.push(Row {
            path: w.path,
            branch: w.branch,
            finished: keep.is_empty(),
            keep,
            build_bytes,
            last_used: last_used
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs()),
            removed: false,
            problem: None,
        });
    }
    let finished = rows.iter_mut().filter(|r| r.finished);
    if apply {
        for row in finished {
            remove(row, main.as_deref());
            if !json {
                println!("{}", outcome(row));
            }
        }
    } else if !json {
        let (n, bytes) = finished.fold((0, 0), |(n, bytes), r| (n + 1, bytes + r.build_bytes));
        println!(
            "{n} finished, with {} of build output{}",
            jw_store::human(bytes),
            if n > 0 {
                ": `just worktrees --apply` removes them and their local branches"
            } else {
                ""
            }
        );
        println!(
            "to free only the build of one that is kept: `cargo clean` there, when nothing is building in it"
        );
    }
    if json {
        let text = serde_json::to_string(&rows).map_err(|e| e.to_string())?;
        println!("{text}");
    }
    match rows.iter().filter(|r| r.problem.is_some()).count() {
        0 => Ok(()),
        n => Err(format!("git refused something for {n} worktree(s)")),
    }
}

/// What came of removing a worktree.
fn outcome(row: &Row) -> String {
    let path = row.path.display();
    match (&row.problem, row.removed) {
        (None, true) => format!("removed {path}"),
        (None, false) => format!("kept {path} after all: {}", row.keep.join("; ")),
        (Some(why), true) => format!("removed {path}, but not its branch: {why}"),
        (Some(why), false) => format!("not removed: {path}: {why}"),
    }
}

fn print(w: &Worktree, keep: &[String], bytes: u64, last_used: Option<SystemTime>) {
    println!(
        "{:<8} {:>8}  used {:>7}  {}  ({})",
        if keep.is_empty() { "finished" } else { "keep" },
        jw_store::human(bytes),
        last_used.map_or("unknown".into(), |t| format!("{} ago", passes::ago(t))),
        w.path.display(),
        w.branch.as_deref().unwrap_or("no branch")
    );
    if !keep.is_empty() {
        println!("          {}", keep.join("; "));
    }
}

/// Look at a finished worktree once more, since someone may have started there meanwhile, then let git remove it and
/// its branch.
fn remove(row: &mut Row, main: Option<&str>) {
    let again = all(Path::new(".")).map(|now| {
        now.into_iter()
            .find(|w| w.path == row.path && w.branch == row.branch)
            .map_or(vec!["it has changed".into()], |w| look(&w, false, main).0)
    });
    row.keep = again.unwrap_or_else(|why| vec![why]);
    row.finished = row.keep.is_empty();
    if !row.finished {
        return;
    }
    let path = row.path.to_string_lossy();
    let removed = git(&["worktree", "remove", &path]);
    row.removed = removed.is_ok();
    let gone = removed.and_then(|_| match &row.branch {
        // Without git's advice to use -D.
        Some(branch) => git(&[
            "-c",
            "advice.forceDeleteBranch=false",
            "branch",
            "--quiet",
            "-d",
            "--",
            branch,
        ]),
        None => Ok(String::new()),
    });
    row.problem = gone.err();
}

/// Why a worktree is kept, nothing when it is finished, and its build output.
fn look(w: &Worktree, main_checkout: bool, main: Option<&str>) -> (Vec<String>, Vec<PathBuf>) {
    let mut keep = Vec::new();
    if w.gone {
        keep.push("its folder is gone: `git worktree prune` forgets it".into());
        return (keep, Vec::new());
    }
    if main_checkout {
        keep.push("the main checkout".into());
    }
    if w.locked {
        keep.push("locked".into());
    }
    let mut output = Vec::new();
    let all = [
        in_use(w),
        files(w, &mut output),
        commits(w, main),
        stashes(w),
    ];
    for part in all {
        keep.extend(part.unwrap_or_else(|why| vec![why]));
    }
    // Said only of one that nothing else keeps: most of the others have work to show.
    if keep.is_empty() {
        match committed_here(w) {
            Ok(true) => {}
            Ok(false) => keep.push("nothing of its own yet".into()),
            Err(why) => keep.push(why),
        }
    }
    (keep, output)
}

/// Whether it is where this runs, what `just merge` keeps, or the folder of a job in the queue.
fn in_use(w: &Worktree) -> Result<Vec<String>> {
    let real = |path: &Path| {
        path.canonicalize()
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    let path = real(&w.path)?;
    let mut keep = Vec::new();
    if real(Path::new("."))?.starts_with(&path) {
        keep.push("you are in it".into());
    }
    if real(Path::new(&gate::merge_folder()?)).is_ok_and(|merge| merge == path) {
        keep.push("`just merge` keeps it".into());
    }
    for job in jw_queue::Queue::open().status()? {
        let (lane, ticket) = (job.lane, job.ticket);
        match job.folder {
            Some(folder) if !folder.starts_with(&path) => {}
            Some(_) => keep.push(format!("job #{ticket} in the {lane} lane is from here")),
            None => keep.push(format!(
                "job #{ticket} in the {lane} lane doesn't say where it is from"
            )),
        }
    }
    Ok(keep)
}

/// The files no commit has. Build output goes to `output` instead.
fn files(w: &Worktree, output: &mut Vec<PathBuf>) -> Result<Vec<String>> {
    // Every option, since a setting can turn each of them off.
    let status = git_in(
        &w.path,
        &[
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            "--untracked-files=normal",
            "--ignored=matching",
            "--ignore-submodules=none",
        ],
    )?;
    let mut keep = Vec::new();
    let mut changed = 0;
    for entry in status.split('\0').filter(|e| !e.is_empty()) {
        let Some(path) = entry.strip_prefix("!! ") else {
            changed += 1;
            continue;
        };
        let name = path.trim_end_matches('/').rsplit('/').next();
        let name = name.unwrap_or_default();
        if OUTPUT.contains(&name) || name == "pkg" || name.starts_with("pkg-") {
            output.push(w.path.join(path));
        } else {
            keep.push(format!("{path} is ignored by git, but not build output"));
        }
    }
    if changed > 0 {
        keep.insert(0, format!("{changed} uncommitted change(s)"));
    }
    // `git update-index --assume-unchanged` (lower case) and `--skip-worktree` (S) hide edits from `git status`.
    let listed = git_in(&w.path, &["ls-files", "-v", "-z"])?;
    let hidden = |f: &&str| f.starts_with(|c: char| c == 'S' || c.is_ascii_lowercase());
    if let Some(file) = listed.split('\0').find(hidden) {
        keep.push(format!("git is told to overlook changes to {}", &file[2..]));
    }
    Ok(keep)
}

/// The commits main doesn't have, and whether git is in the middle of making some.
fn commits(w: &Worktree, main: Option<&str>) -> Result<Vec<String>> {
    let mut keep = Vec::new();
    let folder = PathBuf::from(git_in(&w.path, &["rev-parse", "--absolute-git-dir"])?);
    if let Some(what) = UNDER_WAY.iter().find(|f| folder.join(f).exists()) {
        keep.push(format!("git is in the middle of something ({what})"));
    }
    let Some(main) = main else {
        keep.push("main couldn't be fetched".into());
        return Ok(keep);
    };
    let count = |without: &str| git_in(&w.path, &["rev-list", "--count", "HEAD", "--not", without]);
    let ahead = count(main)?;
    if ahead != "0" {
        keep.push(match count("--remotes")?.as_str() {
            "0" => format!("{ahead} commit(s) not in main, all pushed"),
            unpushed => format!("{ahead} commit(s) not in main, {unpushed} not pushed"),
        });
    }
    Ok(keep)
}

/// Stashes are the clone's, but each says which branch it was made on.
fn stashes(w: &Worktree) -> Result<Vec<String>> {
    let from = format!("{}: ", w.branch.as_deref().unwrap_or("(no branch)"));
    let list = git_in(&w.path, &["stash", "list", "--format=%gs"])?;
    let here = |said: &&str| {
        let on = said.strip_prefix("WIP on ").or(said.strip_prefix("On "));
        on.is_some_and(|on| on.starts_with(&from))
    };
    let n = list.lines().filter(here).count();
    Ok((n > 0)
        .then(|| format!("{n} stash(es)"))
        .into_iter()
        .collect())
}

/// Whether its head was committed in this worktree and on this branch. A branch that was only just made is in main as
/// well, whatever it was made from, and somebody may be about to work on it. Git's logs tell: the worktree's own of its
/// HEAD, and the branch's.
fn committed_here(w: &Worktree) -> Result<bool> {
    let head = git_in(&w.path, &["rev-parse", "HEAD"])?;
    let made_in = |log: &str| -> Result<bool> {
        let log = git_in(&w.path, &["reflog", "show", "--format=%H %gs", log, "--"])?;
        let moves: Vec<_> = log
            .lines()
            .map(|l| l.split_once(' ').unwrap_or((l, "")))
            .collect();
        // Newest first, so the one after is what it moved from.
        Ok(moves.windows(2).any(|pair| {
            let ((to, how), (from, _)) = (pair[0], pair[1]);
            to == head && from != head && makes_a_commit(how)
        }))
    };
    Ok(made_in("HEAD")?
        && match &w.branch {
            Some(branch) => made_in(&format!("refs/heads/{branch}"))?,
            None => true,
        })
}

/// Whether what git's log says moved a branch also made the commit it moved to, unlike a checkout, a reset or a
/// fast-forward.
fn makes_a_commit(how: &str) -> bool {
    let made = ["commit", "cherry-pick", "revert", "rebase"];
    how.contains("Merge made by")
        || made.iter().any(|m| how.starts_with(m)) && !how.starts_with("rebase (start)")
}

/// When HEAD last moved there.
fn head_log(worktree: &Path) -> Option<SystemTime> {
    let folder = git_in(worktree, &["rev-parse", "--absolute-git-dir"]).ok()?;
    let log = Path::new(&folder).join("logs/HEAD");
    log.metadata().ok()?.modified().ok()
}

/// What these take on disk, and their newest change. A file with several names, as cargo makes them, counts once.
fn size(paths: &[PathBuf]) -> (u64, Option<SystemTime>) {
    let (mut bytes, mut newest, mut seen) = (0, None, HashSet::new());
    let mut left = paths.to_vec();
    while let Some(path) = left.pop() {
        // A build that is running removes files meanwhile.
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        newest = newest.max(meta.modified().ok());
        if meta.is_dir() {
            left.extend(
                path.read_dir()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path()),
            );
        } else {
            bytes += on_disk(&meta, &mut seen);
        }
    }
    (bytes, newest)
}

#[cfg(unix)]
fn on_disk(meta: &std::fs::Metadata, seen: &mut HashSet<(u64, u64)>) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let first = meta.nlink() == 1 || seen.insert((meta.dev(), meta.ino()));
    if first { meta.blocks() * 512 } else { 0 }
}

#[cfg(not(unix))]
fn on_disk(meta: &std::fs::Metadata, _: &mut HashSet<(u64, u64)>) -> u64 {
    meta.len()
}
