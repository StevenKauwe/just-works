//! `jw new`: a tool in the shape docs/adding-a-tool.md describes, from the files in cli/template/, that passes
//! `just <tool> check` as it is. It holds a small example to replace. In the template `__tool__` stands for the name,
//! `__ident__` for the name in Rust, `__title__` for the name in prose and `__summary__` for the line that says what
//! it does.

use crate::{Result, run};
use std::path::Path;
use std::process::Command;

/// Where each file goes in tools/<tool>/, and what it holds.
const TEMPLATE: [(&str, &str); 11] = [
    ("tool.toml", include_str!("../template/tool.toml")),
    ("justfile", include_str!("../template/justfile")),
    (".gitignore", include_str!("../template/gitignore")),
    ("README.md", include_str!("../template/README.md")),
    (
        "crates/__tool__/Cargo.toml",
        include_str!("../template/library.toml"),
    ),
    (
        "crates/__tool__/src/lib.rs",
        include_str!("../template/library.rs"),
    ),
    (
        "crates/__tool__-cli/Cargo.toml",
        include_str!("../template/cli.toml"),
    ),
    (
        "crates/__tool__-cli/src/main.rs",
        include_str!("../template/cli.rs"),
    ),
    (
        "crates/__tool__-wasm/Cargo.toml",
        include_str!("../template/wasm.toml"),
    ),
    (
        "crates/__tool__-wasm/src/lib.rs",
        include_str!("../template/wasm.rs"),
    ),
    (
        "scripts/test-wasm.mjs",
        include_str!("../template/test-wasm.mjs"),
    ),
];

/// Make the tool in the repository this runs in. If any step fails, everything is put back as it was.
pub fn new(tool: &str, summary: &str) -> Result {
    let summary = sentence(summary)?;
    let read = |path: &str| std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"));
    let before = [
        ("justfile", read("justfile")?),
        ("README.md", read("README.md")?),
        ("Cargo.lock", read("Cargo.lock")?),
    ];
    let [(_, justfile), (_, readme), (_, lock)] = &before;
    check_name(tool, justfile, lock)?;
    let justfile = insert(
        justfile,
        &format!("mod {tool} 'tools/{tool}'"),
        |line| line.strip_prefix("mod ")?.split(' ').next(),
        tool,
    )
    .ok_or("justfile: no `mod <tool> 'tools/<tool>'` lines")?;
    let readme = insert(
        readme,
        &format!("| [{}](tools/{tool}) | {summary} |", title(tool)),
        |line| {
            line.strip_prefix("| [")?
                .split_once("](tools/")?
                .1
                .split(')')
                .next()
        },
        tool,
    )
    .ok_or("README.md: no table of tools")?;

    let folder = Path::new("tools").join(tool);
    // Fails when it is there already, so putting things back only ever removes what this made.
    std::fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let made = make(tool, &summary, &folder, &justfile, &readme);
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&folder);
        for (path, text) in &before {
            std::fs::write(path, text).map_err(|e| format!("{path}: {e}"))?;
        }
        return made;
    }
    println!(
        "tools/{tool}/ is a working example. Put the tool in its place, then: just {tool} check"
    );
    println!(
        "The contract is docs/adding-a-tool.md; what `cli` saves goes in the table in docs/store.md."
    );
    Ok(())
}

fn make(tool: &str, summary: &str, folder: &Path, justfile: &str, readme: &str) -> Result {
    let write = |path: &Path, text: &str| {
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    };
    for (path, text) in TEMPLATE {
        let path = folder.join(path.replace("__tool__", tool));
        let parent = path.parent().expect("inside the tool's folder");
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        write(&path, &fill(text, tool, summary))?;
    }
    write(Path::new("justfile"), justfile)?;
    write(Path::new("README.md"), readme)?;
    // The template uses only crates that are locked already, so this adds the tool's own and moves nothing.
    run(Command::new("cargo").args(["update", "--workspace", "--quiet"]))?;
    // How lines are ordered and broken depends on the name.
    run(Command::new("cargo")
        .arg("fmt")
        .args(["", "-cli", "-wasm"].map(|end| format!("--package={tool}{end}"))))
}

fn fill(text: &str, tool: &str, summary: &str) -> String {
    text.replace("__tool__", tool)
        .replace("__ident__", &tool.replace('-', "_"))
        .replace("__title__", &title(tool))
        .replace("__summary__", summary)
}

/// `photoworks` is PhotoWorks, `my-tool` is MyTool; anything else is for its author to write.
fn title(tool: &str) -> String {
    let capital = |word: &str| word[..1].to_uppercase() + &word[1..];
    let words = tool
        .split('-')
        .map(|word| match word.strip_suffix("works") {
            Some(first) if !first.is_empty() => capital(first) + "Works",
            _ => capital(word),
        });
    words.collect()
}

/// The summary goes as it is into TOML, Rust comments and a Markdown table.
fn sentence(summary: &str) -> Result<String> {
    let summary = summary.trim();
    if summary.is_empty() || summary.contains(|c: char| c.is_control() || "\"\\|".contains(c)) {
        return Err("say what the tool does in one line, without \" \\ or |".into());
    }
    let end = if summary.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    };
    Ok(format!("{summary}{end}"))
}

fn check_name(tool: &str, justfile: &str, lock: &str) -> Result {
    let word = |w: &str| {
        w.starts_with(|c: char| c.is_ascii_lowercase())
            && w.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    if !tool.split('-').all(word) {
        return Err(format!(
            "{tool:?}: a tool's name is lower-case words joined by hyphens, each starting with a letter"
        ));
    }
    if ["alloc", "core", "std", "test"].contains(&tool) {
        return Err(format!("{tool}: Rust has a library of that name"));
    }
    let first_word = |line: &str| line.split([' ', ':']).next() == Some(tool);
    if justfile.lines().any(first_word) {
        return Err(format!(
            "{tool}: the root justfile has a recipe of that name"
        ));
    }
    // `cargo -p` can't tell two packages of one name apart.
    let locked = crate::tools::parse_lock(lock)?;
    for end in ["", "-cli", "-wasm"] {
        if locked.iter().any(|p| p.name == format!("{tool}{end}")) {
            return Err(format!("{tool}{end}: Cargo.lock has a crate of that name"));
        }
    }
    Ok(())
}

/// `text` with `new` among the lines that `key` finds a name in, before the first whose name comes after `name`.
/// None when there are no such lines.
fn insert(text: &str, new: &str, key: impl Fn(&str) -> Option<&str>, name: &str) -> Option<String> {
    let mut lines: Vec<&str> = text.lines().collect();
    let named = |line: &&str| key(line).is_some();
    let after = lines.iter().position(|l| key(l).is_some_and(|k| k > name));
    let at = after.or_else(|| Some(lines.iter().rposition(named)? + 1))?;
    lines.insert(at, new);
    Some(lines.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_would_not_build_is_refused() {
        let justfile = "mod aworks 'tools/aworks'\n\nsetup:\n    x\nci *args:\n";
        let lock = "[[package]]\nname = \"clap\"\nversion = \"4.0.0\"\n\n[[package]]\nname = \"b-cli\"\nversion = \"0.1.0\"\n";
        let ok = |tool| check_name(tool, justfile, lock).is_ok();
        for tool in ["c", "photoworks", "my-tool2"] {
            assert!(ok(tool), "{tool}");
        }
        let bad = [
            "", "-a", "a-", "a--b", "2d", "a-2d", "A", "a_b", "a b", "../a", "é", "test", "setup",
            "ci", "clap", "b",
        ];
        for tool in bad {
            assert!(!ok(tool), "{tool}");
        }
    }

    #[test]
    fn a_summary_is_one_plain_sentence() {
        assert_eq!(sentence(" Tidies text ").unwrap(), "Tidies text.");
        assert_eq!(sentence("Tidies text.").unwrap(), "Tidies text.");
        for bad in ["", " ", "a\nb", "a \"b\"", "a | b", "a\\b"] {
            assert!(sentence(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn titles_follow_the_tools_names() {
        assert_eq!(title("photoworks"), "PhotoWorks");
        assert_eq!(title("my-works"), "MyWorks");
    }

    #[test]
    fn a_line_goes_where_its_name_sorts() {
        let put = |text: &str, name: &str| {
            insert(
                text,
                &format!("mod {name}"),
                |l| l.strip_prefix("mod "),
                name,
            )
        };
        let text = "x\nmod b\nmod d\n\ny\n";
        assert_eq!(put(text, "a").unwrap(), "x\nmod a\nmod b\nmod d\n\ny\n");
        assert_eq!(put(text, "c").unwrap(), "x\nmod b\nmod c\nmod d\n\ny\n");
        assert_eq!(put(text, "e").unwrap(), "x\nmod b\nmod d\nmod e\n\ny\n");
        assert_eq!(put("x\n", "a"), None);
    }
}
