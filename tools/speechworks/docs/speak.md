# Long-form speech

`speechworks speak` reads text of any length aloud into one WAV: a paragraph, a chapter or a script, in one steady
voice, with natural phrasing, even pauses and pronunciations you can fix. Everything runs locally, natively or in
the browser (`Speaker` in `speechworks-wasm`). The engine is [Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M)
in Rust, with misaki's English pronunciation dictionaries; all are Apache-2.0 (see `THIRD_PARTY_NOTICES.md`).

```sh
speechworks speak chapter.txt                       # writes chapter.wav
echo "Hello there." | speechworks speak - -o hi.wav # stdin
speechworks speak chapter.txt --plan                # the chunks and phonemes it would speak; no audio
speechworks speak chapter.txt --json                # the WAV, plus every chunk's and word's start and end
```

## First use

The files are pinned in `speak.lock.json` by revision, size and SHA-256 and downloaded into the just-works store's
cache of pinned downloads (`~/.just-works/cache`, see docs/store.md) the first time they are needed: the model (327 MB), the two
dictionaries (6 MB), the guesser for unknown words (3 MB) and only the voices you use (0.5 MB each). Later runs work
offline.

## Writing text that sounds right

Write as you would for a reader. The planner does the rest:

- **Paragraphs** (a blank line between them) get a longer pause (`--paragraph-pause-ms`, 800 by default).
- **Sentences** get `--sentence-pause-ms` (350). A line with no closing punctuation, such as a heading, ends a
  sentence too.
- **Long sentences** are split at their best clause boundary (`;` `:` before `,` `—` before a conjunction), near
  the middle, and keep their punctuation so the voice stays mid-thought; `--clause-pause-ms` (120) sits between
  the parts. `--max-phonemes` (300) sets how long a part may be.
- **Very short sentences** ("Yes." "Right.") join the next one, so they don't sound clipped.
- **Your own pauses:** `[pause]` (half a second), `[pause 2s]`, `[pause 400ms]`.
- **Numbers, money, times and abbreviations** are read as words: `$5.50`, `3:05`, `1984` (a year), `2nd`, `50%`,
  `Dr.`, `e.g.`, `vs.`

Every chunk is spoken with the same voice, speed and noise seed, and the voice's timbre is held steady however
short a chunk is. Chunks are trimmed of their own silence, matched in level and joined with the planned pauses, so
the result sounds like one take. The same text, voice and `--seed` always give the same audio.

## Pronunciation

Words come from misaki's dictionaries (over 180,000 American English entries, with the right reading of
heteronyms like *read*, *lead* and *wind* from the sentence around them). Words in neither dictionary are guessed
by a small model, and both `--plan` and every run list them:

```
Not in the dictionaries (add them to a --lexicon file if they sound wrong):
  nginx /ˈɛnʤɪŋks/ (guessed)
```

Fix a word in one of two ways.

**Inline**, for one place in the text: write the word as a link to its pronunciation between slashes.

```
[Kokoro](/kəˈkɔɹoʊ/) is open source. Say [nginx](/ˈɛnʤɪnˈɛks/) carefully.
```

**A lexicon file**, for every occurrence: one word and its pronunciation per line. Blank lines and lines starting
with `#` are ignored; the slashes are optional. A word matches exactly first, then lower-cased.

```
# names.txt
Kokoro    /kəˈkɔɹoʊ/
nginx     /ˈɛnʤɪnˈɛks/
Kaai      /kaˈaɪ/
```

```sh
speechworks speak notes.txt --lexicon names.txt --lexicon product-terms.txt
```

Pronunciations are standard **IPA** or misaki's own phoneme letters; IPA is converted (`tʃ`→`ʧ`, `dʒ`→`ʤ`,
`eɪ`→`A`, `aɪ`→`I`, `aʊ`→`W`, `ɔɪ`→`Y`, `oʊ`→`O`, `ɚ`→`əɹ`, `r`→`ɹ`; length marks and tie bars are dropped). A
symbol the model cannot say is an error that names it, never silently dropped. Mark stress with `ˈ` (primary)
before the stressed syllable's vowel or onset and `ˌ` (secondary); an apostrophe works for `ˈ`. Useful symbols:

| Sound | IPA | Example |
|---|---|---|
| a in *father* | ɑ | /ˈfɑðəɹ/ |
| a in *cat* | æ | /kæt/ |
| u in *cup* | ʌ | /kʌp/ |
| a in *about* | ə | /əˈbWt/ |
| e in *bed* | ɛ | /bɛd/ |
| ee in *see* | i | /si/ |
| i in *sit* | ɪ | /sɪt/ |
| oo in *food* | u | /fud/ |
| oo in *good* | ʊ | /ɡʊd/ |
| aw in *law* | ɔ | /lɔ/ |
| ur in *bird* | ɜɹ | /bɜɹd/ |
| th in *thin* / *this* | θ / ð | /θɪn/ /ðɪs/ |
| sh / zh | ʃ / ʒ | /ʃi/ /ˈvɪʒən/ |
| ng in *sing* | ŋ | /sɪŋ/ |
| ch / j | ʧ / ʤ | /ʧɪp/ /ʤʌʤ/ |

To hear how a word comes out before rendering a whole document, put it in a short file and run `--plan`, or
render just that sentence.

## Voices

`--voice` takes a name, or a mix that blends voices by weight: `--voice af_heart:0.7,am_michael:0.3`.
`af_heart` is the default and the best-rated; `af_bella`, `af_nicole`, `am_michael`, `am_fenrir` and `am_puck` are
also strong. The first letter is the accent (a: American, b: British) and the second the gender. All 28 English
voices of Kokoro v1.0 are pinned; an unknown name lists them. The pronunciation dictionaries are
American English, so British voices keep their timbre but say words the American way.

`--speed` changes the pace (1 is natural; 0.9 is a good audiobook pace, 1.15 brisk).

## Timings

`--json` prints, for every chunk, its text, phonemes, start and end in seconds, and for every word its start and
end: enough for captions, karaoke-style highlighting or cutting the recording. Word times come from the model's own
phoneme durations.

## Device selection

The CLI's `--device` and the last argument to `loadSpeaker` use the same choices as transcription.
With `auto` (the CLI default), Kokoro runs the vocoder on an available GPU and everything else on the CPU.
If the GPU fails, synthesis continues on the CPU from the affected chunk onward. Use `gpu` to surface
GPU errors or `cpu` to skip the GPU. A chunk too large for GPU memory runs on the CPU without changing
the selected device. Check `speaker.device()` after synthesis to see whether a fallback occurred.

Before its first chunk the GPU has to open, compile Kokoro's kernels and take the decoder's weights, so for a short
text the CPU finishes first. On an M2 Max the whole `speak` command (model loading included) ties at 55 phonemes
(0.77 s), so the CLI's `auto` speaks texts of fewer than 55 phonemes, about one short sentence, on the CPU and says
so. Above that the GPU wins: 0.86 s against 0.98 s at 93 phonemes, 1.0 s against 1.4 s for 11 s of speech, 1.9 s
against 3.4 s for 35 s. A speaker in the browser pays that start-up once and then speaks every text, so there `auto`
always uses the GPU.

## In the browser

```js
import init, { loadSpeaker } from './speechworks_web.js';
await init();
const speaker = await loadSpeaker(modelBytes, goldBytes, silverBytes, fallbackBytes, 'auto'); // from speak.lock.json
speaker.addVoice('af_heart', voiceBytes);
speaker.addLexicon('Kokoro /kəˈkɔɹoʊ/');
const spoken = await speaker.speak(text, 'af_heart', { speed: 1, sentence_pause_ms: 350 });
const wav = new Blob([spoken.wav()], { type: 'audio/wav' });
console.log(speaker.device(), spoken.timings, spoken.unsure);
```

Run it in a worker: on one core, speaking takes a little less time than the audio it makes. `speaker.plan(text)` returns
the chunks and unsure words without speaking. The options are the same as the command line's, in snake case.

## Limits

- English (American pronunciation) only, for now.
- Speed: natively, 47 s of audio takes about 4 s on an Apple M2 Max, where the matrix products run on Accelerate as
  PyTorch's do (PyTorch: about 5 s). Elsewhere they are pure Rust on every core (about 7 s on the same machine without
  Accelerate). The browser build is single-threaded; natively on one M2 Max core the same text takes about 37 s.
- The model file is 327 MB in fp32.
