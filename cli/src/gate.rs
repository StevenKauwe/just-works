//! The merge rule, made checkable while GitHub Actions is off. A passing `just ci` is recorded on GitHub as the commit
//! status `ci/local` (`jw snapshot` before the checks, `jw record` after them), and `jw merge` merges only a pull
//! request whose head has it and contains main. A record among people with write access, not a security boundary: any of
//! them can post a status, or merge without this.
//!
//! Both work on the repository they are run in, through `gh api` (REST only).

use crate::Result;
use serde_json::Value;
use std::process::Command;

const CONTEXT: &str = "ci/local";
const BASE: &str = "origin/main";

fn git(args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .args(args)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git {}: {}", args.join(" "), why.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The first file that keeps the working tree from being exactly HEAD, untracked ones included.
fn dirty() -> Result<Option<String>> {
    let status = git(&[
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ])?;
    Ok(status.lines().next().map(|l| l.trim().to_owned()))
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

/// What a run of `just ci` is about to check: HEAD, or `dirty` when the tree is more than that commit.
pub fn snapshot() -> Result {
    match dirty()? {
        Some(_) => println!("dirty"),
        None => println!("{}", git(&["rev-parse", "HEAD"])?),
    }
    Ok(())
}

/// After a pass: record it, or say in one line why not. Never an error: the checks passed either way.
pub fn record(base: &str, start: &str, seconds: u64, ran: &str) -> Result {
    match post(base, start, seconds, ran) {
        Ok(head) => println!("ci: recorded {CONTEXT} on {}", short(&head)),
        Err(why) => println!("ci: not recorded: {why}"),
    }
    Ok(())
}

fn post(base: &str, start: &str, seconds: u64, ran: &str) -> Result<String> {
    if base != BASE {
        return Err(format!("the base was {base}, not {BASE}"));
    }
    match start {
        "" => return Err("the commit couldn't be read when the run began".into()),
        "dirty" => {
            return Err(
                "there were uncommitted or untracked files when the run began (commit, push, \
                 run `just ci` again)"
                    .into(),
            );
        }
        _ => {}
    }
    let head = git(&["rev-parse", "HEAD"])?;
    if head != start {
        return Err(format!(
            "HEAD moved during the run, from {} to {}",
            short(start),
            short(&head)
        ));
    }
    if let Some(file) = dirty()? {
        return Err(format!("the run left or found changes in the tree: {file}"));
    }
    let description = description(seconds, ran);
    api(
        "POST",
        &format!("statuses/{head}"),
        &[
            ("state", "success"),
            ("context", CONTEXT),
            ("description", &description),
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

/// What ran and how long, within the 140 characters GitHub keeps. `ran` is the plan, one command a line.
fn description(seconds: u64, ran: &str) -> String {
    let checks: Vec<&str> = ran
        .lines()
        .filter_map(|l| l.strip_prefix("just "))
        .map(|l| l.strip_suffix(" check").unwrap_or(l))
        .collect();
    let what = if checks.is_empty() {
        format!("nothing to check since {BASE}")
    } else {
        checks.join(", ")
    };
    let all = format!("passed in {}m{:02}s: {what}", seconds / 60, seconds % 60);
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
    fn the_description_says_what_ran_and_fits() {
        let plan = "cargo fmt --all --check\njust deps\njust check-cli\njust imageworks check";
        assert_eq!(
            description(65, plan),
            "passed in 1m05s: deps, check-cli, imageworks"
        );
        assert_eq!(
            description(0, ""),
            "passed in 0m00s: nothing to check since origin/main"
        );
        let long = "just a-rather-long-tool-name check\n".repeat(20);
        assert_eq!(description(1, &long).chars().count(), 140);
    }
}
