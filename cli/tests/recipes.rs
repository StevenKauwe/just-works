//! `just <tool> cli`, the recipe every tool with a command line has: it runs that tool's crate in the folder the user is
//! in, with the arguments exactly as typed. A stand-in `cargo` says where it ran and what it was given. One test, tool
//! after tool: on Linux a script can't run while another thread's new process still holds it open for writing.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

#[test]
fn every_tool_s_command_line_runs_where_you_are_with_what_you_typed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    // Outside the repository, with a space in its name and files that `*` would match.
    let temp = std::env::temp_dir().canonicalize().unwrap();
    let here = temp.join(format!("jw recipes {}", std::process::id()));
    let bin = here.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(here.join("my photo.png"), "").unwrap();
    let cargo = bin.join("cargo");
    std::fs::write(&cargo, "#!/bin/sh\npwd -P\nprintf '%s\\n' \"$@\"\n").unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());

    let mut wrong = Vec::new();
    let mut tools = 0;
    for entry in std::fs::read_dir(root.join("tools")).unwrap() {
        let folder = entry.unwrap().path();
        let tool = folder.file_name().unwrap().to_str().unwrap();
        let krate = folder.join(format!("crates/{tool}-cli/Cargo.toml"));
        if !krate.is_file() {
            continue;
        }
        tools += 1;
        let typed = [
            "my photo.png",
            "*",
            "$(echo no)",
            "it's \"so\"",
            "",
            "--json",
        ];
        for args in [&typed[..], &[]] {
            let out = Command::new("just")
                .arg("--justfile")
                .arg(root.join("justfile"))
                .args([tool, "cli"])
                .args(args)
                .current_dir(&here)
                .env("PATH", &path)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            let ran_here = said.lines().next() == here.to_str();
            let its_crate = said.lines().any(|l| Path::new(l) == krate);
            let as_typed = said
                .split_once("\n--\n")
                .is_some_and(|(_, given)| given.lines().eq(args.iter().copied()));
            if !(out.status.success() && ran_here && its_crate && as_typed) {
                let errors = String::from_utf8_lossy(&out.stderr);
                wrong.push(format!("just {tool} cli {args:?}:\n{said}{errors}"));
            }
        }
    }
    std::fs::remove_dir_all(&here).unwrap();
    assert!(tools > 0);
    assert!(
        wrong.is_empty(),
        "write the `cli` recipe as docs/adding-a-tool.md shows:\n{}",
        wrong.join("\n")
    );
}
