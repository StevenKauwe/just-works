//! priorworks on the command line: TabICL v2 on CSV tables.
//!
//! Once, to turn a published checkpoint into a weight file: `convert` (optionally `--half`), and for web hosting
//! `split` and `join`. Everyday use: `fit` a CSV table, `predict` new rows (CSV, or JSON with `--json`), and
//! `keygen` and `seal` to keep a fitted model encrypted. Timing: the `bench-*` commands. `priorworks help
//! <command>` describes each one.
//!
//! `convert` and `fit` save their results in the just-works store (docs/store.md) as `priorworks.weights` and
//! `priorworks.model` and print the id; every file argument also takes an id or `@name`, and `list`, `show`,
//! `export`, `rm`, `name` and `keep` manage what is there.
#![forbid(unsafe_code)]

use clap::{Args, Parser, Subcommand, ValueEnum};
use jw_device::{Choice, Ran};
use jw_store::cli::Save;
use jw_store::{Input, Spec, Store};
use priorworks::csv::{Schema, parse_checked};
use priorworks::fit::{Accel, Attend, FitOpts, fit_raw, raw_entries};
use priorworks::gpu::{Gpu, NOT_TAKEN, VramTier};
use priorworks::model::{Load, Model};
use priorworks::predict::{Cache, IclWeights, PredictOpts, Stats, predict_raw};
use priorworks::store::{Bundle, BundleWriter};
use priorworks::table::{Classifier, ClassifierOpts, Regressor, fit_classifier_with, fit_regressor_with};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, atomic::Ordering::Relaxed};
use std::time::Instant;

#[derive(Parser)]
#[command(name = "priorworks", version, about = "TabICL v2 tabular prediction: fit CSV tables and predict new rows")]
struct Cli {
    /// Size of the thread pool (default: one thread per processor).
    #[arg(long, global = true)]
    threads: Option<usize>,
    #[command(flatten)]
    device: jw_device::cli::Device,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Turn a published checkpoint (.ckpt), or an existing weight file (.tirs), into a weight file
    /// (`priorworks.weights`).
    Convert {
        input: String,
        /// Store the large tensors as 16-bit floats (half the size).
        #[arg(long)]
        half: bool,
        #[command(flatten)]
        save: Save,
        #[arg(long)]
        json: bool,
    },
    /// Cut a file into PREFIX.00.bin, PREFIX.01.bin ... and a parts list PREFIX.json, for hosts that limit a
    /// file's size.
    Split {
        file: String,
        prefix: String,
        /// The largest part, in MB.
        #[arg(long, default_value_t = 14)]
        max_mb: usize,
        #[arg(long)]
        json: bool,
    },
    /// Put split parts back together, checking every part's length and the total.
    Join {
        /// The parts list, PREFIX.json; the parts are read from beside it.
        parts: String,
        output: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Fit a CSV table (with a header row) into a model (`priorworks.model`). Classifier weights fit a class
    /// column, regression weights a numeric one. Text columns become categories, empty cells missing values.
    Fit {
        weights: String,
        train: String,
        /// The column to predict.
        #[arg(long)]
        target: String,
        /// Ensemble members.
        #[arg(long, default_value_t = 8)]
        estimators: usize,
        #[command(flatten)]
        fit: Fitting,
        #[command(flatten)]
        save: Save,
        /// Print a summary as JSON on standard output.
        #[arg(long)]
        json: bool,
    },
    /// Predict the rows of a CSV table with a fitted model. Prints CSV: for a classifier the predicted label,
    /// then one probability column per class; for a regressor the mean, median, and 5% and 95% quantiles.
    Predict {
        /// A fitted model: a file, or a `priorworks.model` id or @name.
        model: String,
        table: String,
        /// The weights it was fitted with. Default, for a model in the store: the weights it records.
        #[arg(long)]
        weights: Option<String>,
        #[command(flatten)]
        read: Reading,
        /// Also report the time each stage took and the peak memory, on standard error.
        #[arg(long)]
        stats: bool,
        /// Print the predictions as JSON instead of CSV.
        #[arg(long)]
        json: bool,
    },
    /// Write a new random 32-byte key (hex) to a file readable by its owner only; never over an existing file.
    Keygen {
        key: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Encrypt a fitted model with a key; `predict --key` reads it.
    Seal {
        model: String,
        output: PathBuf,
        key: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Write a synthetic, already-numeric classification table for the other benchmarks.
    BenchSynth { rows: usize, test: usize, features: usize, classes: usize, output: PathBuf },
    /// Time fitting an already-numeric table (one ensemble member, no preprocessing).
    BenchFit {
        weights: String,
        table: String,
        cache: PathBuf,
        #[command(flatten)]
        fit: Fitting,
        /// Above this many MB, the large intermediates live on disk.
        #[arg(long)]
        mem: Option<usize>,
    },
    /// Time predicting an already-numeric table against a fitted cache.
    BenchPredict {
        weights: String,
        cache: String,
        table: String,
        #[command(flatten)]
        read: Reading,
        /// Predict only the first N test rows.
        #[arg(long)]
        rows: Option<usize>,
        /// One row per pass instead of all at once.
        #[arg(long)]
        one_at_a_time: bool,
        /// Bytes per read.
        #[arg(long)]
        io: Option<usize>,
        /// Print the time each stage took.
        #[arg(long)]
        stages: bool,
        /// Also predict against this cache (by the plain CPU path) and compare.
        #[arg(long)]
        against: Option<String>,
        /// Keep up to this many MB of the cache in memory, and predict twice to show cold against warm.
        #[arg(long)]
        warm: Option<usize>,
        /// Predict N times and report the fastest, middle and slowest.
        #[arg(long)]
        repeat: Option<usize>,
        /// Put the fitted model in graphics memory, up to this many MB (needs --resident).
        #[arg(long)]
        card: Option<usize>,
        /// The card's working-memory budget in MB.
        #[arg(long)]
        work: Option<usize>,
    },
    /// How fast the inner loops run on this machine, in billions of multiply-adds per second.
    BenchKern,
    /// How few training rows carry the attention, layer by layer.
    BenchAttention {
        weights: String,
        cache: String,
        table: String,
        #[arg(long, default_value_t = 32)]
        rows: usize,
    },
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

/// How a model is fitted.
#[derive(Args)]
struct Fitting {
    /// Number format of the stored in-context keys and values.
    #[arg(long, value_enum, default_value_t = Kv::F32)]
    kv: Kv,
    /// Training rows per stored chunk.
    #[arg(long)]
    chunk: Option<usize>,
}

/// How a fitted model is read.
#[derive(Args)]
struct Reading {
    /// The key a sealed model was sealed with.
    #[arg(long)]
    key: Option<PathBuf>,
    /// Hold the weights in memory instead of streaming them from disk.
    #[arg(long)]
    resident: bool,
    /// Extra threads that read and decrypt ahead.
    #[arg(long)]
    key_threads: Option<usize>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Kv {
    F32,
    I16,
    I8,
}

impl Fitting {
    fn opts(&self) -> FitOpts {
        let mut opts = FitOpts {
            kv: match self.kv {
                Kv::F32 => priorworks::fit::Kv::F32,
                Kv::I16 => priorworks::fit::Kv::I16,
                Kv::I8 => priorworks::fit::Kv::I8,
            },
            ..Default::default()
        };
        if let Some(c) = self.chunk {
            opts.chunk = c;
        }
        opts
    }
}

impl Reading {
    /// The weights, loaded for prediction: resident in memory or streamed from their file.
    fn weights(&self, path: &Path) -> std::io::Result<(Model, IclWeights)> {
        let wb = Bundle::open(path)?;
        let m = Model::load(&wb, if self.resident { Load::Predict } else { Load::PredictStreamed })?;
        Ok((m, if self.resident { IclWeights::Resident } else { IclWeights::Streamed { bundle: wb, buf: Vec::new() } }))
    }

    /// Open a fitted bundle, through decryption if a key was given.
    fn model(&self, path: &Path) -> std::io::Result<Bundle> {
        match &self.key {
            None => Bundle::open(path),
            Some(k) => Bundle::from_source(Box::new(priorworks::crypt::Sealed::open(std::fs::File::open(path)?, &priorworks::crypt::read_key(k)?)?)),
        }
    }

    fn opts(&self, rows_per_pass: usize) -> PredictOpts {
        let mut opts = PredictOpts { rows_per_pass, ..Default::default() };
        if let Some(n) = self.key_threads {
            opts.key_threads = n;
        }
        opts
    }
}

/// Quote a classification field only when needed, preserving the existing ordinary CSV bytes.
fn write_csv_field(out: &mut String, value: &str) {
    if !value.contains([',', '"', '\r', '\n']) {
        out.push_str(value);
        return;
    }
    out.push('"');
    for ch in value.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
}

/// Peak and current resident memory of this process in MB, from the kernel's own accounting (Linux).
fn rss_mb() -> (f64, f64) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let get = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / 1024.0;
    (get("VmHWM:"), get("VmRSS:"))
}

fn mb(path: &Path) -> std::io::Result<f64> {
    Ok(std::fs::metadata(path)?.len() as f64 / 1e6)
}

/// The path a file argument means: a plain path, or the file of an artifact named by id or `@name`.
fn file(arg: &str) -> std::io::Result<PathBuf> {
    Ok(input(arg, "file")?.0)
}

/// A file argument and the input to record for it.
fn input(arg: &str, role: &str) -> std::io::Result<(PathBuf, Input)> {
    Store::open().input("priorworks", role, arg).map_err(std::io::Error::other)
}

/// The weights a model was fitted with, as its artifact records them: another artifact, or a file that must
/// still hold what it held then.
fn recorded_weights(model: &str) -> std::io::Result<PathBuf> {
    let store = Store::open();
    let a = store.resolve("priorworks", model).map_err(std::io::Error::other)?;
    let w = a.meta.inputs.iter().find(|i| i.role == "weights").ok_or_else(|| std::io::Error::other(format!("{} records no weights; pass --weights", a.meta.id)))?;
    match (&w.id, &w.path) {
        (Some(id), _) => Ok(store.resolve("priorworks", id).map_err(|e| std::io::Error::other(format!("the weights {} was fitted with: {e}; pass --weights", a.meta.id)))?.path()),
        (None, Some(path)) => {
            if jw_store::sha256_path(path).ok() != w.sha256 {
                return Err(std::io::Error::other(format!("{} has changed since {} was fitted with it; pass --weights", path.display(), a.meta.id)));
            }
            Ok(path.clone())
        }
        _ => Err(std::io::Error::other(format!("{} records no weights; pass --weights", a.meta.id))),
    }
}

/// Threads the CPU path runs on (the rayon pool, sized by --threads or to the machine).
fn threads() -> usize {
    rayon::current_num_threads()
}

/// The card `device` allows, opened, or why the CPU runs instead (`Ok(Err(why))`); an error under `gpu` only.
fn open_card(device: Choice) -> std::io::Result<Result<Arc<Gpu>, String>> {
    Ok(priorworks::wait::block_on(Gpu::open(device)).map_err(std::io::Error::other)?.map(Arc::new))
}

/// Rows from which `auto` predicts on the GPU from the command line. The card has to open, take the weights
/// (~140 ms) and load the fitted model (70 ms for 1,000 x 100 training rows, 550 ms for 10,000 x 100) before it
/// predicts; measured on an M2 Max (2026-12-17), the CPU is quicker below about 1,000 rows (100 rows: CPU 0.12 s
/// against 0.25 s on a 1,000 x 100 model) and the card above (2,000 rows: 1.75 s against 0.8 s).
const CARD_ROWS: usize = 1000;

/// A finished command's report: JSON on standard output with `--json`, else the sentence on standard error.
fn report(json: bool, value: serde_json::Value, text: String) {
    if json {
        println!("{value}");
    } else {
        eprintln!("{text}");
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(t) = cli.threads {
        rayon::ThreadPoolBuilder::new().num_threads(t).build_global().expect("the thread pool is set once");
    }
    match run(cli.command, cli.device.device) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("priorworks: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command, device: Choice) -> std::io::Result<()> {
    match command {
        Command::Convert { input: source, half, save, json } => {
            let (path, source) = input(&source, "source")?;
            let mut size = 0;
            let saved = save
                .file(Spec::new("priorworks.weights", priorworks::VERSION, json!({ "half": half })).input(source), "weights.tirs", |out| {
                    let bytes = priorworks::ckpt::bundle_bytes(std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?, half).map_err(|e| e.to_string())?;
                    size = bytes.len();
                    std::fs::write(out, &bytes).map_err(|e| format!("{}: {e}", out.display()))
                })
                .map_err(std::io::Error::other)?;
            if !saved.reused && !json {
                eprintln!("wrote {}: {:.1} MB{}", saved.path.display(), size as f64 / 1e6, if half { ", large tensors as 16-bit floats" } else { "" });
            }
            saved.print(json, json!({ "output": saved.path, "bytes": size, "half": half }));
        }
        Command::Split { file: from, prefix, max_mb, json } => {
            let bytes = std::fs::read(file(&from)?)?;
            let max = max_mb << 20;
            let base = Path::new(&prefix).file_name().ok_or_else(|| std::io::Error::other("PREFIX names a file"))?.to_string_lossy().into_owned();
            let mut listed = Vec::new();
            for (i, part) in priorworks::store::split_parts(&bytes, max).iter().enumerate() {
                std::fs::write(format!("{prefix}.{i:02}.bin"), part)?;
                listed.push((format!("{base}.{i:02}.bin"), part.len()));
            }
            std::fs::write(format!("{prefix}.json"), priorworks::store::parts_manifest(bytes.len(), &listed))?;
            report(
                json,
                json!({ "parts_list": format!("{prefix}.json"), "parts": listed.iter().map(|(name, len)| json!({ "file": name, "bytes": len })).collect::<Vec<_>>() }),
                format!("wrote {} parts of at most {max_mb} MB and {prefix}.json", listed.len()),
            );
        }
        Command::Join { parts, output, json } => {
            let parts = file(&parts)?;
            let text = std::fs::read_to_string(&parts)?;
            let dir = parts.parent().unwrap_or(Path::new("."));
            let out = priorworks::store::join_parts(&text, |name| std::fs::read(dir.join(name)))?;
            std::fs::write(&output, &out)?;
            report(json, json!({ "output": output, "bytes": out.len() }), format!("wrote {}: {} bytes", output.display(), out.len()));
        }
        Command::Fit { weights, train, target, estimators, fit, save, json } => {
            let t0 = Instant::now();
            let (weights, wi) = input(&weights, "weights")?;
            let (train, ti) = input(&train, "train")?;
            let text = std::fs::read_to_string(&train)?;
            // Ordinary cached fits need no CSV allocation here. A quoted field or tab may
            // contain a character the legacy line/tab schema cannot represent.
            let mut parsed = text.contains(['"', '\t']).then(|| parse_checked(&text)).transpose()?;
            let mut params = json!({ "target": target, "estimators": estimators, "kv": format!("{:?}", fit.kv).to_lowercase(), "chunk": fit.chunk });
            if parsed.as_ref().is_some_and(|rows| rows.iter().flatten().any(|cell| cell.trim().contains(['\n', '\r', '\t']))) {
                // Do not reuse an old fit that cannot preserve these names, categories or labels.
                // All unaffected fits keep exactly the old artifact identity and schema bytes.
                params["schema_format"] = json!(2);
            }
            let mut summary = json!({});
            let saved = save
                .file(Spec::new("priorworks.model", priorworks::VERSION, params).input(wi).input(ti), "model.tirs", |output| {
                    let mut fit_into = || -> std::io::Result<()> {
                        let m = Model::load(&Bundle::open(&weights)?, Load::Fit)?;
                        let table = match parsed.take() {
                            Some(table) => table,
                            None => parse_checked(&text)?,
                        };
                        let mut opts = ClassifierOpts { n_estimators: estimators, fit: fit.opts(), ..Default::default() };
                        let mut card = open_card(device)?;
                        if let Ok(g) = &card {
                            opts.fit.accel = Accel(Some(g.clone()));
                        }
                        let attempt = |opts: &ClassifierOpts| -> std::io::Result<_> {
                            // regression weights have no classes: the target is a number
                            Ok(if m.max_classes == 0 {
                                let (schema, x, y) = Schema::learn_numeric(&table, &target)?;
                                let (n, h) = (y.len(), schema.columns.len());
                                fit_regressor_with(&m, &x, &y, n, h, output, opts, &[("table/schema", schema.to_text().as_bytes())])?;
                                (schema, n, h)
                            } else {
                                let (schema, x, y) = Schema::learn(&table, &target)?;
                                let (n, h) = (y.len(), schema.columns.len());
                                fit_classifier_with(&m, &x, &y, n, h, output, opts, &[("table/schema", schema.to_text().as_bytes())])?;
                                (schema, n, h)
                            })
                        };
                        let (schema, n, h) = match attempt(&opts) {
                            Err(e) if card.is_ok() => {
                                card = Err(device.fall_back(&e).map_err(std::io::Error::other)?);
                                opts.fit.accel = Accel::default();
                                attempt(&opts)?
                            }
                            result => result?,
                        };
                        let ran = match card {
                            Ok(g) if !g.takes(&m) => Ran::cpu(threads(), NOT_TAKEN),
                            Ok(g) if g.stages.load(Relaxed) > 0 => g.ran.clone(),
                            Ok(_) => Ran::cpu(threads(), "the GPU took no stage of this table"),
                            Err(why) => Ran::cpu(threads(), why),
                        };
                        let (secs, size, peak) = (t0.elapsed().as_secs_f64(), mb(output)?, rss_mb().0);
                        let what = if m.max_classes == 0 { "regression on ".to_string() } else { String::new() };
                        let classes = if m.max_classes == 0 { String::new() } else { format!(" {} classes,", schema.labels.len()) };
                        if !json {
                            eprintln!("device: {ran}");
                            eprintln!("fitted {what}{n} rows, {h} features,{classes} {estimators} ensemble members in {secs:.1} s; {size:.0} MB; peak memory {peak:.0} MB");
                        }
                        summary = json!({
                            "device": ran,
                            "kind": if m.max_classes == 0 { "regressor" } else { "classifier" },
                            "rows": n, "features": h, "labels": schema.labels, "estimators": estimators,
                            "seconds": secs, "megabytes": size, "peak_memory_mb": peak,
                        });
                        Ok(())
                    };
                    fit_into().map_err(|e| e.to_string())
                })
                .map_err(std::io::Error::other)?;
            summary["output"] = saved.path.to_string_lossy().into();
            saved.print(json, summary);
        }
        Command::Predict { weights, model, table, read, stats, json } => {
            let weights = match weights {
                Some(w) => file(&w)?,
                None if model.starts_with('@') || jw_store::is_id(&model) => recorded_weights(&model)?,
                None => return Err(std::io::Error::other("a model file needs --weights (a model in the store records its own)")),
            };
            let rows = parse_checked(&std::fs::read_to_string(file(&table)?)?)?;
            let n = rows.len().saturating_sub(1);
            let card = if device == Choice::Auto && n < CARD_ROWS { Err(format!("fewer than {CARD_ROWS} rows: the CPU answers before the GPU is ready")) } else { open_card(device)? };
            let cb = Arc::new(read.model(&file(&model)?)?);
            let schema = Schema::from_text(&String::from_utf8_lossy(&cb.bytes("table/schema")?));
            let x = schema.features_checked(&rows)?;
            let (m, mut w, opts, tier) = match card {
                Ok(card) => {
                    let m = Model::load(&Bundle::open(&weights)?, Load::Predict)?;
                    let gw = card.weights(&m);
                    let tier = VramTier::new(card.clone(), usize::MAX, usize::MAX);
                    tier.preload_bundle("cli", "model", &cb, &gw)?;
                    let opts = PredictOpts { accel: Some(tier.handle("cli", "model", cb.clone(), gw)), ..read.opts(n.max(1)) };
                    (m, IclWeights::Resident, opts, Ok((card, tier)))
                }
                Err(why) => {
                    let (m, w) = read.weights(&weights)?;
                    (m, w, read.opts(256), Err(why))
                }
            };
            let st = Stats::default();
            let report_device = || -> std::io::Result<Ran> {
                let ran = match &tier {
                    Err(why) => Ran::cpu(threads(), why),
                    Ok((_, tier)) if tier.fallbacks.load(Relaxed) > 0 => Ran::cpu(threads(), device.fall_back(tier.last_error().unwrap_or_default()).map_err(std::io::Error::other)?),
                    Ok((card, _)) if !card.takes(&m) => Ran::cpu(threads(), NOT_TAKEN),
                    Ok((card, _)) if st.card_layers.load(Relaxed) > 0 => card.ran.clone(),
                    Ok(_) => Ran::cpu(threads(), "the fitted model does not fit the GPU"),
                };
                if !json {
                    eprintln!("device: {ran}");
                }
                Ok(ran)
            };
            let t0 = Instant::now();
            if m.max_classes == 0 {
                let r = Regressor::open(&cb)?.predict(&m, &mut w, &x, n, &[0.05, 0.95], &opts, &st)?;
                let ran = report_device()?;
                if json {
                    let rows: Vec<_> = (0..n).map(|i| json!({ "prediction": r.mean[i], "median": r.median[i], "q05": r.quantiles[2 * i], "q95": r.quantiles[2 * i + 1] })).collect();
                    println!("{}", json!({ "device": ran, "kind": "regressor", "rows": rows }));
                } else {
                    let mut out = String::from("prediction,median,q05,q95");
                    for i in 0..n {
                        out += &format!("\n{:.6},{:.6},{:.6},{:.6}", r.mean[i], r.median[i], r.quantiles[2 * i], r.quantiles[2 * i + 1]);
                    }
                    println!("{out}");
                }
            } else {
                let clf = Classifier::open(&cb)?;
                let proba = clf.predict_proba(&m, &mut w, &x, n, &opts, &st)?;
                let ran = report_device()?;
                let best = |row: &[f64]| (0..clf.classes).max_by(|a, b| row[*a].total_cmp(&row[*b])).unwrap_or(0);
                if json {
                    let rows: Vec<_> = proba.chunks_exact(clf.classes).map(|row| json!({ "prediction": schema.labels[best(row)], "probabilities": row })).collect();
                    println!("{}", json!({ "device": ran, "kind": "classifier", "labels": schema.labels, "rows": rows }));
                } else {
                    let mut out = String::from("prediction");
                    for label in &schema.labels {
                        out.push(',');
                        write_csv_field(&mut out, &format!("p({label})"));
                    }
                    for row in proba.chunks_exact(clf.classes) {
                        out.push('\n');
                        write_csv_field(&mut out, &schema.labels[best(row)]);
                        row.iter().for_each(|p| out += &format!(",{p:.6}"));
                    }
                    println!("{out}");
                }
            }
            if stats {
                eprintln!("{st}\n{:.1} ms in all, peak memory {:.1} MB", t0.elapsed().as_secs_f64() * 1e3, rss_mb().0);
            }
        }
        Command::Keygen { key, json } => {
            let bytes = priorworks::crypt::new_key()?;
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            // readable by its owner only (where the platform has such permissions), and never over an existing key
            let mut f = std::fs::File::options();
            f.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut f, 0o600);
            std::io::Write::write_all(&mut f.open(&key)?, (hex + "\n").as_bytes())?;
            report(json, json!({ "key": key }), format!("wrote a new key to {}; keep it safe: without it a sealed model cannot be read", key.display()));
        }
        Command::Seal { model, output, key, json } => {
            let model = file(&model)?;
            priorworks::crypt::seal_file(&model, &output, &priorworks::crypt::read_key(&key)?)?;
            report(json, json!({ "output": output }), format!("sealed {} into {}", model.display(), output.display()));
        }
        Command::BenchSynth { rows, test, features: feats, classes, output } => bench_synth(rows, test, feats, classes, &output)?,
        Command::BenchFit { weights, table, cache, fit, mem } => {
            let t0 = Instant::now();
            let m = Model::load(&Bundle::open(file(&weights)?)?, Load::Fit)?;
            let data = Bundle::open(file(&table)?)?;
            let (x, y) = (data.f32s("x_train")?, data.i32s("y_train")?);
            let (rows, feats) = (y.len(), x.len() / y.len().max(1));
            let classes = y.iter().max().map_or(0, |c| *c as usize + 1);
            let mut opts = fit.opts();
            if let Some(v) = mem {
                opts.mem_budget = v << 20;
            }
            let yf: Vec<f32> = y.iter().map(|v| *v as f32).collect();
            let plan = priorworks::fit::Plan::new(&m, &yf, classes);
            let ents = raw_entries(&m, "", rows, feats, &opts, &plan);
            let ents: Vec<(&str, &str, Vec<usize>)> = ents.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.clone())).collect();
            let w = BundleWriter::create(&cache, &ents)?;
            let t1 = Instant::now();
            let mut card = open_card(device)?;
            if let Ok(g) = &card {
                opts.accel = Accel(Some(g.clone()));
            }
            let attempt = |opts: &FitOpts| fit_raw(&m, &x, &yf, rows, feats, classes, &w, "", opts, &plan);
            if let Err(e) = attempt(&opts) {
                if card.is_err() {
                    return Err(e);
                }
                card = Err(device.fall_back(&e).map_err(std::io::Error::other)?);
                opts.accel = Accel::default();
                attempt(&opts)?;
            }
            let ran = match card {
                Ok(g) if !g.takes(&m) => Ran::cpu(threads(), NOT_TAKEN),
                Ok(g) if g.stages.load(Relaxed) > 0 => g.ran.clone(),
                Ok(_) => Ran::cpu(threads(), "the GPU took no stage of this table"),
                Err(why) => Ran::cpu(threads(), why),
            };
            println!("device: {ran}");
            println!(
                "fit {rows} x {feats}, {classes} classes: load {:.2} s, fit {:.2} s, cache {:.0} MB, peak memory {:.0} MB",
                (t1 - t0).as_secs_f64(),
                t1.elapsed().as_secs_f64(),
                mb(&cache)?,
                rss_mb().0
            );
        }
        Command::BenchPredict { weights, cache: cache_path, table, read, rows, one_at_a_time, io, stages, against, warm, repeat, card, work } => {
            let t0 = Instant::now();
            let (m, mut w) = read.weights(&file(&weights)?)?;
            let cache_path = file(&cache_path)?;
            let cb = read.model(&cache_path)?;
            let cache = Cache::open(&cb, "")?;
            let data = Bundle::open(file(&table)?)?;
            let (x, y) = (data.f32s("x_test")?, data.i32s("y_test")?);
            let n = rows.unwrap_or(y.len()).min(y.len());
            let mut opts = read.opts(if one_at_a_time { 1 } else { n });
            if let Some(v) = io {
                opts.io_bytes = v;
            }
            let x = &x[..n * cache.features];
            let key = cache_path.to_string_lossy().into_owned();
            // keep up to that much of the cache in memory and predict twice, to show cold against warm
            let warm = warm.map(|v| priorworks::warm::Warm::new(v << 20, usize::MAX, true));
            if let Some(tier) = &warm {
                opts.warm = Some(tier.handle("bench", &key));
                let t = Instant::now();
                predict_raw(&m, &mut w, &cache, x, n, &opts, &Stats::default())?;
                println!("cold pass (filling the warm tier): {:.1} ms; tier now holds {:.0} MB", t.elapsed().as_secs_f64() * 1e3, tier.held("bench").0 as f64 / 1e6);
            }
            // put the model in graphics memory (up to the budget). The first prediction is answered by the CPU
            // while it loads; then the card takes over.
            let mut on_card = None;
            if let Some(mb) = card {
                use priorworks::gpu::GpuWeights;
                if !read.resident {
                    return Err(std::io::Error::other("--card needs --resident (the in-context weights are uploaded from memory)"));
                }
                let gpu = Arc::new(Gpu::new(priorworks::wait::block_on(jw_device::gpu()).map_err(std::io::Error::other)?)?);
                if let Some(w) = work {
                    gpu.set_work_budget(w << 20);
                }
                on_card = Some(gpu.clone());
                let tier = VramTier::new(gpu.clone(), mb << 20, mb << 20);
                let gw = std::sync::Arc::new(GpuWeights::new(&gpu, &m));
                let gw_bytes = gw.bytes;
                opts.accel = Some(tier.handle("bench", &key, std::sync::Arc::new(read.model(&cache_path)?), gw));
                let t = Instant::now();
                predict_raw(&m, &mut w, &cache, x, n, &opts, &Stats::default())?;
                let first = t.elapsed().as_secs_f64() * 1e3;
                while tier.ready("bench") == 0 && t.elapsed().as_secs() < 60 {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                println!(
                    "{}: first prediction (CPU, streaming) {first:.1} ms; card holds {:.0} MB of fitted model (and {:.0} MB of weights) after {:.0} ms",
                    gpu.ran,
                    tier.held("bench").0 as f64 / 1e6,
                    gw_bytes as f64 / 1e6,
                    t.elapsed().as_secs_f64() * 1e3
                );
                // warm the pipeline
                predict_raw(&m, &mut w, &cache, x, n, &opts, &Stats::default())?;
            }
            let loaded = t0.elapsed().as_secs_f64();
            let (base_peak, _) = rss_mb();
            let st = Stats::default();
            // predict N times and report the fastest and the middle one (steady-state latency)
            if let Some(reps) = repeat {
                let mut times: Vec<f64> = Vec::new();
                for _ in 0..reps.max(1) {
                    let t = Instant::now();
                    predict_raw(&m, &mut w, &cache, x, n, &opts, &Stats::default())?;
                    times.push(t.elapsed().as_secs_f64() * 1e3);
                }
                times.sort_by(f64::total_cmp);
                println!("repeated {} times: fastest {:.1} ms, middle {:.1} ms, slowest {:.1} ms", times.len(), times[0], times[times.len() / 2], times[times.len() - 1]);
                if let Some(g) = &on_card {
                    let (now, peak) = g.working();
                    println!("card working memory: {} MB now, at most {} MB, budget {} MB", now >> 20, peak >> 20, g.work_budget() >> 20);
                }
            }
            let t1 = Instant::now();
            let logits = predict_raw(&m, &mut w, &cache, x, n, &opts, &st)?;
            let took = t1.elapsed().as_secs_f64();
            let arg = |l: &[f32]| (0..l.len()).max_by(|a, b| l[*a].total_cmp(&l[*b])).unwrap_or(0);
            let right = logits.chunks_exact(cache.classes).zip(&y).filter(|(l, y)| arg(l) as i32 == **y).count();
            let (peak, _) = rss_mb();
            if let Some(other) = against {
                let ob = Bundle::open(file(&other)?)?;
                let oc = Cache::open(&ob, "")?;
                // the other cache is always read by the plain CPU path, so this also checks any accelerator in use
                let plain = PredictOpts { warm: None, accel: None, ..opts.clone() };
                let l2 = predict_raw(&m, &mut w, &oc, x, n, &plain, &Stats::default())?;
                let worst = logits.iter().zip(&l2).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
                let same = logits.chunks_exact(cache.classes).zip(l2.chunks_exact(cache.classes)).filter(|(a, b)| arg(a) == arg(b)).count();
                println!("against {other}: worst logit difference {worst:.4}, same answer on {same}/{n} rows");
            }
            if stages {
                println!("{st}");
            }
            println!(
                "predict {n} rows against {} x {} ({}): start-up {:.1} ms, prediction {:.1} ms total, {:.2} ms per row; {right}/{n} right; peak memory {peak:.1} MB (was {base_peak:.1} MB before predicting)",
                cache.rows,
                cache.features,
                if read.resident { "weights in memory" } else { "weights streamed" },
                loaded * 1e3,
                took * 1e3,
                took * 1e3 / n.max(1) as f64
            );
        }
        Command::BenchKern => bench_kern(),
        Command::Store(verb) => verb.run("priorworks").map_err(std::io::Error::other)?,
        Command::BenchAttention { weights, cache, table, rows } => {
            use priorworks::predict::{attention_profile, embed, represent};
            let m = Model::load(&Bundle::open(file(&weights)?)?, Load::Predict)?;
            let cb = Bundle::open(file(&cache)?)?;
            let cache = Cache::open(&cb, "")?;
            let data = Bundle::open(file(&table)?)?;
            let x = data.f32s("x_test")?;
            let n = rows.min(x.len() / cache.features);
            let opts = PredictOpts::default();
            let mut tok = embed(&m, &cache, &x[..n * cache.features], n, &opts)?;
            let mut rep = represent(&m, &mut tok, n);
            let drops = [0.01f32, 0.001, 0.0001];
            let prof = attention_profile(&m, &cache, &mut rep, n, &drops)?;
            println!("share of the {} training rows needed to keep all but the given fraction of attention weight", cache.rows);
            println!("(average over {n} test rows and {} heads)\n layer   drop 1%   drop 0.1%   drop 0.01%", m.icl_heads);
            for (l, p) in prof.iter().enumerate() {
                println!("  {l:>3}   {:>6.2}%   {:>7.2}%   {:>8.2}%", p[0] * 100.0, p[1] * 100.0, p[2] * 100.0);
            }
            let avg = |i: usize| prof.iter().map(|p| p[i]).sum::<f64>() / prof.len().max(1) as f64 * 100.0;
            println!("  all   {:>6.2}%   {:>7.2}%   {:>8.2}%", avg(0), avg(1), avg(2));
        }
    }
    Ok(())
}

/// A random linear classification problem, already numeric: `x_train`, `y_train`, `x_test`, `y_test`.
fn bench_synth(rows: usize, test: usize, feats: usize, classes: usize, output: &Path) -> std::io::Result<()> {
    let mut s = 0x9E3779B97F4A7C15u64;
    let mut unit = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f32 / (1u64 << 24) as f32
    };
    let mut normal = || (0..12).map(|_| unit()).sum::<f32>() - 6.0;
    let w: Vec<f32> = (0..feats * classes).map(|_| normal()).collect();
    let all = rows + test;
    let x: Vec<f32> = (0..all * feats).map(|_| normal()).collect();
    let y: Vec<i32> = (0..all)
        .map(|r| {
            let mut score = |c: usize| (0..feats).map(|f| x[r * feats + f] * w[f * classes + c]).sum::<f32>() + 2.0 * normal();
            (0..classes).map(|c| (score(c), c)).fold((f32::MIN, 0), |a, b| if b.0 > a.0 { b } else { a }).1 as i32
        })
        .collect();
    let b = BundleWriter::create(output, &[("x_train", "float32", vec![rows, feats]), ("y_train", "int32", vec![rows]), ("x_test", "float32", vec![test, feats]), ("y_test", "int32", vec![test])])?;
    b.write_f32_at("x_train", 0, &x[..rows * feats])?;
    b.write_f32_at("x_test", 0, &x[rows * feats..])?;
    b.write_bytes("y_train", bytemuck::cast_slice(&y[..rows]))?;
    b.write_bytes("y_test", bytemuck::cast_slice(&y[rows..]))?;
    println!("wrote {}: {rows} training rows, {test} test rows, {feats} features, {classes} classes", output.display());
    Ok(())
}

fn bench_kern() {
    use priorworks::kern::*;
    use priorworks::with_simd;
    let time = |name: &str, flops: f64, f: &mut dyn FnMut()| {
        let t = Instant::now();
        let mut n = 0u64;
        while t.elapsed().as_millis() < 200 {
            for _ in 0..50 {
                f();
            }
            n += 50;
        }
        let per = t.elapsed().as_secs_f64() / n as f64;
        println!("{name:44} {:8.2} us   {:6.1} G multiply-adds/s", per * 1e6, flops / per / 1e9);
    };
    for (o, i) in [(128usize, 128usize), (256, 128), (128, 256), (512, 512), (1024, 512), (512, 1024)] {
        let w: Vec<f32> = (0..o * i).map(|k| (k % 13) as f32 * 0.01).collect();
        let x: Vec<f32> = (0..i).map(|k| (k % 7) as f32 * 0.1).collect();
        let mut y = vec![0.0f32; o];
        let (w, x, y) = (&w[..], &x[..], &mut y[..]);
        time(&format!("matvec {o} x {i}"), (o * i) as f64, &mut || with_simd!(|simd| [w: &'a [f32], x: &'a [f32], y: &'a mut [f32]] -> () { matvec(simd, w, x, y) }));
    }
    for (rows, len) in [(16usize, 128usize), (64, 256)] {
        let k: Vec<f32> = (0..rows * len).map(|k| (k % 13) as f32 * 0.01).collect();
        let q: Vec<f32> = (0..rows).map(|k| (k % 7) as f32 * 0.1).collect();
        let mut sc = vec![0.0f32; len];
        let mut out = vec![0.0f32; rows];
        let (k, q, sc, out) = (&k[..], &q[..], &mut sc[..], &mut out[..]);
        time(
            &format!("scores: weighted_sum {rows} rows x {len}"),
            (rows * len) as f64,
            &mut || with_simd!(|simd| [k: &'a [f32], q: &'a [f32], sc: &'a mut [f32]] -> () { weighted_sum(simd, q, k, sc) }),
        );
        time(&format!("values: matvec {rows} x {len}"), (rows * len) as f64, &mut || with_simd!(|simd| [k: &'a [f32], sc: &'a [f32], out: &'a mut [f32]] -> () { matvec(simd, k, sc, out) }));
        time(&format!("exp over {len}"), len as f64, &mut || with_simd!(|_simd| [sc: &'a mut [f32]] -> () { sc.iter_mut().for_each(|v| *v = -0.5); exp_shift_sum(sc, 0.0); }));
    }
    let mut g = vec![0.3f32; 256];
    let g = &mut g[..];
    time("gelu over 256", 256.0, &mut || with_simd!(|_simd| [g: &'a mut [f32]] -> () { g.iter_mut().for_each(|v| *v = 0.3); gelu(g) }));
}
