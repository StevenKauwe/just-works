//! How runs of `jw ci` take turns in the `check` lane (cli/src/ci.rs), on ci.rs's made-up workspace and a queue of its
//! own. Every test waits on what a run says, and a check on its input, never on the clock.

use super::ci::{NONE, workspace};
use super::{Scene, said};
use jw_queue::{Job, Lane, Queue, Ticket};
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// Another job that holds the lane until this is dropped.
fn busy(s: &Scene) -> Ticket {
    let job = Job {
        tool: "other".into(),
        what: "long build".into(),
        key: "other".into(),
    };
    let queue = Queue::at(&s.dir.join("queue"));
    let mut ticket = queue.join(Lane::Check, job).unwrap();
    ticket.wait(|_, _| panic!("the lane is free")).unwrap();
    ticket
}

/// A run in the background, with what it says on both outputs in one pipe.
struct Run {
    child: Child,
    lines: BufReader<std::io::PipeReader>,
    text: String,
    calls: PathBuf,
}

impl Run {
    fn start(s: &Scene, name: &str, change: impl FnOnce(&mut Command)) -> Run {
        let calls = s.dir.join(name);
        let (lines, out) = std::io::pipe().unwrap();
        let mut ci = s.ci(&calls, &[]);
        ci.stdout(out.try_clone().unwrap()).stderr(out);
        change(&mut ci);
        let child = ci.stdin(Stdio::piped()).spawn().unwrap();
        Run {
            child,
            lines: BufReader::new(lines),
            text: String::new(),
            calls,
        }
    }

    /// A run in the middle of checking `a`, which goes on once this lets it, or is gone.
    fn held(s: &Scene) -> Run {
        let mut run = Run::start(s, "first", |ci| {
            ci.env("HOLD", "1");
        });
        run.says("== just a check");
        run
    }

    fn let_go(&mut self) {
        drop(self.child.stdin.take());
    }

    /// The next line that contains `part`. The run's end without one is a failure.
    #[track_caller]
    fn says(&mut self, part: &str) -> String {
        loop {
            let mut line = String::new();
            if self.lines.read_line(&mut line).unwrap() == 0 {
                panic!("it never said {part:?}: {}", self.text);
            }
            self.text += &line;
            if line.contains(part) {
                return line;
            }
        }
    }

    fn ran(&self) -> Vec<String> {
        let ran = std::fs::read_to_string(&self.calls).unwrap_or_default();
        ran.lines().map(str::to_owned).collect()
    }

    /// All it said, once it has passed.
    #[track_caller]
    fn passed(&mut self) -> String {
        self.lines.read_to_string(&mut self.text).unwrap();
        assert!(self.child.wait().unwrap().success(), "{}", self.text);
        self.text.clone()
    }
}

/// A workspace whose check of `a` waits, given HOLD, until the run's input ends, and a second worktree of it on
/// another commit, where only `d` differs.
fn two_worktrees(name: &str) -> (Scene, PathBuf) {
    let s = workspace(name);
    s.write("tools/a/check.sh", "test -z \"$HOLD\" || cat\n");
    s.push();
    s.git(&["worktree", "add", "--quiet", "../other"]);
    let other = s.dir.join("other");
    std::fs::write(other.join("tools/d/notes"), "the other's").unwrap();
    s.git(&["-C", other.to_str().unwrap(), "commit", "-qam", "x"]);
    (s, other)
}

#[test]
fn two_worktrees_take_turns_and_the_second_reuses_what_the_first_passed() {
    let (s, other) = two_worktrees("turns");
    let mut first = Run::held(&s);
    let mut second = Run::start(&s, "second", |ci| {
        ci.current_dir(&other);
    });
    let line = second.says("waiting in the check lane (1 ahead)");
    let repo = s.repo.canonicalize().unwrap();
    let what = format!("just ci origin/main in {} ", repo.display());
    let pid = format!("(process {}, for ", first.child.id());
    for part in [what.as_str(), &pid, ", since 2", "starts by itself"] {
        assert!(line.contains(part), "{part:?} not in {line}");
    }
    let queue = said(&s.run(&["queue"]));
    assert!(queue.contains(&what), "{queue}");
    assert!(queue.contains("/other  (waiting "), "{queue}");

    assert_eq!(second.ran(), NONE);
    first.let_go();
    first.passed();
    let text = second.passed();
    assert_eq!(first.ran(), ["a", "b", "c", "d"]);
    assert_eq!(second.ran(), ["d"], "{text}");
    assert_eq!(text.matches("waiting in").count(), 1, "{text}");
    assert_eq!(text.matches("ci: passed\n").count(), 1, "{text}");
}

#[test]
fn a_killed_run_frees_the_next() {
    let (s, other) = two_worktrees("turns-killed");
    let mut first = Run::held(&s);
    let mut second = Run::start(&s, "second", |ci| {
        ci.current_dir(&other);
    });
    second.says("waiting in the check lane");
    first.child.kill().unwrap();
    first.child.wait().unwrap();
    second.passed();
    assert_eq!(second.ran(), ["a", "b", "c", "d"]);
}

/// Main, the files and the commit all change while it waits: it checks, and records, what is there when its turn comes.
#[test]
fn a_run_that_waited_starts_over_with_the_files_as_they_are_then() {
    let s = workspace("turns-changed");
    s.push();
    let busy = busy(&s);
    let mut run = Run::start(&s, "run", |_| ());
    run.says("waiting in the check lane (1 ahead)");
    // Main has now all of this but a new change to `d`.
    s.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    s.write("tools/d/notes", "changed while it waited");
    let head = s.push();
    assert_eq!(run.ran(), NONE);
    drop(busy);
    let text = run.passed();
    assert_eq!(run.ran(), ["d"], "{text}");
    let recorded = format!("ci: recorded ci/local on {}\n", &head[..10]);
    assert!(text.contains(&recorded), "{text}");
    assert_eq!(s.calls().lines().count(), 1, "{}", s.calls());
}

#[test]
fn a_run_that_waited_keeps_its_arguments_and_fails_if_a_check_does() {
    let s = workspace("turns-arguments");
    s.passes();
    let busy = busy(&s);
    let mut run = Run::start(&s, "run", |ci| {
        ci.args(["HEAD~1", "--fresh"]).env("FAIL", "b");
    });
    run.says("waiting in the check lane");
    drop(busy);
    run.says("starting over");
    run.says("just b check");
    run.says("to run just this check again: just b check");
    assert!(!run.child.wait().unwrap().success());
    assert_eq!(run.ran(), ["a", "b"]);
}

#[test]
fn a_run_without_a_long_check_to_run_does_not_wait() {
    let s = workspace("turns-nothing");
    s.passes();
    let _busy = busy(&s);
    // It would wait for ever.
    assert_eq!(s.passes(), NONE);
    s.write("ROADMAP.md", "two\n");
    s.write("deny.toml", "");
    assert_eq!(s.passes(), ["deps"]);
    // What is quick fails before the wait, too.
    s.write("tools/d/crates/d/src/lib.rs", "fn  x ( ) {}\n");
    let (out, ran) = s.ci_with(&[], &[]);
    assert!(!out.status.success(), "{}", said(&out));
    assert_eq!(ran, NONE);
}

#[test]
fn the_same_run_twice_is_refused_until_something_changes() {
    let (s, _) = two_worktrees("turns-twice");
    let mut first = Run::held(&s);
    let (out, ran) = s.ci_with(&[], &[]);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    assert_eq!(ran, NONE);
    assert!(
        text.contains("is already running in the check lane"),
        "{text}"
    );

    s.write("tools/d/notes", "edited since");
    let mut second = Run::start(&s, "second", |_| ());
    second.says("waiting in the check lane (1 ahead)");
    first.let_go();
    first.passed();
    second.passed();
    // The edit came while `a` was checked, so that alone is not a pass.
    assert_eq!(second.ran(), ["a"]);
}

/// A check that takes a turn in this lane or a later one goes on, and so does a run started inside `jw queue run check`.
/// Started in a later lane's turn, a run with something to check is refused, since another run may hold this lane and
/// wait for that one.
#[test]
fn a_run_and_its_checks_never_wait_for_each_other() {
    let s = workspace("turns-nested");
    let nested = "for lane in check gpu; do \"$JW\" queue run $lane -- sh -c 'echo $JW_QUEUE_HELD' >> \"$CALLS\"; done\n";
    s.write("tools/d/check.sh", nested);
    let (out, ran) = s.ci_with(&[], &[("JW_QUEUE_HELD", "gpu")]);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("Start it without `jw queue run gpu`"),
        "{text}"
    );
    assert_eq!(ran, NONE);

    let all = ["a", "b", "c", "d", "check", "check,gpu"];
    assert_eq!(s.passes(), all);
    // The same inside `jw queue run check`, with the lane really taken: by the job that started this.
    let _outer = busy(&s);
    let (out, ran) = s.ci_with(&["--fresh"], &[("JW_QUEUE_HELD", "check")]);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(ran, all);
}
