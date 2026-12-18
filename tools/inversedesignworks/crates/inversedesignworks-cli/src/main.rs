//! inversedesignworks on the command line: read a workbook, then sample, breed, score or search for the best input rows.
//! Every command prints JSON on standard output; progress goes to standard error.
//!
//! `run` saves its result in the just-works store (docs/store.md) as `inversedesignworks.run`, with the TabICL
//! models it fitted saved through the priorworks library as `priorworks.model` (and the weights they were fitted
//! with as `priorworks.weights`), so `priorworks predict <model id> new.csv` predicts with them. Every file
//! argument also takes an id or `@name`.
use clap::{Args, Parser, Subcommand};
use inversedesignworks::{Book, Collection, Column, Kind, Role, TournamentConfig, WorkRequest};
use jw_store::cli::Save;
use jw_store::{Input as Recorded, Spec, Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "inversedesignworks", version, about)]
struct Cli {
    #[command(flatten)]
    device: jw_device::cli::Device,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print a starting plan for a workbook: every column as an input, with the ranges or classes its records
    /// hold. Edit it (roles, goals, collections, tournament) and pass it to the other commands with --plan.
    Plan {
        book: String,
        /// The worksheet to read (0 is the first).
        #[arg(long, default_value_t = 0)]
        sheet: usize,
    },
    /// Draw new input rows that keep every rule of the plan.
    Sample {
        #[command(flatten)]
        input: Input,
        #[arg(long, default_value_t = 100)]
        count: usize,
        #[arg(long, default_value_t = 7)]
        seed: u32,
    },
    /// Breed new input rows from parent rows (a JSON array of rows of input values), keeping every rule.
    Evolve {
        #[command(flatten)]
        input: Input,
        #[arg(long)]
        parents: String,
        #[arg(long, default_value_t = 100)]
        count: usize,
        #[arg(long, default_value_t = 7)]
        seed: u32,
    },
    /// Fit TabICL on the workbook's records and predict and score given input rows (a JSON array of rows).
    Score {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        weights: Weights,
        #[arg(long)]
        rows: String,
    },
    /// Run the whole tournament: fit, then sample, predict, score and breed for the plan's generations. The
    /// result (`inversedesignworks.run`) is a folder: result.json, as printed, and workbook.xlsx, the workbook
    /// with the surviving rows on a new sheet, "Survivors" (or "Survivors 2"...).
    Run {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        weights: Weights,
        #[command(flatten)]
        save: Save,
    },
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

#[derive(Args)]
struct Input {
    /// The workbook: xlsx, xlsm, xlsb, xls, ods, or delimited text.
    book: String,
    /// The plan (JSON, as `inversedesignworks plan` prints it): one entry per column of the sheet, in order, then any merit
    /// columns the sheet does not have. Without one, every column is an input.
    #[arg(long)]
    plan: Option<String>,
}

#[derive(Args)]
struct Weights {
    /// TabICL regressor weights, for numeric outcomes: a checkpoint (.ckpt), a bundle (.tirs), or the .json
    /// parts list of a split bundle, or a `priorworks.weights` id or @name.
    #[arg(long)]
    regressor: Option<String>,
    /// TabICL classifier weights, for categorical outcomes, in the same forms.
    #[arg(long)]
    classifier: Option<String>,
}

/// A workbook's request without its records: which sheet, what each column is, the collections and the
/// tournament's settings.
#[derive(Serialize, Deserialize)]
struct Plan {
    #[serde(default)]
    sheet: usize,
    columns: Vec<Column>,
    #[serde(default)]
    collections: Vec<Collection>,
    #[serde(default)]
    tournament: TournamentConfig,
}

const TOOL: &str = "inversedesignworks";

/// A file argument: a plain path, or an artifact by id or `@name`; and the input to record for it.
fn file_arg(arg: &str, role: &str) -> Result<(PathBuf, Recorded), String> {
    Store::open().input(TOOL, role, arg)
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    serde_json::from_slice(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))
}

fn print(value: &impl Serialize) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn open(book: &Path) -> Result<Book, String> {
    let book = Book::read(&read(book)?).map_err(|e| format!("{}: {e}", book.display()))?;
    for w in &book.warnings {
        eprintln!("warning: {w}");
    }
    Ok(book)
}

impl Input {
    /// The workbook and the plan, and what to record of them.
    fn inputs(&self) -> Result<Vec<Recorded>, String> {
        let mut out = vec![file_arg(&self.book, "book")?.1];
        if let Some(p) = &self.plan {
            out.push(file_arg(p, "plan")?.1);
        }
        Ok(out)
    }

    fn load(&self) -> Result<(Book, WorkRequest), String> {
        let book = open(&file_arg(&self.book, "book")?.0)?;
        let plan = match &self.plan {
            Some(p) => json(&file_arg(p, "plan")?.0)?,
            None => Plan {
                sheet: 0,
                columns: book.dataset(0)?.infer_columns(),
                collections: vec![],
                tournament: TournamentConfig::default(),
            },
        };
        let mut dataset = book.dataset(plan.sheet)?;
        // A merit is computed, so it need not be a column of the sheet; one that is not gets an empty column.
        for c in &plan.columns {
            if c.role == Role::Merit && !dataset.headers.contains(&c.name) {
                dataset.headers.push(c.name.clone());
                dataset.rows.iter_mut().for_each(|r| r.push(String::new()));
            }
        }
        let request = WorkRequest {
            dataset,
            columns: plan.columns,
            collections: plan.collections,
            tournament: plan.tournament,
        };
        Ok((book, request))
    }
}

/// Regressor and classifier weights, each only if given.
type Loaded = (Option<Vec<u8>>, Option<Vec<u8>>);

/// The bytes of weights given as a file: a checkpoint or bundle, or a split bundle's parts list.
fn weight_bytes(path: &Path) -> Result<Vec<u8>, String> {
    if path.extension().is_some_and(|e| e == "json") {
        let manifest = String::from_utf8(read(path)?).map_err(|e| e.to_string())?;
        let dir = path.parent().unwrap_or(Path::new("."));
        priorworks::store::join_parts(&manifest, |name| std::fs::read(dir.join(name)))
            .map_err(|e| format!("{}: {e}", path.display()))
    } else {
        read(path)
    }
}

/// Weights in the store: a `priorworks.weights` artifact as given, or one made from the file given through
/// the priorworks library, exactly as `priorworks convert` makes it (so either finds the other's).
fn stored_weights(arg: &str) -> Result<jw_store::Artifact, String> {
    let store = Store::open();
    if arg.starts_with('@') || jw_store::is_id(arg) {
        let a = store.resolve(TOOL, arg)?;
        if a.meta.kind != "priorworks.weights" {
            return Err(format!(
                "{} is not TabICL weights (priorworks.weights)",
                a.meta.id
            ));
        }
        return Ok(a);
    }
    let path = Path::new(arg);
    let bytes = weight_bytes(path)?;
    let sha: String = <sha2::Sha256 as sha2::Digest>::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let spec = Spec::new(
        "priorworks.weights",
        priorworks::VERSION,
        json!({ "half": false }),
    )
    .input(Recorded::hashed("source", path, &sha));
    let saved = store.put(spec, &Default::default(), |dir| {
        let tirs =
            priorworks::ckpt::bundle_bytes(bytes, false).map_err(|e| format!("{arg}: {e}"))?;
        std::fs::write(dir.join("weights.tirs"), tirs).map_err(|e| e.to_string())
    })?;
    Ok(saved.artifact)
}

impl Weights {
    fn load(&self) -> Result<Loaded, String> {
        let one = |arg: &Option<String>| -> Result<Option<Vec<u8>>, String> {
            arg.as_ref()
                .map(|a| weight_bytes(&file_arg(a, "weights")?.0))
                .transpose()
        };
        Ok((one(&self.regressor)?, one(&self.classifier)?))
    }
}

fn main() {
    if let Err(e) = run(Cli::parse()) {
        eprintln!("inversedesignworks: {e}");
        std::process::exit(1);
    }
}

use jw_device::{Choice, Ran};
use priorworks::wait::block_on;
fn run(cli: Cli) -> Result<(), String> {
    let device = cli.device.device;
    match cli.command {
        Command::Plan { book, sheet } => {
            let columns = open(&file_arg(&book, "book")?.0)?
                .dataset(sheet)?
                .infer_columns();
            print(&Plan {
                sheet,
                columns,
                collections: vec![],
                tournament: TournamentConfig::default(),
            })
        }
        Command::Sample { input, count, seed } => {
            let (_, req) = input.load()?;
            print(&inversedesignworks::sample_result(
                &req.constraint_request(),
                count,
                seed,
            )?)
        }
        Command::Evolve {
            input,
            parents,
            count,
            seed,
        } => {
            let (_, req) = input.load()?;
            let parents: Vec<Vec<String>> = json(&file_arg(&parents, "parents")?.0)?;
            print(&inversedesignworks::evolve_result(
                &req.constraint_request(),
                &parents,
                count,
                seed,
            )?)
        }
        Command::Score {
            input,
            weights,
            rows,
        } => {
            let (_, req) = input.load()?;
            req.validate()?;
            let rows: Vec<Vec<String>> = json(&file_arg(&rows, "rows")?.0)?;
            let width = req.columns.iter().filter(|c| c.role == Role::Input).count();
            if let Some(r) = rows.iter().find(|r| r.len() != width) {
                return Err(format!(
                    "Each row holds the {width} input values; one has {}",
                    r.len()
                ));
            }
            let (reg, class) = weights.load()?;
            let mut oracle = inversedesignworks::Oracle::new(reg, class);
            block_on(oracle.fit(&req, device, || false))?;
            let predictions = block_on(oracle.predict(&req, &rows))?;
            eprintln!("device: {}", oracle.device());
            print(&inversedesignworks::score_candidates(
                &req,
                rows,
                predictions,
                0,
            )?)
        }
        Command::Run {
            input,
            weights,
            save,
        } => run_tournament(&input, &weights, &save, device),
        Command::Store(verb) => verb.run(TOOL),
    }
}

/// `run`: into the store, the fitted models with it; or with `--no-store`, only into the --out folder.
fn run_tournament(
    input: &Input,
    weights: &Weights,
    save: &Save,
    device: Choice,
) -> Result<(), String> {
    let (book, req) = input.load()?;
    req.validate()?;
    let progress = |g: &inversedesignworks::Generation| {
        eprintln!(
            "generation {}: {} kept, {} dropped, {} judged so far, best chance {}",
            g.generation,
            g.alive,
            g.reaped,
            g.judged,
            g.best.map_or("-".into(), |b| format!("{b:.4e}"))
        )
    };
    // what a run writes: the result, and the workbook with the survivors
    let write = |dir: &Path, result: &inversedesignworks::WorkResult| -> Result<(), String> {
        let mut book = book.clone();
        let taken = |name: &str| book.sheets.iter().any(|s| s.name == name);
        let name = std::iter::once("Survivors".to_string())
            .chain((2..).map(|n| format!("Survivors {n}")))
            .find(|n| !taken(n))
            .unwrap_or_default();
        book.add_table(&name, &survivors(&req, result));
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(dir.join("workbook.xlsx"), book.to_xlsx()?).map_err(|e| e.to_string())?;
        std::fs::write(
            dir.join("result.json"),
            serde_json::to_vec_pretty(result).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())
    };
    let print = |dir: &Path,
                 id: Option<&str>,
                 reused: bool,
                 models: &BTreeMap<String, String>,
                 ran: Option<Ran>| {
        let mut v: Value =
            serde_json::from_slice(&read(&dir.join("result.json"))?).map_err(|e| e.to_string())?;
        v["id"] = id.into();
        v["reused"] = reused.into();
        v["models"] = json!(models);
        if let Some(ran) = ran {
            eprintln!("device: {ran}");
            v["device"] = json!(ran);
        }
        crate::print(&v)
    };
    if save.no_store {
        let out = save.out.clone().ok_or("--no-store needs --out")?;
        let (reg, class) = weights.load()?;
        let (result, ran) = block_on(inversedesignworks::run(&req, reg, class, device, progress))?;
        write(&out, &result)?;
        return print(&out, None, false, &BTreeMap::new(), Some(ran));
    }
    // the weights, in the store; each outcome's model, named by what it is fitted from; then the run
    let reg = weights
        .regressor
        .as_deref()
        .map(stored_weights)
        .transpose()?;
    let class = weights
        .classifier
        .as_deref()
        .map(stored_weights)
        .transpose()?;
    let mut run = Spec::new(
        "inversedesignworks.run",
        env!("CARGO_PKG_VERSION"),
        json!({}),
    );
    for i in input.inputs()? {
        run = run.input(i);
    }
    for (role, w) in [("regressor", &reg), ("classifier", &class)] {
        if let Some(w) = w {
            run = run.input(Recorded::artifact(role, &w.meta.id));
        }
    }
    let mut models = BTreeMap::new();
    let mut specs = BTreeMap::new();
    for c in req.columns.iter().filter(|c| c.role == Role::Output) {
        let w = match c.kind {
            Kind::Number => reg.as_ref().ok_or("Regressor weights missing")?,
            Kind::Category => class.as_ref().ok_or("Classifier weights missing")?,
        };
        // as the oracle fits it: one ensemble member, keys and values as 16-bit integers
        let mut spec = Spec::new(
            "priorworks.model",
            priorworks::VERSION,
            json!({ "target": c.name, "estimators": 1, "kv": "i16" }),
        )
        .input(Recorded::artifact("weights", &w.meta.id));
        for i in input.inputs()? {
            spec = spec.input(i);
        }
        let id = spec.id()?;
        run = run.input(Recorded::artifact(&format!("model:{}", c.name), &id));
        models.insert(c.name.clone(), id);
        specs.insert(c.name.clone(), spec);
    }
    let bytes = |w: &Option<jw_store::Artifact>| w.as_ref().map(|a| read(&a.path())).transpose();
    let mut ran = None;
    let saved = save.folder(run, |dir| {
        let mut oracle = inversedesignworks::Oracle::new(bytes(&reg)?, bytes(&class)?);
        block_on(oracle.fit(&req, device, || false))?;
        let store = Store::open();
        for (name, model) in oracle.models() {
            let spec = specs
                .remove(name)
                .ok_or("a model for an outcome the plan does not have")?;
            store.put(spec, &Default::default(), |d| {
                std::fs::write(d.join("model.tirs"), model).map_err(|e| e.to_string())
            })?;
        }
        let result = block_on(inversedesignworks::tournament(
            &req,
            &mut oracle,
            progress,
            || false,
        ))?;
        ran = Some(oracle.device());
        write(dir, &result)
    })?;
    print(&saved.path, saved.id.as_deref(), saved.reused, &models, ran)
}

/// The archive as a table: the input values, each outcome's prediction (a numeric outcome's median and 90% band,
/// a categorical outcome's most likely class and its chance), each merit, and the chance of meeting the goals.
fn survivors(
    req: &WorkRequest,
    result: &inversedesignworks::WorkResult,
) -> inversedesignworks::Dataset {
    let cols = |role: Role| req.columns.iter().filter(move |c| c.role == role);
    let mut headers: Vec<String> = cols(Role::Input).map(|c| c.name.clone()).collect();
    for c in cols(Role::Output) {
        headers.push(format!("{} (predicted)", c.name));
        headers.push(format!("{} (90% band or chance)", c.name));
    }
    headers.extend(cols(Role::Merit).map(|c| c.name.clone()));
    headers.push("chance of meeting the goals".into());
    let text = |v: Option<f64>| v.map(|v| v.to_string()).unwrap_or_default();
    let rows = result
        .archive
        .iter()
        .map(|c| {
            let mut row = c.row.clone();
            for o in cols(Role::Output) {
                match c.predictions.get(&o.name) {
                    Some(inversedesignworks::Prediction::Numeric {
                        median, q05, q95, ..
                    }) => {
                        row.push(median.to_string());
                        row.push(format!("{q05} to {q95}"));
                    }
                    Some(inversedesignworks::Prediction::Categorical { labels, proba }) => {
                        let best = proba
                            .iter()
                            .enumerate()
                            .max_by(|a, b| a.1.total_cmp(b.1))
                            .map(|(i, _)| i);
                        row.push(best.map(|i| labels[i].clone()).unwrap_or_default());
                        row.push(text(best.map(|i| proba[i])));
                    }
                    None => row.extend([String::new(), String::new()]),
                }
            }
            row.extend(cols(Role::Merit).map(|m| text(c.merits.get(&m.name).copied().flatten())));
            row.push(text(c.hit));
            row
        })
        .collect();
    inversedesignworks::Dataset { headers, rows }
}
