//! Tools are the folders under tools/ with a tool.toml.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    #[serde(default)]
    pub name: String,
    /// One line: what it does.
    pub summary: String,
    /// Other tools this one uses beyond its crates' dependencies (which Cargo.lock already shows), such as a
    /// command line its tests run or a file its page copies: any change to them checks this one too.
    #[serde(default)]
    pub needs: Vec<String>,
    /// Programs its `check` runs that `just setup` doesn't bring and not every tool needs, such as python3:
    /// `jw doctor` looks for them.
    #[serde(default)]
    pub programs: Vec<String>,
    /// The folder (relative to the tool) that `just <tool> web` fills, published at /<tool>/.
    #[serde(default)]
    pub web: Option<String>,
    /// What is compiled into the page, when it is not just `<tool>-wasm` with its default features (`jw notices`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wasm: Option<Wasm>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Wasm {
    pub package: Option<String>,
    /// As cargo's `--features` takes them: `package/feature`.
    #[serde(default)]
    pub features: Vec<String>,
}

pub fn load(root: &Path) -> Result<Vec<Tool>, String> {
    let mut tools = Vec::new();
    let dir = root.join("tools");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(tools);
    };
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        let manifest = path.join("tool.toml");
        if !manifest.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&manifest).map_err(|e| e.to_string())?;
        let mut tool: Tool =
            toml::from_str(&text).map_err(|e| format!("{}: {e}", manifest.display()))?;
        tool.name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        tools.push(tool);
    }
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    for t in &tools {
        for n in &t.needs {
            if !tools.iter().any(|o| &o.name == n) {
                return Err(format!("tools/{}/tool.toml needs unknown tool {n}", t.name));
            }
        }
    }
    Ok(tools)
}

/// What a change touches: whether `just privacy` must run (the privacy check itself), whether `just deps` must
/// (deny.toml against Cargo.lock and the manifests), whether `just check-cli` must (the jw CLI or a crate in
/// shared/), and the tools whose `check` must.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Affected {
    pub privacy: bool,
    pub deps: bool,
    pub core: bool,
    pub tools: Vec<String>,
}

impl Affected {
    pub fn all(tools: &[Tool]) -> Affected {
        Affected {
            privacy: true,
            deps: true,
            core: true,
            tools: tools.iter().map(|t| t.name.clone()).collect(),
        }
    }

    /// The commands to run, in order.
    pub fn checks(&self) -> Vec<String> {
        let mut checks = Vec::new();
        for (wanted, check) in [
            (self.privacy, "just privacy"),
            (self.deps, "just deps"),
            (self.core, "just check-cli"),
        ] {
            if wanted {
                checks.push(check.to_owned());
            }
        }
        checks.extend(self.tools.iter().map(|t| format!("just {t} check")));
        checks
    }
}

/// The workspace's crates: the folder each lives in (relative to the root) and, from Cargo.lock, the packages each
/// package uses, by name (every version, target and feature together, so the graph errs towards checking more).
#[derive(Debug, Default)]
pub struct Crates {
    pub dirs: BTreeMap<String, String>,
    pub uses: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct LockedPackage {
    pub name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Lock {
    #[serde(default)]
    package: BTreeSet<LockedPackage>,
}

/// The packages in a Cargo.lock.
pub fn parse_lock(text: &str) -> Result<BTreeSet<LockedPackage>, String> {
    toml::from_str::<Lock>(text)
        .map(|l| l.package)
        .map_err(|e| format!("Cargo.lock: {e}"))
}

impl Crates {
    pub fn new(dirs: BTreeMap<String, String>, lock: &BTreeSet<LockedPackage>) -> Crates {
        let mut uses: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for p in lock {
            let used = uses.entry(p.name.clone()).or_default();
            // A dependency is written "name", "name version" or "name version (source)".
            used.extend(
                p.dependencies
                    .iter()
                    .filter_map(|d| d.split(' ').next())
                    .map(str::to_owned),
            );
        }
        Crates { dirs, uses }
    }
}

/// The names of the packages whose Cargo.lock entries differ between two locks (added, removed, or changed in
/// version, source, checksum or dependencies).
pub fn lock_changes(
    base: &BTreeSet<LockedPackage>,
    head: &BTreeSet<LockedPackage>,
) -> BTreeSet<String> {
    base.symmetric_difference(head)
        .map(|p| p.name.clone())
        .collect()
}

/// Whether a change to this file can move what `just deps` reads or does: the lock, a manifest, the policy, the
/// reviewed license texts, what a tool's page is built from, or the notices check itself.
fn is_dependency_file(path: &str) -> bool {
    path == "Cargo.lock"
        || path == "deny.toml"
        || path == "cli/src/notices.rs"
        || path.starts_with("notices/")
        || Path::new(path)
            .file_name()
            .is_some_and(|f| f == "Cargo.toml" || f == "tool.toml")
}

/// The privacy check, its tests, its allow list and the hooks that run it: no tool builds from or runs them.
fn is_privacy_file(path: &str) -> bool {
    matches!(
        path,
        ".privacy-allow"
            | "scripts/privacy-check.py"
            | "scripts/privacy-check.py.lock"
            | "scripts/privacy_check_test.py"
    ) || path.starts_with(".githooks/")
}

/// A Python script or its lock, wherever it is: cli/tests/scripts.rs holds every script with its own packages to a
/// lock, and `just privacy` asks uv whether the locks are current.
fn is_script_file(path: &str) -> bool {
    path.ends_with(".py") || path.ends_with(".py.lock")
}

/// What a change touches. `changed` is the changed files (`None`: unknown, which checks everything) and
/// `lock_changed` the packages whose Cargo.lock entries changed. A changed file inside a crate changes that crate,
/// and a changed crate or locked package checks every workspace crate that uses it, directly or not, and so the
/// tools (or the CLI and shared crates) those live in. Any other file in tools/<tool>/ checks that tool. Docs check
/// nothing, the root justfile, the README, docs/adding-a-tool.md, .github/ and any crate's Cargo.toml check the CLI,
/// deny.toml and notices/ check only the dependencies, the privacy check's own files only run `just privacy`, a Python
/// script or its lock also checks the CLI and runs `just privacy`, and every
/// other file (the root Cargo.toml, the toolchain, .gitignore, the scripts tools share) checks everything. What
/// `just deps` runs for: `is_dependency_file`.
pub fn affected(
    tools: &[Tool],
    crates: &Crates,
    changed: Option<&[String]>,
    lock_changed: &BTreeSet<String>,
) -> Affected {
    let Some(changed) = changed else {
        return Affected::all(tools);
    };
    let mut hit = BTreeSet::new();
    let mut core = false;
    let mut seeds: BTreeSet<String> = lock_changed.clone();
    for path in changed {
        core |= is_script_file(path);
        let owner = crates
            .dirs
            .iter()
            .filter(|(_, dir)| path.starts_with(&format!("{dir}/")))
            .max_by_key(|(_, dir)| dir.len());
        if let Some((name, _)) = owner {
            seeds.insert(name.clone());
            // cli/tests/pages.rs reads every crate's targets.
            core |= path.ends_with("/Cargo.toml");
        } else if let Some((tool, _)) = path.strip_prefix("tools/").and_then(|p| p.split_once('/'))
        {
            hit.insert(tool.to_owned());
            // cli/tests/recipes.rs checks the recipe every tool's justfile shares, and a test below that `needs` names
            // the tools a justfile copies from.
            core |= path.ends_with("/justfile") || path.ends_with("/tool.toml");
        } else if path == "Cargo.lock" {
            // Read package by package: `lock_changed`.
        } else if path == "deny.toml" || path.starts_with("notices/") {
            // Only `just deps` reads them.
        } else if is_privacy_file(path) {
            // Only `just privacy` and the hooks read them.
        } else if path.starts_with(".github/") {
            // No tool builds from them; cli/tests/workflows.rs checks them. On GitHub, ci.yml itself runs everything
            // when a workflow changes.
            core = true;
        } else if path == "justfile" {
            // Every tool's recipes live in its own justfile; this one holds check-cli and the jw recipes.
            core = true;
        } else if path == "README.md" || path == "docs/adding-a-tool.md" {
            // cli/tests/new.rs adds a tool to the one's table and holds it to the other.
            core = true;
        } else if is_doc(path) {
        } else {
            return Affected::all(tools);
        }
    }
    // Every package that uses a changed one, directly or not.
    let mut reached = seeds;
    loop {
        let before = reached.len();
        for (name, used) in &crates.uses {
            if !reached.contains(name) && used.iter().any(|u| reached.contains(u)) {
                reached.insert(name.clone());
            }
        }
        if reached.len() == before {
            break;
        }
    }
    for dir in reached.iter().filter_map(|name| crates.dirs.get(name)) {
        match dir.strip_prefix("tools/").and_then(|p| p.split_once('/')) {
            Some((tool, _)) => {
                hit.insert(tool.to_owned());
            }
            None => core = true,
        }
    }
    // Anything that needs a touched tool is touched too.
    loop {
        let before = hit.len();
        for t in tools {
            if t.needs.iter().any(|n| hit.contains(n)) {
                hit.insert(t.name.clone());
            }
        }
        if hit.len() == before {
            break;
        }
    }
    Affected {
        privacy: changed
            .iter()
            .any(|p| is_privacy_file(p) || is_script_file(p)),
        deps: changed.iter().any(|p| is_dependency_file(p)),
        core,
        tools: tools
            .iter()
            .filter(|t| hit.contains(&t.name))
            .map(|t| t.name.clone())
            .collect(),
    }
}

/// Docs and the licences change nothing a tool builds.
fn is_doc(path: &str) -> bool {
    !path.contains('/') && (path.ends_with(".md") || path.starts_with("LICENSE"))
        || path.starts_with("docs/")
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, needs: &[&str]) -> Tool {
        Tool {
            name: name.into(),
            summary: String::new(),
            needs: needs.iter().map(|s| s.to_string()).collect(),
            programs: vec![],
            web: None,
            wasm: None,
        }
    }

    fn paths(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| s.to_string()).collect()
    }

    /// a uses b uses shared, which jw uses too; c uses serde; d needs a (a command line its tests run).
    fn workspace() -> ([Tool; 4], Crates) {
        let tools = [
            tool("a", &[]),
            tool("b", &[]),
            tool("c", &[]),
            tool("d", &["a"]),
        ];
        let lock = parse_lock(LOCK).unwrap();
        let dirs = [
            ("jw", "cli"),
            ("shared", "shared/shared"),
            ("a", "tools/a/crates/a"),
            ("a-cli", "tools/a/crates/a-cli"),
            ("b", "tools/b/crates/b"),
            ("c", "tools/c/crates/c"),
            ("d", "tools/d/crates/d"),
        ]
        .into_iter()
        .map(|(n, d)| (n.to_owned(), d.to_owned()))
        .collect();
        (tools, Crates::new(dirs, &lock))
    }

    const LOCK: &str = r#"
version = 4

[[package]]
name = "jw"
version = "0.1.0"
dependencies = ["shared", "serde"]

[[package]]
name = "shared"
version = "0.1.0"

[[package]]
name = "a"
version = "0.1.0"
dependencies = ["b"]

[[package]]
name = "a-cli"
version = "0.1.0"
dependencies = ["a"]

[[package]]
name = "b"
version = "0.1.0"
dependencies = ["shared"]

[[package]]
name = "c"
version = "0.1.0"
dependencies = ["serde 1.0.200 (registry+https://github.com/rust-lang/crates.io-index)"]

[[package]]
name = "d"
version = "0.1.0"

[[package]]
name = "serde"
version = "1.0.200"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aa"
"#;

    fn check(files: &[&str], lock: &[&str]) -> (bool, Vec<String>) {
        let (tools, crates) = workspace();
        let lock = lock.iter().map(|s| s.to_string()).collect();
        let a = affected(&tools, &crates, Some(&paths(files)), &lock);
        (a.core, a.tools)
    }

    #[test]
    fn a_change_in_a_crate_checks_every_crate_that_uses_it() {
        assert_eq!(
            check(&["tools/a/crates/a/src/lib.rs"], &[]),
            (false, vec!["a".into(), "d".into()])
        );
        assert_eq!(
            check(&["tools/b/crates/b/src/lib.rs"], &[]),
            (false, vec!["a".into(), "b".into(), "d".into()])
        );
        assert_eq!(
            check(&["shared/shared/src/lib.rs"], &[]),
            (true, vec!["a".into(), "b".into(), "d".into()])
        );
        assert_eq!(check(&["cli/src/main.rs"], &[]), (true, vec![]));
        // The CLI's tests read every crate's manifest.
        assert_eq!(
            check(&["tools/b/crates/b/Cargo.toml"], &[]),
            (true, vec!["a".into(), "b".into(), "d".into()])
        );
    }

    #[test]
    fn a_tool_file_outside_its_crates_checks_that_tool_and_what_needs_it() {
        assert_eq!(check(&["tools/b/justfile"], &[]), (true, vec!["b".into()]));
        assert_eq!(check(&["tools/b/tool.toml"], &[]), (true, vec!["b".into()]));
        assert_eq!(
            check(&["tools/a/web/index.html"], &[]),
            (false, vec!["a".into(), "d".into()])
        );
    }

    /// This repository's own tools, by the paths their justfiles write as `../<tool>/...`.
    #[test]
    fn a_file_a_recipe_takes_from_another_tool_checks_both() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let tools = load(root).unwrap();
        let mut shared = Vec::new();
        for t in &tools {
            let justfile = root.join("tools").join(&t.name).join("justfile");
            let recipes = std::fs::read_to_string(justfile).unwrap();
            for path in recipes
                .split_whitespace()
                .filter_map(|w| w.strip_prefix("../"))
            {
                let Some(owner) = path.split('/').next().filter(|o| *o != "..") else {
                    continue;
                };
                let file = format!("tools/{path}");
                assert!(root.join(&file).is_file(), "{} takes {file}", t.name);
                let changed = [file.clone()];
                let hit =
                    affected(&tools, &Crates::default(), Some(&changed), &BTreeSet::new()).tools;
                for tool in [owner, &t.name] {
                    assert!(hit.iter().any(|h| h == tool), "{file} must check {tool}");
                }
                shared.push((t.name.clone(), file));
            }
        }
        let zip = "tools/imageworks/site/zip.js".to_owned();
        assert!(shared.contains(&("photoworks".into(), zip)), "{shared:?}");
    }

    #[test]
    fn a_lock_change_checks_only_what_uses_the_changed_packages() {
        assert_eq!(check(&["Cargo.lock"], &["serde"]), (true, vec!["c".into()]));
        assert_eq!(check(&["Cargo.lock"], &[]), (false, vec![]));
    }

    #[test]
    fn the_lock_a_manifest_or_the_policy_checks_the_dependencies() {
        let (tools, crates) = workspace();
        let deps =
            |file: &str| affected(&tools, &crates, Some(&paths(&[file])), &BTreeSet::new()).deps;
        for f in [
            "Cargo.lock",
            "Cargo.toml",
            "cli/Cargo.toml",
            "tools/a/crates/a/Cargo.toml",
            "deny.toml",
            "notices/notices.toml",
            "notices/LICENSE-x",
            "tools/a/tool.toml",
            "cli/src/notices.rs",
        ] {
            assert!(deps(f), "{f}");
        }
        for f in ["tools/a/crates/a/src/lib.rs", "justfile", "README.md"] {
            assert!(!deps(f), "{f}");
        }
        assert!(Affected::all(&tools).deps);
        // The policy and the license texts change nothing a tool builds.
        assert_eq!(check(&["deny.toml"], &[]), (false, vec![]));
        assert_eq!(check(&["notices/notices.toml"], &[]), (false, vec![]));
    }

    #[test]
    fn the_privacy_check_s_own_files_run_only_the_privacy_scan() {
        let (tools, crates) = workspace();
        let plan =
            |files: &[&str]| affected(&tools, &crates, Some(&paths(files)), &BTreeSet::new());
        for f in [".privacy-allow", ".githooks/pre-commit"] {
            let only_privacy = Affected {
                privacy: true,
                ..Affected::default()
            };
            assert_eq!(plan(&[f]), only_privacy, "{f}");
            // It adds to what the rest of the change checks, and takes nothing away.
            let with_tool = plan(&[f, "tools/b/justfile"]);
            assert!(with_tool.privacy && with_tool.tools == ["b"], "{f}");
            assert_eq!(plan(&[f, "Cargo.toml"]), Affected::all(&tools), "{f}");
        }
        // A script or its lock: the scan, and the CLI's test of the locks. A tool's also checks its tool.
        for (f, tool) in [
            ("scripts/privacy-check.py", None),
            ("scripts/privacy-check.py.lock", None),
            ("scripts/privacy_check_test.py", None),
            ("tools/b/scripts/x.py", Some("b")),
            ("tools/b/scripts/x.py.lock", Some("b")),
        ] {
            let expected = Affected {
                privacy: true,
                core: true,
                tools: tool.into_iter().map(String::from).collect(),
                ..Affected::default()
            };
            assert_eq!(plan(&[f]), expected, "{f}");
        }
        assert!(Affected::all(&tools).privacy);
        assert!(!plan(&["tools/b/justfile"]).privacy);
        // Only the root's own: the same name inside a tool is that tool's file.
        let inside = plan(&["tools/b/.privacy-allow"]);
        assert!(!inside.privacy && inside.tools == ["b"]);
    }

    #[test]
    fn docs_check_nothing_and_other_shared_files_everything() {
        assert_eq!(
            check(&["ROADMAP.md", "docs/x.md", "LICENSE-MIT"], &[]),
            (false, vec![])
        );
        let all = (true, vec!["a".into(), "b".into(), "c".into(), "d".into()]);
        for f in [
            "justfile",
            "README.md",
            "docs/adding-a-tool.md",
            ".github/workflows/ci.yml",
            ".github/dependabot.yml",
            ".github/repository.json",
            ".github/rulesets/main.json",
        ] {
            assert_eq!(check(&[f], &[]), (true, vec![]), "{f}");
        }
        for f in [
            "Cargo.toml",
            "rust-toolchain.toml",
            ".gitignore",
            "scripts/wasm-threaded.sh",
            "scripts/privacy-check.py.new",
            "a-file-nobody-knows",
        ] {
            assert_eq!(check(&[f], &[]), all, "{f}");
        }
        let (tools, crates) = workspace();
        assert_eq!(
            affected(&tools, &crates, None, &BTreeSet::new()),
            Affected::all(&tools)
        );
    }

    #[test]
    fn lock_changes_names_added_removed_and_changed_packages() {
        let base = parse_lock(LOCK).unwrap();
        let head = parse_lock(
            &LOCK
                .replace("checksum = \"aa\"", "checksum = \"bb\"")
                .replace("name = \"d\"", "name = \"e\""),
        )
        .unwrap();
        assert_eq!(
            lock_changes(&base, &head),
            ["d", "e", "serde"].map(String::from).into()
        );
        assert!(lock_changes(&base, &base).is_empty());
    }

    #[test]
    fn manifests_reject_unknown_fields() {
        assert!(toml::from_str::<Tool>("summary = \"x\"\nwebb = \"dist\"").is_err());
    }
}
