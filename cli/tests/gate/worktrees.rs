//! `jw worktrees` (cli/src/worktrees.rs), with real git and a bare repository as origin. The clone's own main and what
//! it knows of origin's are always older than the merges, as in a clone nobody has pulled in.

use super::{Scene, said, with_stubs};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Stdio};

fn clone(name: &str) -> Scene {
    let s = Scene::new(name);
    let origin = s.dir.join("origin");
    let origin = origin.to_str().unwrap();
    s.git(&["init", "--quiet", "--bare", origin]);
    s.git(&["remote", "set-url", "origin", origin]);
    s.git(&["config", "user.name", "a"]);
    s.git(&["config", "user.email", "a"]);
    s.write(".gitignore", "target/\npkg/\n.env\n");
    s.write("file", "one\n");
    s.git(&["add", "-A"]);
    s.commit();
    s.git(&["branch", "-M", "main"]);
    s.git(&["push", "--quiet", "origin", "main"]);
    s
}

impl Scene {
    fn at(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn there(&self, name: &str, args: &[&str]) -> String {
        let at = self.at(name);
        self.git(&[&["-C", at.to_str().unwrap()], args].concat())
    }

    /// A worktree with a pushed branch of this name, one commit made there, and a build.
    fn worked_on(&self, name: &str) {
        let at = self.at(name);
        self.git(&[
            "worktree",
            "add",
            "--quiet",
            "-b",
            name,
            at.to_str().unwrap(),
        ]);
        std::fs::write(at.join(name), "new\n").unwrap();
        self.there(name, &["add", "-A"]);
        self.there(name, &["commit", "--quiet", "-m", "x"]);
        self.there(name, &["push", "--quiet", "-u", "origin", name]);
        std::fs::create_dir_all(at.join("target/debug")).unwrap();
        std::fs::write(at.join("target/debug/built"), [1; 100_000]).unwrap();
        std::fs::create_dir(at.join("pkg")).unwrap();
    }

    /// Merge these branches on origin, as GitHub does: nothing in the clone moves.
    fn merge(&self, names: &[&str]) {
        let known = self.git(&["rev-parse", "origin/main"]);
        for name in names {
            self.git(&["fetch", "--quiet", "origin", "main"]);
            let tree = self.git(&["merge-tree", "--write-tree", "origin/main", name]);
            let parents = ["-p", "origin/main", "-p", name, "-m", "Merge"];
            let commit = self.git(&[&["commit-tree", &tree], &parents[..]].concat());
            self.git(&["push", "--quiet", "origin", &format!("{commit}:main")]);
        }
        self.git(&["update-ref", "refs/remotes/origin/main", &known]);
    }

    fn finished(&self, names: &[&str]) {
        for name in names {
            self.worked_on(name);
        }
        self.merge(names);
    }

    /// What `--json` says of every worktree.
    #[track_caller]
    fn rows(&self, args: &[&str]) -> Vec<Value> {
        let out = self.run(&[&["worktrees", "--json"], args].concat());
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", said(&out)))
    }

    /// `--apply` leaves each of these, and the only reason is the one given.
    #[track_caller]
    fn kept(&self, each: &[(&str, &str)]) {
        for args in [&[][..], &["--apply"]] {
            let rows = self.rows(args);
            for (name, why) in each {
                let row = of(&rows, name);
                assert_eq!(row["finished"], false, "{row}");
                let keep = row["keep"].as_array().unwrap();
                assert_eq!(keep.len(), 1, "{row}");
                let said = keep[0].as_str().unwrap();
                assert!(said.contains(why), "{why:?} not in {row}");
                assert!(self.at(name).join("file").exists());
            }
        }
    }

    /// Everything a listing could change: origin, the clone's branches, worktrees and stashes, and a worktree's index.
    fn all_of_it(&self, name: &str) -> [String; 5] {
        let folder = self.there(name, &["rev-parse", "--absolute-git-dir"]);
        let index = std::fs::metadata(format!("{folder}/index")).unwrap();
        [
            self.git(&["ls-remote", "origin"]),
            self.git(&["for-each-ref", "refs/heads", "refs/stash"]),
            self.git(&["worktree", "list", "--porcelain"]),
            self.there(
                name,
                &["--no-optional-locks", "status", "--porcelain", "--ignored"],
            ),
            format!("{:?}", index.modified().unwrap()),
        ]
    }
}

/// The row of the worktree in the folder `name`.
#[track_caller]
fn of<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    let end = format!("/{name}");
    let row = rows
        .iter()
        .find(|r| r["path"].as_str().unwrap().ends_with(&end));
    row.unwrap_or_else(|| panic!("no {name} in {rows:?}"))
}

#[test]
fn a_finished_one_is_listed_then_removed_with_its_local_branch() {
    let s = clone("worktrees-finished");
    s.finished(&["before"]);
    s.worked_on("done");
    // Its last commit brings in main, as one that is about to be merged does.
    s.there("done", &["fetch", "--quiet", "origin"]);
    s.there("done", &["merge", "--quiet", "--no-edit", "origin/main"]);
    s.there("done", &["push", "--quiet"]);
    s.merge(&["done"]);
    s.worked_on("open");
    // Git would write down that this is still the same file.
    std::fs::write(s.at("done").join("file"), "one\n").unwrap();
    let before = s.all_of_it("done");

    let out = s.run(&["worktrees"]);
    let text = said(&out);
    assert!(out.status.success(), "{text}");
    for part in [
        "finished ",
        "(done)",
        "2 finished",
        "1 commit(s) not in main, all pushed",
    ] {
        assert!(text.contains(part), "{part:?} not in {text}");
    }
    let rows = s.rows(&[]);
    let row = of(&rows, "done");
    assert_eq!(row["finished"], true, "{row}");
    assert_eq!(row["branch"], "done", "{row}");
    assert!(row["build_bytes"].as_u64().unwrap() >= 100_000, "{row}");
    assert!(row["last_used"].as_u64().unwrap() > 0, "{row}");
    assert_eq!(s.all_of_it("done"), before);

    let out = s.run(&["worktrees", "--apply"]);
    let text = said(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("removed "), "{text}");
    assert!(!s.at("done").exists());
    assert_eq!(
        s.git(&["branch", "--format=%(refname:short)"]),
        "main\nopen"
    );
    assert!(s.at("open/target/debug/built").exists());
    assert_eq!(s.git(&["ls-remote", "origin"]), before[0]);
}

#[test]
fn one_with_work_in_it_is_kept() {
    let s = clone("worktrees-work");
    s.finished(&[
        "edited", "new", "hidden", "secret", "stashed", "locked", "bisected",
    ]);
    let write = |path: &str| std::fs::write(s.at(path), "two\n").unwrap();
    write("edited/file");
    write("new/unknown");
    s.git(&["config", "status.showUntrackedFiles", "no"]);
    s.there("hidden", &["update-index", "--assume-unchanged", "file"]);
    write("hidden/file");
    write("secret/.env");
    write("stashed/file");
    s.there("stashed", &["stash", "push", "--quiet"]);
    s.git(&["worktree", "lock", s.at("locked").to_str().unwrap()]);
    s.there("bisected", &["bisect", "start"]);
    s.worked_on("open");
    s.there("open", &["commit", "--quiet", "--allow-empty", "-m", "x"]);

    s.kept(&[
        ("edited", "1 uncommitted change(s)"),
        ("new", "1 uncommitted change(s)"),
        ("hidden", "overlook changes to file"),
        ("secret", ".env is ignored by git"),
        ("stashed", "1 stash(es)"),
        ("locked", "locked"),
        ("bisected", "in the middle of something (BISECT_LOG)"),
        ("open", "2 commit(s) not in main, 1 not pushed"),
    ]);
}

/// Every one of these is in main. None has a commit that was made there, on the branch it has now.
#[test]
fn one_just_made_is_kept() {
    let s = clone("worktrees-fresh");
    s.finished(&["done", "moved"]);
    let add = |name: &str, args: &[&str]| {
        let at = s.at(name);
        let add = ["worktree", "add", "--quiet", at.to_str().unwrap()];
        s.git(&[&add, args].concat());
    };
    add("fresh", &["-b", "fresh"]);
    add("detached", &["--detach", "done"]);
    add("next", &["-b", "next", "done"]);
    // Brought up to date, with nothing committed.
    add("updated", &["-b", "updated"]);
    s.there("updated", &["merge", "--quiet", "--ff-only", "done"]);
    // The next branch in the worktree of the last, and that one checked out again elsewhere.
    s.there("moved", &["checkout", "--quiet", "-b", "second"]);
    add("again", &["moved"]);
    let names = ["fresh", "detached", "next", "updated", "moved", "again"];
    s.kept(&names.map(|name| (name, "nothing of its own yet")));
}

#[test]
fn the_clones_own_places_are_kept() {
    let s = clone("worktrees-places");
    s.finished(&["here", "repo-merge"]);
    let mut inside = s.jw(&with_stubs(), &["worktrees", "--apply"]);
    let text = said(&inside.current_dir(s.at("here/target")).output().unwrap());
    assert!(text.contains("you are in it"), "{text}");
    assert!(s.at("here").exists());
    s.kept(&[("repo-merge", "`just merge` keeps it")]);
    let rows = s.rows(&["--apply"]);
    let main = of(&rows, "repo");
    assert_eq!(main["keep"][0], "the main checkout", "{main}");
}

#[test]
fn nothing_is_finished_while_origin_cannot_be_read() {
    let s = clone("worktrees-offline");
    s.finished(&["done"]);
    s.git(&["fetch", "--quiet", "origin"]);
    s.git(&["remote", "set-url", "origin", "/nowhere"]);
    s.kept(&[("done", "main couldn't be fetched")]);
}

#[test]
fn one_with_a_job_in_the_queue_is_kept_until_the_job_is_over() {
    let s = clone("worktrees-queue");
    s.finished(&["running", "waiting", "other"]);
    let running = Queued::new(&s, "running", "running");
    let waiting = Queued::new(&s, "waiting", "waiting in the check lane");
    assert_eq!(of(&s.rows(&[]), "other")["finished"], true);

    // A ticket of an older `jw` doesn't say where it is from, so it could be from anywhere.
    let ticket = s.dir.join("queue/check/000000000002.json");
    let text = std::fs::read_to_string(&ticket).unwrap();
    let mut old: Value = serde_json::from_str(&text).unwrap();
    old.as_object_mut().unwrap().remove("folder").unwrap();
    std::fs::write(&ticket, old.to_string()).unwrap();
    s.kept(&[(
        "other",
        "job #2 in the check lane doesn't say where it is from",
    )]);

    std::fs::write(&ticket, text).unwrap();
    s.kept(&[
        ("running", "job #1 in the check lane is from here"),
        ("waiting", "job #2 in the check lane is from here"),
    ]);
    drop(waiting);
    drop(running);
    let rows = s.rows(&[]);
    for name in ["running", "waiting"] {
        assert_eq!(of(&rows, name)["finished"], true);
    }
}

/// The hook makes a file in `second` when the branch `first` goes.
#[test]
fn work_that_starts_after_the_listing_is_kept() {
    let s = clone("worktrees-late");
    s.finished(&["first", "second"]);
    let stubs = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stub");
    s.git(&["config", "core.hooksPath", stubs]);
    let mut apply = s.jw(&with_stubs(), &["worktrees", "--apply"]);
    let out = apply.env("TOUCH", s.at("second/late")).output().unwrap();
    let text = said(&out);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("after all: 1 uncommitted change(s)"),
        "{text}"
    );
    assert!(!s.at("first").exists(), "{text}");
    assert!(s.at("second/late").exists());
    assert!(s.git(&["branch"]).contains("second"));
}

/// Without the branch on origin to compare with, git compares with the clone's own main, which is old.
#[test]
fn what_git_refuses_is_said_and_the_rest_goes_on() {
    let s = clone("worktrees-refused");
    s.finished(&["a", "b"]);
    s.there("a", &["branch", "--unset-upstream"]);
    let out = s.run(&["worktrees", "--apply"]);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    assert!(text.contains("but not its branch: "), "{text}");
    assert!(text.contains("not fully merged"), "{text}");
    assert!(!text.contains("-D"), "{text}");
    assert_eq!(s.git(&["branch", "--format=%(refname:short)"]), "a\nmain");
    assert!(!s.at("a").exists() && !s.at("b").exists());
}

/// `jw queue run check` in the worktree `name`, until dropped, once it says `part`.
struct Queued(Child);

impl Queued {
    fn new(s: &Scene, name: &str, part: &str) -> Queued {
        let (lines, out) = std::io::pipe().unwrap();
        let mut queue = s.jw(
            &std::env::var("PATH").unwrap(),
            &[
                "queue",
                "run",
                "check",
                "--",
                "sh",
                "-c",
                "echo running; cat",
            ],
        );
        queue.current_dir(s.at(name)).stdin(Stdio::piped());
        queue.stdout(out.try_clone().unwrap()).stderr(out);
        let child = queue.spawn().unwrap();
        drop(queue);
        let mut lines = BufReader::new(lines).lines();
        assert!(lines.any(|l| l.unwrap().contains(part)), "never {part}");
        Queued(child)
    }
}

impl Drop for Queued {
    fn drop(&mut self) {
        // Killed, since one that waits for its turn doesn't read its input. What it runs ends with that.
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}
