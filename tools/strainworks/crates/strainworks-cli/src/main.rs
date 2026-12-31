//! strainworks on the command line: bend a model, check a clip, and make up for shrinkage.
use clap::{Args, Parser, Subcommand};
use jw_queue::{Job, Lane};
use jw_store::cli::Save;
use jw_store::{Spec, Store};
use serde::Serialize;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::ExitCode;
use strainworks::{
    Case, Choice, Clip, Fill, Hung, Material, Options, Pair, Part, Pattern, Printed, Push, Region,
    Shrinkage, Size, What,
};

const TOOL: &str = "strainworks";

#[derive(Parser)]
#[command(name = TOOL, version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Hold a model somewhere and push it somewhere else: how far it goes, how hard that is, and whether the plastic
    /// can take it. Saves the report and the bent shape. Exits with 0 when it springs back, 3 when it may not, and 1
    /// when it can't be worked out.
    Bend(Bend),
    /// Find the way up to print a model so that it stands a push best: bends it as printed with x, y and z up. Exits
    /// like `bend`, for the best of the three.
    Ways {
        #[command(flatten)]
        load: Load,
        #[arg(long)]
        json: bool,
    },
    /// See how a print curls once it is off the bed: how far each corner rises. Saves the report and the curled shape.
    Warp(Warp),
    /// Check a clip's arm: whether it survives, and what it takes to push it in and pull it out. Exits like `bend`.
    Snap(Snap),
    /// Make a model larger by what its plastic shrinks, so that it comes out the size it was drawn.
    Shrink {
        /// STL or 3MF path, store id or @name.
        input: String,
        #[command(flatten)]
        material: Plastic,
        /// How much smaller prints come out along the bed, in percent, if not the material's own estimate.
        #[arg(long)]
        along: Option<f64>,
        /// The same for their height.
        #[arg(long)]
        across: Option<f64>,
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        save: Save,
    },
    /// Make the test print that shrinkage is measured on: a square ring, 100 mm outside and 80 mm inside, with a post
    /// 40 mm high.
    Gauge {
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        save: Save,
    },
    /// Work out shrinkage from sizes on a test print, each as WHAT=DRAWN:MEASURED in mm, WHAT being outside, inside
    /// (a hole or gap) or height: `outside=100:99.75 inside=80:79.6 height=40:39.9`.
    Measure {
        #[arg(required = true, value_parser = size)]
        sizes: Vec<Size>,
        #[arg(long)]
        json: bool,
    },
    /// Make two test bars for your own plastic's figures: print them solid (100% infill), with a brim.
    Bars {
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        save: Save,
    },
    /// Turn what the test bars did into a file for --material. Clamp a bar to a table with its single ridge at the
    /// edge and hang a weight in the groove.
    Calibrate {
        #[command(flatten)]
        material: Plastic,
        /// The bar printed lying down, as KG:SAG or KG:SAG:BREAKS: a weight in kg, how far it brings the groove down in
        /// mm, and the weight in kg that broke it.
        #[arg(long, value_parser = hung, required_unless_present_any = ["standing", "rises"])]
        lying: Option<Hung>,
        /// The bar printed standing up, written the same way.
        #[arg(long, value_parser = hung)]
        standing: Option<Hung>,
        /// How far the ends of the bar printed lying down rise off a flat table before anything is hung on it, in mm.
        /// This one is for `warp`.
        #[arg(long)]
        rises: Option<f64>,
    },
    /// List the plastics known by name, with where their figures are from. With --json, each is a file for
    /// --material.
    Materials {
        #[arg(long)]
        json: bool,
    },
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

#[derive(Args)]
struct Plastic {
    /// pla, petg, abs or tpu, or a JSON file of your own (`materials --json` shows what one holds).
    #[arg(long, default_value = "pla")]
    material: String,
}

/// A model, and how it is held and pushed.
#[derive(Args)]
struct Load {
    /// STL or 3MF path, store id or @name. It lies the way it is printed.
    input: String,
    #[command(flatten)]
    material: Plastic,
    /// Where it is held: x=min, z=max, x<5, z=3..8, near=X,Y,Z,RADIUS, or several with commas where all are true. Give
    /// it again for another place.
    #[arg(long, required = true)]
    hold: Vec<Region>,
    /// Where it is pushed, written the same way.
    #[arg(long)]
    push: Region,
    /// Which way: -z, +x, or 1,0,-2.
    #[arg(long, value_parser = strainworks::direction, allow_hyphen_values = true)]
    toward: [f64; 3],
    /// Push this hard, in newtons (a kilogram weighs 9.8).
    #[arg(long, required_unless_present = "mm", conflicts_with = "mm")]
    newtons: Option<f64>,
    /// Push until it has moved so far, in mm.
    #[arg(long)]
    mm: Option<f64>,
    #[command(flatten)]
    filled: Filled,
    #[command(flatten)]
    boxes: Boxes,
}

/// What is inside it.
#[derive(Args)]
struct Filled {
    /// How much of the inside is plastic, in percent, as in the slicer: 100 is solid.
    #[arg(long, default_value_t = 15.0)]
    infill: f64,
    /// The way the lines of the infill run, as in the slicer: grid, triangles, cubic, adaptive-cubic or gyroid. Take
    /// gyroid for one that isn't here.
    #[arg(long, default_value = "gyroid")]
    pattern: Pattern,
    /// How thick the solid walls at its sides are, in mm: lines times their width.
    #[arg(long, default_value_t = Fill::default().walls)]
    walls: f64,
    /// How thick the solid skins at its top and bottom are, in mm: layers times their height.
    #[arg(long, default_value_t = Fill::default().skins)]
    skins: f64,
    /// How wide a printed line is, in mm.
    #[arg(long, default_value_t = Fill::default().line)]
    line: f64,
    /// How high a layer is, in mm.
    #[arg(long, default_value_t = Fill::default().layer)]
    layer: f64,
}

/// How finely it is worked out, and where.
#[derive(Args)]
struct Boxes {
    /// The size of the boxes the model is cut into, in mm. Two or more to the thinnest wall is best.
    #[arg(long)]
    cell: Option<f64>,
    /// About how many boxes, when --cell isn't given.
    #[arg(long, default_value_t = Options::default().cells)]
    cells: usize,
    #[command(flatten)]
    device: jw_device::cli::Device,
}

#[derive(Args)]
struct Bend {
    #[command(flatten)]
    load: Load,
    /// Only the bend itself: skip the second run with larger boxes, which says how far to trust the first, and the push
    /// until it breaks.
    #[arg(long)]
    once: bool,
    /// Print the report as JSON.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    save: Save,
}

#[derive(Args)]
struct Warp {
    /// STL or 3MF path, store id or @name. It lies the way it is printed.
    input: String,
    #[command(flatten)]
    material: Plastic,
    #[command(flatten)]
    filled: Filled,
    #[command(flatten)]
    boxes: Boxes,
    /// Print the report as JSON.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    save: Save,
}

#[derive(Args)]
struct Snap {
    #[command(flatten)]
    material: Plastic,
    /// From where the arm is held to the hook, in mm.
    #[arg(long)]
    length: f64,
    /// The arm's thickness where it is held, the way it bends.
    #[arg(long)]
    thickness: f64,
    /// Its thickness at the hook, if it thins.
    #[arg(long)]
    thickness_at_hook: Option<f64>,
    #[arg(long)]
    width: f64,
    /// Its width at the hook, if it narrows.
    #[arg(long)]
    width_at_hook: Option<f64>,
    /// How far the hook reaches over the edge.
    #[arg(long)]
    catch: f64,
    /// The slope of the hook's front, in degrees: 30 is gentle, 90 a wall.
    #[arg(long, default_value_t = 30.0)]
    lead: f64,
    /// The slope of its back: 90 holds for good.
    #[arg(long, default_value_t = 90.0)]
    back: f64,
    /// How many arms the part has.
    #[arg(long, default_value_t = 1)]
    arms: u32,
    /// The arm is printed on end, so that bending pulls its layers apart.
    #[arg(long)]
    standing: bool,
    /// Friction, if not the material's own.
    #[arg(long)]
    friction: Option<f64>,
    #[arg(long)]
    json: bool,
}

fn main() -> ExitCode {
    run(Cli::parse().command).unwrap_or_else(|error| {
        eprintln!("{TOOL}: {error}");
        ExitCode::FAILURE
    })
}

fn hung(text: &str) -> Result<Hung, String> {
    let numbers: Vec<f64> = text
        .split(':')
        .map(|t| {
            t.trim()
                .parse()
                .map_err(|_| format!("{t:?} is not a number"))
        })
        .collect::<Result<_, _>>()?;
    match numbers[..] {
        [kg, sag] => Ok(Hung {
            kg,
            sag,
            breaks: None,
        }),
        [kg, sag, breaks] => Ok(Hung {
            kg,
            sag,
            breaks: Some(breaks),
        }),
        _ => Err("write it as KG:SAG or KG:SAG:BREAKS, like 0.5:4.9:2.4".into()),
    }
}

fn size(text: &str) -> Result<Size, String> {
    let parts = text
        .split_once('=')
        .and_then(|(what, sizes)| Some((what, sizes.split_once(':')?)));
    let (what, (drawn, measured)) = parts.ok_or("write it as outside=100:99.75")?;
    let what = match what {
        "outside" => What::Outside,
        "inside" => What::Inside,
        "height" => What::Height,
        _ => return Err(format!("{what:?} is not outside, inside or height")),
    };
    let number = |t: &str| {
        t.trim()
            .parse::<f64>()
            .map_err(|_| format!("{t:?} is not a number"))
    };
    Ok(Size {
        what,
        drawn: number(drawn)?,
        measured: number(measured)?,
    })
}

impl Plastic {
    fn read(&self) -> Result<Material, String> {
        if let Some(material) = Material::named(&self.material) {
            return Ok(material);
        }
        let path = Path::new(&self.material);
        if !path.exists() {
            return Err(format!(
                "{:?} is not a material: use one of {}, or a JSON file",
                self.material,
                Material::NAMES.join(", ")
            ));
        }
        let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let material: Material =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        material
            .check()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(material)
    }
}

fn read(path: &Path) -> Result<Part, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Part::read(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn run(command: Command) -> Result<ExitCode, String> {
    match command {
        Command::Store(verb) => verb.run(TOOL)?,
        Command::Bend(bend) => return bend.run(),
        Command::Snap(snap) => return snap.run(),
        Command::Warp(warp) => warp.run()?,
        Command::Ways { load, json } => return load.ways(json),
        Command::Bars { json, save } => {
            let spec = Spec::new(
                "strainworks.model",
                env!("CARGO_PKG_VERSION"),
                json!({ "bars": 1 }),
            );
            let saved = save.file(spec, "bars.stl", |to| write(to, &strainworks::bars().stl()))?;
            if !json {
                eprintln!(
                    "Print both solid (100% infill), as they stand, with a brim. Clamp a bar flat on a table with its \
                     single ridge at the edge, hang half a kilogram in the groove and measure how far the groove sinks. \
                     Then add weight until the bar breaks. Then: {TOOL} calibrate --material pla --lying KG:SAG:BREAKS \
                     --standing KG:SAG:BREAKS > my-pla.json"
                );
            }
            saved.print(json, json!({}));
        }
        Command::Calibrate {
            material,
            lying,
            standing,
            rises,
        } => {
            let mut own = material.read()?;
            if lying.is_some() || standing.is_some() {
                own = own.measured(lying, standing).map_err(|e| e.to_string())?;
            }
            if let Some(rises) = rises {
                own = own.curled(rises).map_err(|e| e.to_string())?;
            }
            print(&own)?;
        }
        Command::Shrink {
            input,
            material,
            along,
            across,
            json,
            save,
        } => {
            let own = material.read()?.shrink;
            let shrink = Pair {
                along: along.map_or(own.along, |p| p / 100.0),
                across: across.map_or(own.across, |p| p / 100.0),
            };
            let by = strainworks::factors(shrink);
            let (path, recorded) = Store::open().input(TOOL, "model", &input)?;
            let spec = Spec::new(
                "strainworks.model",
                env!("CARGO_PKG_VERSION"),
                json!({ "scaled": by }),
            );
            let saved = save.file(spec.input(recorded), "model.stl", |to| {
                write(
                    to,
                    &read(&path)?.scaled(by).map_err(|e| e.to_string())?.stl(),
                )
            })?;
            if !json {
                eprintln!("scaled x and y by {:.5}, z by {:.5}", by[0], by[2]);
            }
            saved.print(json, json!({ "scaled": by, "shrink": shrink }));
        }
        Command::Gauge { json, save } => {
            let spec = Spec::new(
                "strainworks.model",
                env!("CARGO_PKG_VERSION"),
                json!({ "gauge": 1 }),
            );
            let saved = save.file(spec, "gauge.stl", |to| {
                write(to, &strainworks::gauge().stl())
            })?;
            if !json {
                eprintln!(
                    "Print it, let it cool, and measure with calipers: outside 100, inside 80, height 40. Then: \
                     {TOOL} measure outside=100:... inside=80:... height=40:..."
                );
            }
            saved.print(json, json!({}));
        }
        Command::Measure { sizes, json } => {
            let found = Shrinkage::from_sizes(&sizes).map_err(|e| e.to_string())?;
            if json {
                print(&found)?;
            } else {
                tell_shrinkage(&found);
            }
        }
        Command::Materials { json } => {
            let all: Vec<Material> = Material::NAMES
                .iter()
                .filter_map(|n| Material::named(n))
                .collect();
            if json {
                print(&all)?;
            } else {
                for m in all {
                    println!(
                        "{:<5} stiffness {:.0} / {:.0} MPa, springs back to {:.1} / {:.1}% strain, takes {:.1} / \
                         {:.1}% once, shrinks {:.1}%, friction {}\n      (along / across the layers) {}",
                        m.name,
                        m.young.along,
                        m.young.across,
                        m.strain_often.along * 100.0,
                        m.strain_often.across * 100.0,
                        m.strain_once.along * 100.0,
                        m.strain_once.across * 100.0,
                        m.shrink.along * 100.0,
                        m.friction,
                        m.source
                    );
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn print(value: &impl Serialize) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string(value).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn exit(verdict: &Value) -> ExitCode {
    if verdict == "springs-back" {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

fn verdict(verdict: &Value) -> &'static str {
    match verdict.as_str() {
        Some("springs-back") => "springs back, time after time",
        Some("once") => "survives a few times, but may not come all the way back",
        _ => "too much: likely to stay bent or crack",
    }
}

fn notes(of: &Value) {
    for note in of["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        eprintln!("note: {note}");
    }
}

/// Work on the GPU waits its turn; on the CPU it need not.
fn queued<T>(
    device: Choice,
    what: String,
    key: String,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    match device {
        Choice::Cpu => work(),
        _ => jw_queue::run(
            Lane::Gpu,
            Job {
                tool: TOOL.into(),
                what,
                key,
            },
            work,
        ),
    }
}

impl Filled {
    fn read(&self) -> Fill {
        Fill {
            infill: self.infill / 100.0,
            pattern: self.pattern,
            walls: self.walls,
            skins: self.skins,
            line: self.line,
            layer: self.layer,
        }
    }
}

impl Boxes {
    fn read(&self) -> Options {
        Options {
            cell: self.cell,
            cells: self.cells,
            compare: false,
            breaks: false,
        }
    }
}

impl Load {
    fn read(&self) -> Result<(Material, Case, Options), String> {
        let material = self.material.read()?;
        let by = match (self.newtons, self.mm) {
            (Some(force), _) => Push::Newtons(force),
            (None, Some(far)) => Push::Millimetres(far),
            (None, None) => return Err("say how hard (--newtons) or how far (--mm)".into()),
        };
        let case = Case {
            hold: self.hold.clone(),
            push: self.push.clone(),
            toward: self.toward,
            by,
            fill: self.filled.read(),
        };
        Ok((material, case, self.boxes.read()))
    }

    fn ways(self, json: bool) -> Result<ExitCode, String> {
        let (material, case, options) = self.read()?;
        let (path, _) = Store::open().input(TOOL, "model", &self.input)?;
        let device = self.boxes.device.device;
        let key = json!({ "material": material, "case": case, "options": options });
        let part = read(&path)?;
        let ways = queued(
            device,
            format!("ways up for {}", self.input),
            format!("ways {} {key}", path.display()),
            || {
                pollster::block_on(part.ways(&material, &case, &options, device))
                    .map_err(|e| e.to_string())
            },
        )?;
        if json {
            print(&ways)?;
        } else {
            for way in &ways {
                let r = &way.report;
                println!(
                    "{} up: gives way at {:.2} times this push; moves {:.2} mm; {}",
                    way.up,
                    r.margin,
                    r.moved,
                    verdict(&json!(r.verdict))
                );
            }
            let [best, .., worst] = &ways[..] else {
                return Err("no way up was tried".into());
            };
            let gain = best.report.margin / worst.report.margin;
            println!(
                "{}",
                if gain < 1.1 {
                    "it matters little: print it whichever way is easiest".to_owned()
                } else {
                    format!(
                        "best with {} up, {gain:.1} times as strong as with {} up",
                        best.up, worst.up
                    )
                }
            );
        }
        Ok(exit(&json!(ways[0].report.verdict)))
    }
}

impl Bend {
    fn run(self) -> Result<ExitCode, String> {
        let (material, case, options) = self.load.read()?;
        let options = Options {
            compare: !self.once,
            breaks: !self.once,
            ..options
        };
        let device = self.load.boxes.device.device;
        let input = &self.load.input;
        let (path, recorded) = Store::open().input(TOOL, "model", input)?;
        let how = json!({ "material": material, "case": case, "options": options });
        let spec =
            Spec::new("strainworks.bend", env!("CARGO_PKG_VERSION"), how.clone()).input(recorded);
        let saved = self.save.folder(spec, |to| {
            let part = read(&path)?;
            let bent = queued(
                device,
                format!("bend {input}"),
                format!("bend {} {how}", path.display()),
                || {
                    pollster::block_on(part.bend(&material, &case, &options, device))
                        .map_err(|e| e.to_string())
                },
            )?;
            let mut report = json!(bent.report);
            report["device"] = json!(bent.device);
            fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
            write(&to.join("report.json"), format!("{report}\n").as_bytes())?;
            write(
                &to.join("bent.stl"),
                &bent.shape(part.triangles(), 1.0).stl(),
            )
        })?;
        // Read back, so that a report made earlier says as much as a new one.
        let text = fs::read_to_string(saved.path.join("report.json")).map_err(|e| e.to_string())?;
        let mut report: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if self.json {
            report["id"] = json!(saved.id);
            report["reused"] = json!(saved.reused);
            println!("{report}");
        } else {
            saved.print(false, Value::Null);
            let n = |v: &Value| v.as_f64().unwrap_or(0.0);
            eprintln!(
                "{:.2} N moves it {:.2} mm ({:.2} N/mm); {:.2} mm where it moves most",
                n(&report["force"]),
                n(&report["moved"]),
                n(&report["stiffness"]),
                n(&report["farthest"])
            );
            for (what, s) in [
                ("stretched", &report["stretched"]),
                ("layers pulled", &report["layers"]),
            ] {
                eprintln!(
                    "{what} {:.2}% at most, at {:.1}, {:.1}, {:.1} (springs back to {:.1}%, takes {:.1}% once)",
                    n(&s["strain"]) * 100.0,
                    n(&s["at"][0]),
                    n(&s["at"][1]),
                    n(&s["at"][2]),
                    n(&s["often"]) * 100.0,
                    n(&s["once"]) * 100.0
                );
            }
            eprintln!(
                "starts to give at about {:.2} times this push",
                n(&report["margin"])
            );
            if let Some(b) = report["breaks"].as_object() {
                eprintln!(
                    "breaks at about {:.0} N, bent {:.1} mm",
                    n(&b["force"]),
                    n(&b["moved"])
                );
            }
            if let Some(d) = report["doubt"].as_object() {
                eprintln!(
                    "with boxes a third larger the stiffness differs by {:.1}% and the strain by {:.1}%",
                    n(&d["stiffness"]) * 100.0,
                    n(&d["strain"]) * 100.0
                );
            }
            notes(&report);
            eprintln!("{}", verdict(&report["verdict"]));
        }
        Ok(exit(&report["verdict"]))
    }
}

impl Warp {
    fn run(self) -> Result<(), String> {
        let (material, fill, options) =
            (self.material.read()?, self.filled.read(), self.boxes.read());
        let device = self.boxes.device.device;
        let (path, recorded) = Store::open().input(TOOL, "model", &self.input)?;
        let how = json!({ "material": material, "fill": fill, "options": options });
        let spec =
            Spec::new("strainworks.warp", env!("CARGO_PKG_VERSION"), how.clone()).input(recorded);
        let saved = self.save.folder(spec, |to| {
            let part = read(&path)?;
            let warped = queued(
                device,
                format!("warp {}", self.input),
                format!("warp {} {how}", path.display()),
                || {
                    pollster::block_on(part.warp(&material, &fill, &options, device))
                        .map_err(|e| e.to_string())
                },
            )?;
            let mut report = json!(warped.report);
            report["device"] = json!(warped.device);
            fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
            write(&to.join("report.json"), format!("{report}\n").as_bytes())?;
            write(
                &to.join("curled.stl"),
                &warped.shape(part.triangles(), 1.0).stl(),
            )
        })?;
        let text = fs::read_to_string(saved.path.join("report.json")).map_err(|e| e.to_string())?;
        let mut report: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if self.json {
            report["id"] = json!(saved.id);
            report["reused"] = json!(saved.reused);
            println!("{report}");
            return Ok(());
        }
        saved.print(false, Value::Null);
        let n = |v: &Value| v.as_f64().unwrap_or(0.0);
        eprintln!(
            "off the bed, it rises {:.2} mm at most",
            n(&report["rises"])
        );
        for corner in report["corners"].as_array().into_iter().flatten() {
            let at = &corner["at"];
            eprintln!(
                "{:.2} mm at {:.1}, {:.1}",
                n(&corner["rises"]),
                n(&at[0]),
                n(&at[1])
            );
        }
        notes(&report);
        Ok(())
    }
}

impl Snap {
    fn run(self) -> Result<ExitCode, String> {
        let material = self.material.read()?;
        let clip = Clip {
            length: self.length,
            thickness: self.thickness,
            thickness_at_hook: self.thickness_at_hook,
            width: self.width,
            width_at_hook: self.width_at_hook,
            catch: self.catch,
            lead: self.lead,
            back: self.back,
            arms: self.arms,
            printed: if self.standing {
                Printed::Standing
            } else {
                Printed::Lying
            },
            friction: self.friction,
        };
        let snap = clip.check(&material).map_err(|e| e.to_string())?;
        let report = json!(snap);
        if self.json {
            println!("{report}");
        } else {
            match snap.push_in {
                Some(force) => println!("{force:.1} N to push it in"),
                None => println!("it won't go in: the front is too steep for the friction"),
            }
            match snap.pull_out {
                Some(force) => println!("{force:.1} N to pull it out"),
                None => println!("it holds until something breaks: bend the arms aside to open it"),
            }
            println!(
                "each arm bends aside with {:.1} N, stretched {:.2}% (springs back to {:.2}%, takes {:.2}% once)",
                snap.aside,
                snap.strain * 100.0,
                snap.often * 100.0,
                snap.once * 100.0
            );
            println!("{}", verdict(&report["verdict"]));
            if exit(&report["verdict"]) != ExitCode::SUCCESS {
                println!(
                    "to spring back every time, change one: no thicker than {:.2} mm, no shorter than {:.1} mm, or a \
                     catch of no more than {:.2} mm",
                    floor(snap.thickest, 100.0),
                    (snap.shortest * 10.0).ceil() / 10.0,
                    floor(snap.most_catch, 100.0)
                );
            }
            notes(&report);
        }
        Ok(exit(&report["verdict"]))
    }
}

/// Rounded down, so that what is advised is enough.
fn floor(value: f64, to: f64) -> f64 {
    (value * to).floor() / to
}

fn tell_shrinkage(found: &Shrinkage) {
    if let Some(s) = found.along {
        println!(
            "along the bed: {:.2}% smaller. Slicer shrinkage: {:.2}%",
            s * 100.0,
            (1.0 - s) * 100.0
        );
    }
    if let Some(s) = found.across {
        println!(
            "in height: {:.2}% smaller. Slicer shrinkage: {:.2}%",
            s * 100.0,
            (1.0 - s) * 100.0
        );
    }
    if let Some(e) = found.spread {
        println!(
            "walls stand out {e:.3} mm a side. Slicer contour compensation: {:.3} mm, hole compensation: {e:.3} mm",
            -e
        );
    }
    println!("the sizes agree to {:.3} mm", found.off);
    for note in &found.notes {
        eprintln!("note: {note}");
    }
    if let (Some(a), b) = (found.along, found.across.unwrap_or(0.0)) {
        eprintln!(
            "To scale a model instead: {TOOL} shrink model.stl --along {:.3} --across {:.3}",
            a * 100.0,
            b * 100.0
        );
    }
}
