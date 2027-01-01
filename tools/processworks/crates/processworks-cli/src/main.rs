//! processworks on the command line: check, solve, sweep and optimise flowsheets, follow
//! vessels over time, and look up states and compounds.
//!
//! `run`, `sweep`, `optimize` and `simulate` save their result in the just-works store (docs/store.md) as
//! `processworks.run`, `processworks.sweep`, `processworks.optimum` and `processworks.simulation`: one file, result.json, everything in SI. Every file argument also
//! takes an id or `@name`. With `--json` a command prints that result, else tables of it.

mod solids;
mod tables;

use clap::{ArgGroup, Args, Parser, Subcommand};
use jw_device::{Choice, Ran};
use jw_store::cli::{Save, Verb};
use jw_store::{Input, Spec, Store};
use processworks::dynamics::Simulation;
use processworks::study::{self, Goal, Vary};
use processworks::{Condition, Expression, Flowsheet, chemsep, compounds};
use serde_json::{Map, Value, json};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

const TOOL: &str = "processworks";
/// What `new` writes.
const STARTER: &str = include_str!("../../../examples/starter.json");
/// DISCLAIMER.md in short.
const RISK: &str = "Use at your own risk: provided as is, with no warranty and no guarantee of any result or performance. \
For studies and learning, not for designing or running real equipment. The full text is in DISCLAIMER.md.";
const CPU_ONLY: &str =
    "a flash branches and iterates in double precision, which WebGPU shaders don't have";

#[derive(Parser)]
#[command(
    name = "processworks",
    version,
    about = "Chemical processes: states, flowsheets, sweeps, optima, and vessels over time",
    after_help = RISK
)]
struct Cli {
    #[command(flatten)]
    device: jw_device::cli::Device,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Solve a flowsheet: every stream and unit, with its recycles and specs.
    Run {
        #[command(flatten)]
        sheet: Sheet,
        #[command(flatten)]
        save: Save,
    },
    /// Read a flowsheet and check everything that can be checked without solving it.
    Check {
        #[command(flatten)]
        sheet: Sheet,
    },
    /// Write a small flowsheet to start from.
    New {
        /// The file to make. One that is there already is left alone.
        path: PathBuf,
    },
    /// Fill in a flowsheet's or simulation's pairs of compounds from your own ChemSep: none of its values come with
    /// ProcessWorks. ChemSep has a free version: <http://www.chemsep.org/downloads/index.html>.
    Chemsep {
        /// ChemSep's folder "ipd", or one of its files, such as nrtl.ipd.
        ipd: PathBuf,
        /// The flowsheet or simulation (JSON): a path, an id or @name.
        flowsheet: String,
        /// The file to make: the same, with the pairs in its model. One that is there already is left alone.
        #[arg(long)]
        out: PathBuf,
    },
    /// Solve a flowsheet over and over with other settings. When some have no solution the rest is saved and printed all
    /// the same, and the exit code is 3.
    Sweep {
        #[command(flatten)]
        sheet: Sheet,
        /// A setting and its values: "units.drum.temperature=85 C..105 C:9" (nine, evenly spaced) or
        /// "feeds.feed.flow=1,2,5". Repeat for every combination.
        #[arg(long, required = true)]
        vary: Vec<String>,
        /// A result to show, such as "units.drum.heat + 2 * streams.top.flow". Repeat for more.
        #[arg(long, required = true)]
        show: Vec<String>,
        /// Change one setting at a time, the others as in the file, and rank them by how much they matter.
        #[arg(long)]
        one_at_a_time: bool,
        #[command(flatten)]
        save: Save,
    },
    /// Find the settings that make a result least or most.
    #[command(group(ArgGroup::new("goal").required(true)))]
    Optimize {
        #[command(flatten)]
        sheet: Sheet,
        /// A setting and its bounds: "units.drum.temperature=85 C..105 C". Repeat for more.
        #[arg(long, required = true)]
        vary: Vec<String>,
        /// The result to make least.
        #[arg(long, group = "goal")]
        minimize: Option<String>,
        /// The result to make most.
        #[arg(long, group = "goal")]
        maximize: Option<String>,
        /// What has to hold: "streams.top.z.benzene >= 0.6". Repeat for more.
        #[arg(long)]
        subject_to: Vec<String>,
        #[command(flatten)]
        save: Save,
    },
    /// Follow vessels, valves and controllers over time.
    Simulate {
        /// The simulation (JSON): a path, an id or @name. examples/drum.json shows what goes into one.
        simulation: String,
        /// What to show, such as "drum.p"; repeat for more. All of it is in the saved result.
        #[arg(long)]
        show: Vec<String>,
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        save: Save,
    },
    /// The equilibrium of a mixture at one state: give two of --t, --p, --vapor-fraction and --h.
    Flash(Flash),
    /// Where a mixture begins to freeze as it is cooled, and what comes out of it.
    Freeze(solids::Freeze),
    /// Where gas hydrates form in a wet gas: the temperature at --p, or the pressure at --t.
    Hydrate(solids::Hydrate),
    /// Search the compounds by name, formula or CAS number; without a text, list them all.
    Compounds {
        #[arg(default_value = "")]
        text: String,
        /// Print all that is known of them, as JSON.
        #[arg(long)]
        json: bool,
    },
    #[command(flatten)]
    Store(Verb),
}

#[derive(Args)]
struct Sheet {
    /// The flowsheet (JSON): a path, an id or @name.
    flowsheet: String,
    /// Print the result as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct Flash {
    /// What is in it, by mole fraction: "benzene=0.4,toluene=rest". A pure compound needs no fraction.
    mixture: String,
    /// The property model.
    #[arg(long, default_value = "pr")]
    model: String,
    /// Temperature, such as "80 C"; a bare number is in kelvin.
    #[arg(long, allow_hyphen_values = true)]
    t: Option<String>,
    /// Pressure, such as "1 atm"; a bare number is in pascal.
    #[arg(long)]
    p: Option<String>,
    /// Share of the moles that is vapour: 0 is the bubble point, 1 the dew point.
    #[arg(long)]
    vapor_fraction: Option<f64>,
    /// Enthalpy, such as "12 kJ/mol", from the ideal gas at 25 C.
    #[arg(long, allow_hyphen_values = true)]
    h: Option<String>,
    /// Print the result as JSON.
    #[arg(long)]
    json: bool,
}

type Result<T> = std::result::Result<T, String>;

/// The exit code of a sweep with rows that have no solution. What can't be done at all ends with 1, a wrong command
/// line with 2.
const PARTLY: i32 = 3;

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli) {
        eprintln!("processworks: {e}");
        std::process::exit(1);
    }
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The text of the file that `argument` stands for, with where it is.
fn read(
    role: &str,
    argument: &str,
) -> Result<(String, impl Fn(processworks::Error) -> String, Input)> {
    let (path, input) = Store::open().input(TOOL, role, argument)?;
    let file = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((file, move |e| format!("{}: {e}", path.display()), input))
}

impl Sheet {
    fn read(&self) -> Result<(Flowsheet, Input)> {
        let (file, at, input) = read("flowsheet", &self.flowsheet)?;
        Ok((Flowsheet::parse(&file).map_err(at)?, input))
    }
}

/// Save what `make` works out, or find it saved, and print it with `show`. What it was comes back.
fn result(
    choice: Choice,
    save: &Save,
    spec: Spec,
    json: bool,
    show: impl FnOnce(&Value) -> Result<String>,
    make: impl FnOnce() -> processworks::Result<Value>,
) -> Result<Value> {
    let ran = ran_on(choice)?;
    let saved = save.file(spec, "result.json", |path| {
        let value = make().map_err(text)?;
        let file = serde_json::to_string_pretty(&value).map_err(text)?;
        std::fs::write(path, file).map_err(|e| format!("{}: {e}", path.display()))
    })?;
    let file = std::fs::read_to_string(&saved.path).map_err(text)?;
    let mut value: Value = serde_json::from_str(&file).map_err(text)?;
    if json {
        value["id"] = saved.id.into();
        value["reused"] = saved.reused.into();
        if !saved.reused {
            value["device"] = json!(ran);
        }
        print(&format!("{value}\n"))?;
        return Ok(value);
    }
    print(&show(&value)?)?;
    if !saved.reused {
        eprintln!("device: {ran}");
    }
    if let Some(id) = saved.id {
        eprintln!("saved: {id}");
    }
    Ok(value)
}

/// Print, and stop quietly when whoever was reading has gone.
fn print(text: &str) -> Result<()> {
    match std::io::stdout().write_all(text.as_bytes()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn ran_on(choice: Choice) -> Result<Ran> {
    let threads = rayon::current_num_threads();
    match choice {
        Choice::Auto => Ok(Ran::cpu(threads, CPU_ONLY)),
        Choice::Cpu => Ok(Ran::cpu(threads, "asked for")),
        Choice::Gpu => Err(format!("there is no GPU path: {CPU_ONLY}")),
    }
}

/// A line on the terminal that is written over as the work goes on; nothing when nobody is watching.
fn tell(line: &str) {
    if std::io::stderr().is_terminal() {
        eprint!("\r\x1b[K{line}");
    }
}

fn spec(kind: &str, input: Input, params: Value) -> Spec {
    Spec::new(kind, env!("CARGO_PKG_VERSION"), params).input(input)
}

fn run(cli: Cli) -> Result<()> {
    let choice = cli.device.device;
    match cli.command {
        Command::Run { sheet, save } => {
            let (flowsheet, input) = sheet.read()?;
            let spec = spec("processworks.run", input, json!({}));
            result(
                choice,
                &save,
                spec,
                sheet.json,
                |r| Ok(tables::run(r)),
                || {
                    let solution = flowsheet.solve(None, &|p| {
                        tell(&format!(
                            "{}: pass {}, {:.1e} to go",
                            p.unit, p.pass, p.error
                        ));
                    });
                    tell("");
                    Ok(solution?.to_json())
                },
            )
            .map(drop)
        }
        Command::Check { sheet } => {
            let (flowsheet, _) = sheet.read()?;
            let units: Vec<&str> = flowsheet.units().collect();
            let streams: Vec<&str> = flowsheet.streams().collect();
            if sheet.json {
                print(&format!(
                    "{}\n",
                    json!({"ok": true, "units": units, "streams": streams})
                ))
            } else {
                print(&format!(
                    "fine: {} units, {} streams\n",
                    units.len(),
                    streams.len()
                ))
            }
        }
        Command::New { path } => {
            create(&path, STARTER)?;
            eprintln!("wrote {0}: try `processworks run {0}`", path.display());
            Ok(())
        }
        Command::Chemsep {
            ipd,
            flowsheet,
            out,
        } => {
            let (sheet, at, _) = read("flowsheet", &flowsheet)?;
            let ipd = if ipd.is_dir() {
                in_folder(&ipd, chemsep::file_for(&sheet).map_err(&at)?)?
            } else {
                ipd
            };
            let bytes = std::fs::read(&ipd).map_err(|e| format!("{}: {e}", ipd.display()))?;
            // Old files have names in a code page of their own; the numbers are plain ASCII.
            let filled = chemsep::fill(&sheet, &String::from_utf8_lossy(&bytes))
                .map_err(|e| format!("{} for {flowsheet}: {e}", ipd.display()))?;
            create(&out, &filled.text)?;
            print(&tables::chemsep(&filled))?;
            eprintln!("wrote {}", out.display());
            Ok(())
        }
        Command::Sweep {
            sheet,
            vary,
            show,
            one_at_a_time,
            save,
        } => {
            let (flowsheet, input) = sheet.read()?;
            let params = json!({"vary": vary, "show": show, "one_at_a_time": one_at_a_time});
            let vary: Vec<Vary> = vary
                .iter()
                .map(|v| Vary::parse(v))
                .collect::<processworks::Result<_>>()
                .map_err(text)?;
            let show = expressions(&show)?;
            let spec = spec("processworks.sweep", input, params);
            let swept = result(
                choice,
                &save,
                spec,
                sheet.json,
                |r| Ok(tables::sweep(r)),
                || {
                    let sweep = if one_at_a_time {
                        study::one_at_a_time
                    } else {
                        study::grid
                    };
                    let swept = sweep(&flowsheet, &vary, &show, &|done, all| {
                        tell(&format!("{done} of {all}"))
                    });
                    tell("");
                    Ok(swept?.to_json())
                },
            )?;
            let rows = swept["rows"].as_array().map_or(&[][..], |rows| rows);
            let failed = rows.iter().filter(|r| r.get("error").is_some()).count();
            if failed > 0 {
                eprintln!("processworks: {failed} of {} have no solution", rows.len());
                std::process::exit(PARTLY);
            }
            Ok(())
        }
        Command::Optimize {
            sheet,
            vary,
            minimize,
            maximize,
            subject_to,
            save,
        } => {
            let (flowsheet, input) = sheet.read()?;
            let params = json!({"vary": vary, "minimize": minimize, "maximize": maximize, "subject_to": subject_to});
            let goal = match (minimize, maximize) {
                (Some(e), _) => Goal::Minimize(Expression::parse(&e).map_err(text)?),
                (_, Some(e)) => Goal::Maximize(Expression::parse(&e).map_err(text)?),
                (None, None) => return Err("give --minimize or --maximize".into()),
            };
            let conditions: Vec<Condition> = subject_to
                .iter()
                .map(|c| Condition::parse(c).map_err(text))
                .collect::<Result<_>>()?;
            let vary: Vec<&str> = vary.iter().map(String::as_str).collect();
            let spec = spec("processworks.optimum", input, params);
            result(
                choice,
                &save,
                spec,
                sheet.json,
                |r| Ok(tables::optimum(r)),
                || {
                    let best = study::optimize(&flowsheet, &vary, goal, &conditions, &|solved| {
                        tell(&format!("solved {solved} times"));
                    });
                    tell("");
                    Ok(best?.to_json())
                },
            )
            .map(drop)
        }
        Command::Simulate {
            simulation,
            show,
            json,
            save,
        } => {
            let (file, at, input) = read("simulation", &simulation)?;
            let simulation = Simulation::parse(&file).map_err(at)?;
            let spec = spec("processworks.simulation", input, json!({}));
            let table = |r: &Value| tables::history(r, &show);
            result(choice, &save, spec, json, table, || {
                Ok(simulation.to_json(&simulation.run()?))
            })
            .map(drop)
        }
        Command::Flash(flash) => flash.run(),
        Command::Freeze(freeze) => freeze.run(),
        Command::Hydrate(hydrate) => hydrate.run(),
        Command::Compounds { text, json } => {
            let found = compounds::search(&text);
            if json {
                let found: Vec<Value> = found.iter().map(|c| c.to_json()).collect();
                return print(&format!("{}\n", Value::from(found)));
            }
            if found.is_empty() {
                return Err(format!("no compound matches \"{text}\""));
            }
            print(&tables::compounds(&found))
        }
        Command::Store(verb) => verb.run(TOOL),
    }
}

/// Write a file that isn't there yet.
fn create(path: &Path, text: &str) -> Result<()> {
    std::fs::File::create_new(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The file called `name` in `folder`, in whatever case: it comes from Windows.
fn in_folder(folder: &Path, name: &str) -> Result<PathBuf> {
    let at = |e: std::io::Error| format!("{}: {e}", folder.display());
    for entry in std::fs::read_dir(folder).map_err(at)? {
        let path = entry.map_err(at)?.path();
        let file = path.file_name().and_then(|f| f.to_str());
        if file.is_some_and(|f| f.eq_ignore_ascii_case(name)) {
            return Ok(path);
        }
    }
    Err(format!(
        "{}: there is no {name}, which ChemSep has in its folder \"ipd\"",
        folder.display()
    ))
}

fn expressions(texts: &[String]) -> Result<Vec<Expression>> {
    texts
        .iter()
        .map(|e| Expression::parse(e).map_err(text))
        .collect()
}

impl Flash {
    /// A flowsheet of one feed and nothing else.
    fn run(self) -> Result<()> {
        let (mut names, mut composition) = (Vec::new(), Map::new());
        for part in self.mixture.split(',') {
            let (name, share) = part.split_once('=').unwrap_or((part, "rest"));
            let share = share.trim();
            let share = share
                .parse::<f64>()
                .map_or_else(|_| share.into(), Value::from);
            names.push(name.trim().to_owned());
            composition.insert(name.trim().to_owned(), share);
        }
        let mut feed = json!({"flow": 1, "composition": composition});
        for (key, value) in [("t", self.t), ("p", self.p), ("h", self.h)] {
            if let Some(value) = value {
                feed[key] = value.into();
            }
        }
        if let Some(fraction) = self.vapor_fraction {
            feed["vapor-fraction"] = fraction.into();
        }
        let sheet = json!({"compounds": names, "model": self.model, "feeds": {"mixture": feed}});
        let solution = Flowsheet::parse(&sheet.to_string())
            .and_then(|sheet| sheet.solve(None, &|_| ()))
            .map_err(text)?;
        let mut solution = solution.to_json();
        let mut state = solution["streams"]["mixture"].take();
        state["doubtful"] = solution["doubtful"].take();
        // It doesn't flow anywhere.
        if let Value::Object(state) = &mut state {
            for key in ["from", "to", "flow", "mass_flow", "flows"] {
                state.remove(key);
            }
        }
        if self.json {
            print(&format!("{state}\n"))
        } else {
            print(&tables::state(&state))
        }
    }
}
