//! meshworks on the command line: check a model, and keep the report as `meshworks.report`.
use clap::{Parser, Subcommand};
use jw_store::cli::Save;
use jw_store::{Spec, Store};
use meshworks::{Mesh, Options};
use serde_json::{Value, json};
use std::fs;
use std::process::ExitCode;

const TOOL: &str = "meshworks";
/// How many findings are printed for a person; --json has them all.
const SHOWN: usize = 20;

#[derive(Parser)]
#[command(name = "meshworks", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Say whether a model will print as it stands, and where it won't. Exits with 0 when there is no error, 3 when
    /// there is one (or a warning, with --strict), and 1 when the file can't be checked.
    Check {
        /// STL or 3MF path, store id or @name.
        input: String,
        /// The height of every layer but the first, in mm.
        #[arg(long, default_value_t = Options::default().layer_height)]
        layer_height: f64,
        /// The height of the first layer, in mm.
        #[arg(long, default_value_t = Options::default().first_layer)]
        first_layer: f64,
        /// How wide one line of plastic is, in mm.
        #[arg(long, default_value_t = Options::default().line_width)]
        line_width: f64,
        /// The steepest overhang that prints without support, in degrees from vertical.
        #[arg(long, default_value_t = Options::default().overhang)]
        overhang: f64,
        /// The longest gap to bridge, in mm.
        #[arg(long, default_value_t = Options::default().bridge)]
        bridge: f64,
        /// Exit with 3 for warnings, too.
        #[arg(long)]
        strict: bool,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        device: jw_device::cli::Device,
        #[command(flatten)]
        save: Save,
    },
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

fn main() -> ExitCode {
    run(Cli::parse()).unwrap_or_else(|error| {
        eprintln!("meshworks: {error}");
        ExitCode::FAILURE
    })
}

fn run(cli: Cli) -> Result<ExitCode, String> {
    let (input, options, strict, json, device, save) = match cli.command {
        Command::Store(verb) => return verb.run(TOOL).map(|()| ExitCode::SUCCESS),
        Command::Check {
            input,
            layer_height,
            first_layer,
            line_width,
            overhang,
            bridge,
            strict,
            json,
            device,
            save,
        } => {
            let options = Options {
                layer_height,
                first_layer,
                line_width,
                overhang,
                bridge,
            };
            (input, options, strict, json, device, save)
        }
    };
    let ran = meshworks::device(device.device)?;
    let (path, recorded) = Store::open().input(TOOL, "model", &input)?;
    let spec = Spec::new(
        "meshworks.report",
        env!("CARGO_PKG_VERSION"),
        json!(options),
    );
    let saved = save.file(spec.input(recorded), "report.json", |to| {
        let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mesh = Mesh::read(&bytes).map_err(|e| e.to_string())?;
        drop(bytes);
        let mut report = json!(mesh.check(&options).map_err(|e| e.to_string())?);
        report["device"] = json!(ran);
        fs::write(to, format!("{report}\n")).map_err(|e| format!("{}: {e}", to.display()))
    })?;
    // Read back, so that a report made earlier says as much as a new one.
    let text = fs::read_to_string(&saved.path).map_err(|e| e.to_string())?;
    let mut report: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let verdict = report["verdict"].as_str().unwrap_or_default().to_string();
    if json {
        report["id"] = json!(saved.id);
        report["reused"] = json!(saved.reused);
        println!("{report}");
    } else {
        saved.print(false, Value::Null);
        tell(&report);
    }
    Ok(
        match verdict == "errors" || (strict && verdict == "warnings") {
            true => ExitCode::from(3),
            false => ExitCode::SUCCESS,
        },
    )
}

/// The report for a person.
fn tell(report: &Value) {
    let mesh = &report["mesh"];
    let side = |k: usize| mesh["size"][k].as_f64().unwrap_or(0.0);
    eprintln!(
        "{:.1} × {:.1} × {:.1} mm, {} triangles, {}, {} layers",
        side(0),
        side(1),
        side(2),
        mesh["triangles"],
        if mesh["watertight"] == true {
            "watertight"
        } else {
            "not watertight"
        },
        report["layers"]
    );
    let findings = report["findings"].as_array().map_or(&[][..], Vec::as_slice);
    for f in findings.iter().take(SHOWN) {
        let at = |end: &str, k: usize| f["box"][end][k].as_f64().unwrap_or(0.0);
        eprintln!(
            "{:<8} {:<13} {} [x {:.1} to {:.1}, y {:.1} to {:.1}]",
            f["severity"].as_str().unwrap_or_default(),
            f["kind"].as_str().unwrap_or_default(),
            f["message"].as_str().unwrap_or_default(),
            at("min", 0),
            at("max", 0),
            at("min", 1),
            at("max", 1)
        );
    }
    let more =
        findings.len().saturating_sub(SHOWN) as u64 + report["omitted"].as_u64().unwrap_or(0);
    if more > 0 {
        eprintln!("and {more} more (--json lists them)");
    }
    eprintln!(
        "{}",
        match report["verdict"].as_str() {
            Some("good") => "nothing in the way of printing it as it stands",
            Some("warnings") => "should print; look at the warnings",
            _ => "will not print well as it stands",
        }
    );
}
