use super::*;
use serde_json::json;

/// A store in a fresh folder, removed afterwards.
struct Temp(Store);

impl Temp {
    fn new(what: &str) -> Temp {
        let root = std::env::temp_dir().join(format!("jw-store-{what}-{}", unique()));
        Temp(Store::at(&root))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.root());
    }
}

fn spec(n: u32) -> Spec {
    Spec::new(
        "demo.thing",
        "1.0.0",
        json!({ "n": n, "b": [1, 2], "a": { "y": 1, "x": 2 } }),
    )
}

fn put(s: &Store, n: u32, bytes: usize, opts: &Options) -> Saved {
    s.put(spec(n), opts, |dir| {
        fs::write(dir.join("out.bin"), vec![7u8; bytes]).map_err(|e| e.to_string())
    })
    .unwrap()
}

#[test]
fn ids_are_stable_and_follow_from_what_made_them() {
    let id = spec(1).id().unwrap();
    assert!(is_id(&id) && id.starts_with("demo.thing:"), "{id}");
    // the same however the parameters' keys were ordered
    let reordered = Spec::new(
        "demo.thing",
        "1.0.0",
        json!({ "a": { "x": 2, "y": 1 }, "b": [1, 2], "n": 1 }),
    );
    assert_eq!(reordered.clone().id().unwrap(), id);
    // pinned: an id must not change between builds or machines
    assert_eq!(id, "demo.thing:124b9cd82652889c");
    assert_ne!(spec(2).id().unwrap(), id);
    assert_ne!(
        Spec::new("demo.thing", "1.0.1", spec(1).params)
            .id()
            .unwrap(),
        id,
        "the version counts"
    );
    assert_ne!(
        Spec::new("demo.other", "1.0.0", spec(1).params)
            .id()
            .unwrap()
            .split(':')
            .nth(1),
        id.split(':').nth(1)
    );
    // an input's content counts, not its path
    let t = Temp::new("ids");
    fs::create_dir_all(t.0.root()).unwrap();
    let (a, b) = (t.0.root().join("a.txt"), t.0.root().join("b.txt"));
    fs::write(&a, "same").unwrap();
    fs::write(&b, "same").unwrap();
    let with = |p: &Path, role: &str| spec(1).input(Input::file(role, p)).id().unwrap();
    assert_eq!(with(&a, "train"), with(&b, "train"));
    assert_ne!(with(&a, "train"), with(&a, "test"), "the role counts");
    fs::write(&b, "other").unwrap();
    assert_ne!(with(&a, "train"), with(&b, "train"));
    assert!(Spec::new("Demo", "1", json!(null)).id().is_err());
    assert!(
        !is_id("demo.thing:1DC3E39BEC1BD0B9") && !is_id("model.tirs") && !is_id("demo.thing:123")
    );
}

#[test]
fn putting_the_same_thing_twice_makes_it_once() {
    let t = Temp::new("idempotent");
    let first = put(&t.0, 1, 10, &Options::default());
    assert!(!first.reused);
    assert_eq!(first.artifact.meta.bytes, 10);
    assert_eq!(first.artifact.path(), first.artifact.dir.join("out.bin"));
    let mut called = false;
    let again =
        t.0.put(spec(1), &Options::default(), |_| {
            called = true;
            Ok(())
        })
        .unwrap();
    assert!(again.reused && !called, "found, not made again");
    assert_eq!(again.artifact.meta.id, first.artifact.meta.id);
    assert_eq!(t.0.list().unwrap().len(), 1);
    let meta: Meta =
        serde_json::from_str(&fs::read_to_string(first.artifact.dir.join(META)).unwrap()).unwrap();
    assert_eq!(
        (
            meta.tool.as_str(),
            meta.kind.as_str(),
            meta.tool_version.as_str()
        ),
        ("demo", "demo.thing", "1.0.0")
    );
}

#[test]
fn a_failed_make_leaves_nothing_behind() {
    let t = Temp::new("atomic");
    let e =
        t.0.put(spec(1), &Options::default(), |dir| {
            fs::write(dir.join("half.bin"), b"half").unwrap();
            Err("the tool failed".into())
        })
        .unwrap_err();
    assert_eq!(e, "the tool failed");
    assert!(t.0.get(&spec(1).id().unwrap()).is_err());
    assert!(t.0.list().unwrap().is_empty());
    assert_eq!(
        fs::read_dir(t.0.root().join("tmp")).unwrap().count(),
        0,
        "the half-made folder is gone"
    );
    // and the next try makes it
    assert!(!put(&t.0, 1, 3, &Options::default()).reused);
}

#[test]
fn references_resolve_by_id_and_name() {
    let t = Temp::new("names");
    let a = put(
        &t.0,
        1,
        1,
        &Options {
            name: Some("best".into()),
            ..Default::default()
        },
    )
    .artifact
    .meta
    .id;
    let b = put(&t.0, 2, 1, &Options::default()).artifact.meta.id;
    assert_eq!(t.0.lookup("demo", &a).unwrap(), a);
    assert_eq!(t.0.lookup("demo", "@best").unwrap(), a);
    assert_eq!(
        t.0.lookup("other", "@best").unwrap(),
        a,
        "another tool's name, when only one tool has it"
    );
    t.0.set_name(&b, "best").unwrap();
    assert_eq!(t.0.lookup("demo", "@best").unwrap(), b, "a name moves");
    assert!(
        t.0.lookup("demo", "@nope")
            .unwrap_err()
            .contains("no artifact is named nope")
    );
    assert!(t.0.lookup("demo", "@../x").is_err());
    assert!(t.0.set_name(&b, ".hidden").is_err());
    // a tool's own names come first
    let other =
        t.0.put(
            Spec::new("other.thing", "1", json!(1)),
            &Options::default(),
            |_| Ok(()),
        )
        .unwrap()
        .artifact
        .meta
        .id;
    t.0.set_name(&other, "best").unwrap();
    assert_eq!(t.0.lookup("other", "@best").unwrap(), other);
    assert_eq!(t.0.lookup("demo", "@best").unwrap(), b);
    assert!(
        t.0.lookup("third", "@best")
            .unwrap_err()
            .contains("more than one")
    );
    // a plain path is a path, and never touches the store
    let (path, input) = t.0.input("demo", "train", "data/train.csv").unwrap();
    assert_eq!(path, Path::new("data/train.csv"));
    assert!(input.id.is_none());
    let (path, input) = t.0.input("demo", "model", "@best").unwrap();
    assert_eq!(
        (path, input.id),
        (t.0.get(&b).unwrap().dir.join("out.bin"), Some(b.clone()))
    );
    // removing one removes its names
    t.0.remove(&b).unwrap();
    assert!(t.0.lookup("demo", "@best").is_err() || t.0.lookup("demo", "@best").unwrap() == other);
    assert!(t.0.names().unwrap().iter().all(|n| n.2 != b));
}

#[test]
fn gc_removes_what_expired_but_not_what_is_kept_or_named() {
    let t = Temp::new("ttl");
    let zero = Some(Duration::ZERO);
    let gone = put(
        &t.0,
        1,
        1,
        &Options {
            ttl: zero,
            ..Default::default()
        },
    )
    .artifact
    .meta
    .id;
    let kept = put(
        &t.0,
        2,
        1,
        &Options {
            ttl: zero,
            keep: true,
            ..Default::default()
        },
    )
    .artifact
    .meta
    .id;
    let named = put(
        &t.0,
        3,
        1,
        &Options {
            ttl: zero,
            name: Some("n".into()),
            ..Default::default()
        },
    )
    .artifact
    .meta
    .id;
    let later = put(
        &t.0,
        4,
        1,
        &Options {
            ttl: Some(Duration::from_secs(3600)),
            ..Default::default()
        },
    )
    .artifact
    .meta
    .id;
    let forever = put(&t.0, 5, 1, &Options::default()).artifact.meta.id;
    assert_eq!(t.0.gc().unwrap(), vec![gone.clone()]);
    for id in [kept, named, later, forever] {
        assert!(t.0.get(&id).is_ok(), "{id}");
    }
    // the config's default time to live applies when --ttl is not given
    t.0.set_config("ttl", "0s").unwrap();
    let defaulted = put(&t.0, 6, 1, &Options::default()).artifact;
    assert!(defaulted.meta.expires.is_some());
    assert_eq!(t.0.gc().unwrap(), vec![defaulted.meta.id]);
}

#[test]
fn over_budget_collects_expired_then_least_recently_used_sparing_kept_named_and_their_inputs() {
    let t = Temp::new("budget");
    t.0.set_config("budget", "1000").unwrap();
    t.0.set_config("warn_at", "800").unwrap();
    let opts = Options::default();
    let old = put(&t.0, 1, 200, &opts).artifact.meta.id;
    let kept = put(
        &t.0,
        2,
        200,
        &Options {
            keep: true,
            ..Default::default()
        },
    )
    .artifact
    .meta
    .id;
    let named = put(
        &t.0,
        3,
        200,
        &Options {
            name: Some("n".into()),
            ..Default::default()
        },
    )
    .artifact
    .meta
    .id;
    // an input of a kept result is kept too
    let base = put(&t.0, 4, 100, &opts).artifact.meta.id;
    let on_base =
        t.0.put(
            spec(5).input(Input::artifact("base", &base)),
            &Options {
                keep: true,
                ..Default::default()
            },
            |_| Ok(()),
        )
        .unwrap()
        .artifact
        .meta
        .id;
    let recent = put(&t.0, 6, 100, &opts).artifact.meta.id;
    let expired = put(
        &t.0,
        7,
        100,
        &Options {
            ttl: Some(Duration::ZERO),
            ..Default::default()
        },
    )
    .artifact
    .meta
    .id;
    // made first, but used last
    std::thread::sleep(Duration::from_millis(2));
    t.0.resolve("demo", &old).unwrap();
    assert_eq!(
        t.0.usage().unwrap().total,
        900,
        "within budget: nothing collected yet"
    );
    // 250 more is 1150: the expired one goes (1050), then the least recently used unprotected one, `recent`
    // (950); `old` was used since, and the new one is spared
    let newest = put(&t.0, 8, 250, &opts).artifact.meta.id;
    let left: Vec<String> = t.0.list().unwrap().into_iter().map(|a| a.meta.id).collect();
    assert!(
        !left.contains(&expired) && !left.contains(&recent),
        "{left:?}"
    );
    for id in [&old, &kept, &named, &base, &on_base, &newest] {
        assert!(left.contains(id), "{id} stays: {left:?}");
    }
    assert!(t.0.usage().unwrap().total <= 1000);
}

#[test]
fn config_sizes_and_settings() {
    assert_eq!(parse_size("20GB").unwrap(), 20_000_000_000);
    assert_eq!(parse_size("1.5 GB").unwrap(), 1_500_000_000);
    assert_eq!(parse_size("2GiB").unwrap(), 2 << 30);
    assert_eq!(parse_size("4096").unwrap(), 4096);
    assert!(parse_size("lots").is_err() && parse_size("5XB").is_err());
    let t = Temp::new("config");
    assert_eq!(t.0.config().unwrap(), Config::default());
    assert!(t.0.set_config("budget", "huge").is_err());
    assert!(t.0.set_config("colour", "blue").is_err());
    t.0.set_config("ttl", "7d").unwrap();
    assert_eq!(
        t.0.config().unwrap().ttl().unwrap(),
        Some(Duration::from_secs(7 * 86400))
    );
    t.0.set_config("ttl", "none").unwrap();
    assert_eq!(t.0.config().unwrap().ttl, None);
}

#[test]
fn fetch_pinned_checks_size_and_hash_once() {
    let t = Temp::new("fetch");
    fs::create_dir_all(t.0.root()).unwrap();
    let src = t.0.root().join("model.bin");
    fs::write(&src, b"abc").unwrap();
    let url = format!("file://{}", src.display());
    let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let got = t.0.fetch_pinned(&url, 3, sha).unwrap();
    assert_eq!(got, t.0.cache_path(sha));
    assert_eq!(fs::read(&got).unwrap(), b"abc");
    // there already: not read again (the source is gone)
    fs::remove_file(&src).unwrap();
    assert_eq!(t.0.fetch_pinned(&url, 3, sha).unwrap(), got);
    // a wrong size or hash is refused and leaves nothing
    fs::write(&src, b"abd").unwrap();
    let wrong = "0".repeat(64);
    assert!(
        t.0.fetch_pinned(&url, 3, &wrong)
            .unwrap_err()
            .contains("does not match")
    );
    assert!(
        t.0.fetch_pinned(&url, 2, &wrong)
            .unwrap_err()
            .contains("larger than")
    );
    assert!(!t.0.cache_path(&wrong).exists());
    assert_eq!(fs::read_dir(t.0.root().join("tmp")).unwrap().count(), 0);
    assert!(
        t.0.fetch_pinned("ftp://x/y", 3, sha.get(..63).unwrap_or_default())
            .is_err()
    );
    assert!(
        t.0.fetch_pinned("ftp://x/y", 3, &"1".repeat(64))
            .unwrap_err()
            .contains("only https")
    );
    assert_eq!(t.0.usage().unwrap().cache, 3);
}

#[test]
fn fetch_pinned_over_http() {
    use std::io::Write;
    use std::net::TcpListener;
    let t = Temp::new("http");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut req = [0u8; 1024];
        let _ = s.read(&mut req).unwrap();
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc")
            .unwrap();
    });
    let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let got =
        t.0.fetch_pinned(&format!("http://127.0.0.1:{port}/m.bin"), 3, sha)
            .unwrap();
    server.join().unwrap();
    assert_eq!(fs::read(got).unwrap(), b"abc");
}

#[test]
fn folders_hash_by_their_files() {
    let t = Temp::new("dirs");
    let (a, b) = (t.0.root().join("a"), t.0.root().join("b"));
    for d in [&a, &b] {
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("sub/x"), "1").unwrap();
        fs::write(d.join("y"), "2").unwrap();
    }
    assert_eq!(sha256_path(&a).unwrap(), sha256_path(&b).unwrap());
    fs::write(b.join("sub/x"), "3").unwrap();
    assert_ne!(sha256_path(&a).unwrap(), sha256_path(&b).unwrap());
}

/// A resumable result keeps what a stopped attempt made, the next attempt carries on from it, and the finished
/// result is the same as one made in one go.
#[test]
fn a_resumable_result_picks_up_where_it_stopped() {
    let t = Temp::new("resume");
    let s = &t.0;
    let opts = Options::default();
    let stopped = s.put_resumable(spec(1), &opts, |dir| {
        fs::write(dir.join("part1"), b"one").map_err(|e| e.to_string())?;
        Err("stopped".into())
    });
    assert_eq!(stopped.unwrap_err(), "stopped");
    assert!(
        s.get(&spec(1).id().unwrap()).is_err(),
        "nothing half made in artifacts/"
    );
    assert!(s.usage().unwrap().work > 0);
    let saved = s
        .put_resumable(spec(1), &opts, |dir| {
            assert!(
                dir.join("part1").is_file(),
                "what the stopped attempt made is there"
            );
            fs::write(dir.join("part2"), b"two").map_err(|e| e.to_string())
        })
        .unwrap();
    assert!(!saved.reused);
    assert_eq!(saved.artifact.entries(), ["part1", "part2"]);
    assert_eq!(s.usage().unwrap().work, 0);
    assert!(
        fs::read_dir(s.root().join("work"))
            .unwrap()
            .next()
            .is_none()
    );
}

/// One command at a time makes a given id: the lock is an OS file lock, let go when its process ends.
#[test]
fn a_resumable_result_is_made_by_one_command_at_a_time() {
    let t = Temp::new("resume-one");
    let s = &t.0;
    let id = spec(2).id().unwrap();
    let held = s.hold_work(&id).unwrap();
    let e = s
        .put_resumable(spec(2), &Options::default(), |_| Ok(()))
        .unwrap_err();
    assert!(e.contains("being made by another command"), "{e}");
    drop(held);
    assert!(
        s.put_resumable(spec(2), &Options::default(), |_| Ok(()))
            .is_ok()
    );
}

#[cfg(unix)]
#[test]
fn gc_removes_work_untouched_for_a_week() {
    let t = Temp::new("resume-gc");
    let s = &t.0;
    for n in [3, 4] {
        let _ = s.put_resumable(spec(n), &Options::default(), |dir| {
            fs::write(dir.join("part"), b"x").map_err(|e| e.to_string())?;
            Err("stopped".into())
        });
    }
    let old = s.root().join("work").join(spec(3).id().unwrap());
    fs::File::open(&old)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(8 * 24 * 3600))
        .unwrap();
    s.gc().unwrap();
    assert!(!old.exists(), "a week old");
    assert!(
        s.root().join("work").join(spec(4).id().unwrap()).is_dir(),
        "recent"
    );
}

/// Store ids and recorded hashes outlive the build that made them: these values were made independently of this code.
#[test]
fn hashes_and_ids_are_the_ones_already_in_stores() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let mut spec = Spec::new("demo.thing", "1", json!({ "b": 2, "a": [1, "x"] })).input(
        Input::hashed("file", Path::new("unused"), &sha256_hex(b"abc")),
    );
    assert_eq!(spec.id().unwrap(), "demo.thing:96cf3db16b2b2e04");
}
