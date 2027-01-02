//! `jw doctor`: what this machine and this clone need to work on the tools, and how to fix what is missing.

use crate::tools::{self, Tool};
use crate::{CARGO_DENY, Result, has_version, locked_wasm_bindgen, output, worktrees};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Ok,
    /// Everyone needs it: doctor fails.
    Missing,
    /// Only some work needs it: doctor says so and passes.
    Optional,
}

#[derive(Debug, Serialize)]
struct Check {
    what: String,
    state: State,
    /// How to put it right, when it is not there.
    #[serde(skip_serializing_if = "Option::is_none")]
    fix: Option<String>,
}

impl Check {
    fn new(
        there: bool,
        otherwise: State,
        what: impl Into<String>,
        fix: impl Into<String>,
    ) -> Check {
        Check {
            what: what.into(),
            state: if there { State::Ok } else { otherwise },
            fix: (!there).then(|| fix.into()),
        }
    }
}

/// Print every check, as lines or as JSON, and fail when something everyone needs is missing.
pub fn doctor(root: &Path, json: bool) -> Result {
    let checks = checks(root, &tools::load(root)?);
    let missing = checks.iter().filter(|c| c.state == State::Missing).count();
    if json {
        println!(
            "{}",
            serde_json::json!({ "ok": missing == 0, "checks": checks })
        );
    } else {
        for c in &checks {
            let state = match c.state {
                State::Ok => "ok",
                State::Missing => "missing",
                State::Optional => "optional",
            };
            println!("{state:<9} {}", c.what);
            if let Some(fix) = &c.fix {
                println!("          fix: {fix}");
            }
        }
    }
    if missing == 0 {
        Ok(())
    } else {
        Err(format!("{missing} thing(s) to fix"))
    }
}

fn checks(root: &Path, tools: &[Tool]) -> Vec<Check> {
    let need = |there, what: &str, fix: &str| Check::new(there, State::Missing, what, fix);
    let targets = output("rustup", &["target", "list", "--installed"]).unwrap_or_default();
    let mut checks = vec![
        need(
            installed("just"),
            "just",
            "brew install just (or cargo install just)",
        ),
        need(installed("rustup"), "rustup", "https://rustup.rs"),
        need(
            targets.lines().any(|t| t == "wasm32-unknown-unknown"),
            "wasm32-unknown-unknown target",
            "just setup",
        ),
    ];
    if let Some(want) = locked_wasm_bindgen(root) {
        checks.push(need(
            has_version("wasm-bindgen", &want),
            &format!("wasm-bindgen CLI {want}"),
            "just setup",
        ));
    }
    checks.push(need(
        has_version("cargo-deny", CARGO_DENY),
        &format!("cargo-deny CLI {CARGO_DENY}"),
        "just setup",
    ));
    checks.extend([
        need(installed("node"), "node (web tests)", "brew install node"),
        need(
            installed("uv"),
            "uv (the privacy hooks run on it)",
            "https://docs.astral.sh/uv/",
        ),
        need(
            hooks_on(root),
            "privacy hooks on in this clone",
            "just setup",
        ),
        Check::new(
            names_private_terms(root),
            State::Optional,
            "private names for the hooks to refuse",
            "list them, one per line, in .git/info/privacy-terms (untracked)",
        ),
    ]);
    // Only uv can say: it runs the rule.
    if installed("uv") {
        checks.push(need(
            identity_is_public(root),
            "a public commit address (author and committer)",
            "git config user.email ID+LOGIN@users.noreply.github.com (your GitHub no-reply address)",
        ));
    }
    checks.push(Check::new(
        installed("gh"),
        State::Optional,
        "gh, signed in (records `just ci` and runs `just merge`)",
        "brew install gh, then gh auth login",
    ));
    if let Some(free) = free_space(root) {
        checks.push(Check::new(
            free >= ENOUGH_SPACE,
            State::Optional,
            format!("{} free on this disk", jw_store::human(free)),
            "just worktrees (shows which are finished and what their builds take)",
        ));
    }
    if let Some((main, behind)) = old_recipes(root) {
        checks.push(Check::new(
            behind == 0,
            State::Optional,
            "the main checkout's recipes and `jw` are those of origin/main, as last fetched",
            format!(
                "git -C {} merge origin/main (it lacks {behind} commits to them)",
                main.display()
            ),
        ));
    }
    checks.extend(programs(tools).into_iter().map(|(program, users)| {
        Check::new(
            installed(program),
            State::Optional,
            format!("{program} (for {})", users.join(", ")),
            format!("install {program} to run every check there"),
        )
    }));
    checks
}

/// A worktree's first build takes several GB.
const ENOUGH_SPACE: u64 = 10_000_000_000;

/// The bytes free on the disk `root` is on. None where there is no `df`.
fn free_space(root: &Path) -> Option<u64> {
    let df = output("df", &["-Pk", root.to_str()?])?;
    // The number before the capacity, since the names around them may contain spaces.
    let words: Vec<_> = df.lines().nth(1)?.split_whitespace().collect();
    let capacity = words.iter().position(|w| w.ends_with('%'))?;
    let free: u64 = words.get(capacity.checked_sub(1)?)?.parse().ok()?;
    Some(free * 1024)
}

/// The clone's main checkout, and how many of origin/main's commits to the recipes and this program it lacks.
fn old_recipes(root: &Path) -> Option<(PathBuf, u32)> {
    let main = worktrees::all(root).ok()?.into_iter().next()?.path;
    let range = "HEAD..origin/main";
    let args = ["-C", main.to_str()?, "rev-list", "--count", range, "--"];
    let behind = output("git", &[&args[..], &["justfile", "cli"]].concat())?;
    Some((main, behind.parse().ok()?))
}

/// Whether a command can be started. How it answers `--version` doesn't matter: not every one knows it.
fn installed(program: &str) -> bool {
    Command::new(program).arg("--version").output().is_ok()
}

/// Each program the tools' checks run (`programs` in tool.toml), with the tools that run it.
fn programs(tools: &[Tool]) -> BTreeMap<&str, Vec<&str>> {
    let mut users: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for t in tools {
        for p in &t.programs {
            users.entry(p).or_default().push(&t.name);
        }
    }
    users
}

/// A path `git rev-parse` prints, which is relative to where it runs unless it is absolute.
fn git_path(root: &Path, args: &[&str]) -> Option<PathBuf> {
    let out = Command::new("git")
        .current_dir(root)
        .arg("rev-parse")
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| root.join(String::from_utf8_lossy(&out.stdout).trim()))
}

/// Whether git runs this repository's own hooks here.
fn hooks_on(root: &Path) -> bool {
    let used = git_path(root, &["--git-path", "hooks"]).and_then(|p| p.canonicalize().ok());
    used.is_some() && used == root.join(".githooks").canonicalize().ok()
}

/// Whether the hooks would take the identity git commits with here (scripts/privacy-check.py has the rule).
fn identity_is_public(root: &Path) -> bool {
    Command::new("uv")
        .current_dir(root)
        .args(["run", "--no-project", "--python", "3.12", "python"])
        .args(["scripts/privacy-check.py", "--identity"])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Whether `.git/info/privacy-terms` lists anything (scripts/privacy-check.py reads it, `#` starting a comment).
fn names_private_terms(root: &Path) -> bool {
    git_path(root, &["--git-common-dir"])
        .and_then(|dir| std::fs::read_to_string(dir.join("info/privacy-terms")).ok())
        .is_some_and(|text| {
            text.lines()
                .any(|l| !l.trim().is_empty() && !l.starts_with('#'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) {
        let status = Command::new("git").current_dir(root).args(args).status();
        assert!(status.unwrap().success(), "git {args:?}");
    }

    #[test]
    fn hooks_and_private_terms_are_read_from_the_clone() {
        let root = std::env::temp_dir().join(format!("jw-doctor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".githooks")).unwrap();
        git(&root, &["init", "--quiet"]);

        assert!(!hooks_on(&root));
        git(&root, &["config", "core.hooksPath", ".githooks"]);
        assert!(hooks_on(&root));

        let terms = root.join(".git/info/privacy-terms");
        assert!(!names_private_terms(&root));
        std::fs::create_dir_all(terms.parent().unwrap()).unwrap();
        std::fs::write(&terms, "# only a comment\n\n").unwrap();
        assert!(!names_private_terms(&root));
        std::fs::write(&terms, "# a made-up name\nexample term\n").unwrap();
        assert!(names_private_terms(&root));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn free_space_is_read_and_old_recipes_are_counted() {
        #[cfg(unix)]
        assert!(free_space(&std::env::temp_dir()).is_some());
        let root = std::env::temp_dir().join(format!("jw-doctor-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "--quiet"]);
        let commit = |file: &str| {
            std::fs::write(root.join(file), file).unwrap();
            git(&root, &["add", "-A"]);
            let me = ["-c", "user.name=a", "-c", "user.email=a"];
            git(
                &root,
                &[&me[..], &["commit", "--quiet", "-m", "x"]].concat(),
            );
        };
        commit("other");
        assert!(old_recipes(&root).is_none(), "there is no origin/main");
        commit("justfile");
        commit("docs");
        git(&root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        assert_eq!(old_recipes(&root).unwrap().1, 0);
        git(&root, &["reset", "--quiet", "--hard", "HEAD~2"]);
        assert_eq!(old_recipes(&root).unwrap().1, 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_program_is_listed_once_with_every_tool_that_runs_it() {
        let tool = |name: &str, programs: &[&str]| Tool {
            name: name.into(),
            summary: String::new(),
            needs: vec![],
            programs: programs.iter().map(|p| p.to_string()).collect(),
            web: None,
            wasm: None,
        };
        let tools = [tool("a", &["x", "y"]), tool("b", &["y"]), tool("c", &[])];
        assert_eq!(
            programs(&tools),
            BTreeMap::from([("x", vec!["a"]), ("y", vec!["a", "b"])])
        );
    }

    #[test]
    fn only_what_is_not_there_has_a_fix() {
        let there = Check::new(true, State::Missing, "x", "install x");
        assert_eq!((there.state, there.fix), (State::Ok, None));
        let not = Check::new(false, State::Optional, "x", "install x");
        assert_eq!(
            (not.state, not.fix.as_deref()),
            (State::Optional, Some("install x"))
        );
    }

    #[test]
    fn a_pinned_program_must_say_exactly_its_version() {
        let cargo = output("cargo", &["--version"]).unwrap();
        let version = cargo.strip_prefix("cargo ").unwrap();
        assert!(has_version("cargo", version));
        assert!(!has_version("cargo", "0.0.0"));
        assert!(!has_version("jw-no-such-program", version));
    }

    #[test]
    fn a_program_that_is_not_there_is_not_installed() {
        assert!(installed("git"));
        assert!(!installed("jw-no-such-program"));
    }
}
