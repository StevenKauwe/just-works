//! Every test waits on events, never on the clock: a thread or process that breaks the queue makes a test fail
//! (or hang, which CI's timeout reports), and a slow machine never does.
use super::*;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

fn temp(name: &str) -> Queue {
    let d = std::env::temp_dir().join(format!("jw-queue-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    Queue::at(&d)
}

fn job(key: &str) -> Job {
    Job {
        tool: "test".into(),
        what: format!("job {key}"),
        key: key.into(),
    }
}

fn tickets(q: &Queue, lane: Lane) -> Vec<u64> {
    q.lane(lane)
        .expect("lane")
        .iter()
        .map(|e| e.ticket)
        .collect()
}

#[test]
fn lanes_have_names() {
    for lane in Lane::ALL {
        assert_eq!(lane.name().parse::<Lane>(), Ok(lane));
    }
    assert!("cpu".parse::<Lane>().is_err());
}

#[test]
fn first_come_first_served_and_lanes_are_separate() {
    let q = temp("order");
    let mut a = q.join(Lane::Gpu, job("a")).expect("a");
    let b = q.join(Lane::Gpu, job("b")).expect("b");
    let mut e = q.join(Lane::Encode, job("e")).expect("e");
    assert_eq!(tickets(&q, Lane::Gpu), [1, 2]);
    assert_eq!(b.ahead().expect("ahead").len(), 1);
    // first in each lane runs straight away
    a.wait(|_, _| panic!("a is first")).expect("a runs");
    e.wait(|_, _| panic!("e is first in its own lane"))
        .expect("e runs");
    let first = &q.lane(Lane::Gpu).expect("gpu")[0];
    assert!(first.started.is_some());
    assert_eq!(first.folder, std::env::current_dir().ok());
    assert!(q.lane(Lane::Gpu).expect("gpu")[1].started.is_none());
    drop(a);
    assert_eq!(tickets(&q, Lane::Gpu), [2]);
    assert!(b.ahead().expect("ahead").is_empty());
    // numbers are never used twice
    drop(b);
    let c = q.join(Lane::Gpu, job("c")).expect("c");
    assert_eq!(c.entry().ticket, 3);
}

#[test]
fn the_same_job_is_not_queued_twice() {
    let q = temp("twice");
    let a = q.join(Lane::Transcribe, job("song")).expect("first");
    let e = q
        .join(Lane::Transcribe, job("song"))
        .expect_err("a second copy");
    assert!(e.contains("already waiting"), "{e}");
    assert!(q.join(Lane::Gpu, job("song")).is_ok(), "another lane");
    drop(a);
    assert!(
        q.join(Lane::Transcribe, job("song")).is_ok(),
        "once it is done"
    );
}

/// A waiter runs only after the ticket ahead of it is given back, in the order they joined.
#[test]
fn a_waiter_runs_when_the_one_ahead_finishes() {
    let q = temp("wait");
    let mut a = q.join(Lane::Gpu, job("a")).expect("a");
    a.wait(|_, _| {}).expect("a");
    let log = Arc::new(Mutex::new(Vec::new()));
    let waiters: Vec<_> = ["b", "c"]
        .into_iter()
        .map(|k| {
            let mut t = q.join(Lane::Gpu, job(k)).expect("join");
            let log = Arc::clone(&log);
            let (told, heard) = std::sync::mpsc::channel();
            let handle = std::thread::spawn(move || {
                t.wait(|first, ahead| {
                    let _ = told.send((first.job.key.clone(), ahead));
                })
                .expect("wait");
                log.lock().expect("log").push(format!("{k} runs"));
                drop(t);
            });
            (handle, heard)
        })
        .collect();
    // both have seen that `a` runs (so both are waiting) before `a` is given back
    let mut handles = Vec::new();
    for ((handle, heard), ahead) in waiters.into_iter().zip([1, 2]) {
        assert_eq!(heard.recv().expect("told"), ("a".to_string(), ahead));
        handles.push(handle);
    }
    log.lock().expect("log").push("a done".into());
    drop(a);
    for h in handles {
        h.join().expect("waiter");
    }
    assert_eq!(*log.lock().expect("log"), ["a done", "b runs", "c runs"]);
    assert!(tickets(&q, Lane::Gpu).is_empty());
}

/// A ticket whose lock nobody holds (its process ended without giving it back) is removed. Made by hand here:
/// a ticket taken and let go in this process could still be held for a moment by a child another test starts
/// (a child holds its parent's open files from fork to exec).
#[test]
fn a_dead_ticket_is_cleaned_up() {
    let q = temp("dead");
    let live = q.join(Lane::Encode, job("live")).expect("live");
    let dead = Entry {
        ticket: 7,
        pid: 0,
        ..live.entry().clone()
    };
    let dead = Entry {
        job: job("dead"),
        ..dead
    };
    fs::write(
        q.ticket_path(Lane::Encode, 7, "json"),
        serde_json::to_string(&dead).expect("json"),
    )
    .expect("json");
    fs::write(q.ticket_path(Lane::Encode, 7, "lock"), "").expect("lock");
    // and a description whose ticket was never made
    fs::write(q.ticket_path(Lane::Encode, 9, "json"), "{}").expect("json");
    assert_eq!(tickets(&q, Lane::Encode), [1]);
    for (n, ext) in [(7, "json"), (7, "lock"), (9, "json")] {
        assert!(!q.ticket_path(Lane::Encode, n, ext).exists(), "{n}.{ext}");
    }
    // and the same job may be queued again
    assert!(q.join(Lane::Encode, job("dead")).is_ok());
}

/// The child half of `a_killed_job_frees_the_lane`: it takes a ticket, says so, and waits to be killed.
#[test]
fn hold_a_ticket_until_killed() {
    let Ok(dir) = std::env::var("JW_QUEUE_TEST_CHILD") else {
        return;
    };
    let mut t = Queue::at(Path::new(&dir))
        .join(Lane::Gpu, job("child"))
        .expect("child");
    t.wait(|_, _| {}).expect("child runs");
    println!("holding");
    loop {
        std::thread::park();
    }
}

#[test]
fn a_killed_job_frees_the_lane() {
    let q = temp("killed");
    let mut child = Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "tests::hold_a_ticket_until_killed",
            "--nocapture",
        ])
        .env("JW_QUEUE_TEST_CHILD", &q.dir)
        .stdout(Stdio::piped())
        .spawn()
        .expect("child");
    let mut out = BufReader::new(child.stdout.take().expect("stdout"));
    let mut line = String::new();
    while !line.contains("holding") {
        line.clear();
        assert!(
            out.read_line(&mut line).expect("read") > 0,
            "the child ended"
        );
    }
    let mut me = q.join(Lane::Gpu, job("me")).expect("me");
    let (told, heard) = std::sync::mpsc::channel();
    let waiter = std::thread::spawn(move || {
        me.wait(|first, _| {
            let _ = told.send(first.job.key.clone());
        })
        .expect("wait");
        me
    });
    assert_eq!(heard.recv().expect("told"), "child");
    child.kill().expect("kill");
    child.wait().expect("reaped");
    let me = waiter.join().expect("runs once the child is gone");
    assert_eq!(tickets(&q, Lane::Gpu), [me.entry().ticket]);
}

#[test]
fn how_long_ago() {
    assert_eq!(since("not a time"), "not a time");
    let t =
        humantime::format_rfc3339_seconds(SystemTime::now() - std::time::Duration::from_secs(185));
    // a second may pass between the stamp and the reading
    assert!(["3m 5s", "3m 6s"].contains(&since(&t.to_string()).as_str()));
}

/// A job that holds a lane waits only for a later one, so there is no circle of jobs that wait for each other.
#[test]
fn a_job_waits_only_for_lanes_after_those_it_holds() {
    for (h, holds) in Lane::ALL.into_iter().enumerate() {
        for (w, wants) in Lane::ALL.into_iter().enumerate() {
            let said = inside(&[holds], wants);
            match w.cmp(&h) {
                std::cmp::Ordering::Equal => assert_eq!(said, Ok(true)),
                std::cmp::Ordering::Greater => assert_eq!(said, Ok(false)),
                std::cmp::Ordering::Less => {
                    let why = said.expect_err("refused");
                    assert!(
                        why.contains(&format!("inside a turn in the {holds} lane")),
                        "{why}"
                    );
                }
            }
        }
    }
    assert_eq!(inside(&[], Lane::Check), Ok(false));
    // It is the last lane held that counts, and a lane held already is held, whatever else is.
    let held = [Lane::Check, Lane::Encode];
    assert!(inside(&held, Lane::Gpu).is_err());
    assert_eq!(inside(&held, Lane::Check), Ok(true));
    assert_eq!(inside(&held, Lane::Transcribe), Ok(false));
}

/// (Whatever lanes this test run was started holding, e.g. under `jw queue run gpu -- cargo test`.)
#[test]
fn held_lanes_add_up() {
    let with = held_with(Lane::Encode);
    let lanes: Vec<Lane> = with
        .split(',')
        .map(|l| l.parse().expect("a lane"))
        .collect();
    assert!(lanes.contains(&Lane::Encode));
    assert!(held().iter().all(|l| lanes.contains(l)));
    assert_eq!(held_with(Lane::Encode), with, "added once");
}
