// The browser build under Node: a click track made here, as a WAV file, analysed back to its tempo, lyric lines
// timed against made-up recogniser phrases, and a frame of the pulse film. Run after `just cueworks wasm`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { initSync, analyze, align_lyrics, render_frame } from "../pkg/cueworks_wasm.js";

initSync({ module: readFileSync(new URL("../pkg/cueworks_wasm_bg.wasm", import.meta.url)) });

/** A 16-bit mono WAV file: `seconds` of clicks at `bpm` (short decaying noise bursts), louder on each downbeat. */
function clickTrack(bpm, seconds, rate = 44100) {
  const n = Math.round(seconds * rate);
  const pcm = new Int16Array(n);
  let seed = 1;
  const noise = () => ((seed = (seed * 1103515245 + 12345) >>> 0) / 2 ** 32) * 2 - 1;
  for (let beat = 0; beat * 60 / bpm < seconds; beat++) {
    const start = Math.round(beat * 60 / bpm * rate);
    const gain = beat % 4 === 0 ? 0.9 : 0.5;
    for (let i = 0; i < rate * 0.03 && start + i < n; i++) {
      pcm[start + i] = Math.round(32767 * gain * noise() * Math.exp(-i / (rate * 0.006)));
    }
  }
  const wav = new DataView(new ArrayBuffer(44 + 2 * n));
  const text = (at, s) => [...s].forEach((c, i) => wav.setUint8(at + i, c.charCodeAt(0)));
  text(0, "RIFF"); wav.setUint32(4, 36 + 2 * n, true); text(8, "WAVE");
  text(12, "fmt "); wav.setUint32(16, 16, true); wav.setUint16(20, 1, true); wav.setUint16(22, 1, true);
  wav.setUint32(24, rate, true); wav.setUint32(28, 2 * rate, true);
  wav.setUint16(32, 2, true); wav.setUint16(34, 16, true);
  text(36, "data"); wav.setUint32(40, 2 * n, true);
  pcm.forEach((v, i) => wav.setInt16(44 + 2 * i, v, true));
  return new Uint8Array(wav.buffer);
}

const timing = analyze(clickTrack(120, 12), "{}");

test("analyze finds a click track's tempo and beats", () => {
  const map = JSON.parse(timing);
  assert.ok(Math.abs(map.duration - 12) < 0.05, `duration ${map.duration}`);
  assert.ok(Math.abs(map.tempo.bpm - 120) < 0.5, `tempo ${map.tempo.bpm}`);
  assert.ok(map.beats.length >= 22 && map.beats.length <= 25, `${map.beats.length} beats`);
  assert.throws(() => analyze(new Uint8Array(8), "{}"), /not an audio file/);
  assert.throws(() => analyze(clickTrack(120, 1), '{"min_bpm": 150, "max_bpm": 90}'), /tempo range/);
});

test("align_lyrics times the lines and words from a recogniser's timed words", () => {
  const timed = (text, start, step) =>
    ({ start, end: start + step * text.split(" ").length, text,
       words: text.split(" ").map((w, k) => ({ start: start + step * k, end: start + step * (k + 1), text: w })) });
  const phrases = [timed("la la la", 2, 0.5), timed("turn and turn", 6, 0.5)];
  const map = JSON.parse(align_lyrics(timing, "[Verse]\nla la la\nturn and turn\n", JSON.stringify(phrases)));
  assert.deepEqual(map.lyrics.map(l => [l.text, l.start, l.matched]), [["la la la", 2, 1], ["turn and turn", 6, 1]]);
  assert.deepEqual(map.lyrics[1].words.map(w => [w.text, w.start]), [["turn", 6], ["and", 6.5], ["turn", 7]]);
});

test("render_frame paints the pulse film to the timing", () => {
  const px = render_frame(timing, 0.25, 64, 36);
  assert.equal(px.length, 64 * 36 * 4);
  assert.ok(px.every((v, i) => i % 4 !== 3 || v === 255), "opaque");
  assert.throws(() => render_frame("{}", 0, 64, 36), /timing map/);
});
