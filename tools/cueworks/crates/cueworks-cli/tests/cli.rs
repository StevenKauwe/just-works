//! The command line as a user runs it, with a just-works store of its own: the timing map and frames are saved,
//! made once, referred to by id and name, and a transcript stands in for a model.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Dir(PathBuf);

impl Dir {
    fn new(what: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("cueworks-cli-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn p(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_cueworks"))
            .args(args)
            .env("JUST_WORKS_HOME", self.0.join("store"))
            .env("JW_QUEUE_HOME", self.0.join("queue"))
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    }
    fn fails(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(!o.status.success(), "{args:?} should have failed");
        String::from_utf8_lossy(&o.stderr).into_owned()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn analyze_and_render_save_to_the_store() {
    let d = Dir::new("store");
    d.ok(&["synth", &d.p("song.wav")]);
    let id = d.ok(&["analyze", &d.p("song.wav"), "--name", "pulse-song"]);
    let id = id.trim();
    assert!(id.starts_with("cueworks.timing:"), "{id}");
    // made once: the same id, without analysing again
    let again: Value =
        serde_json::from_str(&d.ok(&["analyze", &d.p("song.wav"), "--json"])).unwrap();
    assert_eq!(
        (again["id"].as_str(), again["reused"].as_bool()),
        (Some(id), Some(true))
    );
    d.ok(&["export", "@pulse-song", &d.p("timing.json")]);
    let timing: Value =
        serde_json::from_str(&std::fs::read_to_string(d.p("timing.json")).unwrap()).unwrap();
    assert!((timing["tempo"]["bpm"].as_f64().unwrap() - 120.0).abs() < 0.5);
    // it records what it was made from
    let shown: Value = serde_json::from_str(&d.ok(&["show", id, "--json"])).unwrap();
    assert_eq!(shown["inputs"][0]["role"], "audio");
    assert!(
        shown["inputs"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("song.wav")
    );
    assert_ne!(
        d.ok(&["analyze", &d.p("song.wav"), "--bpm", "90-160"])
            .trim(),
        id,
        "other parameters, another result"
    );

    // lyrics timed by a transcript instead of a model; the transcript must be one
    std::fs::write(d.p("lyrics.txt"), "la la la\nturn and turn\n").unwrap();
    std::fs::write(
        d.p("transcript.json"),
        r#"{"phrases": [{"start": 1.0, "end": 2.0, "text": "la la la", "words": [{"start": 1.2, "end": 1.4, "text": "la"}, {"start": 1.4, "end": 1.6, "text": "la"}, {"start": 1.6, "end": 2.0, "text": "la"}]}, {"start": 3.0, "end": 4.5, "text": "turn and turn", "words": [{"start": 3.0, "end": 3.5, "text": "turn"}, {"start": 3.5, "end": 4.0, "text": "and"}, {"start": 4.0, "end": 4.5, "text": "turn"}]}]}"#,
    )
    .unwrap();
    let report: Value = serde_json::from_str(&d.ok(&[
        "analyze",
        &d.p("song.wav"),
        "--lyrics",
        &d.p("lyrics.txt"),
        "--transcript",
        &d.p("transcript.json"),
        "--json",
        "--out",
        &d.p("lyric-timing.json"),
    ]))
    .unwrap();
    assert_eq!(report["reused"], false);
    let timed: Value =
        serde_json::from_str(&std::fs::read_to_string(d.p("lyric-timing.json")).unwrap()).unwrap();
    assert_eq!(timed["lyrics"][0]["start"].as_f64(), Some(1.2));
    assert_eq!(timed["lyrics"][1]["words"][2]["start"].as_f64(), Some(4.0));
    let e = d.fails(&[
        "analyze",
        &d.p("song.wav"),
        "--lyrics",
        &d.p("lyrics.txt"),
        "--transcript",
        id,
    ]);
    assert!(e.contains("is not a speechworks transcript"), "{e}");
    assert!(
        d.fails(&[
            "analyze",
            &d.p("song.wav"),
            "--transcript",
            &d.p("transcript.json")
        ])
        .contains("--lyrics")
    );

    // frames: a folder artifact; --out copies it out; encode takes the id
    let frames: Value = serde_json::from_str(&d.ok(&[
        "render", "pulse", "--frames", "0..2", "--size", "64x36", "--json", "--keep",
    ]))
    .unwrap();
    let fid = frames["id"].as_str().unwrap();
    assert!(fid.starts_with("cueworks.frames:"));
    assert_eq!(
        d.ok(&["render", "pulse", "--frames", "0..2", "--size", "64x36"])
            .trim(),
        fid
    );
    d.ok(&["export", fid, &d.p("frames")]);
    assert!(
        Path::new(&d.p("frames/000001.png")).is_file()
            && !Path::new(&d.p("frames/artifact.json")).exists()
    );
    let listed: Value = serde_json::from_str(&d.ok(&["list", "--json"])).unwrap();
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == fid && a["protected"] == true)
    );
    let o = d.run(&["encode", fid, "--out", &d.p("pulse.mp4")]);
    if !o.status.success() {
        assert!(String::from_utf8_lossy(&o.stderr).contains("ffmpeg"));
    }
    d.ok(&["rm", fid]);
    assert!(d.fails(&["show", fid]).contains("no artifact"));
}

/// Frames into a plain folder: ranges add up, a stopped render picks up where it was, a folder of another film's
/// frames is refused, and a run of frames encodes (when ffmpeg is installed).
#[test]
fn render_resume_and_encode() {
    let d = Dir::new("frames");
    let frames = d.p("frames");
    let render = |range: &str, size: &str| {
        d.run(&[
            "render",
            "pulse",
            "--frames",
            range,
            "--size",
            size,
            "--out",
            &frames,
            "--no-store",
        ])
    };
    // a beat (frames 0 to 12) and the first frames of the second section (8 s = frame 192)
    for range in ["0..3", "192..194"] {
        let o = render(range, "160x90");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let e = d.fails(&["encode", &frames, "--out", &d.p("x.mp4")]);
    assert!(e.contains("3 is missing"), "{e}");
    // stopped after frame 0: frames 1 and 2 are painted again, frame 0 kept
    for n in [1, 2] {
        std::fs::remove_file(d.p(&format!("frames/{n:06}.png"))).unwrap();
    }
    let o = render("0..3", "160x90");
    let said = String::from_utf8_lossy(&o.stderr);
    assert!(
        said.contains("2 frames into") && said.contains("1 were there already"),
        "{said}"
    );
    // another size is another film's frames
    let o = render("0..3", "320x180");
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("frames of another film"));

    std::fs::remove_dir_all(&frames).unwrap();
    assert!(render("0..3", "160x90").status.success());
    let png = image::open(d.p("frames/000000.png")).unwrap().to_rgb8();
    assert_eq!(png.dimensions(), (160, 90));
    d.ok(&["synth", &d.p("song.wav")]);
    let o = d.run(&[
        "encode",
        &frames,
        "--audio",
        &d.p("song.wav"),
        "--out",
        &d.p("pulse.mp4"),
    ]);
    if o.status.success() {
        assert!(std::fs::metadata(d.p("pulse.mp4")).unwrap().len() > 0);
        assert!(String::from_utf8_lossy(&o.stderr).contains("with "));
    } else {
        assert!(String::from_utf8_lossy(&o.stderr).contains("ffmpeg"));
    }
    // HEVC on the CPU, where this ffmpeg has x265
    let x265 = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("libx265"));
    if x265 {
        let o = d.run(&[
            "--device",
            "cpu",
            "encode",
            &frames,
            "--hevc",
            "--out",
            &d.p("pulse-hevc.mp4"),
        ]);
        assert!(
            String::from_utf8_lossy(&o.stderr).contains("with libx265"),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(std::fs::metadata(d.p("pulse-hevc.mp4")).unwrap().len() > 0);
    }
    // nothing is left in the queue
    let queue = d.0.join("queue/gpu");
    assert!(
        std::fs::read_dir(&queue)
            .unwrap()
            .filter_map(|e| e.ok())
            .all(|e| !e.file_name().to_string_lossy().ends_with(".lock")
                || e.file_name() == "lane.lock")
    );
}
