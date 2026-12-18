//! The command-line program, run as a user would run it, on the tiny committed model: convert a PyTorch
//! checkpoint, fit a CSV table, predict, seal with a key, split and join, and the benchmark commands. Checks the
//! files, the CSV and JSON it prints, and that mistakes end with an error status rather than a crash or silence.

#[path = "../../priorworks/tests/common/mod.rs"]
mod common;
use common::*;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A scratch folder, whose `store/` is the just-works store of every command run from it.
struct Dir(PathBuf);
impl Dir {
    fn new() -> Dir {
        let d = scratch("cli");
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn p(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_priorworks")).args(args).env("JUST_WORKS_HOME", self.0.join("store")).output().unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(o.status.success(), "{args:?} failed:\n{}", String::from_utf8_lossy(&o.stderr));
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

/// Write a fixture table as CSV: features, a text column, and the target last. Returns the target labels.
fn write_csv(fx: &priorworks::store::Bundle, path: &Path, test_path: &Path, numeric: bool) -> Vec<String> {
    let t = table(fx);
    let label = |i: usize| if numeric { format!("{}", t.yf[i]) } else { ["no", "yes", "maybe"][t.y[i] % 3].to_string() };
    let cell = |v: f64| if v.is_nan() { String::new() } else { format!("{v}") };
    let head: Vec<String> = (0..t.h).map(|j| format!("f{j}")).chain(["colour".into(), "y".into()]).collect();
    let mut s = head.join(",") + "\n";
    let mut labels = Vec::new();
    for r in 0..t.n {
        labels.push(label(r));
        s += &format!("{},{},{}\n", (0..t.h).map(|j| cell(t.x[r * t.h + j])).collect::<Vec<_>>().join(","), ["red", "green"][r % 2], label(r));
    }
    std::fs::write(path, s).unwrap();
    let mut s = head[..t.h + 1].join(",") + "\n";
    for r in 0..t.nt {
        s += &format!("{},\"blue, new\"\n", (0..t.h).map(|j| cell(t.xt[r * t.h + j])).collect::<Vec<_>>().join(","));
    }
    std::fs::write(test_path, s).unwrap();
    labels
}

#[test]
fn convert_fit_predict_seal() {
    let d = Dir::new();
    let ck = root().join("tests/data/tiny-clf.ckpt");
    // into the store: the id on standard output, a plain file too with --out, and made once
    let w_id = d.ok(&["convert", ck.to_str().unwrap(), "--out", &d.p("w.tirs")]).trim().to_string();
    assert!(w_id.starts_with("priorworks.weights:"), "{w_id}");
    assert_eq!(d.ok(&["convert", ck.to_str().unwrap()]).trim(), w_id);
    d.ok(&["convert", &d.p("w.tirs"), "--out", &d.p("w-half.tirs"), "--half", "--no-store"]);
    assert!(priorworks::store::Bundle::open(d.p("w-half.tirs")).is_ok());
    let fx = data("tiny-table");
    let labels = write_csv(&fx, d.0.join("train.csv").as_path(), d.0.join("new.csv").as_path(), false);
    let m_id = d.ok(&["fit", &w_id, &d.p("train.csv"), "--target", "y", "--out", &d.p("m.tirs"), "--estimators", "2", "--kv", "i16", "--chunk", "50", "--name", "grades"]);
    let m_id = m_id.trim();
    assert!(m_id.starts_with("priorworks.model:"), "{m_id}");
    let streamed = d.ok(&["predict", &d.p("m.tirs"), &d.p("new.csv"), "--weights", &d.p("w.tirs")]);
    let resident = d.ok(&["predict", &d.p("m.tirs"), &d.p("new.csv"), "--weights", &d.p("w.tirs"), "--resident", "--key-threads", "2", "--stats"]);
    // a model in the store knows the weights it was fitted with, by id or by name
    assert_eq!(d.ok(&["predict", m_id, &d.p("new.csv")]), streamed);
    assert_eq!(d.ok(&["predict", "@grades", &d.p("new.csv")]), streamed);
    assert!(d.fails(&["predict", &d.p("m.tirs"), &d.p("new.csv")]).contains("needs --weights"));
    let lines: Vec<&str> = streamed.lines().collect();
    let mut distinct = labels.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(lines[0], format!("prediction,{}", distinct.iter().map(|l| format!("p({l})")).collect::<Vec<_>>().join(",")));
    assert_eq!(lines.len(), 1 + table(&fx).nt, "a header and one line per new row");
    for l in &lines[1..] {
        let f: Vec<&str> = l.split(',').collect();
        assert!(distinct.iter().any(|x| x == f[0]), "the predicted label is one of the training labels");
        let p: Vec<f64> = f[1..].iter().map(|v| v.parse().unwrap()).collect();
        assert!((p.iter().sum::<f64>() - 1.0).abs() < 1e-5);
    }
    // weights streamed from disk or held in memory, with or without extra reader threads: the same CSV to 1e-6
    for (a, b) in streamed.lines().zip(resident.lines()).skip(1) {
        let (a, b): (Vec<&str>, Vec<&str>) = (a.split(',').collect(), b.split(',').collect());
        assert_eq!(a[0], b[0]);
        assert!(a[1..].iter().zip(&b[1..]).all(|(x, y)| (x.parse::<f64>().unwrap() - y.parse::<f64>().unwrap()).abs() <= 2e-6));
    }
    // --json: the same predictions, as JSON
    let j: serde_json::Value = serde_json::from_str(&d.ok(&["predict", &d.p("m.tirs"), &d.p("new.csv"), "--weights", &w_id, "--json"])).unwrap();
    assert_eq!(j["kind"], "classifier");
    assert_eq!(j["labels"].as_array().unwrap().len(), distinct.len());
    for (row, line) in j["rows"].as_array().unwrap().iter().zip(&lines[1..]) {
        let f: Vec<&str> = line.split(',').collect();
        assert_eq!(row["prediction"], f[0]);
        for (p, c) in row["probabilities"].as_array().unwrap().iter().zip(&f[1..]) {
            assert!((p.as_f64().unwrap() - c.parse::<f64>().unwrap()).abs() <= 1e-6);
        }
    }
    let fitted: serde_json::Value = serde_json::from_str(&d.ok(&["fit", &d.p("w.tirs"), &d.p("train.csv"), "--target", "y", "--estimators", "1", "--json"])).unwrap();
    assert_eq!((fitted["kind"].as_str(), fitted["estimators"].as_u64(), fitted["features"].as_u64()), (Some("classifier"), Some(1), Some(table(&fx).h as u64 + 1)));
    assert!(fitted["id"].as_str().unwrap().starts_with("priorworks.model:") && fitted["reused"] == false);
    // the same fit again is found, not made
    let again: serde_json::Value = serde_json::from_str(&d.ok(&["fit", &d.p("w.tirs"), &d.p("train.csv"), "--target", "y", "--estimators", "1", "--json"])).unwrap();
    assert_eq!((&again["id"], &again["reused"]), (&fitted["id"], &serde_json::Value::Bool(true)));
    // sealed with a key: the same answers; without the key, or with another key, an error
    d.ok(&["keygen", &d.p("key.txt")]);
    d.fails(&["keygen", &d.p("key.txt")]); // never overwrites a key
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(d.p("key.txt")).unwrap().permissions().mode() & 0o777, 0o600, "a key is readable by its owner only");
    }
    d.ok(&["seal", &d.p("m.tirs"), &d.p("m.sealed"), &d.p("key.txt")]);
    assert_eq!(d.ok(&["predict", &d.p("m.sealed"), &d.p("new.csv"), "--weights", &d.p("w.tirs"), "--key", &d.p("key.txt")]), streamed);
    d.fails(&["predict", &d.p("m.sealed"), &d.p("new.csv"), "--weights", &d.p("w.tirs")]);
    d.ok(&["keygen", &d.p("other.txt")]);
    let e = d.fails(&["predict", &d.p("m.sealed"), &d.p("new.csv"), "--weights", &d.p("w.tirs"), "--key", &d.p("other.txt")]);
    assert!(e.contains("wrong key"), "{e}");
    let header = std::fs::read_to_string(d.p("new.csv")).unwrap();
    let header = header.lines().next().unwrap();
    let wide = header.split(',').count();
    let numeric = ["1"].repeat(wide - 1).join(",");
    let blank = format!("{header}\n{numeric},\"multi\nline\"\n\n");
    for (tail, message) in [("2".to_string(), "row 3 has 1 fields, the header has"), (format!("{numeric},\"open"), "row 3: unclosed quoted CSV field")] {
        std::fs::write(d.p("bad.csv"), format!("{blank}{tail}")).unwrap();
        let out = d.run(&["predict", m_id, &d.p("bad.csv")]);
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains(message), "{out:?}");
    }
    std::fs::write(d.p("bad.csv"), "f0,colour,y\n1,red,\"open").unwrap();
    assert!(d.fails(&["fit", &d.p("w.tirs"), &d.p("bad.csv"), "--target", "y"]).contains("row 2: unclosed quoted CSV field"));
    // a table missing a column the model was fitted on
    std::fs::write(d.p("bad.csv"), "f0,colour\n1,red\n").unwrap();
    assert!(d.fails(&["predict", m_id, &d.p("bad.csv")]).contains("no column named"));
    assert!(d.fails(&["fit", &d.p("w.tirs"), &d.p("train.csv"), "--target", "nope"]).contains("no column named nope"));
}

#[test]
fn predict_from_a_saved_quoted_csv_schema() {
    use priorworks::csv::{Schema, parse};
    use priorworks::store::Bundle;
    let d = Dir::new();
    d.ok(&["convert", root().join("tests/data/tiny-clf.ckpt").to_str().unwrap(), "--out", &d.p("w.tirs"), "--no-store"]);
    let train = "y,site,size\n\"stay\nlate\",\"north\nannex\",1\n\"visit,\"\"early\"\"\",\"south\tannex\",2\n\"stay\nlate\",\"north\nannex\",1.1\n\"visit,\"\"early\"\"\",\"south\tannex\",2.1\n";
    let query = "site,size\n\"north\nannex\",1.05\n\"south\tannex\",2.05\nunknown,1.5\n";
    std::fs::write(d.p("quoted.csv"), train).unwrap();
    std::fs::write(d.p("query.csv"), query).unwrap();
    let fitted: serde_json::Value =
        serde_json::from_str(&d.ok(&["--device", "cpu", "fit", &d.p("w.tirs"), &d.p("quoted.csv"), "--target", "y", "--out", &d.p("q.tirs"), "--estimators", "2", "--json"])).unwrap();
    let (restored, _) = Schema::from_text(&String::from_utf8(Bundle::open(d.p("q.tirs")).unwrap().bytes("table/schema").unwrap()).unwrap()).unwrap();
    assert_eq!(restored.labels, ["stay\nlate", "visit,\"early\""]);
    assert_eq!(restored.features(&parse(query).unwrap()).unwrap(), [0.0, 1.05, 1.0, 2.05, -1.0, 1.5]);
    let out = parse(&d.ok(&["--device", "cpu", "predict", fitted["id"].as_str().unwrap(), &d.p("query.csv")])).unwrap();
    assert_eq!(out[0], ["prediction", "p(stay\nlate)", "p(visit,\"early\")"]);
    assert_eq!(out.len(), 4);
    assert!(out[1..].iter().all(|r| r.len() == 3 && restored.labels.contains(&r[0])));
}

#[test]
fn fit_never_reuses_a_pre_epoch_csv_artifact() {
    use jw_store::{Input, Options, Spec, Store};
    let d = Dir::new();
    let weights = d.p("w.tirs");
    let train = d.p("bad.csv");
    d.ok(&["convert", root().join("tests/data/tiny-clf.ckpt").to_str().unwrap(), "--out", &weights, "--no-store"]);
    std::fs::write(&train, "y,site,size\n0,north,10\n1,south,\"123").unwrap();
    let store = Store::at(&d.0.join("store"));
    let old_key = Spec::new(
        "priorworks.model",
        priorworks::VERSION,
        serde_json::json!({
            "target": "y", "estimators": 2, "kv": "i16", "chunk": null
        }),
    )
    .input(Input::file("weights", Path::new(&weights)))
    .input(Input::file("train", Path::new(&train)));
    let old = store.put(old_key, &Options::default(), |dir| std::fs::write(dir.join("model.tirs"), b"old cached result").map_err(|e| e.to_string())).unwrap();
    let failure = d.fails(&["--device", "cpu", "fit", &weights, &train, "--target", "y", "--estimators", "2", "--kv", "i16", "--json"]);
    assert!(failure.contains("row 3: unclosed quoted CSV field"), "{failure}");
    assert_eq!(std::fs::read(old.artifact.path()).unwrap(), b"old cached result");
}

#[test]
fn regression_from_the_command_line() {
    let d = Dir::new();
    d.ok(&["convert", root().join("tests/data/tiny-reg.ckpt").to_str().unwrap(), "--out", &d.p("r.tirs"), "--no-store"]);
    let fx = data("tiny-reg-a");
    write_csv(&fx, d.0.join("train.csv").as_path(), d.0.join("new.csv").as_path(), true);
    let m_id = d.ok(&["fit", &d.p("r.tirs"), &d.p("train.csv"), "--target", "y", "--estimators", "2"]);
    let m_id = m_id.trim();
    // the model records the weights file it was fitted with, and its hash
    let out = d.ok(&["predict", m_id, &d.p("new.csv"), "--stats"]);
    let mut lines = out.lines();
    assert_eq!(lines.next(), Some("prediction,median,q05,q95"));
    for l in lines {
        let v: Vec<f64> = l.split(',').map(|x| x.parse().unwrap()).collect();
        assert!(v[2] <= v[1] && v[1] <= v[3], "q05 <= median <= q95: {l}");
    }
    let j: serde_json::Value = serde_json::from_str(&d.ok(&["predict", m_id, &d.p("new.csv"), "--weights", &d.p("r.tirs"), "--json"])).unwrap();
    assert_eq!(j["kind"], "regressor");
    for (row, l) in j["rows"].as_array().unwrap().iter().zip(out.lines().skip(1)) {
        let v: Vec<f64> = l.split(',').map(|x| x.parse().unwrap()).collect();
        for (k, want) in ["prediction", "median", "q05", "q95"].iter().zip(v) {
            assert!((row[k].as_f64().unwrap() - want).abs() <= 1e-6, "{k}");
        }
    }
    // a regression fit takes --chunk like a classifier's
    d.ok(&["fit", &d.p("r.tirs"), &d.p("train.csv"), "--target", "y", "--out", &d.p("m2.tirs"), "--no-store", "--estimators", "1", "--chunk", "16"]);
    assert!(Path::new(&d.p("m2.tirs")).is_file());
    let weights = d.p("r.tirs");
    let train = d.p("train.csv");
    let fit_path = d.p("device.tirs");
    let args = ["fit", &weights, &train, "--target", "y", "--estimators", "3", "--no-store", "--out", &fit_path, "--json"];
    let cpu: serde_json::Value = serde_json::from_str(&d.ok(&[&args[..], &["--device", "cpu"]].concat())).unwrap();
    assert_eq!(cpu["device"]["kind"], "cpu");
    assert_eq!(cpu["device"]["why"], "asked for");
    let auto: serde_json::Value = serde_json::from_str(&d.ok(&args)).unwrap();
    match auto["device"]["kind"].as_str() {
        Some("gpu") => (),
        Some("cpu") => assert!(!auto["device"]["why"].as_str().unwrap().is_empty()),
        _ => panic!("{auto}"),
    }
    assert!(d.fails(&[&args[..], &["--device", "tpu"]].concat()).contains("invalid value 'tpu'"));
    // weights changed since the fit are not silently used
    std::fs::copy(d.p("r.tirs"), d.p("r-copy.tirs")).unwrap();
    std::fs::write(d.p("r.tirs"), b"changed").unwrap();
    assert!(d.fails(&["predict", m_id, &d.p("new.csv")]).contains("has changed since"));
    assert_eq!(d.ok(&["predict", m_id, &d.p("new.csv"), "--weights", &d.p("r-copy.tirs"), "--stats"]), out);
}

#[test]
fn split_and_join() {
    let d = Dir::new();
    let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(d.p("big.bin"), &data).unwrap();
    let split: serde_json::Value = serde_json::from_str(&d.ok(&["split", &d.p("big.bin"), &d.p("parts"), "--max-mb", "1", "--json"])).unwrap();
    assert_eq!(split["parts"].as_array().unwrap().len(), 3);
    assert!(Path::new(&d.p("parts.02.bin")).exists() && !Path::new(&d.p("parts.03.bin")).exists());
    d.ok(&["join", &d.p("parts.json"), &d.p("back.bin")]);
    assert_eq!(std::fs::read(d.p("back.bin")).unwrap(), data);
    std::fs::write(d.p("parts.01.bin"), b"short").unwrap();
    assert!(d.fails(&["join", &d.p("parts.json"), &d.p("back2.bin")]).contains("parts list says"));
}

#[test]
fn benchmark_commands_run() {
    let d = Dir::new();
    d.ok(&["convert", root().join("tests/data/tiny-clf.ckpt").to_str().unwrap(), "--out", &d.p("w.tirs"), "--no-store"]);
    assert!(d.ok(&["bench-synth", "200", "16", "5", "3", &d.p("t.tirs")]).contains("200 training rows"));
    for kv in ["f32", "i8"] {
        assert!(d.ok(&["bench-fit", &d.p("w.tirs"), &d.p("t.tirs"), &d.p(&format!("c-{kv}.tirs")), "--kv", kv, "--mem", "0"]).contains("fit 200 x 5, 3 classes"));
    }
    let same = d.ok(&["bench-predict", &d.p("w.tirs"), &d.p("c-f32.tirs"), &d.p("t.tirs"), "--against", &d.p("c-f32.tirs"), "--stages", "--warm", "16", "--repeat", "2"]);
    assert!(same.contains("worst logit difference 0.0000, same answer on 16/16 rows"), "{same}");
    let one = d.ok(&["bench-predict", &d.p("w.tirs"), &d.p("c-i8.tirs"), &d.p("t.tirs"), "--resident", "--one-at-a-time", "--rows", "4", "--io", "4096", "--key-threads", "2"]);
    assert!(one.contains("predict 4 rows"), "{one}");
    assert!(d.ok(&["bench-attention", &d.p("w.tirs"), &d.p("c-f32.tirs"), &d.p("t.tirs"), "--rows", "3"]).contains("layer"));
    assert!(d.ok(&["bench-fit", &d.p("w.tirs"), &d.p("t.tirs"), &d.p("c.tirs"), "--device", "cpu"]).contains("device: CPU:"));
}

#[test]
fn usage_and_mistakes() {
    let d = Dir::new();
    assert!(d.fails(&[]).contains("Usage: priorworks"), "no command: the usage, and an error status");
    assert!(d.ok(&["--help"]).contains("predict"));
    assert!(d.fails(&["frobnicate"]).contains("unrecognized subcommand 'frobnicate'"));
    assert!(d.fails(&["fit", "w.tirs", "train.csv"]).contains("--target"), "a missing argument is named, not a crash");
    assert!(d.fails(&["fit", "w.tirs", "t.csv", "--target", "y", "--kv", "i4"]).contains("invalid value 'i4'"));
    d.fails(&["convert", "/no/such/file.ckpt"]);
    assert!(d.fails(&["convert", "/no/such/file.ckpt", "--no-store"]).contains("--out"));
    assert!(d.fails(&["predict", "priorworks.model:0123456789abcdef", "new.csv"]).contains("no artifact"));
    assert!(d.fails(&["predict", "@nothing", "new.csv"]).contains("no artifact is named nothing"));
    let d = Dir::new();
    std::fs::write(d.p("junk.ckpt"), b"junk").unwrap();
    assert!(d.fails(&["convert", &d.p("junk.ckpt")]).contains("not a zip"));
}

#[test]
fn the_store_verbs_list_show_export_name_keep_and_rm() {
    let d = Dir::new();
    let ck = root().join("tests/data/tiny-clf.ckpt");
    let w = d.ok(&["convert", ck.to_str().unwrap(), "--name", "tiny", "--keep"]);
    let w = w.trim();
    let listed: serde_json::Value = serde_json::from_str(&d.ok(&["list", "--json"])).unwrap();
    assert_eq!(listed[0]["id"], w);
    assert_eq!((listed[0]["names"][0].as_str(), listed[0]["protected"].as_bool()), (Some("@tiny"), Some(true)));
    let shown: serde_json::Value = serde_json::from_str(&d.ok(&["show", "@tiny", "--json"])).unwrap();
    assert_eq!(shown["kind"], "priorworks.weights");
    assert_eq!(shown["params"]["half"], false);
    assert_eq!(shown["inputs"][0]["role"], "source");
    assert!(shown["inputs"][0]["path"].as_str().unwrap().ends_with("tiny-clf.ckpt") && shown["inputs"][0]["sha256"].as_str().unwrap().len() == 64);
    assert!(d.ok(&["show", w]).contains("input     source:"));
    d.ok(&["export", w, &d.p("exported.tirs")]);
    assert_eq!(std::fs::read(d.p("exported.tirs")).unwrap(), priorworks::ckpt::bundle_bytes(std::fs::read(&ck).unwrap(), false).unwrap());
    d.ok(&["name", w, "other"]);
    d.ok(&["keep", "@other"]);
    d.ok(&["rm", "@other"]);
    assert_eq!(d.ok(&["list"]), "");
    assert!(d.fails(&["show", "@tiny"]).contains("no artifact"));
}

#[test]
fn predict_device() {
    let d = Dir::new();
    let weights = d.ok(&["convert", root().join("tests/data/tiny-clf.ckpt").to_str().unwrap()]);
    write_csv(&data("tiny-table"), &d.0.join("train.csv"), &d.0.join("new.csv"), false);
    let model = d.ok(&["fit", weights.trim(), &d.p("train.csv"), "--target", "y", "--estimators", "2", "--device", "cpu"]);
    let path = d.p("new.csv");
    let args = ["predict", model.trim(), &path, "--json"];
    let small: serde_json::Value = serde_json::from_str(&d.ok(&args)).unwrap();
    assert_eq!(small["device"]["kind"], "cpu");
    assert!(small["device"]["why"].as_str().unwrap().contains("fewer than 1000 rows"));
    let csv = std::fs::read_to_string(&path).unwrap();
    let mut lines = csv.lines();
    let mut large = lines.next().unwrap().to_owned();
    for row in lines.cycle().take(1000) {
        large.push('\n');
        large.push_str(row);
    }
    std::fs::write(&path, large).unwrap();
    let cpu: serde_json::Value = serde_json::from_str(&d.ok(&[&args[..], &["--device", "cpu"]].concat())).unwrap();
    let auto: serde_json::Value = serde_json::from_str(&d.ok(&args)).unwrap();
    assert_eq!(cpu["device"]["kind"], "cpu");
    let forced = [&args[..], &["--device", "gpu"]].concat();
    if priorworks::wait::block_on(jw_device::gpu()).is_ok() {
        // the GPU opens, and declines the tiny test model, whose attention heads are not TabICL v2's (tests/card.rs
        // compares the card with the CPU on the real weights): the CPU answers, and says why
        let gpu: serde_json::Value = serde_json::from_str(&d.ok(&forced)).unwrap();
        for result in [&auto, &gpu] {
            assert_eq!(result["device"]["kind"], "cpu", "{}", result["device"]);
            assert!(result["device"]["why"].as_str().unwrap().contains("TabICL v2's attention heads"), "{}", result["device"]);
            assert_eq!(result["rows"], cpu["rows"]);
        }
    } else {
        assert_eq!(auto["device"]["kind"], "cpu");
        d.fails(&forced);
    }
}
