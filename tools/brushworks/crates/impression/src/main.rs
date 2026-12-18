use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

use image::{ImageFormat, RgbImage};
use impression::{Options, SampleStats, compare, compare_with_diagnostic, coordinate_grid, sample};
use serde_json::Value;

const USAGE: &str =
    "usage: impression compare <reference> <painting> [--profile <handling.json>] [--view-deg D] [--grid C] [--json <out.json>] [--diag <out.png>]
       impression grid <image> <out.png> --width W [--step S]
       impression sample <image> <area> [<area> ...] [--against <other>] [--clusters K] [--grid CxR] [--json <out.json>]";

fn read(path: &Path) -> Result<RgbImage, String> {
    Ok(image::open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .to_rgb8())
}

fn read_profile_view_deg(path: &Path) -> Result<f64, String> {
    #[derive(Default, serde::Deserialize)]
    #[serde(default)]
    struct Profile {
        format: Value,
        view_deg: Value,
    }

    let error = |message: &str| format!("--profile {}: {message}", path.display());
    let input = std::fs::read_to_string(path).map_err(|e| error(&e.to_string()))?;
    // Serde also accepts positional arrays for structs.
    if !input.trim_ascii_start().starts_with('{') {
        return Err(error("expected a JSON object"));
    }
    let profile: Profile = serde_json::from_str(&input).map_err(|e| error(&e.to_string()))?;
    if !profile
        .format
        .as_str()
        .is_some_and(|s| s.starts_with("handling-profile/"))
    {
        return Err(error(
            "format must be a string starting with handling-profile/",
        ));
    }
    profile
        .view_deg
        .as_f64()
        .filter(|d| d.is_finite() && *d > 0.0)
        .ok_or_else(|| error("view_deg must be a positive number"))
}

fn png(image: &RgbImage, path: &Path) -> Result<(), String> {
    image
        .save_with_format(path, ImageFormat::Png)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn print_json(mut output: String, path: Option<&Path>) -> Result<(), String> {
    output.push('\n');
    if let Some(path) = path {
        std::fs::write(path, &output).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    print!("{output}");
    Ok(())
}

fn summary(stats: &SampleStats) -> String {
    let [l, a, b] = stats.mean;
    format!(
        "L {l:.1}±{:.1} a {a:.1} b {b:.1} C {:.1} {}",
        stats.l_spread, stats.chroma, stats.mean_hex
    )
}

fn run_sample(args: &[OsString]) -> Result<(), String> {
    let (path, rest) = args.split_first().ok_or(USAGE)?;
    let mut args = rest.iter();
    let mut areas = Vec::new();
    let (mut against, mut json, mut grid) = (None, None, None);
    let mut k = 3;
    while let Some(arg) = args.next() {
        let arg = arg
            .to_str()
            .ok_or("sample areas and flags must be valid UTF-8")?;
        let mut value = || {
            args.next()
                .filter(|v| !v.as_encoded_bytes().starts_with(b"--"))
                .ok_or_else(|| format!("missing value for {arg}"))
        };
        match arg {
            "--against" => against = Some(Path::new(value()?)),
            "--json" => json = Some(Path::new(value()?)),
            "--clusters" => {
                k = value()?
                    .to_str()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--clusters requires an integer from 0 to 8")?
            }
            "--grid" => {
                let error = "--grid requires CxR with each dimension from 1 to 32";
                let (cols, rows) = value()?
                    .to_str()
                    .and_then(|v| v.split_once('x'))
                    .ok_or(error)?;
                grid = Some([
                    cols.parse().map_err(|_| error)?,
                    rows.parse().map_err(|_| error)?,
                ]);
            }
            flag if flag.starts_with("--") || (flag.starts_with('-') && !flag.contains(',')) => {
                return Err(format!("unknown flag {flag}"));
            }
            area => areas.push(area),
        }
    }
    let image = read(Path::new(path))?;
    let against = against.map(read).transpose()?;
    let report = sample(&image, &areas, against.as_ref(), k, grid)?;
    print_json(
        serde_json::to_string(&report).map_err(|e| e.to_string())?,
        json,
    )?;
    for area in &report.areas {
        let name = area.area.escape_debug();
        let first = summary(&area.image);
        if let (Some(other), Some(delta)) = (&area.against, area.delta_e) {
            eprintln!("{name}  {first} | against {} ΔE {delta:.1}", summary(other));
        } else {
            eprintln!("{name}  {first}");
        }
    }
    Ok(())
}

fn run(args: &[OsString]) -> Result<(), String> {
    if let Some((command, rest)) = args.split_first()
        && command == "sample"
    {
        return run_sample(rest);
    }
    let [command, first, second, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    let (first, second) = (Path::new(first), Path::new(second));
    let (pairs, remainder) = rest.as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(format!(
            "missing value for {}\n{USAGE}",
            remainder[0].to_string_lossy()
        ));
    }
    let integer = |v: &OsString, name: &str| {
        v.to_str()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(|| format!("{name} requires an unsigned integer"))
    };
    match command.to_str() {
        Some("compare") => {
            let mut options = Options::default();
            let (mut json, mut diag) = (None, None);
            let (mut view_deg, mut profile_deg) = (None, None);
            for [flag, v] in pairs {
                match flag.to_str() {
                    Some("--view-deg") => {
                        view_deg = Some(
                            v.to_str()
                                .and_then(|s| s.parse().ok())
                                .ok_or("--view-deg requires a number")?,
                        )
                    }
                    Some("--profile") => {
                        let path = Path::new(v);
                        if profile_deg.is_some() {
                            return Err(format!(
                                "--profile {}: specified more than once",
                                path.display()
                            ));
                        }
                        profile_deg = Some(read_profile_view_deg(path)?);
                    }
                    Some("--grid") => options.grid = integer(v, "--grid")?,
                    Some("--json") => json = Some(Path::new(v)),
                    Some("--diag") => diag = Some(Path::new(v)),
                    _ => return Err(USAGE.into()),
                }
            }
            options.view_deg = view_deg.or(profile_deg).unwrap_or(options.view_deg);
            let (reference, painting) = (read(first)?, read(second)?);
            let report = if let Some(path) = diag {
                let (report, diagnostic) =
                    compare_with_diagnostic(&reference, &painting, &options)?;
                png(&diagnostic, path)?;
                report
            } else {
                compare(&reference, &painting, &options)?
            };
            print_json(
                serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?,
                json,
            )?;
        }
        Some("grid") => {
            let mut width = None;
            let mut step = 50;
            for [flag, v] in pairs {
                match flag.to_str() {
                    Some("--width") => width = Some(integer(v, "--width")?),
                    Some("--step") => step = integer(v, "--step")?,
                    _ => return Err(USAGE.into()),
                }
            }
            let width = width.ok_or(USAGE)?;
            png(&coordinate_grid(&read(first)?, width, step)?, second)?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("impression: {e}");
            ExitCode::FAILURE
        }
    }
}
