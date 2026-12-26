//! `jw`: the just-works command line. The root justfile calls it; agents call it with `--json`.

mod doctor;
mod gate;
mod tools;

use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

#[derive(Parser)]
#[command(
    name = "jw",
    about = "Set up, list, check, merge and publish the just-works tools."
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List the tools.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Say what is missing on this machine and in this clone, and how to fix it. Fails when it is something everyone
    /// needs; what only some work needs is listed as optional.
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Install the Rust targets and the wasm-bindgen and cargo-deny CLIs the tools need, turn on this clone's privacy
    /// hooks, and say what is still missing.
    Setup,
    /// Print the checks a change since BASE needs: `just privacy` when it touches the privacy check itself, `just deps`
    /// when it touches what the crates in Cargo.lock may be, `just check-cli` when it touches the CLI, a shared
    /// crate or .github/, and `just <tool> check` for every tool it touches, following the crates' dependencies.
    Affected {
        #[arg(long, default_value = "origin/main")]
        base: String,
        /// Every check, whatever changed.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Print what a run of `just ci` is about to check: HEAD's commit, or `dirty`.
    Snapshot,
    /// Record a passing `just ci` on GitHub as the `ci/local` status of HEAD, or say why it was not.
    Record {
        /// What the run checked against.
        #[arg(long)]
        base: String,
        /// What `jw snapshot` printed before the checks.
        #[arg(long)]
        start: String,
        #[arg(long)]
        seconds: u64,
        /// The commands that ran, one a line.
        #[arg(long)]
        ran: String,
    },
    /// Merge a pull request with a merge commit: only when it is open, ready and targets main, and its head contains
    /// main and passed `just ci` (the `ci/local` status, or Actions' `ci` check).
    Merge {
        pr: u64,
        /// Only say whether it may be merged.
        #[arg(long)]
        check: bool,
    },
    /// Run one recipe in every tool that has it.
    RunAll { recipe: String },
    /// Build every tool's web page into _site/<tool>/, with an index.
    Site,
    /// The local artifact store every tool saves its results in ($JUST_WORKS_HOME, default ~/.just-works).
    #[command(subcommand)]
    Store(StoreCmd),
    /// The machine's job queue: heavy jobs run one at a time in each lane (gpu, encode, transcribe), first come
    /// first served. With no command: what is running and waiting.
    Queue {
        #[command(subcommand)]
        command: Option<QueueCmd>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum QueueCmd {
    /// Run a command with a ticket in LANE: it waits its turn, and the same command is not queued twice.
    /// `jw queue run gpu -- cargo bench -p brushworks`
    Run {
        /// gpu, encode or transcribe.
        lane: jw_queue::Lane,
        /// What makes two runs the same job (default: the command line).
        #[arg(long)]
        key: Option<String>,
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },
}

#[derive(Subcommand)]
enum StoreCmd {
    /// List every result in the store, of every tool.
    List {
        /// Only this tool's results.
        #[arg(long)]
        tool: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// How much the store holds, by kind, against its budget.
    Du {
        #[arg(long)]
        json: bool,
    },
    /// Remove expired results, then the least recently used until the store is within its budget. Never a kept
    /// or named result, nor what one was made from.
    Gc {
        #[arg(long)]
        json: bool,
    },
    /// Print the settings (budget, warn_at, ttl), or set one: `jw store config budget 50GB`.
    Config {
        key: Option<String>,
        value: Option<String>,
    },
}

fn main() -> ExitCode {
    let root = repo_root();
    let result = match Cli::parse().command {
        Cmd::List { json } => list(&root, json),
        Cmd::Doctor { json } => doctor::doctor(&root, json),
        Cmd::Setup => setup(&root),
        Cmd::Affected { base, all, json } => affected(&root, &base, all, json),
        Cmd::Snapshot => gate::snapshot(),
        Cmd::Record {
            base,
            start,
            seconds,
            ran,
        } => gate::record(&base, &start, seconds, &ran),
        Cmd::Merge { pr, check } => gate::merge(pr, check),
        Cmd::RunAll { recipe } => run_all(&root, &recipe),
        Cmd::Site => site(&root),
        Cmd::Store(cmd) => store(cmd),
        Cmd::Queue { command, json } => queue(command, json),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("jw: {e}");
            ExitCode::FAILURE
        }
    }
}

type Result<T = ()> = std::result::Result<T, String>;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("cli/ sits in the repo root")
        .to_path_buf()
}

fn list(root: &Path, json: bool) -> Result {
    let tools = tools::load(root)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&tools).map_err(|e| e.to_string())?
        );
    } else {
        for t in &tools {
            println!("{:<20} {}", t.name, t.summary);
        }
    }
    Ok(())
}

/// The wasm-bindgen version in Cargo.lock: the CLI must match it exactly.
fn locked_wasm_bindgen(root: &Path) -> Option<String> {
    let lock = std::fs::read_to_string(root.join("Cargo.lock")).ok()?;
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line == "name = \"wasm-bindgen\"" {
            return lines
                .next()?
                .strip_prefix("version = \"")?
                .strip_suffix('"')
                .map(str::to_owned);
        }
    }
    None
}

fn output(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The cargo-deny that `just deps` and `just advisories` run (deny.toml). CI reads this line too.
const CARGO_DENY: &str = "0.22.3";

/// Whether the command line tool on PATH is exactly this version, as its `--version` says it.
fn has_version(program: &str, version: &str) -> bool {
    output(program, &["--version"]) == Some(format!("{program} {version}"))
}

fn run(cmd: &mut Command) -> Result {
    let status = cmd.status().map_err(|e| format!("{cmd:?}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{cmd:?} failed ({status})"))
    }
}

fn setup(root: &Path) -> Result {
    run(Command::new("rustup").current_dir(root).args([
        "target",
        "add",
        "wasm32-unknown-unknown",
    ]))?;
    if let Some(v) = locked_wasm_bindgen(root)
        && !has_version("wasm-bindgen", &v)
    {
        install("wasm-bindgen-cli", &v)?;
    }
    if !has_version("cargo-deny", CARGO_DENY) {
        install("cargo-deny", CARGO_DENY)?;
    }
    run(Command::new("git")
        .current_dir(root)
        .args(["config", "core.hooksPath", ".githooks"]))?;
    doctor::doctor(root, false)
}

fn install(package: &str, version: &str) -> Result {
    run(Command::new("cargo").args(["install", "--locked", package, "--version", version]))
}

fn affected(root: &Path, base: &str, all: bool, json: bool) -> Result {
    let tools = tools::load(root)?;
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    // An unknown base (first push, force-push, a typo) checks everything, and says so.
    let fork = git(&["merge-base", base, "HEAD"]);
    if fork.is_none() && !all {
        eprintln!("jw: no commit in common with {base}, so every check is listed");
    }
    let a = match fork.as_deref().map(str::trim) {
        Some(fork) if !all => {
            // Committed or not, and new files too: what CI sees once this is pushed.
            // A moved file counts where it was as well as where it is.
            let diff =
                git(&["diff", "--name-only", "--no-renames", fork]).ok_or("git diff failed")?;
            let new = git(&["ls-files", "--others", "--exclude-standard"])
                .ok_or("git ls-files failed")?;
            let changed: Vec<String> = diff.lines().chain(new.lines()).map(str::to_owned).collect();
            let head = tools::parse_lock(
                &std::fs::read_to_string(root.join("Cargo.lock")).map_err(|e| e.to_string())?,
            )?;
            // A base with no Cargo.lock locked nothing: every package in the new one has changed.
            let before = match git(&["show", &format!("{fork}:Cargo.lock")]) {
                Some(text) => tools::parse_lock(&text)?,
                None => Default::default(),
            };
            let crates = tools::Crates::new(workspace_crates(root)?, &head);
            tools::affected(
                &tools,
                &crates,
                Some(&changed),
                &tools::lock_changes(&before, &head),
            )
        }
        _ => tools::Affected::all(&tools),
    };
    if json {
        println!("{}", serde_json::to_string(&a).map_err(|e| e.to_string())?);
    } else {
        if a.privacy {
            println!("just privacy");
        }
        if a.deps {
            println!("just deps");
        }
        if a.core {
            println!("just check-cli");
        }
        for t in a.tools {
            println!("just {t} check");
        }
    }
    Ok(())
}

/// Each workspace crate's folder, relative to the root, by package name.
fn workspace_crates(root: &Path) -> Result<std::collections::BTreeMap<String, String>> {
    #[derive(serde::Deserialize)]
    struct Metadata {
        packages: Vec<Package>,
    }
    #[derive(serde::Deserialize)]
    struct Package {
        name: String,
        manifest_path: PathBuf,
    }
    let out = Command::new("cargo")
        .current_dir(root)
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let meta: Metadata = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    meta.packages
        .into_iter()
        .map(|p| {
            let dir = p.manifest_path.parent().unwrap_or(&p.manifest_path);
            let rel = dir
                .strip_prefix(&root)
                .map_err(|_| format!("{} is outside the repository", dir.display()))?;
            Ok((p.name, rel.to_string_lossy().into_owned()))
        })
        .collect()
}

fn store(cmd: StoreCmd) -> Result {
    let store = jw_store::Store::open();
    let json_out = |v: serde_json::Value| println!("{v}");
    match cmd {
        StoreCmd::List { tool, json } => {
            let names = store.names()?;
            let all: Vec<_> = store
                .list()?
                .into_iter()
                .filter(|a| tool.as_ref().is_none_or(|t| &a.meta.tool == t))
                .collect();
            let named = |id: &str| -> Vec<String> {
                names
                    .iter()
                    .filter(|n| n.2 == id)
                    .map(|n| format!("@{}", n.1))
                    .collect()
            };
            if json {
                json_out(serde_json::Value::from(
                    all.iter()
                        .map(|a| {
                            serde_json::json!({ "id": a.meta.id, "tool": a.meta.tool, "names": named(&a.meta.id),
                                "bytes": a.meta.bytes, "created": a.meta.created, "used": a.meta.used,
                                "protected": a.meta.protected, "expires": a.meta.expires })
                        })
                        .collect::<Vec<_>>(),
                ));
            } else {
                for a in &all {
                    let mut flags = named(&a.meta.id);
                    if a.meta.protected {
                        flags.push("kept".into());
                    }
                    println!(
                        "{:<44} {:>8}  {}  {}",
                        a.meta.id,
                        jw_store::human(a.meta.bytes),
                        a.meta.used.get(..19).unwrap_or_default(),
                        flags.join(" ")
                    );
                }
            }
        }
        StoreCmd::Du { json } => {
            let u = store.usage()?;
            if json {
                let mut v = serde_json::to_value(&u).map_err(|e| e.to_string())?;
                v["root"] = store.root().to_string_lossy().into();
                json_out(v);
            } else {
                println!("{}", store.root().display());
                for (kind, bytes) in &u.kinds {
                    println!("  {kind:<30} {:>9}", jw_store::human(*bytes));
                }
                println!(
                    "  {:<30} {:>9}",
                    "pinned downloads",
                    jw_store::human(u.cache)
                );
                if u.work > 0 {
                    println!(
                        "  {:<30} {:>9}",
                        "unfinished (picked up on rerun)",
                        jw_store::human(u.work)
                    );
                }
                println!(
                    "  {:<30} {:>9} (warn at {}, budget {})",
                    "total",
                    jw_store::human(u.total),
                    jw_store::human(u.warn_at),
                    jw_store::human(u.budget)
                );
            }
        }
        StoreCmd::Gc { json } => {
            let removed = store.gc()?;
            if json {
                json_out(serde_json::json!({ "removed": removed }));
            } else {
                for id in &removed {
                    println!("removed {id}");
                }
                println!("{}", jw_store::human(store.usage()?.total));
            }
        }
        StoreCmd::Config { key, value } => {
            let c = match (key, value) {
                (None, None) => store.config()?,
                (Some(k), Some(v)) => store.set_config(&k, &v)?,
                _ => {
                    return Err(
                        "jw store config takes no arguments, or a setting and its value".into(),
                    );
                }
            };
            print!("{}", c.to_toml()?);
        }
    }
    Ok(())
}

fn queue(command: Option<QueueCmd>, json: bool) -> Result {
    match command {
        None => {
            let entries = jw_queue::Queue::open().status()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_value(&entries).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            for lane in jw_queue::Lane::ALL {
                let here: Vec<_> = entries.iter().filter(|e| e.lane == lane).collect();
                if here.is_empty() {
                    println!("{lane:<11} free");
                }
                for (i, e) in here.iter().enumerate() {
                    let state = match &e.started {
                        Some(t) => format!("running {}", jw_queue::since(t)),
                        None => format!("waiting {}, {i} ahead", jw_queue::since(&e.queued)),
                    };
                    println!(
                        "{:<11} #{:<5} {} {}  ({state}, process {})",
                        if i == 0 { lane.name() } else { "" },
                        e.ticket,
                        e.job.tool,
                        e.job.what,
                        e.pid
                    );
                }
            }
            Ok(())
        }
        Some(QueueCmd::Run { lane, key, command }) => {
            let line = command.join(" ");
            let job = jw_queue::Job {
                tool: "jw".into(),
                what: format!("queue run {line}"),
                key: key.unwrap_or_else(|| line.clone()),
            };
            // a command that queues for the same lane itself runs inside this turn, not behind it
            jw_queue::run(lane, job, || {
                run(Command::new(&command[0])
                    .args(&command[1..])
                    .env(jw_queue::HELD, jw_queue::held_with(lane)))
            })
        }
    }
}

fn just(root: &Path, tool: &str, recipe: &str) -> Command {
    let mut cmd = Command::new("just");
    cmd.current_dir(root).args([tool, recipe]);
    cmd
}

fn run_all(root: &Path, recipe: &str) -> Result {
    for t in tools::load(root)? {
        println!("== {} {recipe}", t.name);
        run(&mut just(root, &t.name, recipe))?;
    }
    Ok(())
}

fn site(root: &Path) -> Result {
    let out = root.join("_site");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let mut cards = String::new();
    for t in tools::load(root)? {
        let Some(web) = &t.web else { continue };
        run(&mut just(root, &t.name, "web"))?;
        let from = root.join("tools").join(&t.name).join(web);
        copy_dir(&from, &out.join(&t.name))?;
        cards.push_str(&format!(
            "<li><a href=\"{n}/\">{n}</a> {s}</li>\n",
            n = t.name,
            s = tools::escape(&t.summary)
        ));
    }
    let index = include_str!("site-index.html").replace("{{tools}}", &cards);
    std::fs::write(out.join("index.html"), index).map_err(|e| e.to_string())
}

fn copy_dir(from: &Path, to: &Path) -> Result {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let dest = to.join(entry.file_name());
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            copy_dir(&entry.path(), &dest)?;
        } else {
            std::fs::copy(entry.path(), dest).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
