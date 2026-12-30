use std::{fs, io::ErrorKind, path::Path};

use brushworks_program::{Program, render, render_at};
use serde::Deserialize;
use sha2::{Digest, Sha256};

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replay {
    target: String,
    rgb_sha256: String,
    brushstrokes: usize,
    width: usize,
    height: usize,
}

/// Each painting on a thread of its own: they have nothing to do with one another, and take 5 seconds each.
#[test]
fn checked_in_paintings_replay() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/paintings");
    let entries = match fs::read_dir(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    let dirs = entries
        .map(|entry| Ok(entry?.path()))
        .collect::<Result<Vec<_>, std::io::Error>>()?;
    std::thread::scope(|threads| {
        for dir in dirs.iter().filter(|dir| dir.is_dir()) {
            threads.spawn(move || {
                replays(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
            });
        }
    });
    Ok(())
}

fn replays(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let source = dir.join("program.json");
    if !source.try_exists()? {
        return Ok(());
    }
    let program = Program::from_json(&fs::read_to_string(&source)?)
        .unwrap_or_else(|e| panic!("{}: {e}", source.display()));
    let rendered = render(&program)?;
    let replay_file = dir.join("replay.json");
    let replay: Replay = serde_json::from_str(
        &fs::read_to_string(&replay_file)
            .unwrap_or_else(|e| panic!("{}: {e}", replay_file.display())),
    )?;
    assert_eq!(
        (rendered.brushstrokes, rendered.width, rendered.height),
        (replay.brushstrokes, replay.width, replay.height),
        "{}",
        source.display()
    );
    if replay.target == brushworks_program::TARGET {
        assert_eq!(
            sha256_hex(&rendered.rgb),
            replay.rgb_sha256,
            "{}",
            source.display()
        );
    } else {
        assert_eq!(rendered.rgb, render(&program)?.rgb, "{}", source.display());
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnimationReplay {
    target: String,
    brushstrokes: usize,
    width: usize,
    height: usize,
    frames: Vec<FrameHash>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameHash {
    frame: usize,
    rgb_sha256: String,
}

/// Each checked-in animation replays its recorded frames, and its first frame (the rest pose) is its static painting.
#[test]
fn checked_in_animations_replay() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/animations");
    let entries = match fs::read_dir(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let dir = entry?.path();
        let source = dir.join("program.json");
        if !dir.is_dir() || !source.try_exists()? {
            continue;
        }
        let program = Program::from_json(&fs::read_to_string(&source)?)
            .unwrap_or_else(|e| panic!("{}: {e}", source.display()));
        let replay_file = dir.join("replay.json");
        let replay: AnimationReplay = serde_json::from_str(
            &fs::read_to_string(&replay_file)
                .unwrap_or_else(|e| panic!("{}: {e}", replay_file.display())),
        )?;
        let rest = render(&program)?;
        for f in &replay.frames {
            let rendered = render_at(&program, program.frame_time(f.frame))?;
            assert_eq!(
                (rendered.brushstrokes, rendered.width, rendered.height),
                (replay.brushstrokes, replay.width, replay.height),
                "{}",
                source.display()
            );
            if replay.target == brushworks_program::TARGET {
                assert_eq!(
                    sha256_hex(&rendered.rgb),
                    f.rgb_sha256,
                    "{} frame {}",
                    source.display(),
                    f.frame
                );
            }
            if f.frame == 0 {
                assert_eq!(
                    rendered.rgb,
                    rest.rgb,
                    "{}: the rest frame is the static painting",
                    source.display()
                );
            }
        }
    }
    Ok(())
}
