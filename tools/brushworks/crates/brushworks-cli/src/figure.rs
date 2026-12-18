use std::{collections::BTreeMap, ffi::OsString, path::Path};

use image::RgbImage;

use brushworks_program::{Construction, Error, FigureReport, Program, bytes};

use crate::{CliResult, USAGE, figure_sheet, positive};

#[derive(Default)]
struct Options<'a> {
    json: bool,
    sheet: Option<&'a Path>,
    under: Option<&'a Path>,
    crop: Option<[u32; 4]>,
    zoom: Option<u32>,
    painted: Option<&'a Path>,
    drawn: Option<&'a Path>,
}

/// `--crop x0,y0,x1,y1`, inside a canvas of this size (`figure --sheet` and `render`).
pub(crate) fn crop(text: &OsString, [w, h]: [u32; 2]) -> Result<[u32; 4], Error> {
    let field = || {
        Error::at(
            "--crop",
            "expected x0,y0,x1,y1 within the canvas, with positive width and height",
        )
    };
    let values: Vec<_> = text
        .to_str()
        .ok_or_else(field)?
        .split(',')
        .map(|v| v.trim().parse::<u32>())
        .collect::<Result<_, _>>()
        .map_err(|_| field())?;
    match values[..] {
        [x0, y0, x1, y1] if x0 < x1 && x1 <= w && y0 < y1 && y1 <= h => Ok([x0, y0, x1, y1]),
        _ => Err(field()),
    }
}

fn options<'a>(
    args: &'a [OsString],
    size: [u32; 2],
) -> Result<Options<'a>, Box<dyn std::error::Error>> {
    let mut opts = Options::default();
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        if flag == "--json" && !opts.json {
            opts.json = true;
            continue;
        }
        let value = args.next().ok_or(USAGE)?;
        match flag.to_str() {
            Some("--sheet") if opts.sheet.is_none() => opts.sheet = Some(Path::new(value)),
            Some("--under") if opts.under.is_none() => opts.under = Some(Path::new(value)),
            Some("--crop") if opts.crop.is_none() => opts.crop = Some(crop(value, size)?),
            Some("--zoom") if opts.zoom.is_none() => {
                opts.zoom = Some(positive(value, "--zoom")?.try_into()?)
            }
            Some("--painted") if opts.painted.is_none() => opts.painted = Some(Path::new(value)),
            Some("--drawn") if opts.drawn.is_none() => opts.drawn = Some(Path::new(value)),
            _ => return Err(USAGE.into()),
        }
    }
    if opts.sheet.is_none() && (opts.under.is_some() || opts.zoom.is_some() || opts.crop.is_some())
    {
        return Err("--under, --crop and --zoom require --sheet".into());
    }
    Ok(opts)
}

fn canvas_image(path: &Path, [w, h]: [u32; 2], flag: &str) -> Result<RgbImage, Error> {
    let img = image::open(path).map_err(|e| Error::at(flag, format!("{}: {e}", path.display())))?;
    if img.width() != w || img.height() != h {
        return Err(Error::at(
            flag,
            format!(
                "expected canvas size {w}x{h}, got {}x{}",
                img.width(),
                img.height()
            ),
        ));
    }
    Ok(img.into_rgb8())
}

/// Where a painting puts a landmark against where the construction says it is.
#[derive(serde::Serialize)]
pub(crate) struct Drawn {
    pub name: String,
    pub drawn: [f64; 2],
    pub construction: [f64; 2],
    pub error: [f64; 2],
    pub distance: f64,
}

#[derive(serde::Serialize)]
pub(crate) struct Drawing {
    pub rms: f64,
    pub landmarks: Vec<Drawn>,
}

// `--drawn` reads {figure: {landmark: [x,y]}}: points placed on the painting being checked.
fn drawing(
    path: &Path,
    reports: &[FigureReport],
) -> Result<BTreeMap<String, Drawing>, Box<dyn std::error::Error>> {
    let placed: BTreeMap<String, BTreeMap<String, [f64; 2]>> =
        serde_json::from_str(&std::fs::read_to_string(path)?)
            .map_err(|e| Error::at("--drawn", e))?;
    let mut out = BTreeMap::new();
    for (figure, points) in placed {
        let report = reports
            .iter()
            .find(|r| r.name == figure)
            .ok_or_else(|| Error::at(&format!("--drawn.{figure}"), "unknown figure"))?;
        let mut landmarks = Vec::new();
        for (name, drawn) in points {
            let at = report
                .landmarks
                .iter()
                .find(|l| l.name == name)
                .ok_or_else(|| Error::at(&format!("--drawn.{figure}.{name}"), "unknown landmark"))?
                .at;
            let error = [drawn[0] - at[0], drawn[1] - at[1]];
            landmarks.push(Drawn {
                name,
                drawn,
                construction: at,
                error,
                distance: error[0].hypot(error[1]),
            });
        }
        if landmarks.is_empty() {
            continue;
        }
        let rms = (landmarks
            .iter()
            .map(|l| l.distance * l.distance)
            .sum::<f64>()
            / landmarks.len() as f64)
            .sqrt();
        out.insert(figure, Drawing { rms, landmarks });
    }
    Ok(out)
}

fn summary(
    report: &FigureReport,
    painted: Option<&BTreeMap<String, f64>>,
    drawing: Option<&Drawing>,
) {
    println!("{} ({})", report.name, report.canon);
    for (joint, [yaw, pitch, roll]) in &report.pose {
        println!("  {joint}  yaw {yaw:.2}  pitch {pitch:.2}  roll {roll:.2}");
    }
    if let Some(fit) = &report.fit {
        println!("  fit rms {:.3} px", fit.rms);
        for point in &fit.landmarks {
            println!(
                "    {}  residual [{:.3}, {:.3}] px",
                point.name, point.residual[0], point.residual[1]
            );
        }
    }
    if let Some(drawing) = drawing {
        println!("  drawing rms {:.1} px", drawing.rms);
        for point in &drawing.landmarks {
            println!(
                "    {}  drawn {:.1} px off the construction [{:.1}, {:.1}]",
                point.name, point.distance, point.error[0], point.error[1]
            );
        }
    }
    let value = |l: Option<f64>| l.map(|v| format!("{v:.1}")).unwrap_or_else(|| "—".into());
    for face in report.faces.iter().filter(|f| f.visible) {
        let measured = painted
            .map(|values| format!("  painted L* {}", value(values.get(&face.region).copied())))
            .unwrap_or_default();
        println!(
            "  {}  {}  k {:.2}  planned L* {}{measured}",
            face.region,
            face.class,
            face.k,
            value(face.planned_l)
        );
    }
}

pub(crate) fn run(program: &Program, args: &[OsString]) -> CliResult {
    let size = program.size().map(|v| v as u32);
    let opts = options(args, size)?;
    let construction = Construction::new(program)?;
    let reports = &construction.reports;
    let painted = opts
        .painted
        .map(|p| {
            canvas_image(p, size, "--painted")
                .map(|img| construction.painted_lightness(img.as_raw(), program.size()))
        })
        .transpose()?;
    let drawn = opts
        .drawn
        .map(|p| drawing(p, reports))
        .transpose()?
        .unwrap_or_default();
    if let Some(out) = opts.sheet {
        let image = match opts.under {
            Some(p) => canvas_image(p, size, "--under")?,
            None => {
                let ground = construction.ground(program)?;
                RgbImage::from_pixel(size[0], size[1], image::Rgb(bytes(ground)))
            }
        };
        figure_sheet::draw(
            out,
            image,
            opts.crop.unwrap_or([0, 0, size[0], size[1]]),
            opts.zoom.unwrap_or(2),
            reports,
            painted.as_ref(),
            &drawn,
        )?;
    }
    if opts.json {
        let mut json = serde_json::to_value(reports)?;
        for (i, r) in reports.iter().enumerate() {
            if let Some(values) = &painted {
                for (j, f) in r.faces.iter().enumerate() {
                    json[i]["faces"][j]["painted_l"] = serde_json::to_value(values.get(&f.region))?;
                }
            }
            if let Some(d) = drawn.get(&r.name) {
                json[i]["drawing"] = serde_json::to_value(d)?;
            }
        }
        println!("{}", serde_json::to_string_pretty(&json)?);
    } else {
        for report in reports {
            summary(report, painted.as_ref(), drawn.get(&report.name));
        }
    }
    Ok(())
}
