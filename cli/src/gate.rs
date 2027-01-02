//! The merge rule, made checkable while GitHub Actions is off. A passing `just ci` is recorded on GitHub as the commit
//! status `ci/local`, and `jw merge` merges only a commit that has it and contains main: a pull request's head, or
//! several pull requests merged together. A record among people with write access, not a security boundary: any of them
//! can post a status, or merge without this.
//!
//! Both work on the repository they are run in, through `gh api` (REST only) and git.

use crate::ci::{just_ci, tree};
use crate::{Result, git};
use serde_json::Value;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub(crate) const CONTEXT: &str = "ci/local";
const BASE: &str = "origin/main";

/// Fail, naming one, when the files in `tree` are not exactly those of `commit`.
fn same_files(commit: &str, tree: &Result<String>) -> Result {
    let tree = tree.as_ref().map_err(Clone::clone)?;
    let differ = git(&["diff-tree", "-r", "--name-only", commit, tree])?;
    match differ.lines().next() {
        None => Ok(()),
        Some(file) => Err(format!("{file} is not as committed")),
    }
}

/// `owner/name`: the last two parts of origin's URL, however it is written.
fn repo() -> Result<String> {
    let url = git(&["remote", "get-url", "origin"])?;
    let path = url.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = path.rsplit(['/', ':']).filter(|p| !p.is_empty());
    match (parts.next(), parts.next()) {
        (Some(name), Some(owner)) => Ok(format!("{owner}/{name}")),
        _ => Err(format!("origin's URL names no repository: {url}")),
    }
}

/// One REST call, `path` being under `repos/<owner>/<name>/`, or empty for the repository itself.
pub(crate) fn api(method: &str, path: &str, fields: &[(&str, &str)]) -> Result<Value> {
    call(method, path, fields, None)
}

/// A REST call with a JSON body.
pub(crate) fn send(method: &str, path: &str, body: &Value) -> Result<Value> {
    call(method, path, &[], Some(body))
}

fn call(method: &str, path: &str, fields: &[(&str, &str)], body: Option<&Value>) -> Result<Value> {
    let mut url = format!("repos/{}", repo()?);
    if !path.is_empty() {
        url = format!("{url}/{path}");
    }
    let mut cmd = Command::new("gh");
    cmd.args(["api", "-X", method, &url]);
    for (key, value) in fields {
        cmd.args(["-f", &format!("{key}={value}")]);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if body.is_some() {
        cmd.args(["--input", "-"]).stdin(Stdio::piped());
    }
    let mut run = || {
        let mut child = cmd.spawn()?;
        if let (Some(body), Some(mut stdin)) = (body, child.stdin.take()) {
            // A gh that failed before reading says why on stderr, which matters more.
            let _ = stdin.write_all(body.to_string().as_bytes());
        }
        child.wait_with_output()
    };
    let out = run().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "gh is not installed (https://cli.github.com)".into(),
        _ => format!("gh: {e}"),
    })?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        // gh exits 4 when it has no credentials.
        return Err(if out.status.code() == Some(4) {
            "gh is not signed in (run `gh auth login`)".into()
        } else {
            why.trim().replace('\n', " ")
        });
    }
    // Some writes are answered with no body.
    if out.stdout.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("gh api {path}: {e}"))
}

fn text<'a>(value: &'a Value, pointer: &str) -> Result<&'a str> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("GitHub's answer has no {pointer}"))
}

fn short(sha: &str) -> &str {
    sha.get(..10).unwrap_or(sha)
}

/// The commit a run of `just ci` is about to check, `tree` being the files on disk, or why it checks no commit.
pub fn start(tree: &Result<String>) -> Result<String> {
    let head = git(&["rev-parse", "HEAD"])?;
    match same_files(&head, tree) {
        Ok(()) => Ok(head),
        Err(why) => Err(format!(
            "when the run began, {why} (commit, push, run `just ci` again)"
        )),
    }
}

/// What a run of `just ci` that passed did.
pub struct Passed<'a> {
    pub base: &'a str,
    /// What `start` said before the checks.
    pub start: Result<String>,
    /// Whether the files on disk were the same before and after every check.
    pub steady: bool,
    pub seconds: u64,
    /// The checks that ran, and those not run again since they had passed on the same inputs.
    pub ran: Vec<&'a str>,
    pub earlier: Vec<&'a str>,
}

/// After a pass: record it, or say in one line why not. Never an error: the checks passed either way.
pub fn record(run: &Passed) {
    match post(run) {
        Ok(head) => println!("ci: recorded {CONTEXT} on {}", short(&head)),
        Err(why) => println!("ci: not recorded: {why}"),
    }
}

fn post(run: &Passed) -> Result<String> {
    if run.base != BASE {
        return Err(format!("the base was {}, not {BASE}", run.base));
    }
    let start = run.start.clone()?;
    let head = git(&["rev-parse", "HEAD"])?;
    if head != start {
        return Err(format!(
            "HEAD moved during the run, from {} to {}",
            short(&start),
            short(&head)
        ));
    }
    same_files(&head, &tree()).map_err(|why| format!("when the run ended, {why}"))?;
    if !run.steady {
        return Err("files changed during the run (run `just ci` again)".into());
    }
    api(
        "POST",
        &format!("statuses/{head}"),
        &[
            ("state", "success"),
            ("context", CONTEXT),
            ("description", &description(run)),
        ],
    )
    .map_err(|why| {
        if why.contains("No commit found") {
            format!(
                "{} is not on GitHub (push it, then run `just ci` again)",
                short(&head)
            )
        } else {
            why
        }
    })?;
    Ok(head)
}

/// What ran and how long, then what had passed before, within the 140 characters GitHub keeps.
fn description(run: &Passed) -> String {
    let names = |checks: &[&str]| -> Vec<String> {
        checks
            .iter()
            .filter_map(|c| c.strip_prefix("just "))
            .map(|c| c.strip_suffix(" check").unwrap_or(c).to_owned())
            .collect()
    };
    let (ran, earlier) = (names(&run.ran), names(&run.earlier));
    let mut what = Vec::new();
    if !ran.is_empty() {
        what.push(ran.join(", "));
    }
    if !earlier.is_empty() {
        // The count first: a long list is cut.
        what.push(format!(
            "{} not run again, passed before on the same inputs: {}",
            earlier.len(),
            earlier.join(", ")
        ));
    }
    if what.is_empty() {
        what.push(format!("nothing to check since {BASE}"));
    }
    let (minutes, seconds) = (run.seconds / 60, run.seconds % 60);
    let all = format!("passed in {minutes}m{seconds:02}s: {}", what.join("; "));
    all.chars().take(140).collect()
}

/// A pull request that is open, ready and targets main.
struct Pull {
    number: u64,
    head: String,
    branch: String,
    title: String,
}

/// Read pull request `number`, or say why it can't be merged; `list` is what to give `just merge` once it can.
fn pull(number: u64, list: &str) -> Result<Pull> {
    let pr = api("GET", &format!("pulls/{number}"), &[])
        .map_err(|why| format!("#{number} couldn't be read ({why}): see `jw doctor`"))?;
    if text(&pr, "/state")? != "open" {
        return Err(if pr["merged"] == true {
            format!("#{number} is already merged")
        } else {
            format!("#{number} is closed: reopen it on GitHub, then `just merge {list}`")
        });
    }
    if pr["draft"] != false {
        return Err(format!(
            "#{number} is a draft: mark it ready for review on GitHub, then `just merge {list}`"
        ));
    }
    let base = text(&pr, "/base/ref")?;
    if base != "main" {
        return Err(format!(
            "#{number} targets {base}, not main: \
             `gh api -X PATCH repos/{}/pulls/{number} -f base=main`",
            repo()?
        ));
    }
    Ok(Pull {
        number,
        head: text(&pr, "/head/sha")?.to_owned(),
        branch: text(&pr, "/head/ref")?.to_owned(),
        title: text(&pr, "/title")?.to_owned(),
    })
}

/// The commit main is at on GitHub.
fn main_now() -> Result<String> {
    let main = api("GET", "git/ref/heads/main", &[])?;
    text(&main, "/object/sha").map(str::to_owned)
}

/// Merge these pull requests into main, or with `check` only say whether they may be.
pub fn merge(numbers: &[u64], check: bool) -> Result {
    match numbers {
        [number] => merge_one(*number, check),
        _ => merge_several(numbers, check),
    }
}

/// Merge pull request `number` with a merge commit: its head must contain main and have passed.
fn merge_one(number: u64, check: bool) -> Result {
    let pr = pull(number, &number.to_string())?;
    let (head, branch) = (pr.head.as_str(), pr.branch.as_str());
    let main = main_now()?;
    let main = main.as_str();
    let compared = api("GET", &format!("compare/{main}...{head}"), &[])?;
    let behind = compared["behind_by"]
        .as_u64()
        .ok_or("GitHub's answer has no behind_by")?;
    if behind != 0 {
        return Err(format!(
            "#{number}'s head {} is {behind} commit(s) behind main {}: on {branch}, \
             `git fetch origin && git merge origin/main && git push && just ci`",
            short(head),
            short(main)
        ));
    }
    let Some(passed) = passed(head)? else {
        return Err(format!(
            "#{number}'s head {} has no successful {CONTEXT} status or Actions `ci` check: \
             on {branch}, `git pull && just ci`",
            short(head)
        ));
    };
    if check {
        println!(
            "merge: #{number} may be merged: head {} contains main {} ({passed})",
            short(head),
            short(main)
        );
        return Ok(());
    }
    // `sha` makes GitHub refuse if the head has moved since it was read.
    let merged = api(
        "PUT",
        &format!("pulls/{number}/merge"),
        &[("sha", head), ("merge_method", "merge")],
    )
    .map_err(|why| {
        format!("GitHub didn't merge #{number} ({why}): look with `just merge {number} --check`")
    })?;
    let commit = text(&merged, "/sha")?;
    println!("merge: merged #{number} as {}", short(commit));
    // GitHub can't pin the base, so look afterwards at what the head was merged into.
    let after = api("GET", &format!("commits/{commit}"), &[]);
    let onto = after.as_ref().map(|c| text(c, "/parents/0/sha"));
    match onto {
        Ok(Ok(onto)) if onto == main => Ok(()),
        _ => Err(format!(
            "#{number} IS merged, but main may have moved past {} first, so the result may be \
             unchecked: `git switch main && git pull && just ci {main}`",
            short(main)
        )),
    }
}

/// Merge several with one run of `just ci`: on main with each merged in turn, made without touching any branch or
/// working tree. When that commit has passed, main moves to it and nothing else, which also makes GitHub mark every one
/// merged, since their heads are then in main ("Indirect merges" in GitHub's documentation).
fn merge_several(numbers: &[u64], check: bool) -> Result {
    let list = joined(numbers, "", " ");
    if let Some(twice) = (1..numbers.len()).find(|&i| numbers[..i].contains(&numbers[i])) {
        return Err(format!("#{} is named twice", numbers[twice]));
    }
    // Another merge may hold the turn below while its `just ci` waits for the lane this would be holding.
    if let (false, Some(lane)) = (check, jw_queue::held().first()) {
        return Err(format!(
            "start `just merge {list}` without `jw queue run {lane}`: its `just ci` takes its turn itself"
        ));
    }
    // Held until this returns, or the process ends.
    let _turn = if check { None } else { Some(turn()?) };
    let (main, pulls, commit) = together(numbers, &list).map_err(nothing)?;
    let (all, onto) = (joined(numbers, "#", ", "), short(&main));
    if check {
        println!(
            "merge: {all} merge without conflicts onto main {onto}; `just merge {list}` runs `just ci` on the result \
             and merges them if it passes"
        );
        return Ok(());
    }

    // `just ci` plans from origin/main: an old one would have it check again what main already has.
    git(&[
        "fetch",
        "--quiet",
        "--no-write-fetch-head",
        "origin",
        "main",
    ])
    .map_err(nothing)?;
    let dir = checkout(&commit).map_err(nothing)?;
    // `just ci` can only record a commit GitHub has.
    let branch = format!("jw-merge/{}", joined(numbers, "", "-"));
    let delete = format!("git push origin --delete {branch}");
    let to_branch = format!("{commit}:refs/heads/{branch}");
    git(&["-C", &dir, "push", "--quiet", "origin", &to_branch]).map_err(|why| {
        let left = format!("refs/heads/{branch}");
        nothing(match git(&["ls-remote", "--exit-code", "origin", &left]) {
            Ok(_) => format!(
                "{branch} is on GitHub already ({why}): another run is merging these, or one was stopped: \
                 then `{delete}`"
            ),
            Err(_) => why,
        })
    })?;
    println!(
        "merge: checking {all} on main {onto} as {} in {dir}",
        short(&commit)
    );
    let landed = check_together(&pulls, &list, &commit, &dir)
        .map_err(nothing)
        .and_then(|()| move_main(&commit, &list, &dir));
    if let Err(why) = git(&["-C", &dir, "push", "--quiet", "origin", "--delete", &branch]) {
        eprintln!("jw: {branch} is still on GitHub ({why}): `{delete}`");
    }
    landed?;
    println!("merge: merged {all}: main is {}", short(&commit));
    for number in numbers {
        let pr = api("GET", &format!("pulls/{number}"), &[]);
        if !pr.is_ok_and(|pr| pr["merged"] == true) {
            println!("merge: #{number} is in main, but GitHub doesn't show it as merged yet");
        }
    }
    Ok(())
}

fn joined(numbers: &[u64], before: &str, between: &str) -> String {
    let each: Vec<_> = numbers.iter().map(|n| format!("{before}{n}")).collect();
    each.join(between)
}

fn nothing(why: String) -> String {
    format!("{why}\njw: nothing was merged")
}

/// The git folder all of this clone's worktrees share.
fn common_dir() -> Result<String> {
    git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
}

/// Wait until no other process is merging several from this clone: they share a folder, and each moves main.
fn turn() -> Result<File> {
    let path = Path::new(&common_dir()?).join("jw-merge.lock");
    let wrong = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = File::create(&path).map_err(wrong)?;
    if file.try_lock().is_err() {
        println!("merge: waiting for another `just merge` in this clone");
        file.lock().map_err(wrong)?;
    }
    Ok(file)
}

/// Main, the pull requests as GitHub has them now, and the commit that merges them into it.
fn together(numbers: &[u64], list: &str) -> Result<(String, Vec<Pull>, String)> {
    let main = main_now()?;
    let pulls = numbers.iter().map(|&n| pull(n, list));
    let pulls = pulls.collect::<Result<Vec<_>>>()?;
    // By commit, so no branch here moves and what is fetched is what was read.
    let mut fetch = vec!["fetch", "--quiet", "--no-write-fetch-head", "origin", &main];
    fetch.extend(pulls.iter().map(|p| p.head.as_str()));
    git(&fetch)?;
    let commit = combine(&main, &pulls)?;
    Ok((main, pulls, commit))
}

/// A commit with each of `pulls` merged in turn into `main`. It is on no branch.
fn combine(main: &str, pulls: &[Pull]) -> Result<String> {
    let mut on = main.to_owned();
    for (i, pr) in pulls.iter().enumerate() {
        let number = pr.number;
        let out = Command::new("git")
            .args(["merge-tree", "--write-tree", "--name-only", "--no-messages"])
            .args([&on, &pr.head])
            .output()
            .map_err(|e| format!("git: {e}"))?;
        // The tree, then the files in conflict.
        let said = String::from_utf8_lossy(&out.stdout);
        let mut lines = said.lines();
        let tree = lines.next().unwrap_or_default();
        match out.status.code() {
            Some(0) => {}
            Some(1) => {
                let before: Vec<_> = pulls[..i].iter().map(|p| p.number).collect();
                let and = match i {
                    0 => String::new(),
                    _ => format!(" and {}", joined(&before, "#", ", ")),
                };
                return Err(format!(
                    "#{number} conflicts with main{and} in {}: merge the others without it, then on {}, \
                     `git fetch origin && git merge origin/main && git push`",
                    lines.collect::<Vec<_>>().join(", "),
                    pr.branch
                ));
            }
            _ => {
                let why = String::from_utf8_lossy(&out.stderr);
                return Err(format!("git merge-tree, for #{number}: {}", why.trim()));
            }
        }
        let subject = format!("Merge pull request #{number} from {}", pr.branch);
        on = git(&[
            "commit-tree",
            tree,
            "-p",
            &on,
            "-p",
            &pr.head,
            "-m",
            &subject,
            "-m",
            &pr.title,
        ])?;
    }
    Ok(on)
}

/// The worktree kept for merging several, beside the clone: `<clone>-merge`.
pub(crate) fn merge_folder() -> Result<String> {
    let common = common_dir()?;
    let clone = Path::new(&common).parent().unwrap_or(Path::new(&common));
    Ok(format!("{}-merge", clone.display()))
}

/// Check out `commit` in the worktree kept for this, and say where that is. It stays, so the next run finds what this
/// one built.
fn checkout(commit: &str) -> Result<String> {
    let (common, dir) = (common_dir()?, merge_folder()?);
    if !Path::new(&dir).exists() {
        // --force: also where git still lists one that was deleted by hand.
        git(&[
            "worktree", "add", "--quiet", "--force", "--detach", &dir, commit,
        ])?;
        return Ok(dir);
    }
    let there = |args: &[&str]| git(&[&["-C", &dir], args].concat());
    let ours = there(&["rev-parse", "--path-format=absolute", "--git-common-dir"])? == common;
    if !ours || !there(&["status", "--porcelain"])?.is_empty() {
        return Err(format!(
            "`just merge` checks several together in {dir}, but that has uncommitted changes or is not a worktree of \
             this clone: move it away"
        ));
    }
    there(&["checkout", "--quiet", "--detach", commit])?;
    Ok(dir)
}

fn again(list: &str) -> String {
    format!(
        "`just merge {list}` again (what passed is not run again unless something it depends on changed)"
    )
}

/// Run `just ci` on `commit`, checked out in `dir`: it must pass and be recorded, and no pull request change meanwhile.
fn check_together(pulls: &[Pull], list: &str, commit: &str, dir: &str) -> Result {
    let ci = just_ci(Path::new(dir))
        .status()
        .map_err(|e| format!("just ci: {e}"))?;
    if !ci.success() {
        return Err(format!(
            "`just ci` failed on {list} merged together. To see whose it is, run the failed check in {dir}, then on \
             each branch; fix it there and `just merge {list}` again, or merge the others without it"
        ));
    }
    if passed(commit)?.is_none() {
        return Err(format!(
            "`just ci` passed but isn't recorded on {}: it says why above; then {}",
            short(commit),
            again(list)
        ));
    }
    for pr in pulls {
        let now = pull(pr.number, list)?;
        if now.head != pr.head {
            return Err(format!(
                "#{}'s head moved during the run, from {} to {}: {}",
                pr.number,
                short(&pr.head),
                short(&now.head),
                again(list)
            ));
        }
    }
    Ok(())
}

/// Move main on GitHub to `commit`. Without force, GitHub takes it only if it contains main as it is at that moment.
fn move_main(commit: &str, list: &str, dir: &str) -> Result {
    let to_main = format!("{commit}:refs/heads/main");
    let Err(why) = git(&["-C", dir, "push", "--quiet", "origin", &to_main]) else {
        return Ok(());
    };
    // The answer can get lost after main has moved.
    match main_now() {
        Ok(main) if main == commit => Ok(()),
        Ok(main) => Err(nothing(format!(
            "main, now {}, didn't take {} ({why}): if it moved during the run, {}",
            short(&main),
            short(commit),
            again(list)
        ))),
        Err(unread) => Err(format!(
            "can't tell whether main took {} ({why}; {unread}): look with `git fetch origin && git log origin/main`",
            short(commit)
        )),
    }
}

/// What says `head` passed: its `ci/local` status, or else GitHub Actions' `ci` check.
fn passed(head: &str) -> Result<Option<String>> {
    let status = api("GET", &format!("commits/{head}/status?per_page=100"), &[])?;
    let local = status["statuses"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|s| s["context"] == CONTEXT && s["state"] == "success");
    if let Some(s) = local {
        let said = s["description"].as_str().unwrap_or_default();
        return Ok(Some(format!("{CONTEXT}: {said}")));
    }
    let runs = api(
        "GET",
        &format!("commits/{head}/check-runs?check_name=ci&per_page=100"),
        &[],
    )?;
    let runs: Vec<&Value> = runs["check_runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["app"]["slug"] == "github-actions")
        .collect();
    let green = !runs.is_empty() && runs.iter().all(|r| r["conclusion"] == "success");
    Ok(green.then(|| "Actions ci".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_description_tells_what_ran_from_what_passed_before_and_fits() {
        let say = |seconds, ran: &[&'static str], earlier: &[&'static str]| {
            description(&Passed {
                base: BASE,
                start: Ok(String::new()),
                steady: true,
                seconds,
                ran: ran.to_vec(),
                earlier: earlier.to_vec(),
            })
        };
        let format = "cargo fmt --all --check";
        assert_eq!(
            say(
                65,
                &[
                    format,
                    "just deps",
                    "just check-cli",
                    "just imageworks check"
                ],
                &[]
            ),
            "passed in 1m05s: deps, check-cli, imageworks"
        );
        assert_eq!(
            say(
                65,
                &[format, "just a check"],
                &["just check-cli", "just b check"]
            ),
            "passed in 1m05s: a; 2 not run again, passed before on the same inputs: check-cli, b"
        );
        assert_eq!(
            say(3, &[format], &["just b check"]),
            "passed in 0m03s: 1 not run again, passed before on the same inputs: b"
        );
        assert_eq!(
            say(0, &[], &[]),
            "passed in 0m00s: nothing to check since origin/main"
        );
        let long = ["just a-rather-long-tool-name check"; 20];
        assert_eq!(say(1, &long, &[]).chars().count(), 140);
    }
}
