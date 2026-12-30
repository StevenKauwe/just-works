use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use image::imageops;
use jw_store::{Input, Options, Spec, Store};
use serde_json::{Value, json};

struct Test {
    root: PathBuf,
}

impl Test {
    fn new() -> Self {
        static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        loop {
            let serial = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "brushworks-cli-studio-{}-{stamp}-{serial}",
                std::process::id()
            ));
            match fs::create_dir(&root) {
                Ok(()) => return Self { root },
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create Studio test store: {error}"),
            }
        }
    }

    fn cli(&self, args: &[&str], input: Option<&Value>) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_brushworks"));
        cmd.args(args)
            .current_dir(&self.root)
            .env("JUST_WORKS_HOME", self.root.join("store"));
        // A file, not a pipe: a command that refuses its other arguments ends without reading, which would break the pipe
        // while the test still writes to it.
        if let Some(input) = input {
            let typed = self.root.join("stdin.json");
            fs::write(&typed, serde_json::to_vec(input).unwrap()).unwrap();
            cmd.stdin(fs::File::open(typed).unwrap());
        } else {
            cmd.stdin(Stdio::null());
        }
        cmd.output().unwrap()
    }

    fn result(&self, args: &[&str], input: Option<&Value>) -> Value {
        let result = self.cli(args, input);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice(&result.stdout).unwrap()
    }

    fn error(&self, args: &[&str], input: Option<&Value>, why: &str) {
        let result = self.cli(args, input);
        assert!(
            !result.status.success() && result.stdout.is_empty(),
            "{result:?}"
        );
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(why),
            "{result:?}"
        );
    }

    fn program_file(&self, id: &str) -> PathBuf {
        self.root
            .join("store/artifacts")
            .join(id)
            .join("program.json")
    }

    fn start(&self, opts: &[&str]) -> Value {
        let mut args = vec!["studio", "start", "-", "--json"];
        args.extend_from_slice(opts);
        self.result(&args, Some(&blank()))
    }

    /// The ordinary `render` verb painting a revision: its receipt and the PNG it wrote.
    fn render(&self, id: &str, path: &str, options: &[&str]) -> (Value, Vec<u8>) {
        let mut args = vec!["render", id, "--device", "cpu", "--out", path];
        args.extend_from_slice(options);
        let result = self.result(&args, None);
        (result, fs::read(self.root.join(path)).unwrap())
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn blank() -> Value {
    json!({
        "format":"brushworks-program/1",
        "canvas":{"width":400,"height":250,"ground":"#596a5b"},
        "palette":{"iron":"#7e5247","peach":"#eabe8b"},
        "brushes":{"dry-flat":{"tool":"flat","wet":0.13,"tooth":0.21,"load":1.1}},
        "passes":[]
    })
}

fn marks() -> Value {
    json!({
        "name":"two sweeps","items":[
            {"stroke":{
                "seed":9817,"path":[[15,135],[200,120],[334,43]],"color":"iron","alt":"peach",
                "nib":{"width":76,"angle":58,"edge":0.18},"brush":"dry-flat",
                "clip":{"points":[[20,31],[350,28],[390,183],[23,196]],"feather":3}
            }},
            {"stroke":{
                "seed":9818,"path":[[25,141],[168,107],[285,98]],"color":"peach","carry":"iron",
                "widths":[28,47,28],"tool":"filbert","pickup":0.4,"opacity":0.6
            }}
        ]
    })
}

fn id(receipt: &Value) -> &str {
    receipt["id"].as_str().unwrap()
}

#[test]
fn studio_preserves_native_programs_and_revision_history_between_processes() {
    let t = Test::new();
    let first = t.start(&["--name", "study"]);
    assert!(id(&first).starts_with("brushworks.studio:"));
    assert_eq!(first["canvas"], json!([400, 250]));
    assert_eq!(first["parent"], Value::Null);
    assert_eq!(first["reused"], false);

    fs::write(
        t.root.join("blank.json"),
        serde_json::to_vec_pretty(&blank()).unwrap(),
    )
    .unwrap();
    let repeat = t.result(&["studio", "start", "blank.json", "--json"], None);
    assert_eq!(id(&repeat), id(&first));
    assert_eq!(repeat["reused"], true);

    let (_, before) = t.render("@study", "blank.png", &[]);
    let edited = t.result(
        &[
            "studio", "apply", "@study", "-", "--name", "study", "--json",
        ],
        Some(&marks()),
    );
    assert_eq!(edited["parent"], id(&first));
    assert_eq!(edited["passes"], 1);
    assert_ne!(id(&edited), id(&first));
    let (published, full) = t.render("@study", "full.png", &[]);
    assert_eq!(published["brushstrokes"], 2);
    assert_ne!(full, before);
    assert_eq!(t.render(id(&first), "old.png", &[]).1, before);

    let again = t.result(
        &["studio", "apply", id(&first), "-", "--json"],
        Some(&marks()),
    );
    assert_eq!(id(&again), id(&edited));
    assert_eq!(again["reused"], true);
    let branch = t.result(
        &[
            "studio",
            "branch",
            id(&edited),
            "softer-edge",
            "--keep",
            "--json",
        ],
        None,
    );
    assert_eq!(branch["parent"], id(&edited));
    assert_ne!(id(&branch), id(&edited));
    assert_eq!(branch["program_sha256"], edited["program_sha256"]);
    assert_eq!(
        fs::read(t.program_file(id(&branch))).unwrap(),
        fs::read(t.program_file(id(&edited))).unwrap()
    );
    assert_eq!(t.render(id(&branch), "alternative.png", &[]).1, full);

    let listing = t.result(&["list", "--json"], None);
    let kept = listing
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id(&branch))
        .unwrap();
    assert_eq!(kept["protected"], true);
    let artifact = t
        .root
        .join("store/artifacts")
        .join(id(&edited))
        .join("artifact.json");
    let meta: Value = serde_json::from_slice(&fs::read(artifact).unwrap()).unwrap();
    assert_eq!(meta["inputs"], json!([{"role":"parent","id":id(&first)}]));

    let native = image::load_from_memory(&full).unwrap().to_rgb8();
    let (thumbnail, small) = t.render(id(&edited), "thumb.png", &["--thumbnail"]);
    assert_eq!(thumbnail["image"], json!([320, 200]));
    assert_eq!(
        image::load_from_memory(&small).unwrap().to_rgb8(),
        imageops::resize(&native, 320, 200, imageops::FilterType::Triangle)
    );
    let (cropped, crop) = t.render(id(&edited), "crop.png", &["--crop", "60,65,132,103"]);
    assert_eq!(cropped["image"], json!([72, 38]));
    assert_eq!(
        image::load_from_memory(&crop).unwrap().to_rgb8(),
        imageops::crop_imm(&native, 60, 65, 72, 38).to_image()
    );
}

#[test]
fn studio_rejects_bad_passes_crops_and_other_kinds() {
    let t = Test::new();
    let start = t.start(&["--name", "plane"]);
    let id = id(&start);
    let mut bad_pass = marks();
    bad_pass["items"][0]["stroke"]["color"] = json!("no-such-colour");
    t.error(
        &[
            "studio", "apply", "@plane", "-", "--name", "plane", "--json",
        ],
        Some(&bad_pass),
        "no-such-colour",
    );
    let artifacts = t.root.join("store/artifacts");
    assert_eq!(fs::read_dir(&artifacts).unwrap().count(), 1);
    assert_eq!(
        fs::read_to_string(t.root.join("store/names/brushworks/plane"))
            .unwrap()
            .trim(),
        id
    );

    t.error(
        &["render", id, "--crop", "399,10,407,13", "--out", "bad.png"],
        None,
        "expected x0,y0,x1,y1 within the canvas",
    );
    assert!(!t.root.join("bad.png").exists());
    fs::write(
        t.root.join("blank.json"),
        serde_json::to_vec(&blank()).unwrap(),
    )
    .unwrap();
    let render = t.result(&["render", "blank.json", "--device", "cpu"], None);
    t.error(
        &["studio", "apply", render["id"].as_str().unwrap(), "-"],
        Some(&marks()),
        "expected a BrushWorks Studio revision",
    );
    assert_eq!(
        fs::read_dir(&artifacts).unwrap().count(),
        2,
        "the render, and the one revision"
    );
}

#[test]
fn restored_revision_ignores_unverified_renders_and_reuses_verified_ones() {
    let t = Test::new();
    let first = t.start(&["--name", "study"]);
    let (_, expected) = t.render("@study", "expected.png", &["--no-store"]);
    let mut substituted = blank();
    substituted["canvas"]["ground"] = json!("#eabe8b");
    fs::write(t.root.join("other.json"), substituted.to_string()).unwrap();
    let (_, wrong) = t.render("other.json", "other.png", &["--no-store"]);
    assert_ne!(expected, wrong);

    // A build without snapshot checks rendered the wrong ground under this ID.
    // Restoring program.json leaves that render in the store.
    let old = Spec::new(
        "brushworks.render",
        env!("CARGO_PKG_VERSION"),
        json!({"at":null,"passes":false,"reveal":null,"view":"full"}),
    )
    .input(Input::artifact("program", id(&first)));
    let old = Store::at(&t.root.join("store"))
        .put(old, &Options::default(), |dir| {
            fs::write(dir.join("render.png"), &wrong).map_err(|e| e.to_string())
        })
        .unwrap();
    let (fresh, pixels) = t.render("@study", "restored.png", &[]);
    assert_eq!(fresh["reused"], false);
    assert_ne!(id(&fresh), old.artifact.meta.id);
    assert_eq!(pixels, expected);
    let (again, pixels) = t.render(id(&first), "again.png", &[]);
    assert_eq!(again["reused"], true);
    assert_eq!(id(&again), id(&fresh));
    assert_eq!(pixels, expected);
}

#[test]
fn studio_replays_a_revision_using_its_recorded_tool_version() {
    let t = Test::new();
    let first = t.start(&[]);
    let (_, expected) = t.render(id(&first), "expected.png", &["--no-store"]);
    let store = Store::at(&t.root.join("store"));
    let meta = store.get(id(&first)).unwrap().meta;
    let older = Spec::new(&meta.kind, "0.6.1", meta.params);
    let saved = store
        .put(older, &Options::default(), |dir| {
            fs::copy(t.program_file(id(&first)), dir.join("program.json"))
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
        .unwrap();
    let legacy = &saved.artifact.meta.id;
    assert_ne!(legacy, id(&first));
    assert_eq!(t.render(legacy, "older.png", &[]).1, expected);
}

#[test]
fn studio_checks_manifest_identity_before_replay_or_moving_a_name() {
    let t = Test::new();
    let first = t.start(&[]);
    let other = t.result(
        &[
            "studio",
            "branch",
            id(&first),
            "other",
            "--name",
            "study",
            "--json",
        ],
        None,
    );
    let apply = ["studio", "apply", id(&first), "-", "--json"];
    let child = t.result(&apply, Some(&marks()));
    let metadata = t.program_file(id(&child)).with_file_name("artifact.json");
    let original = fs::read(&metadata).unwrap();
    let mut retry = apply.to_vec();
    retry.extend(["--name", "study", "--keep"]);
    let name = t.root.join("store/names/brushworks/study");
    let out = t.root.join("protected.png");
    fs::write(&out, b"existing").unwrap();
    for (pointer, value) in [
        ("/inputs/0/id", json!(id(&other))),
        ("/inputs/0/role", json!("other")),
        ("/tool", json!("other")),
        ("/tool_version", json!("0.0.1")),
        ("/params/branch", json!("different")),
        ("/inputs/0", json!({"role":"parent", "path":"missing.json"})),
        (
            "/inputs/0",
            json!({"role":"parent", "id":id(&first), "path":"extra.json"}),
        ),
    ] {
        let mut changed: Value = serde_json::from_slice(&original).unwrap();
        *changed.pointer_mut(pointer).unwrap() = value;
        let bytes = serde_json::to_vec(&changed).unwrap();
        fs::write(&metadata, &bytes).unwrap();
        t.error(
            &[
                "render",
                id(&child),
                "--device",
                "cpu",
                "--out",
                "protected.png",
            ],
            None,
            "invalid metadata",
        );
        t.error(&retry, Some(&marks()), "invalid metadata");
        assert_eq!(fs::read(&out).unwrap(), b"existing");
        assert_eq!(fs::read(&metadata).unwrap(), bytes);
        assert_eq!(fs::read_to_string(&name).unwrap().trim(), id(&other));
        assert!(!t.root.join("store/names/other/study").exists());
    }
    fs::write(&metadata, original).unwrap();
    let ok = t.result(&retry, Some(&marks()));
    assert_eq!(ok["reused"], true);
    assert_eq!(id(&ok), id(&child));
    assert_eq!(fs::read_to_string(name).unwrap().trim(), id(&child));
}

#[test]
fn studio_rejects_a_program_and_matching_digest_from_another_revision() {
    let t = Test::new();
    let first = t.start(&["--name", "study"]);
    let child = t.result(
        &["studio", "apply", "@study", "-", "--json"],
        Some(&marks()),
    );
    let file = t.program_file(id(&first));
    let manifest = file.with_file_name("artifact.json");
    let mut meta: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    meta["params"]["program_sha256"] = child["program_sha256"].clone();
    fs::write(manifest, meta.to_string()).unwrap();
    fs::copy(t.program_file(id(&child)), file).unwrap();
    t.error(
        &["render", "@study", "--no-store", "--out", "swapped.png"],
        None,
        "invalid metadata",
    );
    assert!(!t.root.join("swapped.png").exists());
}

#[test]
fn duplicate_program_passes_cannot_replace_a_named_painting() {
    let t = Test::new();
    let mut painted = blank();
    painted["passes"] = json!([marks()]);
    let first = t.result(
        &["studio", "start", "-", "--name", "study", "--json"],
        Some(&painted),
    );
    let (_, original) = t.render("@study", "study.png", &[]);
    let ambiguous = format!(
        r#"{}, "pa\u0073ses":[]}}"#,
        painted.to_string().strip_suffix('}').unwrap()
    );
    fs::write(t.root.join("painting.json"), ambiguous).unwrap();
    t.error(
        &[
            "studio",
            "start",
            "painting.json",
            "--name",
            "study",
            "--json",
        ],
        None,
        "duplicate field `passes`",
    );
    t.error(
        &["render", "painting.json", "--out", "study.png"],
        None,
        "duplicate field `passes`",
    );
    assert_eq!(
        fs::read_to_string(t.root.join("store/names/brushworks/study"))
            .unwrap()
            .trim(),
        id(&first)
    );
    assert_eq!(fs::read(t.root.join("study.png")).unwrap(), original);
    assert_eq!(
        fs::read_dir(t.root.join("store/artifacts"))
            .unwrap()
            .count(),
        2
    );
}

#[test]
fn studio_does_not_replay_or_reuse_a_replaced_snapshot() {
    let t = Test::new();
    let first = t.start(&["--name", "study"]);
    let (_, before) = t.render("@study", "before.png", &["--no-store"]);
    let snapshot = t.program_file(id(&first));
    let original = fs::read(&snapshot).unwrap();
    let metadata = snapshot.with_file_name("artifact.json");
    let recorded = fs::read(&metadata).unwrap();
    fs::write(t.root.join("original.json"), &original).unwrap();
    fs::write(t.root.join("pass.json"), marks().to_string()).unwrap();

    // A backup restored the wrong, otherwise valid program into this revision.
    let mut other = blank();
    other["canvas"]["ground"] = json!("#eabe8b");
    let restored = t.root.join("restored.json");
    fs::write(&restored, other.to_string()).unwrap();
    let (_, other_png) = t.render("restored.json", "ordinary.png", &["--no-store"]);
    assert_ne!(before, other_png);
    fs::copy(&restored, &snapshot).unwrap();

    let attempts: &[&[&str]] = &[
        &[
            "render",
            "@study",
            "--device",
            "cpu",
            "--no-store",
            "--out",
            "unverified.png",
        ],
        &["expand", id(&first)],
        &[
            "studio",
            "apply",
            "@study",
            "pass.json",
            "--name",
            "study",
            "--json",
        ],
        &[
            "studio",
            "branch",
            id(&first),
            "alternative",
            "--name",
            "other",
            "--json",
        ],
        &[
            "studio",
            "start",
            "original.json",
            "--name",
            "reused",
            "--keep",
            "--json",
        ],
    ];
    for args in attempts {
        t.error(
            args,
            None,
            "Studio program does not match its revision hash",
        );
    }
    assert!(!t.root.join("unverified.png").exists());
    assert!(!t.root.join("store/names/brushworks/other").exists());
    assert!(!t.root.join("store/names/brushworks/reused").exists());
    assert_eq!(
        fs::read_to_string(t.root.join("store/names/brushworks/study"))
            .unwrap()
            .trim(),
        id(&first),
    );
    assert_eq!(
        fs::read_dir(t.root.join("store/artifacts"))
            .unwrap()
            .count(),
        1
    );
    assert_eq!(fs::read(&metadata).unwrap(), recorded);
    assert_eq!(fs::read(&snapshot).unwrap(), fs::read(restored).unwrap());

    fs::write(snapshot, original).unwrap();
    assert_eq!(
        t.render("@study", "recovered.png", &["--no-store"]).1,
        before
    );
}

#[test]
fn studio_current_snapshot_does_not_need_ancestor_file_to_replay() {
    let t = Test::new();
    let first = t.start(&[]);
    let child = t.result(
        &["studio", "apply", id(&first), "-", "--json"],
        Some(&marks()),
    );
    let (_, before) = t.render(id(&child), "before.png", &[]);
    // An unnamed ancestor can expire or be explicitly removed. The child has its own complete program.
    let removal = t.cli(&["rm", id(&first)], None);
    assert!(removal.status.success(), "{removal:?}");
    assert!(!Path::exists(&t.program_file(id(&first))));
    assert_eq!(t.render(id(&child), "after.png", &[]).1, before);
}

#[test]
fn studio_rejects_duplicate_pass_fields_like_normal_render() {
    let t = Test::new();
    let first = t.start(&["--name", "ambiguous"]);
    let before = fs::read(t.program_file(id(&first))).unwrap();
    let ground = blank().to_string();

    // Write raw JSON. Constructing a Value here would discard the duplicate before either command saw it.
    for (field, pass) in [
        (
            "items",
            r##"{"name":"sweep","items":[{"stroke":{"seed":33,"tool":"flat","path":[[9,58],[91,25]],"width":15,"color":"#a0cbb6"}}],"items":[]}"##,
        ),
        (
            "dry",
            r#"{"name":"dry layer","dry":true,"dry":false,"items":[]}"#,
        ),
    ] {
        fs::write(t.root.join("pass.json"), pass).unwrap();
        let full = ground.replace(r#""passes":[]"#, &format!(r#""passes":[{pass}]"#));
        assert_ne!(ground, full);
        fs::write(t.root.join("painting.json"), full).unwrap();
        let error = format!("duplicate field \x60{field}\x60");
        t.error(
            &[
                "render",
                "painting.json",
                "--device",
                "cpu",
                "--no-store",
                "--out",
                "invalid.png",
            ],
            None,
            &error,
        );
        t.error(
            &[
                "studio",
                "apply",
                "@ambiguous",
                "pass.json",
                "--name",
                "ambiguous",
                "--json",
            ],
            None,
            &error,
        );
        assert!(!t.root.join("invalid.png").exists());
        assert_eq!(
            fs::read_dir(t.root.join("store/artifacts"))
                .unwrap()
                .count(),
            1
        );
        assert_eq!(
            fs::read_to_string(t.root.join("store/names/brushworks/ambiguous"))
                .unwrap()
                .trim(),
            id(&first),
        );
        assert_eq!(fs::read(t.program_file(id(&first))).unwrap(), before);
    }
}

#[test]
fn studio_rejects_repeated_named_entries_without_publishing() {
    let t = Test::new();
    let first = t.start(&["--name", "study"]);
    let before = fs::read(t.program_file(id(&first))).unwrap();
    let mut program = blank();
    program["regions"] = json!({"water":{"points":[[0,0],[400,0],[400,250]]}});
    let source = program.to_string();
    for (map, name, escaped, earlier) in [
        ("palette", "iron", r"ir\u006fn", json!("#ff0000")),
        (
            "brushes",
            "dry-flat",
            r"dry\u002dflat",
            json!({"tool":"round"}),
        ),
        (
            "regions",
            "water",
            r"wa\u0074er",
            json!({"points":[[0,0],[250,0],[250,250]]}),
        ),
    ] {
        let start = format!(r#""{map}":{{"#);
        assert!(source.contains(&start));
        let duplicate = source.replacen(&start, &format!(r#"{start}"{escaped}":{earlier},"#), 1);
        fs::write(t.root.join("painting.json"), duplicate).unwrap();
        let error = format!("duplicate field `{name}`");
        t.error(
            &[
                "studio",
                "start",
                "painting.json",
                "--name",
                "study",
                "--json",
            ],
            None,
            &error,
        );
        t.error(
            &[
                "render",
                "painting.json",
                "--device",
                "cpu",
                "--no-store",
                "--out",
                "invalid.png",
            ],
            None,
            &error,
        );
        assert!(!t.root.join("invalid.png").exists());
        assert_eq!(
            fs::read_dir(t.root.join("store/artifacts"))
                .unwrap()
                .count(),
            1
        );
        assert_eq!(
            fs::read_to_string(t.root.join("store/names/brushworks/study"))
                .unwrap()
                .trim(),
            id(&first),
        );
        assert_eq!(fs::read(t.program_file(id(&first))).unwrap(), before);
    }
}
