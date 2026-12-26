//! The merge rule, made checkable while GitHub Actions is off. A passing `just ci` is recorded on GitHub as the commit
//! status `ci/local`, and `jw merge` merges only a pull request whose head has it and contains main. A record among
//! people with write access, not a security boundary: any of them can post a status, or merge without this.
//!
//! Both work on the repository they are run in, through `gh api` (REST only).

use crate::ci::tree;
use crate::{Result, git};
use serde_json::Value;
use std::process::Command;

const CONTEXT: &str = "ci/local";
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

/// One REST call, `path` being under `repos/<owner>/<name>/`.
fn api(method: &str, path: &str, fields: &[(&str, &str)]) -> Result<Value> {
    let mut cmd = Command::new("gh");
    cmd.args(["api", "-X", method, &format!("repos/{}/{path}", repo()?)]);
    for (key, value) in fields {
        cmd.args(["-f", &format!("{key}={value}")]);
    }
    let out = cmd.output().map_err(|e| match e.kind() {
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

/// Merge pull request `number` with a merge commit, or with `check` only say whether it may be.
pub fn merge(number: u64, check: bool) -> Result {
    let pr = api("GET", &format!("pulls/{number}"), &[])
        .map_err(|why| format!("#{number} couldn't be read ({why}): see `jw doctor`"))?;
    if text(&pr, "/state")? != "open" {
        return Err(if pr["merged"] == true {
            format!("#{number} is already merged")
        } else {
            format!("#{number} is closed: reopen it on GitHub, then `just merge {number}`")
        });
    }
    if pr["draft"] != false {
        return Err(format!(
            "#{number} is a draft: mark it ready for review on GitHub, then `just merge {number}`"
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
    let head = text(&pr, "/head/sha")?;
    let branch = text(&pr, "/head/ref")?;
    let main = api("GET", "git/ref/heads/main", &[])?;
    let main = text(&main, "/object/sha")?;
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
