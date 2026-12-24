use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use image::imageops;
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
            .env("JUST_WORKS_HOME", self.root.join("store"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        let mut run = cmd.spawn().unwrap();
        if let Some(input) = input {
            run.stdin
                .take()
                .unwrap()
                .write_all(&serde_json::to_vec(input).unwrap())
                .unwrap();
        }
        run.wait_with_output().unwrap()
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
