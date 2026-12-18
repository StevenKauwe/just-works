//! `speechworks speak`: text to a WAV with Kokoro-82M. The files it needs are pinned in
//! `speak.lock.json` and downloaded into the model folder the first time they are used: the model,
//! the two pronunciation dictionaries, the fallback for unknown words and only the voices asked for.
use crate::models::{self, Pin};
use jw_device::{Choice, Ran};
use jw_store::Store;
use serde::Serialize;
use serde_json::Value;
use speechworks_tts::g2p::{Bart, G2p, Source};
use speechworks_tts::speak::{self, Options, Plan, Speech, UnsureWord};
use speechworks_tts::{Kokoro, Voice, wav};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const PINNED: &str = include_str!("../../../speak.lock.json");

/// Phonemes from which `auto` speaks with the GPU. Before the first chunk the GPU has to open, compile Kokoro's
/// kernels and take the decoder's weights; from then on every chunk is faster there. Measured through this command
/// on an M2 Max (2026-12-17, model loading included, medians of 7): 36 phonemes 0.69 s on the CPU against 0.74 s
/// with the GPU, 55 phonemes 0.77 s each, 93 phonemes 0.98 s against 0.86 s, 181 phonemes 1.39 s against 1.04 s.
const GPU_PHONEMES: usize = 55;

/// What `speak.lock.json` pins.
struct Files {
    model: Pin,
    gold: Pin,
    silver: Pin,
    fallback: Pin,
    voices: BTreeMap<String, Pin>,
    default_voice: String,
}

fn files() -> Result<Files, String> {
    let m: Value = serde_json::from_str(PINNED).map_err(|e| format!("speak.lock.json: {e}"))?;
    if m["schema"] != 1 {
        return Err("unsupported speak.lock.json".into());
    }
    let voices = m["voices"]
        .as_object()
        .ok_or("voices must be an object")?
        .iter()
        .map(|(name, spec)| Ok((name.clone(), models::pin(name, spec)?)))
        .collect::<Result<BTreeMap<_, _>, String>>()?;
    let default_voice = m["defaultVoice"]
        .as_str()
        .filter(|v| voices.contains_key(*v))
        .ok_or("the default voice is not pinned")?
        .to_string();
    Ok(Files {
        model: models::pin("kokoro", &m["model"])?,
        gold: models::pin("lexicon-gold", &m["lexicon"]["gold"])?,
        silver: models::pin("lexicon-silver", &m["lexicon"]["silver"])?,
        fallback: models::pin("g2p-fallback", &m["fallback"])?,
        voices,
        default_voice,
    })
}

/// How to speak, as given on the command line.
pub struct Request {
    pub device: Choice,
    pub text: PathBuf,
    pub out: Option<PathBuf>,
    pub voice: Option<String>,
    pub lexicons: Vec<PathBuf>,
    pub options: Options,
    pub plan_only: bool,
    pub json: bool,
}

fn read(store: &Store, pin: &Pin) -> Result<Vec<u8>, String> {
    let file = models::install(store, pin)?;
    std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))
}

pub fn run(r: Request) -> Result<bool, String> {
    let files = files()?;
    let store = Store::open();
    let text = if r.text.as_os_str() == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| format!("reading stdin: {e}"))?;
        s
    } else {
        std::fs::read_to_string(&r.text).map_err(|e| format!("{}: {e}", r.text.display()))?
    };
    let voice_spec = r.voice.unwrap_or(files.default_voice.clone());
    let known = || {
        let names: Vec<&str> = files.voices.keys().map(String::as_str).collect();
        format!("the voices are {}", names.join(", "))
    };
    let parts = speak::voice_parts(&voice_spec).map_err(|e| format!("{e}; {}", known()))?;
    let voice_pins = parts
        .iter()
        .map(|(name, weight)| {
            let pin = files
                .voices
                .get(name)
                .ok_or_else(|| format!("no voice {name}; {}", known()))?;
            Ok((pin, *weight))
        })
        .collect::<Result<Vec<_>, String>>()?;

    let mut g2p = G2p::new(&read(&store, &files.gold)?, &read(&store, &files.silver)?)
        .map_err(|e| e.to_string())?
        .with_fallback(
            Bart::from_safetensors(&read(&store, &files.fallback)?).map_err(|e| e.to_string())?,
        );
    for path in &r.lexicons {
        let lexicon =
            std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        g2p.add_lexicon(&lexicon)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let plan = speak::plan(&g2p, &text, &r.options).map_err(|e| e.to_string())?;
    if r.plan_only {
        if r.json {
            println!(
                "{}",
                serde_json::to_string(&plan).map_err(|e| e.to_string())?
            );
        } else {
            print_plan(&plan);
        }
        return Ok(true);
    }

    let out = match r.out {
        Some(out) => out,
        None if r.text.as_os_str() == "-" => PathBuf::from("speech.wav"),
        None => r.text.with_extension("wav"),
    };
    let phonemes: usize = plan.chunks.iter().map(|c| c.phonemes.chars().count()).sum();
    let short = r.device == Choice::Auto && phonemes < GPU_PHONEMES;
    let choice = if short { Choice::Cpu } else { r.device };
    let model = pollster::block_on(Kokoro::from_pth(&read(&store, &files.model)?, choice))
        .map_err(|e| e.to_string())?;
    let voices = voice_pins
        .iter()
        .map(|(pin, w)| {
            Ok((
                Voice::from_pt(&read(&store, pin)?).map_err(|e| e.to_string())?,
                *w,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mix: Vec<(&Voice, f32)> = voices.iter().map(|(v, w)| (v, *w)).collect();
    let voice = Voice::mix(&mix).map_err(|e| e.to_string())?;
    let speech = pollster::block_on(speak::render(
        &model,
        &voice,
        &plan,
        &r.options,
        |done, total| {
            if !r.json {
                eprint!("\rspeaking {done}/{total}");
            }
        },
    ))
    .map_err(|e| e.to_string())?;
    std::fs::write(&out, wav::encode(&speech.samples, speech.sample_rate))
        .map_err(|e| format!("{}: {e}", out.display()))?;
    let device = match model.device() {
        Ran::Cpu { threads, .. } if short => Ran::cpu(
            threads,
            format!("fewer than {GPU_PHONEMES} phonemes: the CPU speaks before the GPU is ready"),
        ),
        ran => ran,
    };
    if r.json {
        let report = Report {
            device,
            out: &out,
            voice: &voice_spec,
            speech: &speech,
            unsure: &plan.unsure,
        };
        println!(
            "{}",
            serde_json::to_string(&report).map_err(|e| e.to_string())?
        );
    } else {
        eprintln!(
            "\r{:.1} s of speech in {} ({} chunks)",
            speech.seconds,
            out.display(),
            speech.chunks.len()
        );
        print_unsure(&plan);
        eprintln!("device: {device}");
    }
    Ok(true)
}

/// What `--json` prints (serialized directly, so times keep their f32 precision).
#[derive(Serialize)]
struct Report<'a> {
    device: Ran,
    out: &'a Path,
    voice: &'a str,
    speech: &'a Speech,
    unsure: &'a [UnsureWord],
}

fn print_plan(plan: &Plan) {
    for chunk in &plan.chunks {
        println!(
            "{}\n  /{}/  then {:?}",
            chunk.text, chunk.phonemes, chunk.then
        );
    }
    print_unsure(plan);
}

/// Words no dictionary had, so the listener can check them.
fn print_unsure(plan: &Plan) {
    if plan.unsure.is_empty() {
        return;
    }
    eprintln!("Not in the dictionaries (add them to a --lexicon file if they sound wrong):");
    for word in &plan.unsure {
        let how = if word.source == Source::Spelled {
            "spelled"
        } else {
            "guessed"
        };
        eprintln!("  {} /{}/ ({how})", word.text, word.phonemes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pins_are_valid() {
        let f = files().unwrap();
        for pin in [&f.model, &f.gold, &f.silver, &f.fallback] {
            assert_eq!(pin.sha256.len(), 64, "{}", pin.id);
        }
        assert!(f.voices.contains_key(&f.default_voice));
        assert!(f.voices.len() >= 20);
    }
}
