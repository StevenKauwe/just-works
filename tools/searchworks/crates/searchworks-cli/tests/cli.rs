//! The command line as a user runs it, on the made-up pages, with a store of its own.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PAGES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../searchworks/tests/data/pages.json"
);

/// A scratch folder of this test's own, whose `store/` is the store.
struct Scratch(PathBuf);

impl Scratch {
    fn new(test: &str) -> Scratch {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("searchworks-{test}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().into()
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_searchworks"))
            .args(args)
            .env("JUST_WORKS_HOME", self.0.join("store"))
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {error}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.ok(args)).unwrap()
    }

    fn fails(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(!out.status.success(), "{args:?} should have failed");
        String::from_utf8(out.stderr).unwrap()
    }
}

#[test]
fn builds_into_the_store_and_searches_by_name() {
    let dir = Scratch::new("store");
    let report = dir.json(&["build", PAGES, "--name", "site", "--json"]);
    assert_eq!(report["pages"], 5);
    assert_eq!(report["reused"], false);
    let results = dir.json(&["search", "@site", "honey", "bake", "--json"]);
    assert_eq!(results["total"], 1);
    assert_eq!(results["hits"][0]["url"], "/pears");
    assert_eq!(
        results["hits"][0]["snippet"][1],
        json!({"text": "honey", "hit": true})
    );
    let text = dir.ok(&["search", "@site", "bread", "--limit", "1"]);
    assert!(
        text.starts_with("/bread  Sourdough bread\n    Mix flour"),
        "{text}"
    );
}

#[test]
fn writes_a_plain_file_only() {
    let dir = Scratch::new("file");
    let out = dir.path("search.idx");
    let report = dir.json(&["build", PAGES, "--no-store", "--out", &out, "--json"]);
    assert_eq!(report["id"], Value::Null);
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(report["bytes_out"], bytes.len());
    assert!(!dir.0.join("store").exists());
    let results = dir.json(&["search", &out, "nothing here", "--json"]);
    assert_eq!(results, json!({"total": 0, "hits": []}));
}

#[test]
fn says_what_is_wrong() {
    let dir = Scratch::new("wrong");
    assert!(
        dir.fails(&["search", PAGES, "bread"])
            .contains("not a searchworks index")
    );
    let pages = dir.path("pages.json");
    std::fs::write(&pages, r#"[{"url": "/", "title": "No text"}]"#).unwrap();
    assert!(
        dir.fails(&["build", &pages])
            .contains("missing field `text`")
    );
    assert!(
        dir.fails(&["build", &dir.path("absent.json")])
            .contains("absent.json")
    );
}
