//! `jw snapshot`, `jw record` and `jw merge` (cli/src/gate.rs) on made-up repositories, with the stand-in `gh` in
//! tests/stub. No network. The stand-in is a committed script, so no test writes a file it then runs.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A clone-like repository with one commit, and the folder the stand-in `gh` answers from.
struct Scene {
    dir: PathBuf,
    repo: PathBuf,
    gh: PathBuf,
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Git as on a machine with no settings of its own, and not as inside the hook that may be running the tests.
fn isolated(cmd: &mut Command) -> &mut Command {
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        cmd.env_remove(name);
    }
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
}

fn said(out: &Output) -> String {
    String::from_utf8_lossy(&[&out.stdout[..], &out.stderr[..]].concat()).into_owned()
}

impl Scene {
    fn new(name: &str) -> Scene {
        let dir = std::env::temp_dir().join(format!("jw-gate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let scene = Scene {
            repo: dir.join("repo"),
            gh: dir.join("gh"),
            dir,
        };
        std::fs::create_dir_all(&scene.repo).unwrap();
        std::fs::create_dir_all(&scene.gh).unwrap();
        scene.git(&["init", "--quiet"]);
        scene.git(&[
            "remote",
            "add",
            "origin",
            "https://example.invalid/someone/things.git",
        ]);
        scene.commit();
        scene
    }

    fn git(&self, args: &[&str]) -> String {
        let out = isolated(Command::new("git").current_dir(&self.repo))
            .args(["-c", "user.name=a", "-c", "user.email=a"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", said(&out));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn commit(&self) -> String {
        self.git(&["commit", "--quiet", "--allow-empty", "-m", "x"]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// What the stand-in says to `METHOD repos/someone/things/PATH`.
    fn answer(&self, method: &str, path: &str, json: &str) {
        let name =
            format!("{method} repos/someone/things/{path}").replace(['/', '?', '&', '=', ' '], "_");
        std::fs::write(self.gh.join(name), json).unwrap();
    }

    fn fail(&self, code: u8, message: &str) {
        std::fs::write(self.gh.join("code"), code.to_string()).unwrap();
        std::fs::write(self.gh.join("error"), message).unwrap();
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.gh.join("calls")).unwrap_or_default()
    }

    fn jw(&self, path: &str, args: &[&str]) -> Output {
        isolated(Command::new(env!("CARGO_BIN_EXE_jw")).current_dir(&self.repo))
            .args(args)
            .env("PATH", path)
            .env("GH_STUB", &self.gh)
            .output()
            .unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        let stub = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stub");
        let path = std::env::var("PATH").unwrap();
        self.jw(&format!("{}:{path}", stub.display()), args)
    }

    fn snapshot(&self) -> String {
        let out = self.run(&["snapshot"]);
        assert!(out.status.success(), "{}", said(&out));
        said(&out).trim().to_owned()
    }

    /// `jw record` as `just ci` runs it; it never fails.
    fn record(&self, base: &str, start: &str) -> String {
        let out = self.run(&record_args(base, start));
        assert!(out.status.success(), "{}", said(&out));
        said(&out)
    }
}

fn record_args<'a>(base: &'a str, start: &'a str) -> [&'a str; 9] {
    [
        "record",
        "--base",
        base,
        "--start",
        start,
        "--seconds",
        "75",
        "--ran",
        "just check-cli",
    ]
}

#[test]
fn a_pass_is_recorded_on_the_commit_that_was_checked() {
    let s = Scene::new("recorded");
    let head = s.snapshot();
    assert_eq!(head, s.git(&["rev-parse", "HEAD"]));
    s.answer("POST", &format!("statuses/{head}"), "{}");
    let text = s.record("origin/main", &head);
    assert_eq!(text, format!("ci: recorded ci/local on {}\n", &head[..10]));
    let calls = s.calls();
    for part in [
        "-f state=success",
        "-f context=ci/local",
        "-f description=passed in 1m15s: check-cli",
    ] {
        assert!(calls.contains(part), "{calls}");
    }
}

#[test]
fn what_is_not_exactly_the_commit_is_not_recorded() {
    let s = Scene::new("not-recorded");
    let not_recorded = |base: &str, start: &str, why: &str| {
        let text = s.record(base, start);
        assert!(text.starts_with("ci: not recorded: "), "{text}");
        assert!(text.contains(why), "{text}");
        assert!(!text.contains("ci: recorded"), "{text}");
        assert_eq!(text.lines().count(), 1, "{text}");
    };
    let head = s.snapshot();
    // It would post, were GitHub asked.
    s.answer("POST", &format!("statuses/{head}"), "{}");

    not_recorded("HEAD~1", &head, "the base was HEAD~1");
    not_recorded("origin/main", "", "couldn't be read");
    not_recorded("origin/main", "dirty", "when the run began");

    std::fs::write(s.repo.join("new"), "").unwrap();
    assert_eq!(s.snapshot(), "dirty");
    not_recorded("origin/main", &head, "?? new");

    s.git(&["add", "new"]);
    assert_eq!(s.snapshot(), "dirty");
    not_recorded("origin/main", &head, "A  new");

    s.commit();
    not_recorded("origin/main", &head, "HEAD moved during the run");
    assert_eq!(s.calls(), "");
}

#[test]
fn a_commit_github_does_not_take_is_not_recorded() {
    let s = Scene::new("refused");
    let head = s.snapshot();
    for (code, message, why) in [
        (
            1,
            "gh: No commit found for SHA: abc (HTTP 422)",
            "is not on GitHub (push it",
        ),
        (4, "To get started, run: gh auth login", "not signed in"),
        (1, "gh: Forbidden (HTTP 403)", "HTTP 403"),
    ] {
        s.fail(code, message);
        let text = s.record("origin/main", &head);
        assert!(text.starts_with("ci: not recorded: "), "{text}");
        assert!(text.contains(why), "{text}");
    }

    // No gh at all: only git on PATH.
    let bin = s.dir.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let path = std::env::var_os("PATH").unwrap();
    let git = std::env::split_paths(&path)
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .unwrap();
    std::os::unix::fs::symlink(git, bin.join("git")).unwrap();
    let out = s.jw(bin.to_str().unwrap(), &record_args("origin/main", &head));
    assert!(out.status.success(), "{}", said(&out));
    assert!(
        said(&out).starts_with("ci: not recorded: gh is not installed"),
        "{}",
        said(&out)
    );
}

const HEAD: &str = "1111111111111111111111111111111111111111";
const MAIN: &str = "2222222222222222222222222222222222222222";
const MERGED: &str = "3333333333333333333333333333333333333333";

fn pr(s: &Scene, state: &str, draft: bool, base: &str, merged: bool) {
    let json = format!(
        r#"{{"state":"{state}","draft":{draft},"merged":{merged},"base":{{"ref":"{base}"}},
            "head":{{"sha":"{HEAD}","ref":"topic"}}}}"#
    );
    s.answer("GET", "pulls/7", &json);
}

fn statuses(s: &Scene, json: &str) {
    s.answer(
        "GET",
        &format!("commits/{HEAD}/status?per_page=100"),
        &format!(r#"{{"statuses":[{json}]}}"#),
    );
}

fn check_runs(s: &Scene, json: &str) {
    s.answer(
        "GET",
        &format!("commits/{HEAD}/check-runs?check_name=ci&per_page=100"),
        &format!(r#"{{"check_runs":[{json}]}}"#),
    );
}

fn behind(s: &Scene, by: u32) {
    s.answer(
        "GET",
        &format!("compare/{MAIN}...{HEAD}"),
        &format!(r#"{{"behind_by":{by}}}"#),
    );
}

/// A pull request that may be merged.
fn ready(name: &str) -> Scene {
    let s = Scene::new(name);
    pr(&s, "open", false, "main", false);
    s.answer(
        "GET",
        "git/ref/heads/main",
        &format!(r#"{{"object":{{"sha":"{MAIN}"}}}}"#),
    );
    behind(&s, 0);
    statuses(
        &s,
        r#"{"context":"ci/local","state":"success","description":"passed"}"#,
    );
    check_runs(&s, "");
    s
}

fn refused(s: &Scene, why: &str) {
    for args in [&["merge", "7", "--check"][..], &["merge", "7"]] {
        let out = s.run(args);
        let text = said(&out);
        assert!(!out.status.success(), "{text}");
        assert!(text.contains(why), "{why:?} not in {text}");
    }
    assert!(!s.calls().contains("PUT"), "{}", s.calls());
}

#[test]
fn a_pull_request_that_is_not_ready_is_refused() {
    let s = ready("not-ready");
    let unread = said(&s.run(&["merge", "8"]));
    assert!(unread.contains("#8 couldn't be read"), "{unread}");
    pr(&s, "closed", false, "main", false);
    refused(&s, "#7 is closed: reopen it");
    pr(&s, "closed", false, "main", true);
    refused(&s, "already merged");
    pr(&s, "open", true, "main", false);
    refused(&s, "is a draft");
    pr(&s, "open", false, "other", false);
    refused(
        &s,
        "gh api -X PATCH repos/someone/things/pulls/7 -f base=main",
    );
    pr(&s, "open", false, "main", false);
    behind(&s, 2);
    refused(&s, "2 commit(s) behind main");
    refused(&s, "git merge origin/main && git push && just ci");
}

#[test]
fn a_head_that_did_not_pass_is_refused() {
    let s = ready("not-passed");
    let why = "no successful ci/local status";
    statuses(&s, "");
    refused(&s, why);
    statuses(&s, r#"{"context":"ci/local","state":"failure"}"#);
    refused(&s, why);
    statuses(&s, r#"{"context":"other","state":"success"}"#);
    refused(&s, why);
    // Someone else's check named ci, a failed one, and one still running.
    let actions = r#""app":{"slug":"github-actions"}"#;
    check_runs(&s, r#"{"conclusion":"success","app":{"slug":"other"}}"#);
    refused(&s, why);
    check_runs(
        &s,
        &format!(r#"{{"conclusion":"success",{actions}}},{{"conclusion":"failure",{actions}}}"#),
    );
    refused(&s, why);
    check_runs(&s, &format!(r#"{{"conclusion":null,{actions}}}"#));
    refused(&s, why);

    check_runs(&s, &format!(r#"{{"conclusion":"success",{actions}}}"#));
    let out = s.run(&["merge", "7", "--check"]);
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("(Actions ci)"), "{}", said(&out));
}

#[test]
fn a_ready_one_is_merged_at_the_head_that_was_checked() {
    let s = ready("merged");
    let out = s.run(&["merge", "7", "--check"]);
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("may be merged"), "{}", said(&out));
    assert!(!s.calls().contains("PUT"), "{}", s.calls());

    // GitHub says no, as when the head has moved since it was read.
    s.fail(1, "gh: Head branch was modified (HTTP 409)");
    let text = said(&s.run(&["merge", "7"]));
    assert!(text.contains("didn't merge #7"), "{text}");
    assert!(text.contains("HTTP 409"), "{text}");

    s.answer("PUT", "pulls/7/merge", &format!(r#"{{"sha":"{MERGED}"}}"#));
    let onto = |sha: &str| {
        let json = format!(r#"{{"parents":[{{"sha":"{sha}"}},{{"sha":"{HEAD}"}}]}}"#);
        s.answer("GET", &format!("commits/{MERGED}"), &json);
    };
    onto(MAIN);
    let out = s.run(&["merge", "7"]);
    assert!(out.status.success(), "{}", said(&out));
    let calls = s.calls();
    let put = format!("-f sha={HEAD} -f merge_method=merge");
    assert!(calls.contains(&put), "{calls}");

    // Main moved between the look and the merge.
    onto("4444444444444444444444444444444444444444");
    let out = s.run(&["merge", "7"]);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("IS merged"), "{text}");
    assert!(text.contains(&format!("just ci {MAIN}")), "{text}");
}
