//! Every Python script that names its own packages (a `# /// script` header) runs only what its lock says: the
//! lock beside it (`uv lock --script <file>`, packages and their hashes) and a shebang with `--locked`, so uv refuses
//! a missing or stale lock and does not rewrite it. `just privacy` asks uv whether each lock still matches its header.

use std::path::Path;
use std::process::Command;

fn problems(script: &str, has_lock: bool) -> Vec<&'static str> {
    let mut found = Vec::new();
    if !matches!(
        script.lines().next(),
        Some(
            "#!/usr/bin/env -S uv run --script --locked"
                | "#!/usr/bin/env -S uv run --script --locked --quiet"
        )
    ) {
        found.push("the first line must run it with `uv run --script --locked`");
    }
    if !has_lock {
        found.push("no lock beside it: `uv lock --script <file>`");
    }
    found
}

#[test]
fn every_script_with_its_own_packages_runs_from_its_lock() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let listed = Command::new("git")
        .current_dir(root)
        .args(["ls-files", "-z"])
        .output()
        .unwrap();
    assert!(listed.status.success());
    let tracked: Vec<&str> = std::str::from_utf8(&listed.stdout)
        .unwrap()
        .split_terminator('\0')
        .collect();
    let mut checked = 0;
    let mut found = Vec::new();
    for path in tracked.iter().filter(|p| p.ends_with(".py")) {
        let script = std::fs::read_to_string(root.join(path)).unwrap();
        if script.lines().any(|l| l == "# /// script") {
            let lock = format!("{path}.lock");
            let has_lock = tracked.contains(&lock.as_str());
            found.extend(
                problems(&script, has_lock)
                    .into_iter()
                    .map(|p| format!("{path}: {p}")),
            );
            checked += 1;
        }
    }
    assert!(checked > 0);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn each_broken_rule_is_reported() {
    let good = "#!/usr/bin/env -S uv run --script --locked --quiet\nprint()\n";
    assert_eq!(problems(good, true), Vec::<&str>::new());
    assert_eq!(problems(good, false).len(), 1);
    for (from, to) in [
        (" --locked", ""),
        (" --locked", " --frozen"),
        ("#!/usr/bin/env -S uv run --script --locked --quiet\n", ""),
    ] {
        let bad = good.replace(from, to);
        assert_ne!(bad, good);
        assert_eq!(problems(&bad, true).len(), 1, "{from:?} -> {to:?}");
    }
}
