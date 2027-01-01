//! Runs AnTT, the proof checker of Anthropic's Rattle, on the proofs.

use crate::translate::Result;
use crate::{Proved, THEOREMS, digests, models, proofs, quotes, tool};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const SOURCE: &str = "https://github.com/anthropics/rattle";
const COMMIT: &str = "3237c1496bb7566637d2bacf51c67d8c984d4e56";
/// Every statement is true or false. Nothing else is taken without proof.
const AXIOMS: &[&str] = &["Prim.Axiom.lem"];

/// Where the checker is: `RATTLE`, or fetched and built under the target folder (once: a quarter of an hour).
pub(crate) fn rattle() -> Result<PathBuf> {
    let at = match std::env::var_os("RATTLE") {
        Some(at) => PathBuf::from(at),
        None => {
            let target = std::env::var_os("CARGO_TARGET_DIR")
                .map_or_else(|| tool().join("../../target"), PathBuf::from);
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            target
                .canonicalize()
                .map_err(|e| e.to_string())?
                .join("rattle")
        }
    };
    let git = || {
        let mut git = Command::new("git");
        git.arg("-C").arg(&at);
        git
    };
    if !at.join(".git").exists() {
        std::fs::create_dir_all(&at).map_err(|e| e.to_string())?;
        run(git().args(["init", "--quiet"]))?;
        run(git().args(["fetch", "--quiet", "--depth", "1", SOURCE, COMMIT]))?;
        run(git().args(["checkout", "--quiet", "FETCH_HEAD"]))?;
    }
    let head = run(git().args(["rev-parse", "HEAD"]))?;
    if head.trim() != COMMIT
        || !run(git().args(["status", "--porcelain", "--untracked-files=no"]))?.is_empty()
    {
        return Err(format!(
            "{} isn't {SOURCE} at {COMMIT} as it was published",
            at.display()
        ));
    }
    if !at.join("antt/target/release/antt-core").exists() {
        println!("Building the proof checker (this takes a while, once)");
        let mut cargo = Command::new("cargo");
        // The checker has its own toolchain and its own target folder.
        cargo
            .env_remove("RUSTUP_TOOLCHAIN")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CARGO");
        run(cargo.current_dir(at.join("antt")).args([
            "build",
            "--release",
            "--locked",
            "-p",
            "antt",
            "-p",
            "antt-core",
        ]))?;
    }
    Ok(at)
}

fn run(command: &mut Command) -> Result<String> {
    let out = command
        .output()
        .map_err(|e| format!("{}: {e}", command.get_program().display()))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        return Ok(text);
    }
    let all = text + &String::from_utf8_lossy(&out.stderr);
    let lines: Vec<_> = all
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.contains(": warning: "))
        .collect();
    let shown = if lines.len() > 80 {
        [&lines[..60], &["…"], &lines[lines.len() - 15..]].concat()
    } else {
        lines
    };
    Err(format!("{command:?} failed:\n{}", shown.join("\n")))
}

pub(crate) fn project(rattle: &Path) -> String {
    let mounts = [
        ("RattleFloats", "rattle/logic/floats"),
        ("RattleIeee", "rattle/logic/semantics/ieee"),
        ("RattleIntegers", "rattle/logic/semantics/integers"),
        ("RattleSep", "rattle/logic/sep"),
        ("RattleTriples", "rattle/logic/triples"),
        ("native", "antt/lib/native"),
        ("reals", "antt/lib/reals"),
        ("reals_classical", "antt/lib/reals-classical"),
        ("std", "antt/lib"),
    ];
    let mounts: BTreeMap<_, _> = mounts
        .iter()
        .map(|(name, at)| (name, rattle.join(at)))
        .collect();
    let project = serde_json::json!({
        "name": "Proofs", "mounts": mounts, "native-extensions": ["nat"], "axioms": AXIOMS,
    });
    format!("{project:#}\n")
}

/// Write the models again from the code, have every proof checked from nothing, and write down what passed.
pub fn prove() -> Result<()> {
    let root = tool().join("proofs");
    for (path, text) in models()? {
        let at = root.join(&path);
        if std::fs::read_to_string(&at).is_ok_and(|old| old == text) {
            continue;
        }
        println!("{} is new", path.display());
        std::fs::write(&at, text).map_err(|e| format!("{}: {e}", at.display()))?;
    }
    let files = proofs()?;
    quotes(&files)?;
    let rattle = rattle()?;
    std::fs::write(root.join("antt-project.json"), project(&rattle)).map_err(|e| e.to_string())?;

    // Elaborated into a new folder, so that nothing of an earlier run is taken on trust.
    let built = rattle.join(format!("antt/target/processworks-{}", std::process::id()));
    std::fs::create_dir_all(&built).map_err(|e| e.to_string())?;
    let passed = check(&rattle, &root, &built);
    std::fs::remove_dir_all(&built).map_err(|e| e.to_string())?;
    let theorems = passed?;
    if proofs()? != files {
        return Err("the proofs changed while they were being checked".into());
    }
    let proved = Proved {
        checker: format!("{SOURCE} {COMMIT}"),
        theorems,
        files: digests(&files),
    };
    let text = serde_json::to_string_pretty(&proved).map_err(|e| e.to_string())? + "\n";
    std::fs::write(Proved::path(), text).map_err(|e| e.to_string())?;
    println!(
        "proved: {} theorems, {} files",
        proved.theorems.len(),
        proved.files.len()
    );
    Ok(())
}

fn check(rattle: &Path, root: &Path, built: &Path) -> Result<BTreeMap<String, Vec<String>>> {
    let tool = |name: &str| Command::new(rattle.join("antt/target/release").join(name));
    let report = run(tool("antt")
        .arg("check")
        .arg(root.join("src"))
        .env("ANTT_CACHE_DIR", built))?;
    // Passing means that nothing is refused and nothing is left open.
    print!(
        "{}",
        report
            .lines()
            .filter(|l| l.contains("checked together"))
            .map(|l| format!("{l}\n"))
            .collect::<String>()
    );

    // Then both of the checker's kernels again, which share no code with what wrote those files.
    let mut kernel = tool("antt-core");
    kernel.args(["--kernel", "both", "--allow-native-ext", "nat"]);
    // The libraries have an axiom of choice that nothing here may use: that is what the next lines look at.
    kernel.args([
        "--allow-axioms",
        &[AXIOMS, &["Prim.Axiom.ac"]].concat().join(","),
    ]);
    for theorem in THEOREMS {
        kernel.args(["--show", &format!("Proofs.Theorems.{theorem}")]);
    }
    let shown = run(kernel.arg(built))?;
    let rests: Vec<_> = shown
        .lines()
        .filter(|l| l.starts_with("-- it rests on"))
        .collect();
    if rests.len() != THEOREMS.len() {
        return Err(format!(
            "the kernel showed {} of {} theorems",
            rests.len(),
            THEOREMS.len()
        ));
    }
    let mut theorems = BTreeMap::new();
    for (theorem, line) in THEOREMS.iter().zip(rests) {
        let axioms = line.split_once("axioms: ").map_or("", |x| x.1);
        let axioms: Vec<String> = axioms
            .split(", ")
            .map(|a| a.trim_matches('"').to_string())
            .filter(|a| !a.is_empty() && a != "none")
            .collect();
        if let Some(a) = axioms.iter().find(|a| !AXIOMS.contains(&a.as_str())) {
            return Err(format!("{theorem} rests on {a}"));
        }
        theorems.insert((*theorem).to_string(), axioms);
    }
    Ok(theorems)
}
