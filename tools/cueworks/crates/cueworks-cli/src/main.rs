//! cueworks: songs in, music videos out. See tools/cueworks/README.md.
//!
//! `analyze` and `render` save what they make in the just-works store (docs/store.md) as `cueworks.timing` and
//! `cueworks.frames`, and print the id; every file argument also takes an id or `@name`, and `list`, `show`,
//! `export`, `rm`, `name` and `keep` manage the results.

/// The starter film's shots (the same file `cueworks new` puts in a new film); here they make the built-in `pulse`.
#[path = "../../../template/film/src/shots.rs"]
mod shots;

use std::path::{Path, PathBuf};
use std::process::{Command as Run, ExitCode};
use std::sync::LazyLock;

use clap::{Args, Parser, Subcommand};
use cueworks_timing::lyrics::Phrase;
use cueworks_timing::synth::{self, Part};
use cueworks_timing::{Options, RATE, TimingMap, lyrics};
use jw_device::{Choice, Ran};
use jw_queue::{Job, Lane};
use jw_store::cli::Save;
use jw_store::{Input, Spec, Store};
use serde_json::json;

const TOOL: &str = "cueworks";

#[derive(Parser)]
#[command(
    name = "cueworks",
    version,
    about = "Songs in, music videos out.",
    after_help = "Audio: m4a/mp4 (AAC), mp3, wav, flac. Lyric lines are timed with --model, a Moonshine GGUF file \
                  (tools/speechworks/models.lock.json; `speechworks models install` downloads them), or with \
                  --transcript, a speechworks transcript of the song."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    #[command(flatten)]
    device: jw_device::cli::Device,
}

#[derive(Subcommand)]
enum Command {
    /// The song's timing map (`cueworks.timing`, timing.json): beats, bars, sections, loudness, lyric lines.
    Analyze {
        /// The song: a file, or an id or @name.
        audio: String,
        #[command(flatten)]
        analysis: Analysis,
        #[command(flatten)]
        save: Save,
        #[arg(long)]
        json: bool,
    },
    /// A film folder: assets/, timing.json, STORYBOARD.md and a starter film crate in film/.
    New {
        dir: PathBuf,
        audio: String,
        #[arg(long)]
        title: Option<String>,
        #[command(flatten)]
        analysis: Analysis,
    },
    /// Render frames (`cueworks.frames`, a folder of <n>.png) of a film: a folder `cueworks new` made, or
    /// `pulse` (the built-in example).
    Render {
        film: String,
        /// The frames to render, a..b (end excluded) or a..=b. Default: all of them.
        #[arg(long)]
        frames: Option<String>,
        /// Width x height. Default: 1920x1080.
        #[arg(long)]
        size: Option<String>,
        /// Frames painted at once. Default: one per core.
        #[arg(long)]
        workers: Option<String>,
        #[command(flatten)]
        save: Save,
        #[arg(long)]
        json: bool,
    },
    /// The film's shots.
    Info { film: String },
    /// H.264 (+ AAC) with ffmpeg, which must be installed.
    Encode {
        /// The frames: a folder of <n>.png, or a cueworks.frames id or @name.
        frames: String,
        #[arg(long, value_name = "FILE.mp4")]
        out: PathBuf,
        #[arg(long)]
        audio: Option<String>,
        /// HEVC (H.265) instead of H.264: about a third smaller at the same quality, but Firefox and some other
        /// players can't play it.
        #[arg(long)]
        hevc: bool,
    },
    /// The built-in example's song: 24 s of clicks at 120 bpm in three parts (A B A).
    Synth { out: PathBuf },
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

/// How a song is analysed.
#[derive(Args, Clone, Default)]
struct Analysis {
    /// The songwriter's lyrics, one line per line.
    #[arg(long)]
    lyrics: Option<String>,
    /// A Moonshine GGUF model to hear the lyrics with.
    #[arg(long, requires = "lyrics", conflicts_with = "transcript")]
    model: Option<String>,
    /// What was heard already: a speechworks transcript (`speechworks.transcript`) of the song.
    #[arg(long, requires = "lyrics")]
    transcript: Option<String>,
    /// The tempo range, LO-HI, like 90-160.
    #[arg(long)]
    bpm: Option<String>,
    /// Beats in a bar.
    #[arg(long)]
    meter: Option<String>,
}

/// The built-in example's timing: its synthetic song, analysed.
static TIMING: LazyLock<TimingMap> =
    LazyLock::new(|| cueworks_timing::analyze(&pulse_song(), &Options::default()));

fn pulse_song() -> Vec<f32> {
    synth::song(120.0, &[Part::A, Part::B, Part::A], 8.0, 0.0, 1)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli.command, cli.device.device) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cueworks: {e}");
            ExitCode::FAILURE
        }
    }
}

/// A file argument: a plain path, or an artifact by id or `@name`; and the input to record for it.
fn file_arg(arg: &str, role: &str) -> Result<(PathBuf, Input), String> {
    Store::open().input(TOOL, role, arg)
}

fn run(command: Command, device: Choice) -> Result<(), String> {
    match command {
        Command::Analyze {
            audio,
            analysis,
            save,
            json,
        } => {
            let (audio, audio_in) = file_arg(&audio, "audio")?;
            let mut spec = Spec::new(
                "cueworks.timing",
                env!("CARGO_PKG_VERSION"),
                json!({ "bpm": analysis.bpm, "meter": analysis.meter }),
            )
            .input(audio_in);
            for (arg, role) in [
                (&analysis.lyrics, "lyrics"),
                (&analysis.model, "model"),
                (&analysis.transcript, "transcript"),
            ] {
                if let Some(a) = arg {
                    spec = spec.input(file_arg(a, role)?.1);
                }
            }
            let mut report = json!({});
            let saved = save.file(spec, "timing.json", |out| {
                let map = analyze_file(&audio, &analysis)?;
                report = json!({
                    "duration": map.duration, "bpm": map.tempo.bpm, "beats": map.beats.len(), "bars": map.bars.len(),
                    "sections": map.sections.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
                });
                write(out, &map.to_json())
            })?;
            report["output"] = saved.path.to_string_lossy().into();
            saved.print(json, report);
            Ok(())
        }
        Command::New {
            dir,
            audio,
            title,
            analysis,
        } => new_film(&dir, &file_arg(&audio, "audio")?.0, title, &analysis),
        Command::Render {
            film,
            frames,
            size,
            workers,
            save,
            json,
        } => {
            // the frames' film: the code and timing they are painted from, at one size
            let mut film_spec = Spec::new(
                "cueworks.frames",
                env!("CARGO_PKG_VERSION"),
                json!({ "film": (film == "pulse").then_some("pulse"), "size": size }),
            );
            if film != "pulse" {
                let dir = Path::new(&film);
                for (part, role) in [
                    ("film/Cargo.toml", "film-crate"),
                    ("film/src", "film-src"),
                    ("timing.json", "timing"),
                    ("assets", "assets"),
                ] {
                    if dir.join(part).exists() {
                        film_spec = film_spec.input(Input::file(role, &dir.join(part)));
                    }
                }
                // built before taking a place in the queue: compiling is not painting
                build_film_crate(dir)?;
            }
            let mut spec = film_spec.clone();
            spec.params["frames"] = frames.clone().into();
            let film_key = film_spec.id()?;
            let target = match &save.out {
                Some(out) if save.no_store => std::path::absolute(out)
                    .unwrap_or(out.clone())
                    .display()
                    .to_string(),
                _ => spec.id()?,
            };
            let job = Job {
                tool: TOOL.into(),
                what: format!(
                    "render {film}, frames {}, {}",
                    frames.as_deref().unwrap_or("all"),
                    size.as_deref().unwrap_or("1920x1080")
                ),
                key: format!("render {target}"),
            };
            let saved = jw_queue::run(Lane::Gpu, job, || {
                save.resumable_folder(spec, |out| {
                    if save.no_store {
                        claim_frames_folder(out, &film_key)?;
                    }
                    let mut args = vec!["render".to_string()];
                    for (flag, v) in [
                        ("--frames", &frames),
                        ("--size", &size),
                        ("--workers", &workers),
                    ] {
                        if let Some(v) = v {
                            args.extend([flag.to_string(), v.clone()]);
                        }
                    }
                    args.extend(["--device".to_string(), device.to_string()]);
                    args.extend(["--out".to_string(), out.to_string_lossy().into_owned()]);
                    film_command(&film, &args)
                })
            })?;
            let mut report = json!({ "output": saved.path.to_string_lossy() });
            // a film folder's own process painted it and said so; `pulse` was painted here
            if film == "pulse" && !saved.reused {
                report["device"] = json!(cueworks::device());
            }
            saved.print(json, report);
            Ok(())
        }
        Command::Info { film } => film_command(&film, &["info".to_string()]),
        Command::Encode {
            frames,
            out,
            audio,
            hevc,
        } => {
            let audio = audio.map(|a| file_arg(&a, "audio")).transpose()?;
            let frames_dir = file_arg(&frames, "frames")?.0;
            let job = Job {
                tool: TOOL.into(),
                what: format!("encode {frames} into {}", out.display()),
                key: format!(
                    "encode into {}",
                    std::path::absolute(&out).unwrap_or(out.clone()).display()
                ),
            };
            jw_queue::run(Lane::Encode, job, || {
                let ran = encode(
                    &frames_dir,
                    &out,
                    audio.as_ref().map(|a| a.0.as_path()),
                    hevc,
                    device,
                )?;
                eprintln!("device: {ran}");
                Ok(())
            })
        }
        Command::Synth { out } => write_wav(&out, &pulse_song()),
        Command::Store(verb) => verb.run(TOOL),
    }
}

/// A film command (`render ...` or `info`) for `pulse` or a film folder.
fn film_command(film: &str, args: &[String]) -> Result<(), String> {
    if film == "pulse" {
        cueworks::command(&shots::film("Pulse", env!("CARGO_MANIFEST_DIR")), args)
    } else {
        run_film_crate(Path::new(film), args)
    }
}

fn options(a: &Analysis) -> Result<Options, String> {
    let mut o = Options::default();
    if let Some(range) = &a.bpm {
        let bad = || format!("--bpm is LO-HI, like 90-160, not {range:?}");
        let (lo, hi) = range.split_once('-').ok_or_else(bad)?;
        (o.min_bpm, o.max_bpm) = (
            lo.parse().map_err(|_| bad())?,
            hi.parse().map_err(|_| bad())?,
        );
    }
    if let Some(m) = &a.meter {
        o.meter = m
            .parse()
            .ok()
            .filter(|&m| m > 0)
            .ok_or(format!("--meter is beats in a bar, not {m:?}"))?;
    }
    o.check()?;
    Ok(o)
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The phrases of a speechworks transcript (its `phrases`: `{"start", "end", "text"}`).
fn transcript_phrases(arg: &str) -> Result<Vec<Phrase>, String> {
    if arg.starts_with('@') || jw_store::is_id(arg) {
        let a = Store::open().resolve(TOOL, arg)?;
        if a.meta.kind != "speechworks.transcript" {
            return Err(format!("{} is not a speechworks transcript", a.meta.id));
        }
    }
    let path = file_arg(arg, "transcript")?.0;
    let v: serde_json::Value =
        serde_json::from_slice(&read(&path)?).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_value(v["phrases"].clone())
        .map_err(|e| format!("{}: not a transcript's phrases: {e}", path.display()))
}

/// Decode, analyse, and time the lyrics when there are lyrics (and a model, or a transcript, to hear them with).
fn analyze_file(audio: &Path, a: &Analysis) -> Result<TimingMap, String> {
    let ext = audio.extension().and_then(|e| e.to_str());
    let decoded = cueworks_timing::decode(read(audio)?, ext)?;
    let pcm = cueworks_timing::to_analysis_rate(&decoded)?;
    let mut map = cueworks_timing::analyze(&pcm, &options(a)?);
    if let Some(lyrics_arg) = &a.lyrics {
        let path = file_arg(lyrics_arg, "lyrics")?.0;
        let text = String::from_utf8(read(&path)?)
            .map_err(|_| format!("{} is not UTF-8 text", path.display()))?;
        map.lyrics = match (&a.model, &a.transcript) {
            (_, Some(t)) => lyrics::align(&text, &transcript_phrases(t)?, map.duration),
            (Some(model), None) => {
                eprintln!("cueworks: listening for the lyrics with {model} ...");
                let model = read(&file_arg(model, "model")?.0)?;
                let job = Job {
                    tool: TOOL.into(),
                    what: format!("listen to {}", audio.display()),
                    key: format!("listen to {}", audio.display()),
                };
                let phrases = jw_queue::run(Lane::Transcribe, job, || {
                    cueworks_timing::speech::recognise(&pcm, model)
                })?;
                lyrics::align(&text, &phrases, map.duration)
            }
            (None, None) => {
                eprintln!(
                    "cueworks: the lyric lines are untimed: pass --model with a Moonshine GGUF file, or --transcript, to time them"
                );
                lyrics::untimed(&text)
            }
        };
    }
    eprintln!(
        "cueworks: {:.1} s, {} bpm (R {}), {} beats, {} bars, sections {}",
        map.duration,
        map.tempo.bpm,
        map.tempo.r,
        map.beats.len(),
        map.bars.len(),
        map.sections
            .iter()
            .map(|s| s.label.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    );
    Ok(map)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A film folder: the song and its timing, a storyboard to fill in, and the starter film crate.
fn new_film(
    dir: &Path,
    audio: &Path,
    title: Option<String>,
    analysis: &Analysis,
) -> Result<(), String> {
    if dir.read_dir().is_ok_and(|mut d| d.next().is_some()) {
        return Err(format!("{} already exists and is not empty", dir.display()));
    }
    let map = analyze_file(audio, analysis)?;
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("film")
        .to_string();
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let title = title.unwrap_or(name.clone()).replace('"', "'");
    let ext = audio.extension().and_then(|e| e.to_str()).unwrap_or("m4a");
    std::fs::create_dir_all(dir.join("assets")).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::copy(audio, dir.join("assets").join(format!("song.{ext}")))
        .map_err(|e| format!("{}: {e}", audio.display()))?;
    if let Some(l) = &analysis.lyrics {
        let l = file_arg(l, "lyrics")?.0;
        std::fs::copy(&l, dir.join("assets/lyrics.txt"))
            .map_err(|e| format!("{}: {e}", l.display()))?;
    }
    write(&dir.join("timing.json"), &map.to_json())?;
    let sections: String = map
        .sections
        .iter()
        .map(|s| {
            format!(
                "- {}: {:.1} to {:.1} s, {:.0} dB\n",
                s.label, s.start, s.end, s.loudness
            )
        })
        .collect();
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../cueworks");
    let crate_dir = crate_dir.canonicalize().unwrap_or(crate_dir);
    let fill = |s: &str| {
        s.replace("__TITLE__", &title)
            .replace("__SLUG__", &slug)
            .replace("__SECTIONS__", sections.trim_end())
            .replace("__CUEWORKS__", &crate_dir.display().to_string())
    };
    write(
        &dir.join("STORYBOARD.md"),
        &fill(include_str!("../../../template/STORYBOARD.md")),
    )?;
    write(
        &dir.join("film/Cargo.toml"),
        &fill(include_str!("../../../template/film/Cargo.toml")),
    )?;
    write(
        &dir.join("film/src/main.rs"),
        &fill(include_str!("../../../template/film/src/main.rs")),
    )?;
    write(
        &dir.join("film/src/shots.rs"),
        include_str!("../../../template/film/src/shots.rs"),
    )?;
    eprintln!(
        "cueworks: {} is ready. Next: listen, fill in STORYBOARD.md, then write the shots in film/src/shots.rs and\n     cueworks render {} --frames 0..48 --size 480x270 --out {}/out/check",
        dir.display(),
        dir.display(),
        dir.display()
    );
    Ok(())
}

/// A frames folder holds the frames of one film (its code and timing) at one size, so frames already there can be
/// kept and the rest painted. `.cueworks-frames` says which; a folder of other frames is refused.
fn claim_frames_folder(dir: &Path, film_key: &str) -> Result<(), String> {
    let mark = dir.join(".cueworks-frames");
    let has_frames = std::fs::read_dir(dir).is_ok_and(|d| {
        d.filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().ends_with(".png"))
    });
    match std::fs::read_to_string(&mark) {
        Ok(k) if k.trim() == film_key => Ok(()),
        Err(_) if !has_frames => write(&mark, film_key),
        _ => Err(format!(
            "{} holds frames of another film, film version or size: render into another folder, or empty it",
            dir.display()
        )),
    }
}

fn film_manifest(dir: &Path) -> Result<PathBuf, String> {
    let manifest = dir.join("film/Cargo.toml");
    if manifest.is_file() {
        Ok(manifest)
    } else {
        Err(format!(
            "{} is not a film folder (no film/Cargo.toml); `cueworks new` makes one, `pulse` is the example",
            dir.display()
        ))
    }
}

/// Compile a film folder's own crate.
fn build_film_crate(dir: &Path) -> Result<(), String> {
    let status = Run::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "--release", "--quiet", "--manifest-path"])
        .arg(film_manifest(dir)?)
        .status()
        .map_err(|e| format!("running cargo: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("the film does not build ({status})"))
    }
}

/// Build and run a film folder's own crate with a film command.
fn run_film_crate(dir: &Path, args: &[String]) -> Result<(), String> {
    let manifest = film_manifest(dir)?;
    let status = Run::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["run", "--release", "--quiet", "--manifest-path"])
        .arg(&manifest)
        .arg("--")
        .args(args)
        .status()
        .map_err(|e| format!("running cargo: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("the film failed ({status})"))
    }
}

/// The frames of a folder (`<n>.png`, as `render` writes them): the first frame number and how many follow on.
fn frame_run(dir: &Path) -> Result<(u64, u64), String> {
    let mut numbers: Vec<u64> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| {
            let name = e.ok()?.file_name();
            let stem = name.to_str()?.strip_suffix(".png")?;
            (stem.len() == 6).then(|| stem.parse().ok()).flatten()
        })
        .collect();
    numbers.sort_unstable();
    let first = *numbers
        .first()
        .ok_or(format!("no frames (<n>.png) in {}", dir.display()))?;
    let run = numbers
        .iter()
        .enumerate()
        .take_while(|&(i, &n)| n == first + i as u64)
        .count() as u64;
    if run < numbers.len() as u64 {
        return Err(format!(
            "frames {}..{} are there but {} is missing",
            first,
            numbers[numbers.len() - 1] + 1,
            first + run
        ));
    }
    Ok((first, run))
}

/// The encoders to try, best first: the video encoder in this machine's hardware (VideoToolbox on a Mac, NVENC on
/// an NVIDIA card), then the CPU's (x264, or x265 for HEVC), all at constant quality matched to x264's `-crf 18`
/// (10 s of `pulse` at 1080p; SSIM within 0.002 and PSNR within 0.5 dB, against the source frames):
///
/// | encoder | setting | size against x264 | measured on |
/// |---|---|---|---|
/// | h264_videotoolbox | `-q:v 85` (80 falls 0.08 dB short) | 1.6 times, 3.3 times faster | M2 Max |
/// | hevc_videotoolbox | `-q:v 80` (75 falls 0.04 dB short) | 0.69 times, 2.7 times faster | M2 Max |
/// | libx265 | `-crf 22` (SSIM 0.9965, PSNR 52.9 dB against 0.9963 and 53.0) | 0.24 times, 1.4 times slower | 4-core Xeon |
///
/// NVENC keeps a bit rate (`bitrate`, bits a second) until it is measured the same way. HEVC is tagged `hvc1` so
/// that Apple's players play it.
fn encoders(available: &str, bitrate: u64, hevc: bool) -> Vec<(&'static str, Vec<String>)> {
    let strs = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let nvenc = vec![
        "-preset".to_string(),
        "p5".into(),
        "-b:v".into(),
        bitrate.to_string(),
    ];
    let (hardware, software) = if hevc {
        (
            vec![
                (
                    "hevc_videotoolbox",
                    strs(&["-q:v", "80", "-allow_sw", "0", "-tag:v", "hvc1"]),
                ),
                ("hevc_nvenc", [nvenc, strs(&["-tag:v", "hvc1"])].concat()),
            ],
            (
                "libx265",
                strs(&[
                    "-crf",
                    "22",
                    "-tag:v",
                    "hvc1",
                    "-x265-params",
                    "log-level=error",
                ]),
            ),
        )
    } else {
        (
            vec![
                ("h264_videotoolbox", strs(&["-q:v", "85", "-allow_sw", "0"])),
                ("h264_nvenc", nvenc),
            ],
            ("libx264", strs(&["-crf", "18"])),
        )
    };
    let mut list: Vec<(&str, Vec<String>)> = hardware
        .into_iter()
        .filter(|(name, _)| {
            available
                .lines()
                .any(|l| l.split_whitespace().nth(1) == Some(*name))
        })
        .collect();
    list.push(software);
    list
}

/// Whether an encoder runs on the CPU.
fn software(encoder: &str) -> bool {
    encoder.starts_with("lib")
}

/// H.264, or HEVC with `hevc` (and AAC, from the song, starting at the first frame's time) with ffmpeg: under `auto`
/// on the hardware encoder where there is one (else, or if it fails, x264 or x265 on every core), under `gpu` on the
/// hardware encoder or not at all, under `cpu` on the CPU.
fn encode(
    frames: &Path,
    out: &Path,
    audio: Option<&Path>,
    hevc: bool,
    device: Choice,
) -> Result<Ran, String> {
    let (first, count) = frame_run(frames)?;
    let Ok(listed) = Run::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
    else {
        return Err("ffmpeg is not installed, and `cueworks encode` hands the frames to it. Install ffmpeg \
                    (macOS: brew install ffmpeg; Debian or Ubuntu: apt install ffmpeg). The frames are in place; \
                    encoding in the browser (WebCodecs) is on the roadmap."
            .into());
    };
    let (w, h) = image_size(&frames.join(format!("{first:06}.png")))?;
    // NVENC's: about a quarter of a bit a pixel, 12 Mbit/s at 1920 x 1080, 24 fps
    let bitrate = u64::from(w) * u64::from(h) * u64::from(cueworks::FPS) / 4;
    let start = std::time::Instant::now();
    let mut failures = Vec::new();
    let mut candidates = encoders(&String::from_utf8_lossy(&listed.stdout), bitrate, hevc);
    match device {
        Choice::Cpu => candidates.retain(|(e, _)| software(e)),
        Choice::Gpu => candidates.retain(|(e, _)| !software(e)),
        Choice::Auto => {}
    }
    if candidates.is_empty() {
        return Err("this ffmpeg has no hardware encoder for it (VideoToolbox, NVENC): use --device auto or cpu".into());
    }
    let mut why_cpu = "asked for".to_string();
    for (encoder, options) in candidates {
        let mut cmd = Run::new("ffmpeg");
        cmd.args(["-v", "error", "-y", "-framerate"])
            .arg(cueworks::FPS.to_string())
            .arg("-start_number")
            .arg(first.to_string())
            .arg("-i")
            .arg(frames.join("%06d.png"));
        if let Some(a) = audio {
            cmd.arg("-ss")
                .arg(format!("{:.6}", cueworks::frame_time(first)))
                .arg("-i")
                .arg(a);
        }
        cmd.args([
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            encoder,
        ])
        .args(&options);
        if audio.is_some() {
            cmd.args(["-c:a", "aac", "-b:a", "192k", "-shortest"]);
        }
        let done = cmd
            .arg(out)
            .output()
            .map_err(|e| format!("running ffmpeg: {e}"))?;
        if done.status.success() {
            eprintln!(
                "cueworks: {count} frames ({:.2} s) into {} with {encoder} in {:.1} s",
                count as f64 / f64::from(cueworks::FPS),
                out.display(),
                start.elapsed().as_secs_f64()
            );
            return Ok(match encoder {
                sw if software(sw) => Ran::cpu(cueworks::default_workers(), why_cpu),
                hw => Ran::Gpu {
                    name: format!("{hw} (hardware video encoder)"),
                    api: hw.split_once('_').map_or(hw, |(_, api)| api).into(),
                },
            });
        }
        let why = String::from_utf8_lossy(&done.stderr);
        let why = why
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string();
        if !software(encoder) {
            eprintln!("cueworks: {encoder} is not usable here ({why}); trying the next encoder");
            why_cpu = device.fall_back(format!("{encoder}: {why}"))?;
        }
        failures.push(format!("{encoder}: {why}"));
    }
    Err(format!("ffmpeg failed: {}", failures.join("; ")))
}

/// A PNG's width and height, from its header.
fn image_size(png: &Path) -> Result<(u32, u32), String> {
    let mut head = [0u8; 24];
    std::io::Read::read_exact(
        &mut std::fs::File::open(png).map_err(|e| format!("{}: {e}", png.display()))?,
        &mut head,
    )
    .map_err(|e| format!("{}: {e}", png.display()))?;
    if &head[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err(format!("{} is not a PNG", png.display()));
    }
    let be = |i: usize| u32::from_be_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
    Ok((be(16), be(20)))
}

fn write_wav(path: &Path, pcm: &[f32]) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let err = |e: hound::Error| format!("{}: {e}", path.display());
    let mut w = hound::WavWriter::create(path, spec).map_err(err)?;
    for &s in pcm {
        w.write_sample((s.clamp(-1.0, 1.0) * 32767.0) as i16)
            .map_err(err)?;
    }
    w.finalize().map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cueworks-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// The command line, in this process; nothing here touches the store (`--no-store`).
    fn cli(a: &[&str]) -> Result<(), String> {
        let parsed = Cli::try_parse_from(std::iter::once("cueworks").chain(a.iter().copied()))
            .map_err(|e| e.to_string())?;
        run(parsed.command, parsed.device.device)
    }

    /// Hardware encoders this ffmpeg has come first, then the CPU's; HEVC has its own.
    #[test]
    fn encoders_in_order() {
        let listed = " V....D libx264  libx264 H.264\n V....D h264_nvenc  NVENC\n V....D hevc_videotoolbox  VT\n";
        let names =
            |hevc| -> Vec<&str> { encoders(listed, 1, hevc).into_iter().map(|e| e.0).collect() };
        assert_eq!(names(false), ["h264_nvenc", "libx264"]);
        assert_eq!(names(true), ["hevc_videotoolbox", "libx265"]);
        assert!(
            encoders(listed, 1, true)
                .iter()
                .all(|(_, o)| o.windows(2).any(|w| w == ["-tag:v", "hvc1"]))
        );
        assert!(software("libx265") && !software("hevc_videotoolbox"));
    }

    #[test]
    fn the_example_song_has_the_timing_it_was_made_with() {
        assert!((TIMING.tempo.bpm - 120.0).abs() < 0.5, "{:?}", TIMING.tempo);
        let labels: Vec<&str> = TIMING.sections.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["A", "B", "A"]);
    }

    /// The example song to a file, analysed back from the file, and a film folder made from it (rendering and
    /// encoding, which take their turn in the machine's queue, are in tests/cli.rs with a store of their own).
    #[test]
    fn song_to_film_folder() {
        let dir = temp("road");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let wav = dir.join("song.wav");
        cli(&["synth", wav.to_str().expect("utf-8")]).expect("synth");
        let lyrics = dir.join("lyrics.txt");
        std::fs::write(&lyrics, "[Intro]\nla la la\nturn and turn\n").expect("lyrics");

        let map = analyze_file(
            &wav,
            &Analysis {
                lyrics: Some(lyrics.display().to_string()),
                ..Analysis::default()
            },
        )
        .expect("analyze");
        assert!((map.tempo.bpm - 120.0).abs() < 0.5);
        assert_eq!(map.lyrics.len(), 2);
        assert!(map.lyrics.iter().all(|l| l.start.is_none()));

        let film = dir.join("my-film");
        cli(&[
            "new",
            film.to_str().expect("utf-8"),
            wav.to_str().expect("utf-8"),
            "--title",
            "My Film",
        ])
        .expect("new");
        for f in [
            "assets/song.wav",
            "timing.json",
            "STORYBOARD.md",
            "film/Cargo.toml",
            "film/src/main.rs",
            "film/src/shots.rs",
        ] {
            assert!(film.join(f).is_file(), "{f}");
        }
        let main = std::fs::read_to_string(film.join("film/src/main.rs")).expect("main.rs");
        assert!(main.contains("\"My Film\"") && !main.contains("__"));
        let storyboard = std::fs::read_to_string(film.join("STORYBOARD.md")).expect("storyboard");
        assert!(storyboard.contains("- B: "), "{storyboard}");
        let t = TimingMap::from_json(
            &std::fs::read_to_string(film.join("timing.json")).expect("timing"),
        );
        assert!(t.is_ok());
        assert!(
            cli(&[
                "new",
                film.to_str().expect("utf-8"),
                wav.to_str().expect("utf-8")
            ])
            .is_err(),
            "a film folder is never overwritten"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
