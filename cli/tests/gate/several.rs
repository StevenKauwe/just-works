//! `jw merge` of several pull requests, with real git and a bare repository in GitHub's place: 1, 2 and 3 change a file
//! each, and 4 changes the same line as 1. `just ci` is the scene's own recipe, not the real one: it writes down the
//! commit it ran on, then does what `during` says.

use super::{Scene, said};
use std::process::Output;

/// `repo`, whose origin is the bare repository `someone/things`, and there the branches t1 to t4.
fn several(name: &str) -> Scene {
    let s = Scene::new(name);
    let origin = s.dir.join("someone/things");
    let origin = origin.to_str().unwrap();
    s.git(&["init", "--quiet", "--bare", origin]);
    s.git(&["remote", "set-url", "origin", origin]);
    s.git(&["config", "user.name", "a"]);
    s.git(&["config", "user.email", "a"]);
    let recipe = "ci:\n    @git rev-parse HEAD >> \"$GH_STUB/ran\"\n    @sh \"$GH_STUB/during\"\n";
    std::fs::write(s.repo.join("justfile"), recipe).unwrap();
    std::fs::write(s.gh.join("during"), "").unwrap();
    s.git(&["add", "-A"]);
    s.commit();
    s.git(&["branch", "-M", "main"]);
    s.git(&["push", "--quiet", "origin", "main"]);
    for (n, file) in [(1, "one"), (2, "two"), (3, "three"), (4, "one")] {
        s.git(&["checkout", "--quiet", "-b", &format!("t{n}"), "main"]);
        std::fs::write(s.repo.join(file), format!("{n}\n")).unwrap();
        s.git(&["add", "-A"]);
        let head = s.commit();
        s.git(&["push", "--quiet", "origin", &format!("t{n}")]);
        open(&s, n, &head, false);
    }
    s.git(&["checkout", "--quiet", "main"]);
    main_is(&s, &s.git(&["rev-parse", "main"]));
    // As if the run had been recorded, whichever commit it was on.
    let status = r#"{"statuses":[{"context":"ci/local","state":"success"}]}"#;
    std::fs::write(s.gh.join("status"), status).unwrap();
    s
}

fn open(s: &Scene, number: u32, head: &str, draft: bool) {
    let json = format!(
        r#"{{"state":"open","draft":{draft},"merged":false,"base":{{"ref":"main"}},"title":"Title {number}",
            "head":{{"sha":"{head}","ref":"t{number}"}}}}"#
    );
    s.answer("GET", &format!("pulls/{number}"), &json);
}

fn main_is(s: &Scene, sha: &str) {
    let json = format!(r#"{{"object":{{"sha":"{sha}"}}}}"#);
    s.answer("GET", "git/ref/heads/main", &json);
}

/// What `just ci` does besides, in the scene's shell.
fn during(s: &Scene, script: &str) {
    std::fs::write(s.gh.join("during"), script).unwrap();
}

/// The recipe's `just ci` records its pass.
const RECORD: &str = r#"cp "$GH_STUB/status" "$GH_STUB/GET_repos_someone_things_commits_$(git rev-parse HEAD)_status_per_page_100"
"#;

/// Every branch on the stand-in GitHub, and here, with what is checked out and its files.
fn everything(s: &Scene) -> [String; 4] {
    [
        s.git(&["ls-remote", "origin"]),
        s.git(&["for-each-ref", "refs/heads"]),
        s.git(&["symbolic-ref", "HEAD"]),
        s.git(&["status", "--porcelain"]),
    ]
}

fn runs(s: &Scene) -> Vec<String> {
    let ran = std::fs::read_to_string(s.gh.join("ran")).unwrap_or_default();
    ran.lines().map(str::to_owned).collect()
}

/// It fails, saying each of these, and leaves GitHub and the clone as they were.
#[track_caller]
fn refused(s: &Scene, args: &[&str], parts: &[&str]) -> Output {
    let before = everything(s);
    let out = s.run(args);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    for part in parts.iter().chain(&["nothing was merged"]) {
        assert!(text.contains(part), "{part:?} not in {text}");
    }
    assert_eq!(everything(s), before);
    out
}

#[test]
fn several_are_merged_in_order_as_the_one_commit_that_passed() {
    let s = several("several");
    during(&s, RECORD);
    // The user's own work is left as it is.
    s.git(&["checkout", "--quiet", "t4"]);
    std::fs::write(s.repo.join("one"), "being edited").unwrap();
    let before = everything(&s);

    let out = s.run(&["merge", "3", "1", "2", "--check"]);
    let text = said(&out);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("#3, #1, #2 merge without conflicts"),
        "{text}"
    );
    assert_eq!(everything(&s), before);
    assert!(runs(&s).is_empty());
    assert!(!s.dir.join("repo-merge").exists());

    // The run finds origin/main up to date.
    s.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    during(&s, &format!("{RECORD}git rev-parse origin/main\n"));
    let out = s.run(&["merge", "3", "1", "2"]);
    let text = said(&out);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("merged #3, #1, #2"), "{text}");
    s.git(&["fetch", "--quiet", "origin"]);
    let main = s.git(&["rev-parse", "origin/main"]);
    assert_eq!(runs(&s), [main]);
    assert_eq!(
        s.git(&[
            "log",
            "--first-parent",
            "--format=%s, %b",
            "-3",
            "origin/main"
        ]),
        "Merge pull request #2 from t2, Title 2\n\nMerge pull request #1 from t1, Title 1\n\n\
         Merge pull request #3 from t3, Title 3"
    );
    for branch in ["main", "t1", "t2", "t3"] {
        s.git(&["merge-base", "--is-ancestor", branch, "origin/main"]);
    }
    assert!(!s.git(&["ls-remote", "origin"]).contains("jw-merge"));
    assert_eq!(everything(&s)[1..], before[1..]);
    // Statuses are for `just ci` to post, and nothing is merged through GitHub's button besides.
    for method in ["POST", "PUT", "PATCH"] {
        assert!(!s.calls().contains(method), "{}", s.calls());
    }
}

#[test]
fn one_that_is_not_ready_or_conflicts_stops_all_before_any_check() {
    let s = several("several-refused");
    during(&s, RECORD);
    for check in [&[][..], &["--check"]] {
        let merge = |numbers: &[&'static str]| [&["merge"], numbers, check].concat();
        let conflict = "#4 conflicts with main and #2, #1 in one: ";
        refused(&s, &merge(&["2", "1", "4"]), &[conflict, "then on t4"]);
        refused(&s, &merge(&["1", "9"]), &["#9 couldn't be read"]);
        let out = s.run(&merge(&["1", "2", "1"]));
        assert!(said(&out).contains("#1 is named twice"), "{}", said(&out));
    }
    open(&s, 2, "none", true);
    let why = ["#2 is a draft", "`just merge 1 2`"];
    refused(&s, &["merge", "1", "2"], &why);
    refused(&s, &["merge", "1", "2", "--check"], &why);
    // What a stopped run left on GitHub, or another clone's run put there.
    s.git(&["push", "--quiet", "origin", "t4:refs/heads/jw-merge/1-3"]);
    let left = "`git push origin --delete jw-merge/1-3`";
    refused(&s, &["merge", "1", "3"], &["is on GitHub already", left]);
    assert!(runs(&s).is_empty());
}

#[test]
fn a_run_that_fails_or_is_not_recorded_merges_nothing_and_the_next_one_can() {
    let s = several("several-failed");
    during(&s, "echo half > made; exit 1\n");
    refused(&s, &["merge", "1", "2"], &["`just ci` failed on 1 2"]);
    // What the check left there is not thrown away unseen.
    refused(&s, &["merge", "1", "2"], &["repo-merge", "uncommitted"]);
    assert_eq!(runs(&s).len(), 1);
    std::fs::remove_file(s.dir.join("repo-merge/made")).unwrap();

    // GitHub knows the commit, and no pass of it.
    let none = r#"echo '{"statuses":[],"check_runs":[]}' > "$GH_STUB/status"
for asked in status_per_page_100 check-runs_check_name_ci_per_page_100; do
    cp "$GH_STUB/status" "$GH_STUB/GET_repos_someone_things_commits_$(git rev-parse HEAD)_$asked"
done
"#;
    let status = std::fs::read(s.gh.join("status")).unwrap();
    during(&s, none);
    refused(&s, &["merge", "1", "2"], &["isn't recorded on"]);
    std::fs::write(s.gh.join("status"), status).unwrap();
    during(&s, RECORD);
    let out = s.run(&["merge", "1", "2"]);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(runs(&s).len(), 3);
}

#[test]
fn a_head_or_main_that_moves_during_the_run_merges_nothing() {
    let s = several("several-moved");
    let moved = s.git(&["rev-parse", "t3"]);
    let old = s.git(&["rev-parse", "t2"]);
    // The new answer for #2 waits in a file until the run.
    open(&s, 2, &moved, false);
    let answer = s.gh.join("GET_repos_someone_things_pulls_2");
    std::fs::rename(&answer, s.gh.join("moved")).unwrap();
    open(&s, 2, &old, false);
    let script = format!("{RECORD}cp \"$GH_STUB/moved\" '{}'\n", answer.display());
    during(&s, &script);
    refused(
        &s,
        &["merge", "1", "2"],
        &["#2's head moved during the run"],
    );

    // Someone merges 3 into main meanwhile.
    open(&s, 2, &old, false);
    during(
        &s,
        &format!("{RECORD}git push --quiet origin {moved}:main\n"),
    );
    let out = s.run(&["merge", "1", "2"]);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    for part in [
        "didn't take",
        "nothing was merged",
        "`just merge 1 2` again",
    ] {
        assert!(text.contains(part), "{text}");
    }
    let there = s.git(&["ls-remote", "origin"]);
    assert!(
        there.contains(&format!("{moved}\trefs/heads/main")),
        "{there}"
    );
    assert!(!there.contains("jw-merge"), "{there}");
}

#[test]
fn a_merge_of_several_inside_a_turn_is_refused() {
    let s = several("several-held");
    let mut merge = s.jw(&super::with_stubs(), &["merge", "1", "2"]);
    let out = merge.env("JW_QUEUE_HELD", "check").output().unwrap();
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("start `just merge 1 2` without `jw queue run check`"),
        "{text}"
    );
    assert!(runs(&s).is_empty());
}

#[test]
fn a_run_waits_for_the_one_before_it() {
    let s = several("several-turns");
    during(&s, RECORD);
    let lock = std::fs::File::create(s.repo.join(".git/jw-merge.lock")).unwrap();
    lock.lock().unwrap();
    let mut second = s.jw(&super::with_stubs(), &["merge", "1", "2"]);
    let mut second = second.stdout(std::process::Stdio::piped()).spawn().unwrap();
    let mut lines = std::io::BufRead::lines(std::io::BufReader::new(second.stdout.take().unwrap()));
    let first = lines.next().unwrap().unwrap();
    assert!(first.contains("waiting for another"), "{first}");
    assert!(runs(&s).is_empty());
    drop(lock);
    lines.for_each(|l| drop(l.unwrap()));
    assert!(second.wait().unwrap().success());
    assert_eq!(runs(&s).len(), 1);
}
