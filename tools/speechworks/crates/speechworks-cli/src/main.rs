//! SpeechWorks on the command line: transcribe an audio file into timed phrases, speak a text into a WAV, and
//! install and verify the pinned models they use. A transcript is saved in the just-works store (docs/store.md) as
//! `speechworks.transcript`; the models live in its cache of pinned downloads.
#![forbid(unsafe_code)]

mod audio;
mod models;
mod speak;

use clap::{Args, Parser, Subcommand};
use jw_device::Choice;
use jw_store::cli::Save;
use jw_store::{Input, Spec, Store};
use serde_json::json;
use speechworks_inference::Model;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "speechworks",
    version,
    about = "Local speech in Rust: recognition with Silero and Moonshine, long-form speech with Kokoro"
)]
struct Cli {
    #[command(flatten)]
    device: jw_device::cli::Device,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Transcribe an audio file (wav, flac, mp3, ogg, m4a, webm) a 20 s window at a time, each word timed from
    /// the model's attention. Saves the timed phrases and their words (`speechworks.transcript`, transcript.json)
    /// and prints its id; the phrases go to standard error, one per line, or with --json into the JSON printed.
    Transcribe {
        /// The audio: a file, or an id or @name.
        audio: String,
        /// A Moonshine GGUF model. Default: the pinned default model, installed.
        #[arg(long)]
        model: Option<String>,
        #[command(flatten)]
        models: Models,
        #[command(flatten)]
        save: Save,
        #[arg(long)]
        json: bool,
    },
    /// Speak a text file (or `-` for stdin) into a 24 kHz WAV with Kokoro-82M: paragraphs, sentences and
    /// long clauses are planned, spoken in one voice and stitched with even pauses. The pinned files
    /// (speak.lock.json) download into --model-dir on first use. Docs: tools/speechworks/docs/speak.md.
    Speak {
        text: PathBuf,
        /// The WAV to write. Default: the text file with a .wav extension (speech.wav for stdin).
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// A voice (af_heart) or a mix (af_heart:0.7,am_michael:0.3). Default: af_heart.
        #[arg(long)]
        voice: Option<String>,
        /// A file of `word /pronunciation/` lines (IPA or misaki phonemes) that win over the dictionaries.
        /// May be given more than once.
        #[arg(long)]
        lexicon: Vec<PathBuf>,
        /// 1 is the natural pace; 0.8 slower, 1.2 faster.
        #[arg(long, default_value_t = 1.0)]
        speed: f32,
        #[arg(long, default_value_t = 350)]
        sentence_pause_ms: u32,
        #[arg(long, default_value_t = 800)]
        paragraph_pause_ms: u32,
        /// Where a long sentence was split.
        #[arg(long, default_value_t = 120)]
        clause_pause_ms: u32,
        /// Silence at the start and the end.
        #[arg(long, default_value_t = 150)]
        edge_ms: u32,
        /// A sentence longer than this many phonemes is split at a clause (32 to 510).
        #[arg(long, default_value_t = 300)]
        max_phonemes: usize,
        /// The same seed and text give the same audio.
        #[arg(long, default_value_t = 7)]
        seed: u64,
        /// Print the planned chunks and their phonemes and stop: no model, no audio.
        #[arg(long)]
        plan: bool,
        /// Print the result as JSON: the chunks and words with their times, and the words no dictionary had.
        #[arg(long)]
        json: bool,
    },
    /// The pinned models (models.lock.json).
    #[command(subcommand)]
    Models(ModelsCommand),
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

#[derive(Subcommand)]
enum ModelsCommand {
    /// Download the pinned models (all, or those named) into the store, checked by size and SHA-256.
    Install {
        /// Model ids, as in the manifest (e.g. streaming-small). Default: every model.
        ids: Vec<String>,
        #[command(flatten)]
        models: Models,
        #[arg(long)]
        json: bool,
    },
    /// Check what the store holds of each pinned model: ok, missing, or mismatch (fails on a mismatch).
    Verify {
        #[command(flatten)]
        models: Models,
        #[arg(long)]
        json: bool,
    },
    /// Install the browser runtime (built by scripts/build-web.sh into PKG) and every pinned model into DEST,
    /// one directory for a web application to serve; scripts/install-web.sh runs this.
    Bundle {
        #[arg(long)]
        pkg: PathBuf,
        #[arg(long)]
        dest: PathBuf,
        #[command(flatten)]
        models: Models,
        /// Serve models larger than this as ordered parts of at most this many bytes (1 to 512 MiB).
        #[arg(long)]
        model_part_bytes: Option<u64>,
    },
}

/// Which models.
#[derive(Args)]
struct Models {
    /// A model manifest to use instead of the pinned models.lock.json.
    #[arg(long)]
    manifest: Option<PathBuf>,
}

impl Models {
    fn manifest(&self) -> Result<serde_json::Value, String> {
        models::manifest(self.manifest.as_deref())
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli.command, cli.device.device) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("speechworks: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Run a command; `Ok(false)` when it finished but found a problem it has reported.
fn run(command: Command, device: Choice) -> Result<bool, String> {
    match command {
        Command::Transcribe {
            audio,
            model,
            models,
            save,
            json,
        } => {
            let store = Store::open();
            let (audio, audio_in) = store.input("speechworks", "audio", &audio)?;
            let (model, model_in) = match model {
                Some(m) => store.input("speechworks", "model", &m)?,
                None => {
                    let pin = models::default_pin(&models.manifest()?)?;
                    let file = pin.file(&store);
                    if !file.is_file() {
                        return Err(format!(
                            "no model {} at {}: {}",
                            pin.id,
                            file.display(),
                            models::HOW_TO_GET
                        ));
                    }
                    // a pinned model is known by its pin: no need to hash it again
                    let input = Input::hashed("model", &file, &pin.sha256);
                    (file, input)
                }
            };
            if !model.is_file() {
                return Err(format!(
                    "{}: no such model; {}",
                    model.display(),
                    models::HOW_TO_GET
                ));
            }
            let spec = Spec::new(
                "speechworks.transcript",
                env!("CARGO_PKG_VERSION"),
                json!({}),
            )
            .input(audio_in)
            .input(model_in);
            let mut transcript = json!({});
            let saved = save.file(spec, "transcript.json", |out| {
                let pcm = audio::read(&audio)?;
                let bytes = std::fs::read(&model)
                    .map_err(|e| format!("{}: {e}; {}", model.display(), models::HOW_TO_GET))?;
                let recogniser = pollster::block_on(Model::from_bytes(bytes, device))
                    .map_err(|e| format!("loading {}: {e}", model.display()))?;
                let segments = pollster::block_on(recogniser.transcribe_long(&pcm))
                    .map_err(|e| format!("transcribing: {e}"))?;
                let ran = recogniser.device();
                if !json {
                    for s in &segments {
                        eprintln!("{}", s.text);
                    }
                    eprintln!("device: {ran}");
                }
                let seconds = |ms: u32| f64::from(ms) / 1000.0;
                let phrases: Vec<_> = segments
                    .iter()
                    .map(|s| {
                        let words: Vec<_> = (s.words.iter())
                            .map(|w| json!({ "start": seconds(w.start_ms), "end": seconds(w.end_ms), "text": w.text }))
                            .collect();
                        json!({ "start": seconds(s.start_ms), "end": seconds(s.end_ms), "text": s.text, "words": words })
                    })
                    .collect();
                transcript = json!({ "audio": audio, "seconds": pcm.len() as f64 / 16_000.0, "model": model, "device": ran, "phrases": phrases });
                std::fs::write(out, transcript.to_string())
                    .map_err(|e| format!("{}: {e}", out.display()))
            })?;
            saved.print(json, transcript);
            Ok(true)
        }
        Command::Speak {
            text,
            out,
            voice,
            lexicon,
            speed,
            sentence_pause_ms,
            paragraph_pause_ms,
            clause_pause_ms,
            edge_ms,
            max_phonemes,
            seed,
            plan,
            json,
        } => speak::run(speak::Request {
            device,
            text,
            out,
            voice,
            lexicons: lexicon,
            options: speechworks_tts::speak::Options {
                speed,
                sentence_pause_ms,
                paragraph_pause_ms,
                clause_pause_ms,
                edge_ms,
                max_phonemes,
                seed,
                ..Default::default()
            },
            plan_only: plan,
            json,
        }),
        Command::Models(ModelsCommand::Install { ids, models, json }) => {
            let pins = chosen(&models, &ids)?;
            let store = Store::open();
            let mut installed = Vec::new();
            for pin in &pins {
                let file = models::install(&store, pin)?;
                if !json {
                    eprintln!("{}: {}", pin.id, file.display());
                }
                installed.push(json!({ "id": pin.id, "file": file, "bytes": pin.bytes }));
            }
            if json {
                println!("{}", json!({ "store": store.root(), "models": installed }));
            }
            Ok(true)
        }
        Command::Models(ModelsCommand::Verify { models, json }) => {
            let store = Store::open();
            let mut ok = true;
            let mut report = Vec::new();
            for pin in models::pins(&models.manifest()?)? {
                let status = models::status(&store, &pin);
                ok &= status != models::Status::Mismatch;
                if !json {
                    println!(
                        "{:9} {} ({})",
                        status.name(),
                        pin.id,
                        pin.file(&store).display()
                    );
                }
                report.push(
                    json!({ "id": pin.id, "file": pin.file(&store), "status": status.name() }),
                );
            }
            if json {
                println!("{}", json!({ "store": store.root(), "models": report }));
            }
            if !ok {
                eprintln!(
                    "speechworks: a model does not match its pin; delete it and run `speechworks models install`"
                );
            }
            Ok(ok)
        }
        Command::Models(ModelsCommand::Bundle {
            pkg,
            dest,
            models,
            model_part_bytes,
        }) => {
            models::bundle(
                &pkg,
                &dest,
                &Store::open(),
                models.manifest()?,
                model_part_bytes,
            )?;
            println!(
                "Installed verified SpeechWorks runtime and models at {}",
                dest.display()
            );
            Ok(true)
        }
        Command::Store(verb) => verb.run("speechworks").map(|()| true),
    }
}

/// The pins named (every pin when none is).
fn chosen(models: &Models, ids: &[String]) -> Result<Vec<models::Pin>, String> {
    let pins = models::pins(&models.manifest()?)?;
    if let Some(unknown) = ids.iter().find(|id| !pins.iter().any(|p| &p.id == *id)) {
        let known: Vec<&str> = pins.iter().map(|p| p.id.as_str()).collect();
        return Err(format!(
            "no model {unknown} in the manifest (it has {})",
            known.join(", ")
        ));
    }
    Ok(pins
        .into_iter()
        .filter(|p| ids.is_empty() || ids.contains(&p.id))
        .collect())
}
