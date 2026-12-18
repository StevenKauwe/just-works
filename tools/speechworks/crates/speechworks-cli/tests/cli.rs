//! The command line, run as a user runs it, on what works without a model (huggingface.co serves the models;
//! docs/validation.md runs the real ones): arguments, audio decoding, the messages that say where models come
//! from, and checking the models in the store (a scratch just-works store for each test).
use std::path::PathBuf;
use std::process::{Command, Output};

struct Dir(PathBuf);
impl Dir {
    fn new(what: &str) -> Dir {
        let d = std::env::temp_dir().join(format!(
            "speechworks-cli-test-{what}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn p(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
    /// The command, with `store/` here as its just-works store.
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_speechworks"))
            .args(args)
            .env("JUST_WORKS_HOME", self.0.join("store"))
            .output()
            .unwrap()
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

/// One second of a quiet 16 kHz mono tone, as a WAV file.
fn wav() -> Vec<u8> {
    let samples: Vec<i16> = (0..16_000)
        .map(|i| ((i as f32 * 0.05).sin() * 3000.0) as i16)
        .collect();
    let data = (samples.len() * 2) as u32;
    let mut b = Vec::new();
    for chunk in [
        &b"RIFF"[..],
        &(36 + data).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
    ] {
        b.extend_from_slice(chunk);
    }
    for chunk in [
        &16_000u32.to_le_bytes()[..],
        &32_000u32.to_le_bytes(),
        &2u16.to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &data.to_le_bytes(),
    ] {
        b.extend_from_slice(chunk);
    }
    samples
        .iter()
        .for_each(|s| b.extend_from_slice(&s.to_le_bytes()));
    b
}

#[test]
fn usage_and_argument_mistakes() {
    let d = Dir::new("usage");
    let help = String::from_utf8(d.run(&["--help"]).stdout).unwrap();
    assert!(
        help.contains("transcribe") && help.contains("models"),
        "{help}"
    );
    assert!(d.fails(&[]).contains("Usage: speechworks"));
    assert!(d.fails(&["transcribe"]).contains("<AUDIO>"));
    assert!(
        d.fails(&["transcribe", "a.wav", "--device", "tpu"])
            .contains("invalid value 'tpu' for '--device")
    );
    assert!(
        d.fails(&["models", "install", "huge"])
            .contains("no model huge in the manifest")
    );
}

#[test]
fn transcribe_says_where_models_come_from() {
    let d = Dir::new("transcribe");
    std::fs::write(d.p("a.wav"), wav()).unwrap();
    // no model in the store: say how to get one
    let e = d.fails(&["transcribe", &d.p("a.wav")]);
    assert!(
        e.contains("speechworks models install") && e.contains("--model"),
        "{e}"
    );
    // the audio decodes; a file that is not a model is refused when it loads
    std::fs::write(d.p("junk.gguf"), b"not a model").unwrap();
    let e = d.fails(&["transcribe", &d.p("a.wav"), "--model", &d.p("junk.gguf")]);
    assert!(e.contains("loading"), "{e}");
    let e = d.fails(&["transcribe", &d.p("a.wav"), "--model", &d.p("none.gguf")]);
    assert!(
        e.contains("none.gguf") && e.contains("speechworks models install"),
        "{e}"
    );
    // what is not audio is refused before any model is read
    std::fs::write(d.p("b.wav"), b"not audio").unwrap();
    assert!(
        d.fails(&["transcribe", &d.p("b.wav"), "--model", &d.p("junk.gguf")])
            .contains("not an audio file")
    );
}

#[test]
fn verify_reports_each_model_and_fails_on_a_mismatch() {
    let d = Dir::new("verify");
    let o = d.run(&["models", "verify", "--json"]);
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let models = v["models"].as_array().unwrap();
    assert!(
        !models.is_empty() && models.iter().all(|m| m["status"] == "missing"),
        "{v}"
    );
    // a file under a model's name that is not that model
    std::fs::create_dir_all(d.p("store/cache")).unwrap();
    std::fs::write(models[0]["file"].as_str().unwrap(), b"truncated").unwrap();
    let o = d.run(&["models", "verify"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).contains("mismatch"));
    // a bundle needs the browser runtime built first
    assert!(
        d.fails(&[
            "models",
            "bundle",
            "--pkg",
            &d.p("pkg"),
            "--dest",
            &d.p("out")
        ])
        .contains("missing built artifact")
    );
}

#[test]
fn bundle_installs_the_runtime_and_verified_models_for_a_web_app() {
    let d = Dir::new("bundle");
    let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"; // of "abc"
    let manifest = serde_json::json!({
        "schema": 1, "sampleRate": 16000, "defaults": {"draft": "tiny", "final": "tiny"},
        "models": {"tiny": {"architecture": "moonshine", "source": "https://example.invalid/m/tiny.gguf", "sha256": sha, "bytes": 3}},
    });
    std::fs::write(d.p("models.lock.json"), manifest.to_string()).unwrap();
    // the model already in the store's cache of pinned downloads: nothing to download
    std::fs::create_dir_all(d.p("store/cache")).unwrap();
    std::fs::write(d.p(&format!("store/cache/{sha}")), b"abc").unwrap();
    for f in [
        "worker.js",
        "worker-entry.js",
        "speechworks.js",
        "pool-owner.js",
        "runtime-loader.js",
        "runtime-config.js",
        "model-cache.js",
        "model-source.js",
        "transcript.js",
        "capture-worklet.js",
        "speechworks_web.js",
        "speechworks_web_bg.wasm",
        "relaxed/speechworks_web.js",
        "relaxed/speechworks_web_bg.wasm",
    ] {
        let p = d.0.join("pkg").join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, f).unwrap();
    }
    let args = [
        "models",
        "bundle",
        "--pkg",
        &d.p("pkg"),
        "--dest",
        &d.p("site/speechworks"),
        "--manifest",
        &d.p("models.lock.json"),
    ];
    let o = d.run(&args);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let installed: serde_json::Value =
        serde_json::from_slice(&std::fs::read(d.p("site/speechworks/models.json")).unwrap())
            .unwrap();
    assert_eq!(
        installed["models"]["tiny"]["url"],
        format!("models/{sha}.gguf")
    );
    assert!(
        installed["models"]["tiny"].get("source").is_none(),
        "download locations stay private"
    );
    assert_eq!(
        std::fs::read(d.p(&format!("site/speechworks/models/{sha}.gguf"))).unwrap(),
        b"abc"
    );
    assert!(
        d.0.join("site/speechworks/relaxed/speechworks_web_bg.wasm")
            .is_file()
    );
    // verify agrees, and a second bundle replaces the first
    let v = String::from_utf8(
        d.run(&["models", "verify", "--manifest", &d.p("models.lock.json")])
            .stdout,
    )
    .unwrap();
    assert!(v.starts_with("ok"), "{v}");
    assert!(d.run(&args).status.success());
    // never into the runtime it copies from
    assert!(
        d.fails(&[
            "models",
            "bundle",
            "--pkg",
            &d.p("pkg"),
            "--dest",
            &d.p("pkg/inside"),
            "--manifest",
            &d.p("models.lock.json")
        ])
        .contains("must not be inside")
    );
}

#[test]
fn transcripts_are_listed_in_the_store() {
    let d = Dir::new("store");
    let o = d.run(&["list", "--json"]);
    assert!(o.status.success());
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "[]");
    assert!(
        d.fails(&["show", "@nothing"])
            .contains("no artifact is named nothing")
    );
    // a reference to audio that is not there
    assert!(
        d.fails(&["transcribe", "speechworks.transcript:0123456789abcdef"])
            .contains("no artifact")
    );
    assert!(
        d.fails(&["transcribe", "a.wav", "--no-store"])
            .contains("--out")
    );
}
