//! `jw merge` (cli/src/gate.rs), of several in several.rs, `jw ci` in ci.rs and turns.rs, and `jw worktrees` in
//! worktrees.rs, on made-up repositories, with the stand-ins in tests/stub. No network. The stand-ins are committed
//! scripts, so no test writes a file it then runs.
#![cfg(unix)]

mod ci;
mod settings;
mod several;
mod turns;
mod worktrees;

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

    /// `jw` with only what is in `path` to run, and a queue of its own, also when `just ci` runs this inside its turn.
    fn jw(&self, path: &str, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jw"));
        isolated(cmd.current_dir(&self.repo))
            .args(args)
            .env("PATH", path)
            .env("GH_STUB", &self.gh)
            .env("JW_QUEUE_HOME", self.dir.join("queue"))
            .env_remove("JW_QUEUE_HELD");
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.jw(&with_stubs(), args).output().unwrap()
    }
}

fn with_stubs() -> String {
    let stub = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stub");
    format!("{}:{}", stub.display(), std::env::var("PATH").unwrap())
}

const HEAD: &str = "1111111111111111111111111111111111111111";
const MAIN: &str = "2222222222222222222222222222222222222222";
const MERGED: &str = "3333333333333333333333333333333333333333";

fn pr(s: &Scene, state: &str, draft: bool, base: &str, merged: bool) {
    let json = format!(
        r#"{{"state":"{state}","draft":{draft},"merged":{merged},"base":{{"ref":"{base}"}},
            "head":{{"sha":"{HEAD}","ref":"topic"}},"title":"x"}}"#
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
