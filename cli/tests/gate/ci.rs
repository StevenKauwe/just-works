//! `jw ci` (cli/src/ci.rs, passes.rs) on a made-up workspace, with the real git, cargo and just: tool `a` uses the shared
//! crate `s`, `b` uses the locked package `dep`, `c` needs `a`, and `d` stands alone. Every check only writes its name
//! down, runs its tool's `check.sh`, and fails when the variable FAIL names it.

use super::{Scene, said, with_stubs};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const JUSTFILE: &str = r#"
mod a 'tools/a'
mod b 'tools/b'
mod c 'tools/c'
mod d 'tools/d'

commits base:
    @test "$FAIL" != commits

[positional-arguments]
ci *args:
    @"$JW" ci "$@"

privacy:
    @echo privacy >> "$CALLS"

deps:
    @echo deps >> "$CALLS"

check-cli:
    @echo cli >> "$CALLS"
    @test "$FAIL" != cli
"#;

const LOCK: &str = r#"version = 4

[[package]]
name = "a"
version = "0.1.0"
dependencies = ["s"]

[[package]]
name = "b"
version = "0.1.0"
dependencies = ["dep"]

[[package]]
name = "c"
version = "0.1.0"

[[package]]
name = "d"
version = "0.1.0"

[[package]]
name = "dep"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aa"

[[package]]
name = "s"
version = "0.1.0"
"#;

/// The scene, its change to every tool since origin/main already committed.
pub fn workspace(name: &str) -> Scene {
    let s = Scene::new(name);
    s.write("justfile", JUSTFILE);
    s.write("Cargo.lock", LOCK);
    s.write(
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"shared/*\", \"tools/*/crates/*\"]\n",
    );
    s.write(".gitignore", "ignored\n");
    s.write("README.md", "one\n");
    let krate = |folder: &str, name: &str| {
        s.write(
            &format!("{folder}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        );
        s.write(&format!("{folder}/src/lib.rs"), "// empty\n");
    };
    krate("shared/s", "s");
    for t in ["a", "b", "c", "d"] {
        krate(&format!("tools/{t}/crates/{t}"), t);
        let needs = if t == "c" { "needs = [\"a\"]\n" } else { "" };
        s.write(
            &format!("tools/{t}/tool.toml"),
            &format!("summary = \"x\"\n{needs}"),
        );
        s.write(
            &format!("tools/{t}/justfile"),
            &format!(
                "check:\n    @echo {t} >> \"$CALLS\"\n    @sh check.sh\n    @test \"$FAIL\" != {t}\n"
            ),
        );
        s.write(&format!("tools/{t}/check.sh"), "");
    }
    s.git(&["add", "-A"]);
    s.commit();
    s.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    for t in ["a", "b", "c", "d"] {
        s.write(&format!("tools/{t}/notes"), "changed");
    }
    s.git(&["add", "-A"]);
    s.commit();
    s
}

impl Scene {
    pub fn write(&self, path: &str, text: &str) {
        let path = self.repo.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// `jw ci` with these arguments, whose checks write their names in `calls`.
    pub fn ci(&self, calls: &Path, args: &[&str]) -> Command {
        let mut ci = self.jw(&with_stubs(), &[&["ci"], args].concat());
        ci.env("CALLS", calls)
            .env("FAIL", "")
            .env("CARGO_NET_OFFLINE", "true")
            // For the recipe `ci`, which a run that had to wait starts over with. The real one goes through cargo,
            // which sets these two again; this one doesn't, so what ran the tests mustn't have set them either.
            .env("JW", env!("CARGO_BIN_EXE_jw"))
            .env_remove("RUSTUP_TOOLCHAIN")
            .env_remove("RUST_RECURSION_COUNT");
        ci
    }

    /// `jw ci` with these arguments and variables, and the checks that ran.
    pub fn ci_with(&self, args: &[&str], vars: &[(&str, &str)]) -> (Output, Vec<String>) {
        let calls = self.dir.join("checks");
        let _ = std::fs::remove_file(&calls);
        let out = self
            .ci(&calls, args)
            .envs(vars.iter().copied())
            .output()
            .unwrap();
        let ran = std::fs::read_to_string(&calls).unwrap_or_default();
        (out, ran.lines().map(str::to_owned).collect())
    }

    /// The checks a passing `jw ci` ran.
    #[track_caller]
    pub fn passes(&self) -> Vec<String> {
        self.passes_with(&[], &[])
    }

    #[track_caller]
    fn passes_with(&self, args: &[&str], vars: &[(&str, &str)]) -> Vec<String> {
        let (out, ran) = self.ci_with(args, vars);
        assert!(out.status.success(), "{}", said(&out));
        ran
    }

    fn remembered(&self, check: &str) -> Vec<PathBuf> {
        let folder = self.repo.join(".git/jw-ci").join(check);
        std::fs::read_dir(folder)
            .map(|d| d.map(|e| e.unwrap().path()).collect())
            .unwrap_or_default()
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    /// Commit everything, and let the stand-in GitHub take a status on it.
    pub fn push(&self) -> String {
        self.git(&["add", "-A"]);
        let head = self.commit();
        self.answer("POST", &format!("statuses/{head}"), "{}");
        head
    }
}

pub const NONE: [&str; 0] = [];

#[test]
fn a_check_runs_again_only_when_what_it_depends_on_changed() {
    let s = workspace("reuse");
    assert_eq!(s.passes(), ["a", "b", "c", "d"]);
    assert_eq!(s.passes(), NONE);

    // Its own file: changed, new, renamed, made executable, deleted. Committing or staging it changes nothing.
    s.write("tools/d/notes", "again");
    assert_eq!(s.passes(), ["d"]);
    s.git(&["add", "-A"]);
    assert_eq!(s.passes(), NONE);
    s.commit();
    assert_eq!(s.passes(), NONE);
    s.write("tools/d/new", "");
    assert_eq!(s.passes(), ["d"]);
    s.git(&["add", "-A"]);
    s.commit();
    s.git(&["mv", "tools/d/new", "tools/d/moved"]);
    assert_eq!(s.passes(), ["d"]);
    s.git(&["update-index", "--chmod=+x", "tools/d/moved"]);
    assert_eq!(s.passes(), NONE, "the index is not what is checked");
    s.git(&["reset", "--quiet"]);
    executable(&s, "tools/d/moved");
    assert_eq!(s.passes(), ["d"]);
    std::fs::remove_file(s.repo.join("tools/d/moved")).unwrap();
    // Without its `new` and `moved`, `d` is what it was when it passed before them.
    assert_eq!(s.passes(), NONE);
    s.write("tools/d/notes", "a third time");
    s.write("tools/d/other", "");
    assert_eq!(s.passes(), ["d"]);

    // From one tool to another: both.
    std::fs::rename(s.repo.join("tools/d/other"), s.repo.join("tools/b/other")).unwrap();
    assert_eq!(s.passes(), ["b", "d"]);

    // A tool another needs, a crate it uses, a locked package.
    s.write("tools/a/notes", "again");
    assert_eq!(s.passes(), ["a", "c"]);
    s.write("shared/s/src/lib.rs", "// changed\n");
    assert_eq!(s.passes(), ["cli", "a", "c"]);
    s.write("Cargo.lock", &LOCK.replace("\"aa\"", "\"bb\""));
    assert_eq!(s.passes(), ["deps", "b"]);

    // What no tool builds from, then a root file nobody knows.
    s.write("ROADMAP.md", "two\n");
    assert_eq!(s.passes(), ["deps"]);
    s.write("some-file", "");
    assert_eq!(s.passes(), ["privacy", "deps", "cli", "a", "b", "c", "d"]);
}

fn executable(s: &Scene, path: &str) {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(s.repo.join(path), mode).unwrap();
}

#[test]
fn an_edit_git_was_told_to_overlook_still_counts() {
    let s = workspace("overlooked");
    s.passes();
    for flag in ["--assume-unchanged", "--skip-worktree"] {
        s.git(&["update-index", flag, "tools/d/notes"]);
        s.write("tools/d/notes", flag);
        assert_eq!(s.passes(), ["d"], "{flag}");
    }
}

#[test]
fn a_failed_run_keeps_what_passed_and_never_what_failed() {
    let s = workspace("failed");
    let (out, ran) = s.ci_with(&[], &[("FAIL", "b")]);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    assert_eq!(ran, ["a", "b"]);
    for part in [
        "ci: not run: just c check\nci: not run: just d check\n",
        "to run just this check again: just b check\n",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert!(!text.contains("ci: passed"), "{text}");
    assert!(!text.contains("recorded"), "{text}");
    assert_eq!(s.passes(), ["b", "c", "d"]);

    // Everything runs when asked, and what then fails is no longer taken as passed.
    assert_eq!(s.passes_with(&["--fresh"], &[]), ["a", "b", "c", "d"]);
    let (out, _) = s.ci_with(&["--fresh"], &[("FAIL", "c")]);
    assert!(!out.status.success());
    assert_eq!(s.passes(), ["c"]);
}

#[test]
fn a_run_that_can_t_be_planned_or_is_badly_formatted_checks_nothing() {
    let s = workspace("unplanned");
    s.write("tools/d/crates/d/src/lib.rs", "fn  x ( ) {}\n");
    let (out, ran) = s.ci_with(&[], &[]);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    assert!(ran.is_empty(), "{ran:?}");
    assert!(text.contains("again: cargo fmt --all --check\n"), "{text}");

    s.write("tools/d/crates/d/Cargo.toml", "not a manifest");
    let (out, ran) = s.ci_with(&[], &[]);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    assert!(ran.is_empty(), "{ran:?}");
    assert!(!text.contains("nothing to check"), "{text}");
}

#[test]
fn files_that_change_during_a_check_leave_it_unproven() {
    let s = workspace("moving");
    // `b` changes a file of `d` as it runs, then never again.
    s.write(
        "tools/b/check.sh",
        "test -e ../d/made || echo x > ../d/made\n",
    );
    s.push();
    let (out, ran) = s.ci_with(&[], &[]);
    let text = said(&out);
    assert!(out.status.success(), "{text}");
    assert_eq!(ran, ["a", "b", "c", "d"]);
    assert!(text.contains("tools/d/made is not as committed"), "{text}");
    assert_eq!(s.passes(), ["b"]);
}

#[test]
fn a_change_undone_before_the_end_is_not_recorded() {
    let s = workspace("undone");
    s.write("tools/a/check.sh", "echo x > ../d/made\n");
    s.write("tools/b/check.sh", "rm -f ../d/made\n");
    s.push();
    let (out, _) = s.ci_with(&[], &[]);
    let text = said(&out);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("ci: not recorded: files changed during the run"),
        "{text}"
    );
    assert_eq!(s.calls(), "");
}

#[test]
fn a_pass_that_can_t_be_read_is_none() {
    let s = workspace("unreadable");
    s.passes();
    let [pass] = &s.remembered("just-d-check")[..] else {
        panic!("one pass each");
    };
    let name = pass.file_name().unwrap().to_str().unwrap();
    let (setup, tree) = name.split_once('-').unwrap();
    let absent = "0123456789012345678901234567890123456789";
    // A tree git no longer has, one that is no tree, half a name, and things that are no pass at all.
    let blob = s.git(&["rev-parse", "HEAD:README.md"]);
    for other in [
        format!("{setup}-{absent}"),
        format!("{setup}-{blob}"),
        format!("{setup}-{}", &tree[..20]),
        format!("{setup}---output={}", "f".repeat(40)),
        "nonsense".into(),
        String::from("-"),
    ] {
        for old in s.remembered("just-d-check") {
            std::fs::remove_file(old).unwrap();
        }
        std::fs::write(pass.with_file_name(&other), "?").unwrap();
        assert_eq!(s.passes(), ["d"], "{other}");
    }
    assert_eq!(s.passes(), NONE);

    // Nowhere to keep them: everything runs, and passes.
    std::fs::remove_dir_all(s.repo.join(".git/jw-ci")).unwrap();
    std::fs::write(s.repo.join(".git/jw-ci"), "").unwrap();
    assert_eq!(s.passes(), ["a", "b", "c", "d"]);
    assert_eq!(s.passes(), ["a", "b", "c", "d"]);
}

#[test]
fn a_pass_counts_only_on_the_setup_it_was_made_on() {
    let s = workspace("setup");
    let all = ["a", "b", "c", "d"];
    assert_eq!(s.passes(), all);
    for var in [
        ("RUSTFLAGS", "-Cdebuginfo=0"),
        ("OIL_TEST_BACKEND", "cpu"),
        ("NODE_STUB_VERSION", "v2"),
    ] {
        assert_eq!(s.passes_with(&[], &[var]), all, "{var:?}");
        assert_eq!(s.passes_with(&[], &[var]), NONE, "{var:?}");
    }
    // Cargo's own settings, outside the repository.
    s.write("../.cargo/config.toml", "[build]\nrustflags = []\n");
    assert_eq!(s.passes(), all);
    // What the setup has nothing to do with, and what `cargo run` sets for jw itself.
    // Nor does it matter whose turn it runs in.
    for var in [
        ("SOMETHING", "else"),
        ("CARGO_MANIFEST_DIR", "/elsewhere"),
        ("JW_QUEUE_HELD", "check"),
    ] {
        assert_eq!(s.passes_with(&[], &[var]), NONE, "{var:?}");
    }
}

#[test]
fn worktrees_share_their_passes_and_only_the_newest_are_kept() {
    let s = workspace("shared");
    s.passes();
    s.git(&["worktree", "add", "--quiet", "../other"]);
    let other = s.dir.join("other");
    let there = |change: &str| {
        std::fs::write(other.join("tools/d/notes"), change).unwrap();
        let calls = s.dir.join("checks");
        let _ = std::fs::remove_file(&calls);
        let out = s.ci(&calls, &[]).current_dir(&other).output().unwrap();
        assert!(out.status.success(), "{}", said(&out));
        std::fs::read_to_string(&calls).unwrap_or_default()
    };
    assert_eq!(there("changed"), "");
    for i in 0..11 {
        assert_eq!(there(&i.to_string()), "d\n");
    }
    assert_eq!(s.remembered("just-d-check").len(), 10);
    assert_eq!(there("10"), "");
    assert_eq!(there("0"), "d\n");
}

#[test]
fn a_repository_inside_this_one_has_every_check_run() {
    let s = workspace("nested");
    s.passes();
    s.git(&["init", "--quiet", "tools/d/inner"]);
    let all = ["privacy", "deps", "cli", "a", "b", "c", "d"];
    assert_eq!(s.passes(), all);
    assert_eq!(s.passes(), all);
}

#[test]
fn a_pass_is_recorded_as_what_ran_and_what_had_passed_before() {
    let s = workspace("recorded");
    let head = s.push();
    let (out, _) = s.ci_with(&[], &[]);
    let text = said(&out);
    let recorded = format!("ci: recorded ci/local on {}\n", &head[..10]);
    assert!(text.contains(&recorded), "{text}");
    let calls = s.calls();
    for part in [
        &format!("statuses/{head} "),
        "-f state=success",
        "-f context=ci/local",
        "s: a, b, c, d\n",
    ] {
        assert!(calls.contains(part), "{calls}");
    }

    s.write("tools/d/notes", "again");
    let head = s.push();
    let (out, ran) = s.ci_with(&[], &[]);
    let text = said(&out);
    assert_eq!(ran, ["d"]);
    assert!(
        text.contains(
            "ci: not run again: just a check (passed 0m ago, and nothing it depends on has changed since)\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("\nnot run again, passed 0m ago  just a check\n"),
        "{text}"
    );
    assert!(text.contains(&head[..10]), "{text}");
    let calls = s.calls();
    let said = "s: d; 3 not run again, passed before on the same inputs: a, b, c\n";
    assert!(calls.contains(said), "{calls}");

    // `jw affected`, which CI's workflow reads, is the whole plan all the same.
    let plan = s.run(&["affected"]);
    assert_eq!(
        super::said(&plan),
        "just a check\njust b check\njust c check\njust d check\n"
    );
}

#[test]
fn what_is_not_exactly_a_pushed_commit_is_not_recorded() {
    let s = workspace("not-recorded");
    let not_recorded = |args: &[&str], why: &str| {
        let (out, _) = s.ci_with(args, &[]);
        let text = said(&out);
        assert!(out.status.success(), "{text}");
        let last = text.lines().last().unwrap();
        assert!(last.starts_with("ci: not recorded: "), "{text}");
        assert!(last.contains(why), "{why:?} not in {text}");
        assert!(!text.contains("ci: recorded"), "{text}");
    };
    // It would post, were GitHub asked.
    s.answer("POST", &format!("statuses/{}", s.head()), "{}");
    not_recorded(&["HEAD~1"], "the base was HEAD~1");
    s.write("new", "");
    not_recorded(&[], "when the run began, new is not as committed");
    s.git(&["add", "new"]);
    not_recorded(&[], "when the run began, new is not as committed");
    s.commit();
    // A commit made during the run.
    s.write(
        "tools/d/check.sh",
        "git -c user.name=a -c user.email=a commit --quiet --allow-empty -m x\n",
    );
    s.push();
    not_recorded(&[], "HEAD moved during the run");
    assert_eq!(s.calls(), "");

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
        not_recorded(&[], why);
    }
}

#[test]
fn a_refused_commit_identity_stops_the_run_before_every_check_even_with_nothing_to_check() {
    let s = workspace("identity");
    for _ in 0..2 {
        let (out, ran) = s.ci_with(&[], &[("FAIL", "commits")]);
        let text = said(&out);
        assert!(!out.status.success(), "{text}");
        assert!(ran.is_empty(), "{ran:?}");
        assert!(text.contains("just commits origin/main"), "{text}");
        assert!(!text.contains("ci: recorded"), "{text}");
        s.git(&["reset", "--quiet", "--hard", "origin/main"]);
    }
}

#[test]
fn nothing_to_check_is_recorded_too() {
    let s = workspace("nothing");
    s.git(&["reset", "--quiet", "--hard", "origin/main"]);
    s.write("ROADMAP.md", "two\n");
    let head = s.push();
    let (out, ran) = s.ci_with(&[], &[]);
    let text = said(&out);
    assert!(ran.is_empty(), "{ran:?}");
    assert!(
        text.contains("ci: nothing to check since origin/main\n"),
        "{text}"
    );
    assert!(text.contains(&head[..10]), "{text}");
    assert!(
        s.calls()
            .contains("s: nothing to check since origin/main\n"),
        "{}",
        s.calls()
    );
}

#[test]
fn just_ci_hands_over_what_was_typed() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let recipe = std::process::Command::new("just")
        .args(["--show", "ci"])
        .current_dir(root)
        .output()
        .unwrap();
    let text = said(&recipe);
    assert!(text.contains("[positional-arguments]\n"), "{text}");
    assert!(
        text.contains("ci *args:\n    @cargo run -q -p jw -- ci \"$@\"\n"),
        "{text}"
    );
}
