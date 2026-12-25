//! The GitHub Actions workflows' safety rules, checked here so they hold before a workflow ever runs: every action
//! pinned to a commit with its release in a comment (.github/dependabot.yml moves both), a read-only token unless a
//! job asks for more, no token left behind by a checkout, and no `${{ }}` expanded into a shell script (pass it
//! through `env`). The files are read line by line, so a workflow writes these keys the plain block way.

use std::path::Path;

fn problems(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let code = |l: &str| !l.trim_start().starts_with('#');
    // The lines under line `i` that are indented past column `col`.
    let under = |i: usize, col: usize| {
        lines[i + 1..]
            .iter()
            .take_while(move |l| l.trim().is_empty() || indent(l) > col)
            .filter(|l| !l.trim().is_empty() && code(l))
    };

    match lines.iter().position(|l| l.starts_with("permissions:")) {
        Some(i) if lines[i] == "permissions: {}" => {}
        Some(i)
            if lines[i] == "permissions:"
                && under(i, 0).map(|l| l.trim()).eq(["contents: read"]) => {}
        _ => found.push("the workflow's permissions must be {} or contents: read".into()),
    }
    for (i, line) in lines.iter().enumerate().filter(|(_, l)| code(l)) {
        let at = i + 1;
        let key = line.trim_start().trim_start_matches("- ");
        if line.contains("write-all") {
            found.push(format!("line {at}: write-all"));
        }
        if line.contains("uses:") {
            let pinned = key.strip_prefix("uses: ").is_some_and(|value| {
                value.starts_with("./")
                    || value
                        .split_once('@')
                        .and_then(|(_, rest)| rest.split_once(" # v"))
                        .is_some_and(|(sha, version)| {
                            sha.len() == 40
                                && sha.bytes().all(|b| b.is_ascii_hexdigit())
                                && version.split('.').count() == 3
                                && version.split('.').all(|n| n.parse::<u32>().is_ok())
                        })
            });
            if !pinned {
                found.push(format!("line {at}: not pinned as `@<commit> # vX.Y.Z`"));
            }
        }
        if key.starts_with("uses: actions/checkout@") {
            // The step's keys sit two columns right of its dash.
            let dash = lines[..=i]
                .iter()
                .rev()
                .find(|l| l.trim_start().starts_with("- "))
                .map_or(0, |l| indent(l));
            if !under(i, dash).any(|l| l.trim() == "persist-credentials: false") {
                found.push(format!(
                    "line {at}: checkout without persist-credentials: false"
                ));
            }
        }
        if let Some(script) = key.strip_prefix("run:") {
            let col = line.len() - key.len();
            if script.contains("${{") || under(i, col).any(|l| l.contains("${{")) {
                found.push(format!("line {at}: ${{{{ }}}} in a run script"));
            }
        }
    }
    found
}

#[test]
fn every_workflow_follows_the_safety_rules() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join(".github/workflows");
    let mut checked = 0;
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "yml" || e == "yaml") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            found.extend(problems(&text).into_iter().map(|p| format!("{name}: {p}")));
            checked += 1;
        }
    }
    assert!(checked > 0);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn each_broken_rule_is_reported() {
    let good = "permissions:
  contents: read
jobs:
  a:
    steps:
      - uses: actions/checkout@0000000000000000000000000000000000000000 # v1.2.3
        with:
          persist-credentials: false
      - env:
          X: ${{ github.ref }}
        run: |
          echo \"$X\"
";
    assert_eq!(problems(good), Vec::<String>::new());
    for (from, to) in [
        ("permissions:\n  contents: read\n", ""),
        ("contents: read", "contents: write"),
        ("contents: read", "contents: read\n  id-token: write"),
        ("    steps:", "    permissions: write-all\n    steps:"),
        ("@0000000000000000000000000000000000000000 # v1.2.3", "@v1"),
        (" # v1.2.3", ""),
        (
            "          persist-credentials: false\n",
            "          fetch-depth: 0\n",
        ),
        ("echo \"$X\"", "echo ${{ github.ref }}"),
    ] {
        let bad = good.replace(from, to);
        assert_ne!(bad, good);
        assert_eq!(
            problems(&bad).len(),
            1,
            "{from:?} -> {to:?}: {:?}",
            problems(&bad)
        );
    }
}
