# SpeechWorks

Local speech in Rust. Dictation: editable live previews, stable final phrases, optional
GPU acceleration, and the same engine in native applications and browser workers. And long-form
text to speech: whole documents read in one steady voice, with phrasing, pauses and pronunciation
you control ([docs/speak.md](docs/speak.md)).

**[Try the live playground →](https://stevenkauwe.github.io/speechworks/)**
Use your microphone or a sample clip, try Streaming Medium or Small, and compare
automatic GPU acceleration with CPU inference. No account or installation;
recognition runs in your browser. The first use downloads the selected model.

The dictation behavior is independent of the model. Applications choose draft
and final models, device, pause thresholds, preview cadence, phrase limits, and
memory budgets. The included inference engine supports Moonshine Streaming
Medium/Small and the original tiny/base models from GGUF metadata. Other architectures need an inference adapter; changing a
model name does not make an unsupported architecture work.

## What runs where

| Component | Responsibility |
|---|---|
| `speechworks` | Rust phrase boundaries, bounded queues, stop/flush, preview policy, resampling |
| `speechworks-inference` | Moonshine and Moonshine Streaming, Rust CPU kernels |
| `speechworks-gpu` | Shared wgpu runtime and portable and cooperative-matrix WGSL kernels |
| `speechworks-vad` | Rust Silero voice detection, with streaming audio context preserved |
| `speechworks-wasm` | WASM bindings including `await recognizer.transcribeLong(samples)` (the transcript’s `phrases` array in seconds) and Rust Silero VAD; no ONNX Runtime (its JS output keeps the name `speechworks_web.js`) |
| `web/` | Small microphone, worker, caching, and application interface bridges |
| `speechworks-tts` | Long-form text to speech: Kokoro-82M in Rust, the misaki pronunciation dictionaries, planning, pauses and stitching |
| `speechworks-cli` | The `speechworks` command: transcribe audio files, speak text; pinned model download, checksum validation, same-origin bundle installation |

Native GPU backends are Metal, Vulkan, and DirectX 12; browser GPU execution uses
WebGPU. The global `--device auto|cpu|gpu` flag defaults to `auto`, as does the browser client.
`auto` tries a hardware GPU and replays the current phrase on CPU if GPU setup or
execution fails. `cpu` forces CPU; `gpu` makes GPU failures explicit. Detection
does not imply that every model is faster on the GPU; benchmark your workload.
Browsers without WebGPU use WASM SIMD CPU inference. Plain SIMD remains the
compatible fallback; relaxed SIMD and shared-memory workers are optional.
Cross-origin isolation is not required for the serial fallback.

Streaming Medium and Small cache the causal audio frontend, each encoder layer's
bounded attention history, and decoder cross-attention projections. New audio
is encoded once; the model's look-ahead is flushed when a phrase ends. The text
decoder revises the current hypothesis as audio context grows. Original tiny/base
models retain whole-phrase previews.
Final-only mode skips preview inference. Audio never goes to a transcription
service. Applications retain control of their own text fields.

The default profile uses `streaming-medium` for both live and final text. Set
`models: {draft: 'streaming-small', final: 'streaming-small'}` for a smaller model.
Using the same model for both keeps its encoder cache available at finalization. Preview
frequency adapts to measured inference time so CPU fallback leaves processing
time for capture and VAD; final phrases always have priority. See the
[Streaming Medium benchmarks and validation](docs/moonshine-streaming.md).

## Command line

```sh
cargo install --path crates/speechworks-cli    # in this folder: the `speechworks` command
speechworks models install streaming-small     # pinned models from huggingface.co, checked by size and SHA-256
speechworks transcribe talk.m4a                # one phrase per line (standard error), the transcript's id
speechworks transcribe talk.wav --json         # timed phrases and words in seconds on a fresh run
speechworks models verify                      # ok, missing or mismatch for each pinned model
speechworks speak chapter.txt                  # chapter.wav, read in one voice; files download on first use
speechworks speak notes.md --voice am_michael --lexicon names.txt --json   # with word timings
```

`transcribe` reads WAV, FLAC, MP3, Ogg Vorbis, AAC/M4A and WebM, resamples to 16 kHz and calls
`transcribe_long` without voice detection or a dictation session. It uses the default model (`defaults.final` in
`models.lock.json`) or `--model FILE.gguf`. `--device cpu|gpu` overrides `auto`. The models are pinned
downloads in the just-works store ([docs/store.md](../../docs/store.md)), shared with every tool and with
`just speechworks web`. A transcript is saved there too, as `speechworks.transcript` (`transcript.json`, the timed
phrases and words): `transcribe` prints its id (`--out FILE` also writes the file, `--no-store` only that), and `list`,
`show`, `export`, `rm`, `name` and `keep` manage them; the audio and `--model` also take an id or `@name`.

Each phrase holds the words kept from one window of up to 20 s. The saved transcript has the form
`{"audio", "seconds", "model", "device", "phrases": [{"start", "end", "text", "words": [{"start", "end", "text"}]}]}`.
The `device` object has `kind: "gpu"` with `name` and `api`, or `kind: "cpu"` with `threads` and `why`.
Without `--json`, the command reports the device on standard error after the phrases.
`speak` reports its device after synthesis. When a GPU is selected, it runs Kokoro's vocoder and the CPU runs
the rest; under `auto` a text of fewer than 55 phonemes is spoken on the CPU, which finishes first
([docs/speak.md](docs/speak.md#device-selection)). As with transcription, `--device auto` (the default) falls back to CPU on GPU failure, `--device gpu`
returns the error, and `--device cpu` skips the GPU.
Times are in seconds. `--json` adds `id` and `reused`. On reuse it prints only those two fields.

On Kokoro speech with known word times, clean and mixed with loud band music at 0 and −6 dB, 87% of word starts
fell within 0.1 s (median error 35 ms). Spreading words evenly through voice-detected phrases gave 24% (234 ms).
Voice detection missed singing over loud music. Across 19 songs, the share of lyric
lines heard rose from 21% to 94%.

`speak` turns text of any length into one 24 kHz WAV with Kokoro-82M (Apache-2.0): it plans paragraphs, sentences
and long clauses, speaks them in one steady voice and stitches them with even pauses. Pronunciations can be given
inline (`[Kokoro](/kəˈkɔɹoʊ/)`) or in a lexicon file, and `--plan` shows the phonemes before anything is spoken.
See [docs/speak.md](docs/speak.md).

## Native Rust

```rust,no_run
use speechworks_inference::{Choice, Model};

async fn transcribe(weights: Vec<u8>, pcm: &[f32]) -> speechworks_inference::Result<String> {
    let model = Model::from_bytes(weights, Choice::Auto).await?;
    let transcript = model.transcribe(pcm).await?;
    eprintln!("{}", model.device());
    Ok(transcript.text)
}
```

For incremental audio, keep a `speechworks_inference::StreamState` for each phrase:

```rust,no_run
# async fn stream(model: &speechworks_inference::Model, chunks: &[Vec<f32>]) -> speechworks_inference::Result<String> {
use speechworks_inference::StreamState;
let mut state = StreamState::new();
for chunk in chunks {
    let preview = model.transcribe_chunk(&mut state, chunk, false).await?;
    // Replace tentative text with preview.text.
}
let final_text = model.transcribe_chunk(&mut state, &[], true).await?.text;
# Ok(final_text)
# }
```

Pass only new samples to `transcribe_chunk`. A final call flushes the model's
look-ahead and a partial 5-ms frame; it is not reusable for a new phrase. Streaming
Small/Medium have 240 ms of cumulative encoder look-ahead before decode and capture
overhead. `Session` requests include `audio_samples`, the captured length before
synthetic silence: omit that synthetic tail from streaming previews and include it
once at finalization. The browser adapter handles this, phrase-boundary revisions,
and cancelled recordings automatically.

PCM is mono 16 kHz, finite samples in `[-1, 1]`. By default, `Model::transcribe` is
limited to 30 seconds and 256 MiB of working memory, excluding weights. Use
`LoadOptions` to set explicit limits. The working-memory bound may be reached
before the audio-length limit for a larger model. For continuous audio, feed `speechworks::Session`
frames and speech probabilities, drain `take_final()` before `preview()`, and
discard a preview if its recording or phrase is no longer current. Session errors
must reach the application; do not turn recognition failures into empty text.
Session phrase limits include frame rounding and final silence padding within
the default 30-second inference budget.

## Browser applications

Prerequisites: Rust 1.99+, `wasm32-unknown-unknown` and `wasm-bindgen-cli` **0.2.129**;
`just setup` in just-works installs them. Node is only used for
development tests.

```sh
just setup
tools/speechworks/scripts/install-web.sh --dest /path/to/app/public/speechworks
```

The installer builds the WASM module, fetches missing models, verifies each file,
and installs a complete directory (`speechworks models bundle` does the last three). The default manifest downloads from exact
Hugging Face revisions. Supply `--manifest path/to/models.lock.json` to choose
other models or download hosts. SHA-256 and byte lengths are required. The
generated `models.json` points to same-origin, content-addressed model files.
Large browser downloads are cached in 64 MiB pieces with a completion marker,
and the complete pinned checksum is rechecked on every load.
For hosts with a per-file limit, add `--model-part-bytes 67108864` to the
installer. Models larger than 64 MiB are served as ordered files of at most
that size. The worker joins them while downloading and verifies the same full
checksum before inference; all requests remain same-origin. The manifest's
`url` remains the cache identity, while optional `parts` entries specify each
download's `url` (relative to that identity) and `bytes`. No single full-size
file is published for a split model.
The normal build includes both plain and relaxed-SIMD serial artifacts. The
worker probes support before loading the optional faster artifact and preserves
the compatible fallback. Direct imports of `speechworks_web.js` remain plain
SIMD; `runtime-loader.js` exposes the feature-selecting `loadRuntime()` helper.

For optional shared-memory CPU workers, see [the threaded build guide](docs/wasm-threads.md).
Install with `SPEECHWORKS_WASM_THREADS=1` and the pinned nightly prerequisite in
the guide. When that artifact is installed and hosting supports isolation,
`createDictation` defaults to a conservative `cpuThreads: 'auto'`: half the
reported logical processors, capped at four. Unsupported contexts retain the
fast serial path. Set `cpuThreads: 1` to opt out, or an explicit 2–32 to override.
The installer does not set server headers or relax CSP. See
[the follow-up benchmark notes](docs/wasm-cpu-phase2.md).

Serve `.wasm` as `application/wasm`, `.js` as JavaScript, and `.json` as JSON.
Use HTTPS (localhost is allowed for development), microphone permission, and
`worker-src 'self'` in your CSP; include `wasm-unsafe-eval` where your CSP requires it.

```js
import {createDictation} from '/speechworks/speechworks.js';

const speech = createDictation({
  device: 'auto',
  models: {draft: 'streaming-medium', final: 'streaming-medium'},
  session: {previews: true, preview_interval_ms: 250},
});
speech.onStatus(({ready, progress, error}) => updateStatus({ready, progress, error}));
// Optional preload: downloads only models selected by this profile, without opening the microphone.
await speech.preload();
const recording = await speech.record({
  onText: ({committed, live}) => showTranscript({committed, live}),
  onError: error => showError(error.message),
});
const finalText = await recording.stop();
// recording.cancel() discards this recording; speech.destroy() frees its worker/models.
```

Keep tentative text separate from the user's editable value. Append only newly
committed final phrases to the *current* field value, preserving typing and edits.
Record supports `signal: AbortSignal`. A clip API is also available:
`await speech.transcribe(float32Pcm, {model: 'streaming-medium'})`. Clip inputs are capped at
10 minutes; long clips are split into bounded speech phrases. Applications with
their own microphone capture can import `startWorker` from `worker.js` and use
the message protocol in `docs/protocol.md`.

Silero VAD v6.2 runs in Rust; microphone sample rates are converted to 16 kHz by
a stateful windowed-sinc resampler. Stop flushes the remaining microphone block
and final phrase. The audio queue is bounded; overload is reported explicitly.
Downloads and cached models are checked against the pinned checksum before use.
Offline transcription works once application assets and selected weights are cached.

## Demo page

The [playground](https://stevenkauwe.github.io/speechworks/) is built from `demo/`
and published with GitHub Pages. It uses the same browser
API and pinned assets as consumer applications. Models, WASM, and the public-domain
sample are served from the same site; no transcription service or analytics is used.
Live previews are optional, final text is editable, and the displayed device and
sample transcription time come from the running engine.

To run it locally (Node 22+, plus the browser build prerequisites above):

```sh
just speechworks web      # builds dist/; models come from the just-works store, the sample is cached in models/
just speechworks serve    # http://127.0.0.1:8080
```

The models come from the just-works store's cache of pinned downloads (`$JUST_WORKS_HOME`, default
`~/.just-works`), so they are downloaded once for every tool. Only demo source is committed; the Pages workflow builds and verifies
the published runtime and models. GitHub Pages does not supply cross-origin
isolation headers, so this demo ships the compatible serial CPU variants and
uses WebGPU when available. Shared-memory CPU workers remain available to apps
with suitable hosting; see [the threaded build guide](docs/wasm-threads.md).

`just speechworks test-demo` runs against real models,
including sample transcription, microphone stop/cancel, error recovery, and a
mobile layout check. Use `node tests/demo-browser.mjs --root /path/to/demo` to test another built directory.

## Tests

```sh
just speechworks check    # fmt, clippy, Rust tests, wasm32 check, Node tests: what CI runs
```

Real-model and hardware tests are separate from unit tests: see
[`docs/validation.md`](docs/validation.md), `crates/inference/README.md`, and
`tests/browser-smoke.mjs`. No universal latency or
accuracy guarantee is implied by a smoke test. Check word accuracy, first useful
preview, pause-to-final delay, missed/duplicated boundary words, CPU fallback,
and memory use on the devices your application supports.

## Ownership and licenses

SpeechWorks is maintained here under MIT OR Apache-2.0, at your option
([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)). Its inference implementation is derived
from Wavo's MIT-licensed code, with original notices preserved. The session layer,
browser portability, integration, and product behavior are owned here. See
`THIRD_PARTY_NOTICES.md` for the pinned upstream revision and separate model licenses.
New model adapters can be implemented without changing the recording or app APIs.
