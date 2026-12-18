//! A music video is code. A film is a BrushWorks [`Film`]: shots that are pure functions of song time t, painted
//! by BrushWorks' oil painter. The song's [`TimingMap`] (from `cueworks-timing`) tells the shots where the
//! beats, bars, sections and lyric lines are, so motion lands on the music.
//!
//! Rendering is frame-exact: frame n is song time `n / fps`, painted once, the same every time.
//!
//! ```ignore
//! use cueworks::prelude::*;
//! use std::sync::LazyLock;
//!
//! static TIMING: LazyLock<TimingMap> =
//!     LazyLock::new(|| TimingMap::from_json(include_str!("../timing.json")).expect("a timing map"));
//!
//! fn shot(r: &mut Rec, t: f64, _lt: f64) {
//!     r.boil("dot");
//!     let s = 200.0 + 100.0 * TIMING.pulse(t, 6.0);
//!     r.paint("dot", &ell_pts(W / 2.0, H / 2.0, s, s, 32, 0.0), wash(rgb(0xD97757)));
//! }
//!
//! let film = Film::new("Dot", TIMING.duration, vec![Shot::new(0.0, "dot", shot)], env!("CARGO_MANIFEST_DIR"));
//! cueworks::run(&film);
//! ```

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

pub use brushworks::{Choice, Ran, Style, set_style, use_device};
pub use brushworks_paint::{Film, Rec, Shot};
pub use cueworks_timing::{Section, TimingMap};

/// What a film's code uses: BrushWorks' painting kit and the timing map.
pub mod prelude {
    pub use brushworks_paint::prelude::*;
    pub use cueworks_timing::{LyricLine, Section, TimingMap};
}

/// Frames per second of every film.
pub const FPS: u32 = 24;

/// What paints frames now: the GPU or the CPU, and why (set by a `render` command's `--device`).
pub fn device() -> Ran {
    brushworks::device()
}

/// Song time of frame n.
pub fn frame_time(n: u64) -> f64 {
    n as f64 / f64::from(FPS)
}

/// How many frames a film of `duration` seconds has (the last frame shows the song's last moment).
pub fn frame_count(duration: f64) -> u64 {
    (duration * f64::from(FPS)).ceil().max(1.0) as u64
}

/// Paint frame n at `width` x `height` (BrushWorks paints at 1920 x 1080; other sizes are scaled from that).
pub fn render_frame(film: &Film, n: u64, width: u32, height: u32) -> image::RgbImage {
    render_at(film, frame_time(n), width, height)
}

/// Paint the film at song time `t` (any time, not only a frame's), at `width` x `height`.
pub fn render_at(film: &Film, t: f64, width: u32, height: u32) -> image::RgbImage {
    let px = brushworks::paint_frame(film, t, 1);
    let full = image::RgbImage::from_raw(brushworks::WIDTH as u32, brushworks::HEIGHT as u32, px)
        .unwrap_or_else(|| {
            image::RgbImage::new(brushworks::WIDTH as u32, brushworks::HEIGHT as u32)
        });
    if (width, height) == full.dimensions() {
        full
    } else {
        image::imageops::resize(&full, width, height, image::imageops::FilterType::Triangle)
    }
}

/// The file frame n is written to in a frames folder (what `cueworks encode` reads).
pub fn frame_path(dir: &Path, n: u64) -> PathBuf {
    dir.join(format!("{n:06}.png"))
}

/// What a render did: frames painted now, and frames that were there already (a stopped render, resumed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rendered {
    pub painted: u64,
    pub kept: u64,
}

/// Paint frames `frames` into `dir` as PNGs, `workers` frames at a time. A frame already in `dir` is kept, so a
/// render that was stopped picks up where it was: each frame is written beside its place and renamed into it,
/// so a frame in `dir` is always whole. Frames are handed out in order, to whichever worker is free.
pub fn render_frames(
    film: &Film,
    frames: Range<u64>,
    width: u32,
    height: u32,
    dir: &Path,
    workers: usize,
) -> Result<Rendered, String> {
    film.check()?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // frames a stopped render was writing; they are painted again
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
        if e.file_name().to_string_lossy().ends_with(".png.part") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let todo: Vec<u64> = frames
        .clone()
        .filter(|&n| !frame_path(dir, n).is_file())
        .collect();
    let kept = frames.end - frames.start - todo.len() as u64;
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..workers.clamp(1, todo.len().max(1)) {
            s.spawn(|| {
                while failed.lock().is_ok_and(|f| f.is_none()) {
                    let Some(&n) = todo.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    if let Err(e) = write_frame(film, n, width, height, dir)
                        && let Ok(mut f) = failed.lock()
                    {
                        f.get_or_insert(e);
                    }
                }
            });
        }
    });
    match failed
        .into_inner()
        .map_err(|_| "a render worker panicked")?
    {
        Some(e) => Err(e),
        None => Ok(Rendered {
            painted: todo.len() as u64,
            kept,
        }),
    }
}

/// Paint frame n into `dir`, whole or not at all.
fn write_frame(film: &Film, n: u64, width: u32, height: u32, dir: &Path) -> Result<(), String> {
    let path = frame_path(dir, n);
    let part = dir.join(format!(".{n:06}.png.part"));
    render_frame(film, n, width, height)
        .save_with_format(&part, image::ImageFormat::Png)
        .map_err(|e| format!("{}: {e}", part.display()))?;
    std::fs::rename(&part, &path).map_err(|e| format!("{}: {e}", path.display()))
}

/// How many frames to paint at once by default: one per core the painter leaves idle. BrushWorks plans a frame on
/// one core and spreads only parts of it across the rest, so on four cores one frame at a time keeps about one busy.
pub fn default_workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// `a..b` (b excluded) or `a..=b`, frame numbers.
pub fn parse_frames(s: &str) -> Result<Range<u64>, String> {
    let bad = || format!("frames are a..b or a..=b, not {s:?}");
    let (a, b, inclusive) = match s.split_once("..=") {
        Some((a, b)) => (a, b, true),
        None => {
            let (a, b) = s.split_once("..").ok_or_else(bad)?;
            (a, b, false)
        }
    };
    let a: u64 = a.trim().parse().map_err(|_| bad())?;
    let b: u64 = b.trim().parse().map_err(|_| bad())?;
    let b = if inclusive { b + 1 } else { b };
    if b <= a {
        return Err(format!("{s:?} has no frames"));
    }
    Ok(a..b)
}

/// `WxH`.
pub fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let bad = || format!("a size is WxH, like 1920x1080, not {s:?}");
    let (w, h) = s.split_once('x').ok_or_else(bad)?;
    let (w, h): (u32, u32) = (w.parse().map_err(|_| bad())?, h.parse().map_err(|_| bad())?);
    if w == 0 || h == 0 {
        return Err(bad());
    }
    Ok((w, h))
}

pub const USAGE: &str = "\
  info                                       the shots and their times
  render [--frames a..b] [--size WxH] [--workers N] [--device auto|cpu|gpu] --out DIR
                                             frames as DIR/<n>.png (default: the whole film, 1920x1080, a frame
                                             per core at a time); frames already in DIR are kept, so a stopped
                                             render picks up where it was. --device: where
                                             frames are painted (default auto: the GPU if there
                                             is a real one, else every core)";

/// A film's command line (`info`, `render`): what a film crate's `main` hands its arguments to.
pub fn run(film: &Film) -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match command(film, &args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Run one film command.
pub fn command(film: &Film, args: &[String]) -> Result<(), String> {
    film.check()?;
    match args.first().map(String::as_str) {
        Some("info") => {
            println!(
                "{}: {:.2} s, {} frames at {FPS} fps",
                film.title,
                film.duration,
                frame_count(film.duration)
            );
            for (i, s) in film.shots.iter().enumerate() {
                println!("{:>8.2} {:>8.2}  {}", s.t0, film.end_of(i), s.name);
            }
            Ok(())
        }
        Some("render") => {
            let mut frames = 0..frame_count(film.duration);
            let (mut size, mut out, mut workers) = ((1920, 1080), None, default_workers());
            let mut device = Choice::Auto;
            let mut it = args[1..].iter();
            while let Some(a) = it.next() {
                let mut value = || it.next().ok_or(format!("{a} needs a value"));
                match a.as_str() {
                    "--frames" => frames = parse_frames(value()?)?,
                    "--size" => size = parse_size(value()?)?,
                    "--out" => out = Some(PathBuf::from(value()?)),
                    "--device" => device = value()?.parse()?,
                    "--workers" => {
                        let v = value()?;
                        workers =
                            v.parse().ok().filter(|&w| w > 0).ok_or(format!(
                                "--workers is how many frames at once, not {v:?}"
                            ))?;
                    }
                    other => return Err(format!("unknown option {other}\n{USAGE}")),
                }
            }
            let out = out.ok_or(format!("render needs --out DIR\n{USAGE}"))?;
            pollster::block_on(use_device(device))?;
            let start = std::time::Instant::now();
            let r = render_frames(film, frames, size.0, size.1, &out, workers)?;
            let secs = start.elapsed().as_secs_f64();
            eprintln!(
                "{} frames into {} in {secs:.1} s ({:.2} s a frame, {workers} at a time){}",
                r.painted,
                out.display(),
                secs / r.painted.max(1) as f64,
                if r.kept > 0 {
                    format!("; {} were there already", r.kept)
                } else {
                    String::new()
                }
            );
            // what painted them: a GPU that failed part way hands the rest to the CPU, and says why
            eprintln!("device: {}", self::device());
            Ok(())
        }
        _ => Err(format!("commands:\n{USAGE}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_numbers_and_sizes() {
        assert_eq!(parse_frames("0..4"), Ok(0..4));
        assert_eq!(parse_frames("3..=5"), Ok(3..6));
        assert!(parse_frames("5..5").is_err() && parse_frames("x").is_err());
        assert_eq!(parse_size("160x90"), Ok((160, 90)));
        assert!(parse_size("0x90").is_err() && parse_size("160").is_err());
        assert_eq!(frame_time(36), 1.5);
        assert_eq!(frame_count(1.0), 24);
        assert_eq!(frame_count(1.01), 25);
    }

    fn dot(r: &mut Rec, t: f64, _lt: f64) {
        use prelude::*;
        r.boil("ground");
        r.paint(
            "ground",
            &rect_pts(-60.0, -60.0, W + 120.0, H + 120.0),
            wash(rgb(0x1B2A5A)).no_ink(),
        );
        r.boil("dot");
        let s = 150.0 + 300.0 * t;
        r.paint(
            "dot",
            &ell_pts(W / 2.0, H / 2.0, s, s, 32, 0.0),
            wash(rgb(0xF0C27A)),
        );
    }

    #[test]
    fn frames_are_exact_and_repeatable() {
        let film = Film::new(
            "dot",
            1.0,
            vec![Shot::new(0.0, "dot", dot)],
            "/tmp/cueworks",
        );
        let a = render_frame(&film, 12, 160, 90);
        assert_eq!(a.dimensions(), (160, 90));
        assert_eq!(a, render_frame(&film, 12, 160, 90), "the same frame twice");
        // the dot grows with t: its warm paint covers more of frame 20 than of frame 0
        let warm = |img: &image::RgbImage| img.pixels().filter(|p| p[0] > 150).count();
        let (f0, f20) = (
            render_frame(&film, 0, 160, 90),
            render_frame(&film, 20, 160, 90),
        );
        assert!(warm(&f20) > warm(&f0) + 200, "{} {}", warm(&f0), warm(&f20));
    }

    /// Several workers paint what one does, and a render picks up where a stopped one was.
    #[test]
    fn workers_and_resume() {
        let film = Film::new(
            "dot",
            1.0,
            vec![Shot::new(0.0, "dot", dot)],
            "/tmp/cueworks",
        );
        let base = std::env::temp_dir().join(format!("cueworks-workers-{}", std::process::id()));
        let (one, three) = (base.join("one"), base.join("three"));
        let _ = std::fs::remove_dir_all(&base);
        let r = render_frames(&film, 0..5, 80, 45, &one, 1).expect("one worker");
        assert_eq!(
            r,
            Rendered {
                painted: 5,
                kept: 0
            }
        );
        render_frames(&film, 0..5, 80, 45, &three, 3).expect("three workers");
        for n in 0..5 {
            let read = |d: &Path| std::fs::read(frame_path(d, n)).expect("frame");
            assert_eq!(read(&one), read(&three), "frame {n}");
        }
        // stopped part way: frame 2 missing and half written
        std::fs::remove_file(frame_path(&three, 2)).expect("rm");
        std::fs::write(three.join(".000002.png.part"), b"half").expect("part");
        let r = render_frames(&film, 0..5, 80, 45, &three, 3).expect("resume");
        assert_eq!(
            r,
            Rendered {
                painted: 1,
                kept: 4
            }
        );
        assert_eq!(
            std::fs::read(frame_path(&one, 2)).expect("one"),
            std::fs::read(frame_path(&three, 2)).expect("three")
        );
        assert!(!three.join(".000002.png.part").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
