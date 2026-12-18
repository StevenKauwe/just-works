//! __TITLE__: a cueworks film. Every frame is a pure function of song time t; the song's beats, bars,
//! sections and lyric lines are in ../timing.json (`cueworks analyze` wrote it).
//!
//!   cargo run --release -- info                                  the shots
//!   cargo run --release -- render --frames 0..48 --out ../out/frames   frames as PNG (or `cueworks render ..`)

mod shots;

use std::process::ExitCode;
use std::sync::LazyLock;

use cueworks::TimingMap;

/// The song's timing, built into the film.
pub static TIMING: LazyLock<TimingMap> = LazyLock::new(|| {
    TimingMap::from_json(include_str!("../../timing.json")).expect("../timing.json is a timing map")
});

fn main() -> ExitCode {
    cueworks::run(&shots::film("__TITLE__", env!("CARGO_MANIFEST_DIR")))
}
