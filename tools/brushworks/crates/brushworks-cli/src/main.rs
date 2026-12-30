//! brushworks: a painting written as JSON (`brushworks-program/1`, see docs/program-format.md) rendered, expanded,
//! animated, laid out pass by pass, linted and its figures checked. Results are JSON on stdout where they are data.
//! `render` saves its painting in the just-works store (docs/store.md) as `brushworks.render`.

mod figure;
mod figure_sheet;
mod studio;

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use brushworks_program::{
    Error, Focus, Program, Rendered, TARGET, bytes, lint, render_at, render_frames,
};
use clap::{Parser, Subcommand};
use image::{ColorType, ImageFormat, RgbImage, imageops};
use jw_device::{Choice, Ran};
use jw_store::cli::Save;
use jw_store::{Input, Spec, Store};
use rayon::prelude::*;
use serde_json::json;

pub(crate) type CliResult = Result<(), Box<dyn std::error::Error>>;

/// What `figure`'s own options look like, for its errors.
pub(crate) const USAGE: &str = "usage: brushworks figure <program.json> [--json] [--sheet <out.png> [--under <image>] [--crop x0,y0,x1,y1] [--zoom N]] [--painted <image>] [--drawn <points.json>]";

const TOOL: &str = "brushworks";

#[derive(Parser)]
#[command(
    name = "brushworks",
    version,
    about = "A painting written as JSON (brushworks-program/1): render, explore, animate, or revise in Studio.",
    after_help = "`render` saves its painting in the just-works store (brushworks.render) and prints its statistics \
                  with its id; every program argument also takes an id or @name."
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
    #[command(flatten)]
    device: jw_device::cli::Device,
}

#[derive(Subcommand)]
enum Cmd {
    /// Paint the program (`brushworks.render`: render.png, and passes/ and reveal/ when asked); prints its
    /// statistics as JSON.
    Render {
        program: String,
        /// Paint the program as it is at this time of its timeline (seconds).
        #[arg(long, value_parser = finite)]
        at: Option<f64>,
        /// Also write the canvas after each pass to this folder (NN-<pass>.png).
        #[arg(long)]
        passes: Option<PathBuf>,
        /// Also write N frames of the painting going down to this folder (frame-NNN.png); needs --frames.
        #[arg(long, requires = "frames")]
        reveal: Option<PathBuf>,
        /// How many frames --reveal writes.
        #[arg(long, requires = "reveal", value_parser = clap::value_parser!(u64).range(1..))]
        frames: Option<u64>,
        /// Write only this part of the painting, in canvas pixels (the painting itself is unchanged).
        #[arg(long, value_name = "X0,Y0,X1,Y1", conflicts_with = "thumbnail")]
        crop: Option<OsString>,
        /// Write the painting scaled to fit 320 pixels, never enlarged.
        #[arg(long)]
        thumbnail: bool,
        #[command(flatten)]
        save: Save,
    },
    /// The program with everything spelled out (as JSON), or as it is at a time of its timeline.
    Expand {
        program: String,
        #[arg(long, value_parser = finite)]
        at: Option<f64>,
    },
    /// Every frame of a timeline as DIR/fNNNNN.png, one line of statistics each.
    Animate {
        program: String,
        dir: PathBuf,
        #[arg(long)]
        first: Option<usize>,
        #[arg(long)]
        last: Option<usize>,
    },
    /// The canvas after each pass, side by side, at this height.
    Sheet {
        program: String,
        out: PathBuf,
        #[arg(long, default_value_t = 240, value_parser = clap::value_parser!(u32).range(1..))]
        height: u32,
    },
    /// Advice on the painting; exits 0 whatever it finds.
    Lint {
        program: String,
        /// A region name, or x0,y0,x1,y1.
        #[arg(long)]
        focus: Option<OsString>,
        #[arg(long)]
        json: bool,
    },
    /// How far the painting draws each landmark of its figures from their construction.
    #[command(after_help = USAGE)]
    Figure {
        program: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        options: Vec<OsString>,
    },
    /// Develop a local painting in immutable, replayable revisions in the JustWorks store.
    Studio {
        #[command(subcommand)]
        command: studio::Command,
    },
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

fn finite(s: &str) -> Result<f64, String> {
    s.parse::<f64>()
        .ok()
        .filter(|t| t.is_finite())
        .ok_or_else(|| format!("expected finite seconds, not {s:?}"))
}

pub(crate) fn positive(s: &OsString, flag: &str) -> Result<usize, Error> {
    s.to_str()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| Error::at(flag, "expected a positive integer"))
}

pub(crate) fn png(path: &Path, rgb: &[u8], width: u32, height: u32) -> Result<(), Error> {
    image::save_buffer_with_format(path, rgb, width, height, ColorType::Rgb8, ImageFormat::Png)
        .map_err(|e| Error::at(&path.display().to_string(), e))
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    match run(cli.command, cli.device.device) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// A program argument: a file, or an artifact by id or `@name`.
fn program_arg(arg: &str) -> Result<(Program, Input), Box<dyn std::error::Error>> {
    let store = Store::open();
    if arg.starts_with('@') || jw_store::is_id(arg) {
        let id = store.lookup(TOOL, arg)?;
        let mut artifact = store.get(&id)?;
        let studio_program = studio::artifact_program(&artifact, &id)?;
        store.touch(&mut artifact)?;
        let program = match studio_program {
            Some(program) => program,
            None => Program::from_json(&fs::read_to_string(artifact.path())?)?,
        };
        return Ok((program, Input::artifact("program", &artifact.meta.id)));
    }

    let (path, input) = store.input(TOOL, "program", arg)?;
    Ok((Program::from_json(&fs::read_to_string(path)?)?, input))
}

fn run(cmd: Cmd, choice: Choice) -> CliResult {
    match cmd {
        Cmd::Render {
            program,
            at,
            passes,
            reveal,
            frames,
            crop,
            thumbnail,
            save,
        } => {
            let (program, input) = program_arg(&program)?;
            let ran = device(choice, 1)?;
            let frames = frames.map(|n| n as usize);
            let size = program.size().map(|v| v as u32);
            let view = match crop {
                Some(c) => View::Crop(figure::crop(&c, size)?),
                None if thumbnail => View::Thumbnail,
                None => View::Full,
            };
            let mut params = json!({
                "at": at, "passes": passes.is_some(), "reveal": frames, "view": view.param()
            });
            if input.id.as_deref().is_some_and(studio::is_revision) {
                // The verified revision ID binds the program digest. Older
                // renders used the same ID without checking the snapshot.
                params["verified_studio"] = json!(true);
            }
            let spec =
                Spec::new("brushworks.render", env!("CARGO_PKG_VERSION"), params).input(input);
            let mut stats = json!({});
            let mut paint =
                |out: &Path, passes: Option<&Path>, reveal: Option<&Path>| -> Result<(), String> {
                    let reveal = reveal.zip(frames);
                    stats = render_png(&program, out, at, passes, reveal, view, &ran)
                        .map_err(|e| e.to_string())?;
                    Ok(())
                };
            let saved = if save.no_store {
                let out = save.out.clone().ok_or("--no-store needs --out")?;
                paint(&out, passes.as_deref(), reveal.as_deref())?;
                jw_store::cli::Saved {
                    id: None,
                    path: out,
                    reused: false,
                    artifact: None,
                }
            } else {
                let made = save.put(spec, |dir| {
                    paint(
                        &dir.join("render.png"),
                        passes.as_ref().map(|_| dir.join("passes")).as_deref(),
                        reveal.as_ref().map(|_| dir.join("reveal")).as_deref(),
                    )
                })?;
                let dir = &made.artifact.dir;
                for (from, to) in [
                    ("render.png", &save.out),
                    ("passes", &passes),
                    ("reveal", &reveal),
                ] {
                    if let Some(to) = to {
                        jw_store::copy_all(&dir.join(from), to)?;
                    }
                }
                jw_store::cli::Saved {
                    id: Some(made.artifact.meta.id.clone()),
                    path: dir.join("render.png"),
                    reused: made.reused,
                    artifact: Some(made.artifact),
                }
            };
            saved.print(true, stats);
        }
        Cmd::Expand { program, at } => {
            let (program, _) = program_arg(&program)?;
            let expanded = match at {
                None => program.expanded_program(),
                Some(t) => {
                    let (ground, passes) = program.resolve_at(t)?;
                    program.explicit(ground, passes)
                }
            };
            println!("{}", serde_json::to_string_pretty(&expanded)?);
        }
        Cmd::Animate {
            program,
            dir,
            first,
            last,
        } => animate(&program_arg(&program)?.0, &dir, first, last, choice)?,
        Cmd::Sheet {
            program,
            out,
            height,
        } => {
            let ran = device(choice, 1)?;
            eprintln!("device: {ran}");
            sheet(&program_arg(&program)?.0, &out, height)?
        }
        Cmd::Lint {
            program,
            focus: at,
            json,
        } => lint_program(
            &program_arg(&program)?.0,
            at.as_ref().map(focus).transpose()?,
            json,
        )?,
        Cmd::Figure { program, options } => figure::run(&program_arg(&program)?.0, &options)?,
        Cmd::Studio { command } => studio::run(command)?,
        Cmd::Store(verb) => verb.run(TOOL)?,
    }
    Ok(())
}

// The kth frame is due at ceil(k * total / frames). Multiple frames may share a stroke.
fn frames_due(laid: usize, total: usize, frames: usize) -> usize {
    ((laid as u128 * frames as u128) / total as u128) as usize
}

/// Paint into `out`, the canvas after each pass into `passes` and `frames` frames of the painting going down into
/// `reveal`, when given; returns the statistics.
fn render_png(
    p: &Program,
    out: &Path,
    at: Option<f64>,
    passes: Option<&Path>,
    reveal: Option<(&Path, usize)>,
    view: View,
    ran: &Ran,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let (reveal, frames) = (reveal.map(|r| r.0), reveal.map_or(0, |r| r.1));
    for dir in [passes, reveal].into_iter().flatten() {
        fs::create_dir_all(dir)?;
    }
    let [w, h] = p.size().map(|v| v as u32);
    let (mut pass, mut written) = (0, 0);
    let mut reveal_through = |due, rgb: &[u8]| -> Result<(), Error> {
        if let Some(dir) = &reveal {
            while written < due {
                written += 1;
                png(&dir.join(format!("frame-{written:03}.png")), rgb, w, h)?;
            }
        }
        Ok(())
    };
    // (the time it took to paint, without the time spent writing the frames along the way)
    let start = Instant::now();
    let mut writing = Duration::ZERO;
    let result = render_frames(
        p,
        match at {
            Some(t) => p.resolve_at(t)?,
            None => p.resolve()?,
        },
        passes.is_some(),
        |laid, total| {
            frames > 0 && frames_due(laid, total, frames) != frames_due(laid - 1, total, frames)
        },
        |frame, total| {
            let now = Instant::now();
            if let Some(name) = frame.after_pass {
                if let Some(dir) = passes {
                    pass += 1;
                    let name = name.replace(|c: char| c == '/' || c == '\\' || c.is_control(), "_");
                    png(&dir.join(format!("{pass:02}-{name}.png")), &frame.rgb, w, h)?;
                }
            } else {
                reveal_through(frames_due(frame.strokes_laid, total, frames), &frame.rgb)?;
            }
            writing += now.elapsed();
            Ok(())
        },
    )?;
    let ms = (start.elapsed() - writing).as_secs_f64() * 1000.;
    if result.brushstrokes == 0 {
        reveal_through(frames, &result.rgb)?;
    }
    let mut stats = stats(&result, ms, ran);
    let image = view
        .of(RgbImage::from_raw(w, h, result.rgb).ok_or("the painting does not fill its canvas")?);
    png(out, image.as_raw(), image.width(), image.height())?;
    stats["image"] = json!([image.width(), image.height()]);
    Ok(stats)
}

/// The longer side of `render --thumbnail`.
const THUMBNAIL: u32 = 320;

/// The part of the painting `render` writes.
#[derive(Clone, Copy)]
enum View {
    Full,
    /// x0, y0, x1, y1 in canvas pixels, checked against the canvas.
    Crop([u32; 4]),
    Thumbnail,
}

impl View {
    fn param(self) -> serde_json::Value {
        match self {
            View::Full => json!("full"),
            View::Crop(c) => json!(c),
            View::Thumbnail => json!("thumbnail"),
        }
    }

    fn of(self, full: RgbImage) -> RgbImage {
        let (w, h) = full.dimensions();
        match self {
            View::Crop([x0, y0, x1, y1]) => {
                imageops::crop_imm(&full, x0, y0, x1 - x0, y1 - y0).to_image()
            }
            View::Thumbnail if w.max(h) > THUMBNAIL => {
                let longer = w.max(h);
                let scale = |n: u32| ((n * THUMBNAIL + longer / 2) / longer).max(1);
                imageops::resize(&full, scale(w), scale(h), imageops::FilterType::Triangle)
            }
            _ => full,
        }
    }
}

/// Programs use Painting::keep_wet, which the GPU does not support yet.
const WET: &str = "programs keep their paint wet, which the GPU does not lay yet";
/// What paints a program on this many threads.
fn device(choice: Choice, threads: usize) -> Result<Ran, String> {
    match choice {
        Choice::Gpu => Err(format!("--device gpu: {WET}")),
        Choice::Cpu => Ok(Ran::cpu(threads, "asked for")),
        Choice::Auto => Ok(Ran::cpu(threads, WET)),
    }
}

fn stats(result: &Rendered, ms: f64, ran: &Ran) -> serde_json::Value {
    serde_json::json!({
        "brushstrokes": result.brushstrokes, "pieces": result.pieces, "passes": result.passes, "device": ran, "render_ms": ms,
        "width": result.width, "height": result.height, "rgb_sha256": jw_store::sha256_hex(&result.rgb), "target": TARGET
    })
}

fn animate(
    p: &Program,
    dir: &Path,
    first: Option<usize>,
    last: Option<usize>,
    choice: Choice,
) -> CliResult {
    let ran = device(choice, rayon::current_num_threads())?;
    if !p.has_timeline() {
        return Err("animate requires a timeline".into());
    }
    let (first, last) = (first.unwrap_or(0), last.unwrap_or(p.frame_count() - 1));
    if first > last || last >= p.frame_count() {
        return Err(format!("expected 0 <= first <= last < {}", p.frame_count()).into());
    }
    fs::create_dir_all(dir)?;
    // A pool's worth of frames at a time: `collect` keeps them in frame order, so each batch's lines print in order
    // whichever frame finishes first.
    let frames: Vec<usize> = (first..=last).collect();
    for batch in frames.chunks(rayon::current_num_threads()) {
        let lines = batch
            .par_iter()
            .map(|&k| -> Result<String, Error> {
                let t = p.frame_time(k);
                let start = Instant::now();
                let result = render_at(p, t)?;
                let ms = start.elapsed().as_secs_f64() * 1000.;
                png(
                    &dir.join(format!("f{k:05}.png")),
                    &result.rgb,
                    result.width as u32,
                    result.height as u32,
                )?;
                let mut line = stats(&result, ms, &ran);
                line["frame"] = k.into();
                line["t"] = t.into();
                Ok(line.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        for line in lines {
            println!("{line}");
        }
    }
    Ok(())
}

fn sheet(p: &Program, out: &Path, height: u32) -> CliResult {
    let count = u64::try_from(p.pass_count())?;
    if count == 0 {
        return Err("sheet needs at least one pass".into());
    }
    let [w, h] = p.size().map(|v| v as u32);
    let thumb = ((u64::from(w) * u64::from(height) + u64::from(h) / 2) / u64::from(h)).max(1);
    let width = count
        .checked_mul(thumb + 8)
        .and_then(|n| n.checked_sub(8))
        .and_then(|n| u32::try_from(n).ok())
        .ok_or("sheet width is too large")?;
    let thumb = thumb as u32;
    let resolved = p.resolve()?;
    let ground = bytes(resolved.0);
    let len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or("sheet is too large")?;
    let mut data = Vec::new();
    data.try_reserve_exact(len)?;
    for _ in 0..len / 3 {
        data.extend_from_slice(&ground);
    }
    let mut sheet = RgbImage::from_raw(width, height, data).ok_or("invalid sheet dimensions")?;
    let mut x = 0i64;
    render_frames(
        p,
        resolved,
        true,
        |_, _| false,
        |frame, _| {
            let full = RgbImage::from_raw(w, h, frame.rgb)
                .ok_or_else(|| Error::at("sheet", "invalid frame dimensions"))?;
            let scaled = imageops::resize(&full, thumb, height, imageops::FilterType::Triangle);
            imageops::replace(&mut sheet, &scaled, x, 0);
            x += i64::from(thumb) + 8;
            Ok(())
        },
    )?;
    png(out, &sheet, width, height)?;
    Ok(())
}

fn focus(value: &OsString) -> Result<Focus, Error> {
    let text = value
        .to_str()
        .ok_or_else(|| Error::at("--focus", "expected a region name or x0,y0,x1,y1"))?;
    let numbers: Vec<f32> = text
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    match numbers[..] {
        [x0, y0, x1, y1] if text.split(',').count() == 4 && x0 < x1 && y0 < y1 => {
            Ok(Focus::Box([x0, y0, x1, y1]))
        }
        _ if text.contains(',') => Err(Error::at(
            "--focus",
            "expected x0,y0,x1,y1 with x0 < x1 and y0 < y1",
        )),
        _ => Ok(Focus::Region(text.to_owned())),
    }
}

// Advice only: the lint reports and exits 0 whatever it finds.
fn lint_program(p: &Program, focus_at: Option<Focus>, json: bool) -> CliResult {
    let report = lint(p, focus_at.as_ref())?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    let t = &report.thickness;
    match t.focus_over_rest {
        Some(f) => println!(
            "thickness: lights/darks {:.2}, focus/rest {f:.2}",
            t.light_over_dark
        ),
        None => println!("thickness: lights/darks {:.2}", t.light_over_dark),
    }
    if report.findings.is_empty() {
        println!("no findings");
    }
    for f in &report.findings {
        println!(
            "warning: {} at {} near ({:.0}, {:.0}): {}",
            f.rule, f.at, f.near[0], f.near[1], f.message
        );
        println!(
            "  suggested: {}\n  risk: {}\n  see {}",
            f.fix, f.risk, f.principle
        );
    }
    Ok(())
}
