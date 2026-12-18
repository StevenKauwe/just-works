# CueWorks

Songs in, music videos out. A film is code: a Rust crate whose shots are pure functions of song time `t`, painted
by [BrushWorks](../brushworks)'s oil painter. The song's **timing map** (its beats, bars, sections, loudness and lyric
lines and words, found by `cueworks analyze`) tells the shots where the music is, so motion lands on it. Rendering is
frame-exact: frame n is song time `n / 24`, and it is the same picture every time it is rendered.

Everything is Rust. The analysis and the film code also build for WebAssembly, so the same films will run in a
browser studio (see the [roadmap](#roadmap)).

## Try it

```sh
just cueworks cueworks render pulse --frames 0..48 --size 480x270 --out /tmp/pulse   # the built-in example: 2 s
just cueworks cueworks synth /tmp/pulse/song.wav                                    # its song
just cueworks cueworks encode /tmp/pulse --audio /tmp/pulse/song.wav --out /tmp/pulse.mp4
```

`pulse` is the starter film (four shapes in a ring, swelling and turning on the beat, a colour for each section)
on a synthetic song: clicks at 120 bpm in three parts, A B A. At 1920x1080 a frame takes about 0.1 s on four cores
(four frames at a time).

## Commands

`just cueworks cueworks <command>` runs `cueworks` from where you are (paths are yours); `cargo run --release -p
cueworks-cli -- <command>` is the same.

| command | what it does |
|---|---|
| `analyze <audio> [--lyrics FILE] [--model GGUF \| --transcript T] [--bpm LO-HI] [--meter N]` | the timing map (`cueworks.timing`, `timing.json`) |
| `new <dir> <audio> [--title T] [--lyrics FILE] [--model GGUF \| --transcript T] [--bpm LO-HI] [--meter N]` | a film folder (below) |
| `render <film> [--frames a..b] [--size WxH] [--workers N]` | frames (`cueworks.frames`, `000123.png` ...); `<film>` is a film folder or `pulse`. Default: every frame at 1920x1080, a frame per core at a time. Stopped, the same command again picks up where it was |
| `info <film>` | the shots and their times |
| `encode <frames> --out FILE.mp4 [--audio FILE] [--hevc]` | H.264 and AAC with ffmpeg (it must be installed; cueworks says so if it is not), on the machine's hardware encoder (VideoToolbox on a Mac, NVENC on an NVIDIA card) where there is one, else x264; it says which. The sound starts at the first frame's time, so a stretch of frames encodes in sync |
| `synth <out.wav>` | the example's song |
| `list`, `show`, `export`, `rm`, `name`, `keep` | the timing maps and frames in the store |

Every command takes `--device auto|cpu|gpu` ([docs/devices.md](../../docs/devices.md)) and says what ran on a
`device:` line (`"device"` with `--json`). `encode` runs on the hardware video encoder under `auto` (x264 if there is
none or it fails), only there under `gpu`, and with x264 under `cpu`. `--hevc` makes HEVC instead (VideoToolbox, NVENC,
else x265): about a third smaller than H.264 at the same quality, but Firefox and some other players can't play it. `render` paints with BrushWorks on the GPU
under `auto` when there is a real one (Metal, Vulkan, DirectX 12; else every core), still a frame per core at a time
since BrushWorks plans each frame's strokes on the CPU. GPU frames match the CPU's within BrushWorks' bar
(`tests/gpu.rs`), not bit for bit, so a resumed render may mix the two.

`render`, `encode` and listening for lyrics (`analyze --model`) take turns with every other heavy job on the machine
through the [queue](../../docs/queue.md): one render at a time in the `gpu` lane, one encode in `encode`, one
recogniser in `transcribe`, first come first served, and the same render is never started twice. A render waiting its
turn says what is running; `jw queue` shows the lanes.

A render keeps every frame it finishes (each is written whole, then renamed into place), so a render that was stopped,
killed or crashed picks up where it was when the same command runs again: in the store its frames wait in
`work/<id>` until the last one is painted, and with `--no-store` the `--out` folder holds them. A frames folder holds
one film (its code and timing) at one size; frames of another are refused rather than mixed in.

`analyze` and `render` save what they make in the just-works store ([docs/store.md](../../docs/store.md)) and print
its id (`--json` adds a summary); the same command again finds it instead of making it again. `--out PATH` also
writes the file (or the frames' folder), `--no-store` only there, `--name` names it. Every file argument also
takes an id or `@name`: `encode @check --out check.mp4` encodes frames from the store.

Audio in: AAC or Opus in `.m4a`/`.mp4`, MP3, WAV, FLAC, Ogg (Vorbis, Opus) and WebM, decoded in Rust
([Symphonia](https://github.com/pdeljanov/Symphonia) with [symphonia-opus](https://crates.io/crates/symphonia-opus),
both MPL-2.0, used unmodified as dependencies).

## The timing map

`cueworks analyze` decodes the song, mixes it to mono at 16 kHz and finds:

| field | what | how |
|---|---|---|
| `beats` | every beat, following the song if it drifts | onset strength (log-mel spectral flux), tempo by autocorrelation weighted toward 120 bpm, beats by dynamic programming (Ellis 2007) |
| `tempo` | one steady grid: `bpm`, `offset`, `r` and the same per 15 s `windows` | the beats fitted by circular phase, as the old `beatfit.py`. `r` above about 0.6 is a solid lock; lower, key motion to `beats`, `onsets` and lyrics rather than the grid |
| `bars`, `meter` | the downbeats (4/4 unless `--meter`) | the beat phase with the most accent: kick and bass onsets, all onsets, and harmony changing across the beat |
| `onsets` | hits | peaks of the onset strength |
| `sections` | the song's parts, back to back, with a `label` (parts that sound alike share it) and `loudness` | self-similarity of bar-long passages of timbre and harmony, cut where a checkerboard kernel finds the most change (Foote 2000), at least four bars apart, moved to the nearest bar |
| `energy` | loudness in dBFS every 0.1 s | RMS |
| `lyrics` | each line's `text`, `start`, `end`, `matched` (how much of it was heard) and its `words: [{text, start, end}]` | below |

If the tempo comes out doubled or halved (slow ballads often read at double time), narrow it: `--bpm 60-100`.
Sections are a first cut to check by ear: the analysis finds where the sound changes, not what a verse is, so rename
and move them in the storyboard.

A film asks the map questions at time `t` (all in `cueworks-timing`, `TimingMap`): `beat_at(t)` (the beat
count, fractional), `beat_time(n)`, `beat_phase(t)`, `pulse(t, sharpness)` (1 on the beat, falling to 0),
`on_beat(t, window)`, `step(t, share, ease)` (a count that eases up by one each beat and holds),
`between_beats(t, from, to, ease)`, `bar_at(t)`, `bar_index(t)`, `section_at(t)`, `section_progress(t)`,
`energy_at(t)` (0 to 1 across the song), `loudness(t)`, `lyric_at(t)`, `onset_near(t, window)`.

### Lyrics

Give the songwriter's lyrics as text, one line per line (`[Chorus]`-style markers are skipped). With `--model`, a
Moonshine GGUF file, speechworks listens in 20 s windows with `transcribe_long`, without voice detection.
The written and heard words are aligned as two sequences. Near-miss spellings count as partial matches.
Each written word takes its match’s times in seconds. Both times are `null` for an unheard word.

A line starts at its first heard word, less one mean word duration from that phrase for each unheard leading word.
It ends at its last heard word’s end or the next line’s start, whichever comes first. A line nobody heard is placed
between its neighbours by word count and keeps `matched: 0`, so you know it is a guess. Without either `--model`
or `--transcript`, the lines are kept untimed.

The models are pinned in [../speechworks/models.lock.json](../speechworks/models.lock.json) and served by
huggingface.co; `just speechworks cli models install` downloads them into the just-works store, once for every tool. Or transcribe
the song first (`speechworks transcribe song.m4a --name song`) and pass `--transcript @song` instead of `--model`:
each `lyrics::Phrase` needs `start`, `end`, `text` and `words: [{start, end, text}]`. Singing is harder to hear
than speech. Check the lines against the song, and fix them in `timing.json`.

## A film folder

`cueworks new my-song song.m4a --lyrics lyrics.txt --title "My Song"` makes:

```
my-song/
  assets/song.m4a, assets/lyrics.txt
  timing.json          the timing map
  STORYBOARD.md        to fill in, with the sections found
  film/                the film: a Rust crate built against cueworks
    src/main.rs        loads ../timing.json into TIMING, hands the command line to cueworks::run
    src/shots.rs       the starter shots (the same as `pulse`): replace them with yours
```

A shot is `fn(r: &mut Rec, t: f64, lt: f64)`: paint the whole frame at song time `t`, `lt` seconds into the shot.
Shots start at times you choose (the starter starts one per section). The painting API is BrushWorks'
([`brushworks-paint`](../brushworks/crates/brushworks-paint)): `r.boil(key)` before each separate thing, `r.paint`,
`r.ink_line`, `r.glow`, the camera, and transitions such as `flash`, `iris` and `brush_wipe`. Every boil key and tag
must be the same from frame to frame (never put `t` in one): that is how the painter keeps a thing's brushwork steady
as it moves.

```rust
fn chorus(r: &mut Rec, t: f64, lt: f64) {
    r.boil("sky");
    r.paint("sky", &rect_pts(-60.0, -60.0, W + 120.0, H + 120.0), wash(rgb(0x1B2A5A)).no_ink());
    r.boil("hero");
    let hop = TIMING.pulse(t, 6.0);                  // on every beat
    let x = lerp(400.0, 1500.0, TIMING.section_progress(t));
    r.paint("hero", &ell_pts(x, 700.0 - 80.0 * hop, 120.0, 160.0, 32, 0.0), wash(rgb(0xD97757)));
    flash(r, 1.0 - lt / 0.4, pal::PAPER);             // the shot opens with a flash
}
```

`cueworks render my-song ...` builds the film crate (`cargo run --release` in `film/`) and renders with it.

## The pipeline

Each song becomes one finished, checked music video. It is written so a person or an agent can follow it from
song to MP4.

1. **Concept.** Listen to the whole song. What is it about, who is in it, what does it feel like? Write it down in
   a few lines before anything else.
2. **Timing.** `cueworks new my-song song.m4a --lyrics lyrics.txt [--model ...]`. Then check `timing.json` against the
   song: the tempo's `r` and its windows (a low one means drift: key that stretch to beats and lyrics, not the
   grid), the sections (rename them verse, chorus, bridge; move a boundary that is off), and the lyric lines (fix
   any with a low `matched`, and every interpolated one).
3. **Storyboard** (`STORYBOARD.md`): logline, world, colour arc, motif, cast, and a shot table keyed to sections and
   lyric times. Write it before any shot code.
4. **Cast first.** Draw the characters in a shot of their own and render a few frames of it at full size. Look at
   them and fix the designs before building scenes.
5. **Shots**, one act at a time. After each, render frames from across the act
   (`cueworks render my-song --frames a..b --size 480x270 --out my-song/out/check`) and look at every one; then
   stretches of every frame for the key motions.
6. **Render** every frame at 1920x1080: `cueworks render my-song --out my-song/out/frames --no-store` (a whole film is
   large; leave it out of the store). If it stops, run the same command again: it keeps the frames it made.
7. **Encode**: `cueworks encode my-song/out/frames --audio my-song/assets/song.m4a --out my-song/out/my-song.mp4`.
8. **Check the MP4 itself**: its length matches the song, it is H.264 + AAC at 1920x1080, and a contact sheet of
   it (`ffmpeg -i out/my-song.mp4 -vf "fps=1/5,scale=274:-1,tile=7x7" -frames:v 1 sheet.jpg`) has been looked at.
   Any black, blank or washed-out frame is either a transition or a bug.

Rules of the craft:

- Every frame is a pure function of `t`. Nothing random that is not `hash`-seeded, nothing that remembers the frame
  before.
- Things move on the beat; every shot has an event; every seam has a transition.
- No lyrics or other text on screen unless the concept asks for it.
- A colour arc across the film, and an ending that rhymes with the opening.
- Scale: main characters a quarter to half of the frame's height in acting shots. Too small is the most common
  failure.
- Variety: wide, medium and close shots; change angle and place; move the camera.
- You cannot judge a film you have not looked at. Open every frame you render to check.

## Crates

| crate | what it is |
|---|---|
| [`cueworks-timing`](crates/cueworks-timing) | audio in, timing map out: decoding, the analysis, lyric alignment, the speechworks recogniser (feature `speech`), synthetic test songs. Builds for wasm32 |
| [`cueworks`](crates/cueworks) | films as code: BrushWorks' `Film`, `Shot` and `Rec` with the timing map, the frame-exact renderer, a film's command line. Builds for wasm32 |
| [`cueworks-cli`](crates/cueworks-cli) | `cueworks` |
| [`cueworks-wasm`](crates/cueworks-wasm) | the browser binding: `analyze(bytes, options_json)` (decode and analyse a song's bytes into its timing map), `align_lyrics(timing_json, lyrics, phrases_json)` (pass the phrases with timed words from speechworks’ `await recognizer.transcribeLong(samples)` as JSON) and `render_frame(timing_json, t, width, height)` (the `pulse` film at song time `t`, as RGBA, to any song's timing). `just cueworks wasm` builds it into `pkg/` |

The starter film lives in [template/](template) and is compiled into `cueworks` as `pulse`, so CI builds and renders it.

`just cueworks check` is what CI runs: fmt, clippy (natively and for wasm32), and the tests, which analyse
synthetic songs with known beats and sections, align lyrics to made-up recogniser output, render a few frames of
`pulse` at 160x90, and encode them when ffmpeg is installed; then the browser build under Node
([tests/wasm.test.mjs](tests/wasm.test.mjs)) analyses a click track made as a WAV file back to its tempo, times
lyric lines and paints a frame of `pulse`.

## Roadmap

- **A browser studio.** The timing analysis and the film code compiled to WebAssembly (`cueworks-wasm` already
  analyses a song, times its lyrics and paints `pulse` in a browser): drop a song in, get its timing map, scrub the
  film, render frames in a worker (BrushWorks already paints in a browser, on the GPU through
  WebGPU where there is one) and encode the MP4 with WebCodecs, with no server and no ffmpeg. Lyric timing in the
  browser with speechworks' web runtime.
- **More engines.** The old pipeline's other looks as Rust engines beside BrushWorks: a pixel engine (16-bit game
  sprites and tiles) and a 3D engine for what three.js did (low-poly to lit and shaded). Each paints a frame from the
  same `Film` and timing map.
- **Better timing.** Section labels that know verse from chorus (repetition plus vocals), downbeats from a learned
  model, word times from a recogniser that reports them.
- **Several machines at once.** On one machine the queue already runs one heavy job per kind of hardware at a time
  and never a second copy of a job, and a render paints a frame per core at a time. Next: frame ranges handed to
  whichever machine is free.
- **Out of scope:** Blender. Its clay-puppet films stay in the old repository.

## Licence

MIT OR Apache-2.0, as the rest of just-works. This is a new implementation: no code came over from the old
Node and Blender pipeline or from the brush engine it used.
