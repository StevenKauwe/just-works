//! `jw new`: the tool it makes passes its own check as it is, in a copy of this repository, and has what
//! docs/adding-a-tool.md asks for.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Run it in `dir` as a person at a terminal would, without what cargo set for this test: what it printed, or why not.
fn run(dir: &Path, program: &str, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new(program);
    command.current_dir(dir).args(args);
    command.env("CARGO_NET_OFFLINE", "true");
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        // Git's are set when a hook runs this, and name the repository the hook is in.
        if name == "CARGO_TARGET_DIR" || name.starts_with("CARGO_PKG_") || name.starts_with("GIT_")
        {
            command.env_remove(&*name);
        }
    }
    let out = command.output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(said)
    } else {
        Err(said + &String::from_utf8_lossy(&out.stderr))
    }
}

/// A copy of what `jw new` and the new tool's check read: the workspace's settings, the crates in shared/, and of every
/// other crate its manifest and empty targets. It stays in target/tmp with its own target folder, so a second run
/// compiles only the new tool. Files are written afresh, so cargo sees every one of them as changed.
fn copy() -> PathBuf {
    let copy = Path::new(env!("CARGO_TARGET_TMPDIR")).join("new-tool");
    std::fs::create_dir_all(&copy).unwrap();
    for entry in std::fs::read_dir(&copy).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() && !path.ends_with("target") {
            std::fs::remove_dir_all(path).unwrap();
        } else if path.is_file() {
            std::fs::remove_file(path).unwrap();
        }
    }
    let listed = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let listed = run(root(), "git", &listed).unwrap();
    for path in listed.split('\0').filter(|p| !p.is_empty()) {
        let name = path.rsplit('/').next().unwrap();
        let from = root().join(path);
        let whole = !path.contains('/')
            || path.starts_with("shared/")
            || ["Cargo.toml", "justfile"].contains(&name);
        if !from.is_file() || !(whole || path.ends_with(".rs")) {
            continue;
        }
        let to = copy.join(path);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        let bytes = if whole {
            std::fs::read(from).unwrap()
        } else {
            Vec::new()
        };
        std::fs::write(to, bytes).unwrap();
    }
    run(&copy, "git", &["init", "--quiet"]).unwrap();
    copy
}

fn new(copy: &Path, tool: &str) -> Result<String, String> {
    run(
        copy,
        env!("CARGO_BIN_EXE_jw"),
        &["new", tool, "Made up for a test"],
    )
}

#[test]
fn a_new_tool_passes_its_check_and_a_refused_one_leaves_nothing() {
    let copy = copy();
    let files = ["justfile", "README.md", "Cargo.lock"];
    let before = files.map(|f| read(copy.join(f)));

    // rustfmt refuses a keyword after everything is written.
    assert!(new(&copy, "match").is_err());
    assert!(!copy.join("tools/match").exists());
    assert_eq!(files.map(|f| read(copy.join(f))), before);

    // A hyphen: the name is not the same in Rust, and its lines are not in the order the template has them.
    let tool = "a-new-one";
    new(&copy, tool).unwrap();
    for (file, before) in files.iter().zip(&before) {
        let after = read(copy.join(file));
        let mut rest = after.lines();
        // Lines were added, none changed or moved.
        assert!(before.lines().all(|l| rest.any(|r| r == l)), "{file}");
        assert!(after.contains(tool), "{file}");
    }
    let again = new(&copy, tool).unwrap_err();
    assert!(again.contains("Cargo.lock has a crate"), "{again}");
    assert!(copy.join("tools").join(tool).is_dir());

    if let Err(why) = run(&copy, "just", &[tool, "check"]) {
        panic!("just {tool} check:\n{why}");
    }
}

/// The page shows a tool.toml and a `cli` recipe: the template's are those.
#[test]
fn the_template_is_what_the_contract_shows() {
    let page = read(root().join("docs/adding-a-tool.md"));
    let shown = |language: &str| -> Vec<String> {
        let start = format!("```{language}");
        let block = page.lines().skip_while(|l| l.trim() != start).skip(1);
        let block: Vec<_> = block.take_while(|l| l.trim() != "```").collect();
        let indent = block[0].len() - block[0].trim_start().len();
        let line = |l: &&str| l.get(indent..).unwrap_or("").replace("<tool>", "__tool__");
        block.iter().map(line).collect()
    };
    let template = |file: &str| read(root().join("cli/template").join(file));

    let recipe = shown("just");
    // The first line's example is each tool's own.
    let recipe = recipe[1..].join("\n");
    assert!(recipe.contains("cli *args:"), "{recipe}");
    assert!(template("justfile").contains(&recipe), "{recipe}");

    let keys = |toml: &str, optional: bool| -> BTreeSet<String> {
        toml.lines()
            .filter(|l| optional || !l.contains("# optional"))
            .filter_map(|l| Some(l.split_once(" = ")?.0.to_owned()))
            .collect()
    };
    let contract = shown("toml").join("\n");
    let ours = keys(&template("tool.toml"), true);
    assert!(ours.is_superset(&keys(&contract, false)), "{ours:?}");
    assert!(ours.is_subset(&keys(&contract, true)), "{ours:?}");
}
