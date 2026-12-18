//! The analysis: a log-mel spectrogram, its onset strength, tempo by autocorrelation, beats by dynamic
//! programming (Ellis 2007), a steady-tempo fit by circular phase (what beatfit.py did), downbeats by accent,
//! sections by self-similarity novelty (Foote 2000), and loudness.

use realfft::RealFftPlanner;

use crate::RATE;
use crate::map::{Curve, Section, Tempo, TimingMap, Window};

const N_FFT: usize = 1024;
const HOP: usize = 256;
const N_MELS: usize = 40;
/// Spectrogram frames per second.
const FPS: f64 = RATE as f64 / HOP as f64;
/// Mel bands centred below this carry the kick and the bass: downbeat accents.
const LOW_HZ: f64 = 200.0;
/// Loudness is sampled this often, seconds.
const ENERGY_HOP: f64 = 0.1;

/// What the caller knows about the song (in JSON, any of `{"min_bpm": 60, "max_bpm": 200, "meter": 4}`).
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// The tempo is looked for between these (as beatfit's `lo hi`); narrow them if it comes out doubled or halved.
    pub min_bpm: f64,
    pub max_bpm: f64,
    /// Beats in a bar.
    pub meter: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            min_bpm: 60.0,
            max_bpm: 200.0,
            meter: 4,
        }
    }
}

impl Options {
    /// A tempo range above 0 with its low end below its high end, and at least one beat in a bar.
    pub fn check(&self) -> Result<(), String> {
        if !(self.min_bpm > 0.0 && self.min_bpm < self.max_bpm && self.max_bpm.is_finite()) {
            return Err(format!(
                "the tempo range is {}-{} bpm: it must be above 0 and its low end below its high end",
                self.min_bpm, self.max_bpm
            ));
        }
        if self.meter == 0 {
            return Err("a bar has at least one beat".into());
        }
        Ok(())
    }
}

/// Analyse mono samples at [`RATE`] into a timing map (with no lyrics: see [`crate::lyrics::align`]).
pub fn analyze(pcm: &[f32], opts: &Options) -> TimingMap {
    let duration = pcm.len() as f64 / f64::from(RATE);
    let meter = opts.meter.max(1);
    let spec = Spectrogram::new(pcm);
    let env = spec.onset(0..N_MELS);
    let low_bands = spec.low_bands();
    let low = spec.onset(0..low_bands);

    let period = tempo_period(&env, opts);
    let beat_frames = track_beats(&env, period);
    let beats: Vec<f64> = beat_frames.iter().map(|&f| frame_time(f)).collect();
    let tempo = fit_tempo(&beats, 60.0 * FPS / period, duration);
    let first_bar = downbeat_phase(&beat_frames, &env, &low, &spec.chroma, meter as usize);
    let bars: Vec<f64> = beats
        .iter()
        .skip(first_bar)
        .step_by(meter as usize)
        .copied()
        .collect();
    let energy = loudness(pcm);
    let sections = sections(&spec, &beat_frames, &bars, &energy, duration);
    TimingMap {
        version: TimingMap::VERSION,
        duration,
        tempo,
        meter,
        beats,
        bars,
        onsets: pick_onsets(&env),
        sections,
        energy,
        lyrics: Vec::new(),
    }
}

fn frame_time(f: usize) -> f64 {
    round3(f as f64 / FPS)
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// The log-mel spectrogram (dB) and a chromagram, one frame every HOP samples, each frame centred on its time.
struct Spectrogram {
    mel: Vec<[f32; N_MELS]>,
    chroma: Vec<[f32; 12]>,
    /// Centre frequency of each mel band.
    centres: Vec<f64>,
}

impl Spectrogram {
    fn new(pcm: &[f32]) -> Spectrogram {
        let n_frames = pcm.len() / HOP + 1;
        let half = N_FFT / 2;
        let window: Vec<f32> = (0..N_FFT)
            .map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / N_FFT as f64).cos()) as f32)
            .collect();
        let (filters, centres) = mel_filters();
        let pitch_class: Vec<Option<usize>> = (0..=half)
            .map(|k| {
                let f = k as f64 * f64::from(RATE) / N_FFT as f64;
                (60.0..4000.0).contains(&f).then(|| {
                    ((12.0 * (f / 440.0).log2() + 69.0).round() as i64).rem_euclid(12) as usize
                })
            })
            .collect();
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(N_FFT);
        let mut input = fft.make_input_vec();
        let mut output = fft.make_output_vec();
        let mut mel = Vec::with_capacity(n_frames);
        let mut chroma = Vec::with_capacity(n_frames);
        let mut power = vec![0f32; half + 1];
        for t in 0..n_frames {
            let start = (t * HOP) as i64 - half as i64;
            for (i, v) in input.iter_mut().enumerate() {
                let j = start + i as i64;
                let s = if j >= 0 && (j as usize) < pcm.len() {
                    pcm[j as usize]
                } else {
                    0.0
                };
                *v = s * window[i];
            }
            // the lengths are the planner's own, so this cannot fail
            let _ = fft.process(&mut input, &mut output);
            for (p, c) in power.iter_mut().zip(&output) {
                *p = c.norm_sqr();
            }
            let mut m = [0f32; N_MELS];
            for (b, f) in filters.iter().enumerate() {
                let e: f32 = f.iter().map(|&(k, w)| power[k] * w).sum();
                m[b] = 10.0 * e.max(1e-10).log10();
            }
            mel.push(m);
            let mut c = [0f32; 12];
            for (k, pc) in pitch_class.iter().enumerate() {
                if let Some(pc) = pc {
                    c[*pc] += power[k].sqrt();
                }
            }
            let norm = c.iter().map(|v| v * v).sum::<f32>().sqrt();
            if norm > 1e-6 {
                c.iter_mut().for_each(|v| *v /= norm);
            }
            chroma.push(c);
        }
        // 80 dB of range under the loudest band, as librosa's power_to_db(top_db=80)
        let top = mel
            .iter()
            .flat_map(|m| m.iter())
            .fold(f32::MIN, |a, &b| a.max(b));
        for m in &mut mel {
            m.iter_mut().for_each(|v| *v = v.max(top - 80.0));
        }
        Spectrogram {
            mel,
            chroma,
            centres,
        }
    }

    fn low_bands(&self) -> usize {
        self.centres.iter().filter(|&&c| c < LOW_HZ).count().max(1)
    }

    /// Onset strength: the mean rise in dB over the given bands from one frame to the next.
    fn onset(&self, bands: std::ops::Range<usize>) -> Vec<f32> {
        let n = bands.len().max(1) as f32;
        // the first frame has nothing before it to rise from
        std::iter::once(0.0)
            .chain(self.mel.windows(2).map(|w| {
                bands
                    .clone()
                    .map(|b| (w[1][b] - w[0][b]).max(0.0))
                    .sum::<f32>()
                    / n
            }))
            .take(self.mel.len())
            .collect()
    }
}

/// Triangular mel filters from 30 Hz to 8 kHz (sparse: bin and weight), and their centre frequencies.
fn mel_filters() -> (Vec<Vec<(usize, f32)>>, Vec<f64>) {
    let mel = |f: f64| 2595.0 * (1.0 + f / 700.0).log10();
    let hz = |m: f64| 700.0 * (10f64.powf(m / 2595.0) - 1.0);
    let (lo, hi) = (mel(30.0), mel(f64::from(RATE) / 2.0));
    let edges: Vec<f64> = (0..N_MELS + 2)
        .map(|i| hz(lo + (hi - lo) * i as f64 / (N_MELS + 1) as f64))
        .collect();
    let bin_hz = f64::from(RATE) / N_FFT as f64;
    let filters = (0..N_MELS)
        .map(|b| {
            let (l, c, r) = (edges[b], edges[b + 1], edges[b + 2]);
            let mut f: Vec<(usize, f32)> = (0..=N_FFT / 2)
                .filter_map(|k| {
                    let x = k as f64 * bin_hz;
                    let w = if x <= l || x >= r {
                        0.0
                    } else if x <= c {
                        (x - l) / (c - l)
                    } else {
                        (r - x) / (r - c)
                    };
                    (w > 0.0).then_some((k, w as f32))
                })
                .collect();
            if f.is_empty() {
                // a band narrower than one bin takes its nearest bin
                f.push((((c / bin_hz).round() as usize).min(N_FFT / 2), 1.0));
            }
            f
        })
        .collect();
    (filters, edges[1..=N_MELS].to_vec())
}

/// The beat period in frames: the autocorrelation peak of the onset strength, weighted toward 120 bpm (a
/// log-normal prior one octave wide), refined between frames.
fn tempo_period(env: &[f32], opts: &Options) -> f64 {
    let n = env.len();
    let mean = env.iter().sum::<f32>() / n.max(1) as f32;
    let x: Vec<f64> = env.iter().map(|&v| f64::from(v - mean)).collect();
    let lo = ((60.0 * FPS / opts.max_bpm.max(1.0)).floor() as usize).max(1);
    let hi = (60.0 * FPS / opts.min_bpm.max(1.0)).ceil() as usize;
    if n < hi + 2 {
        return 60.0 * FPS / 120.0;
    }
    let ac = |lag: usize| -> f64 {
        x[..n - lag]
            .iter()
            .zip(&x[lag..])
            .map(|(a, b)| a * b)
            .sum::<f64>()
            / (n - lag) as f64
    };
    let acs: Vec<f64> = (lo - 1..=hi + 1).map(ac).collect();
    let weight = |lag: f64| {
        let bpm = 60.0 * FPS / lag;
        (-0.5 * (bpm / 120.0).log2().powi(2)).exp()
    };
    let best = (lo..=hi)
        .max_by(|&a, &b| {
            (acs[a - lo + 1] * weight(a as f64)).total_cmp(&(acs[b - lo + 1] * weight(b as f64)))
        })
        .unwrap_or(lo);
    // parabola through the peak and its neighbours
    let (a, b, c) = (acs[best - lo], acs[best - lo + 1], acs[best - lo + 2]);
    let d = a - 2.0 * b + c;
    let shift = if d < 0.0 {
        (0.5 * (a - c) / d).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    best as f64 + shift
}

/// Beats by dynamic programming: each beat is an onset peak about one period after the one before.
fn track_beats(env: &[f32], period: f64) -> Vec<usize> {
    let n = env.len();
    let mean = env.iter().map(|&v| f64::from(v)).sum::<f64>() / n.max(1) as f64;
    let sd = (env
        .iter()
        .map(|&v| (f64::from(v) - mean).powi(2))
        .sum::<f64>()
        / n.max(1) as f64)
        .sqrt();
    if n < 4 || sd < 1e-9 {
        return Vec::new();
    }
    // the onset strength smoothed by a Gaussian 1/32 of a period wide
    let half = period.round() as i64;
    let kernel: Vec<f64> = (-half..=half)
        .map(|k| (-0.5 * (k as f64 * 32.0 / period).powi(2)).exp())
        .collect();
    let local: Vec<f64> = (0..n as i64)
        .map(|i| {
            kernel
                .iter()
                .enumerate()
                .filter_map(|(j, w)| {
                    let k = i + j as i64 - half;
                    (0..n as i64)
                        .contains(&k)
                        .then(|| w * f64::from(env[k as usize]) / sd)
                })
                .sum()
        })
        .collect();
    const TIGHTNESS: f64 = 100.0;
    let (near, far) = (
        (period / 2.0).round() as usize,
        (2.0 * period).round() as usize,
    );
    let mut score = vec![0f64; n];
    let mut back: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        // the beat before is between half a period and two periods back
        let best = (i.saturating_sub(far)..(i + 1).saturating_sub(near.max(1)))
            .map(|p| {
                let gap = ((i - p) as f64 / period).ln();
                (score[p] - TIGHTNESS * gap * gap, p)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((s, p)) if s > 0.0 => {
                score[i] = local[i] + s;
                back[i] = Some(p);
            }
            _ => score[i] = local[i],
        }
    }
    // the last beat: the last local maximum of the score that reaches half the median maximum
    let maxima: Vec<usize> = (1..n.saturating_sub(1))
        .filter(|&i| score[i] >= score[i - 1] && score[i] >= score[i + 1])
        .collect();
    let mut heights: Vec<f64> = maxima.iter().map(|&i| score[i]).collect();
    heights.sort_by(f64::total_cmp);
    let Some(&median) = heights.get(heights.len() / 2) else {
        return Vec::new();
    };
    let Some(mut at) = maxima
        .iter()
        .rev()
        .copied()
        .find(|&i| score[i] >= 0.5 * median)
    else {
        return Vec::new();
    };
    let mut beats = vec![at];
    while let Some(p) = back[at] {
        beats.push(p);
        at = p;
    }
    beats.reverse();
    // drop weak beats at the ends (fade-ins and fade-outs)
    let rms = (beats.iter().map(|&b| local[b] * local[b]).sum::<f64>() / beats.len() as f64).sqrt();
    let strong = |b: &usize| local[*b] >= 0.5 * rms;
    let first = beats.iter().position(strong).unwrap_or(0);
    let last = beats.iter().rposition(strong).unwrap_or(beats.len() - 1);
    beats[first..=last].to_vec()
}

/// One steady tempo near `bpm` for the beats, by circular phase (beatfit.py): every beat wrapped onto one period;
/// the tightest cluster (mean resultant length R) wins.
fn fit_tempo(beats: &[f64], bpm: f64, duration: f64) -> Tempo {
    let resultant = |ts: &[f64], bpm: f64| -> (f64, f64) {
        let p = 60.0 / bpm;
        let (mut c, mut s) = (0.0, 0.0);
        for t in ts {
            let a = std::f64::consts::TAU * t / p;
            c += a.cos();
            s += a.sin();
        }
        let n = ts.len().max(1) as f64;
        let (c, s) = (c / n, s / n);
        let phase = (s.atan2(c) / std::f64::consts::TAU).rem_euclid(1.0) * p;
        ((c * c + s * s).sqrt(), phase)
    };
    if beats.len() < 2 || !bpm.is_finite() {
        return Tempo {
            bpm: round2(bpm),
            ..Tempo::default()
        };
    }
    let (mut best_r, mut best_bpm, mut best_off) = (-1.0, bpm, 0.0);
    let steps = 800;
    for i in 0..=steps {
        let b = bpm * (0.96 + 0.08 * f64::from(i) / f64::from(steps));
        let (r, off) = resultant(beats, b);
        if r > best_r {
            (best_r, best_bpm, best_off) = (r, b, off);
        }
    }
    let windows = (0..(duration / 15.0).ceil() as usize)
        .filter_map(|w| {
            let w0 = 15.0 * w as f64;
            let seg: Vec<f64> = beats
                .iter()
                .copied()
                .filter(|t| (w0..w0 + 15.0).contains(t))
                .collect();
            (seg.len() > 8).then(|| {
                let (r, phase) = resultant(&seg, best_bpm);
                Window {
                    t: w0,
                    r: round3(r),
                    phase: round3(phase),
                }
            })
        })
        .collect();
    Tempo {
        bpm: round2(best_bpm),
        offset: round3(best_off),
        r: round3(best_r),
        windows,
    }
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// Which beat (0 to meter - 1) starts the first bar: the phase whose beats carry the most accent (low-band
/// onsets, all onsets, and harmony changing across the beat, since chords change on the bar).
fn downbeat_phase(
    beats: &[usize],
    env: &[f32],
    low: &[f32],
    chroma: &[[f32; 12]],
    meter: usize,
) -> usize {
    if beats.len() < 2 * meter || meter == 1 {
        return 0;
    }
    let peak = |x: &[f32], f: usize| -> f64 {
        let (a, b) = (f.saturating_sub(2), (f + 3).min(x.len()));
        f64::from(x[a..b].iter().fold(0f32, |m, &v| m.max(v)))
    };
    let mean_chroma = |a: usize, b: usize| -> [f32; 12] {
        let mut c = [0f32; 12];
        for f in &chroma[a.min(chroma.len())..b.min(chroma.len())] {
            c.iter_mut().zip(f).for_each(|(c, v)| *c += v);
        }
        c
    };
    let change: Vec<f64> = (0..beats.len())
        .map(|i| {
            let prev = if i > 0 { beats[i - 1] } else { 0 };
            let next = beats.get(i + 1).copied().unwrap_or(chroma.len());
            let (a, b) = (mean_chroma(prev, beats[i]), mean_chroma(beats[i], next));
            1.0 - cosine(&a, &b)
        })
        .collect();
    let norm = |v: Vec<f64>| -> Vec<f64> {
        let m = v.iter().sum::<f64>() / v.len() as f64;
        if m > 1e-12 {
            v.iter().map(|x| x / m).collect()
        } else {
            vec![0.0; v.len()]
        }
    };
    let lows = norm(beats.iter().map(|&f| peak(low, f)).collect());
    let alls = norm(beats.iter().map(|&f| peak(env, f)).collect());
    let changes = norm(change);
    let accent: Vec<f64> = (0..beats.len())
        .map(|i| lows[i] + 0.5 * alls[i] + changes[i])
        .collect();
    (0..meter)
        .max_by(|&a, &b| {
            let mean = |k: usize| {
                let v: Vec<f64> = accent.iter().skip(k).step_by(meter).copied().collect();
                v.iter().sum::<f64>() / v.len().max(1) as f64
            };
            mean(a).total_cmp(&mean(b))
        })
        .unwrap_or(0)
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| f64::from(x * y)).sum();
    let na: f64 = a.iter().map(|x| f64::from(x * x)).sum::<f64>().sqrt();
    let nb: f64 = b.iter().map(|x| f64::from(x * x)).sum::<f64>().sqrt();
    if na < 1e-9 || nb < 1e-9 {
        1.0
    } else {
        dot / (na * nb)
    }
}

/// Onset peaks: local maxima above their neighbourhood's mean, at least 80 ms apart.
fn pick_onsets(env: &[f32]) -> Vec<f64> {
    let top = env.iter().fold(0f32, |a, &b| a.max(b));
    if top <= 0.0 {
        return Vec::new();
    }
    let x: Vec<f32> = env.iter().map(|v| v / top).collect();
    let (pre_max, post_max, pre_avg, post_avg, delta, wait) = (3, 3, 10, 10, 0.07, 5);
    let mut out = Vec::new();
    let mut last: Option<usize> = None;
    for i in 0..x.len() {
        let w = &x[i.saturating_sub(pre_max)..(i + post_max + 1).min(x.len())];
        if x[i] < w.iter().fold(0f32, |a, &b| a.max(b)) {
            continue;
        }
        let a = &x[i.saturating_sub(pre_avg)..(i + post_avg + 1).min(x.len())];
        let avg = a.iter().sum::<f32>() / a.len() as f32;
        if x[i] < avg + delta || last.is_some_and(|l| i - l <= wait) {
            continue;
        }
        out.push(frame_time(i));
        last = Some(i);
    }
    out
}

/// RMS loudness in dBFS every ENERGY_HOP seconds (floored at -90).
fn loudness(pcm: &[f32]) -> Curve {
    let hop = (ENERGY_HOP * f64::from(RATE)) as usize;
    let values = pcm
        .chunks(hop)
        .map(|c| {
            let ms = c.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>() / c.len() as f64;
            let db = (10.0 * ms.max(1e-9).log10()).max(-90.0);
            ((db * 10.0).round() / 10.0) as f32
        })
        .collect();
    Curve {
        hop: ENERGY_HOP,
        values,
    }
}

/// The song's parts: boundaries where the self-similarity of its sound changes most (a checkerboard kernel
/// slid along the diagonal), at least four bars apart and moved to the nearest bar; parts that sound alike
/// share a label.
fn sections(
    spec: &Spectrogram,
    beats: &[usize],
    bars: &[f64],
    energy: &Curve,
    duration: f64,
) -> Vec<Section> {
    let n_frames = spec.mel.len();
    // the units the song is cut into: beats when there are enough, else half seconds
    let mut edges: Vec<usize> = if beats.len() >= 32 {
        beats.to_vec()
    } else {
        (0..n_frames).step_by((FPS / 2.0) as usize).collect()
    };
    if edges.first() != Some(&0) {
        edges.insert(0, 0);
    }
    edges.push(n_frames);
    edges.dedup();
    let units: Vec<(usize, usize)> = edges
        .windows(2)
        .map(|w| (w[0], w[1]))
        .filter(|(a, b)| b > a)
        .collect();
    let whole = |label: &str| Section {
        label: label.into(),
        start: 0.0,
        end: round3(duration),
        loudness: mean_loudness(energy, 0.0, duration),
    };
    // a section is at least 16 units (four bars of beats, or 8 s)
    const MIN_LEN: usize = 16;
    const HALF: usize = 8;
    // each unit is heard with the three after it (a bar of beats), so the comparison is of passages, not hits
    const SPAN: usize = 4;
    if units.len() < 2 * MIN_LEN {
        return vec![whole("A")];
    }
    let single = unit_features(spec, &units);
    let n = single.len();
    let feats: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            (0..SPAN)
                .flat_map(|k| single[(i + k).min(n - 1)].iter().copied())
                .collect()
        })
        .collect();
    let sim: Vec<Vec<f64>> = (0..n)
        .map(|i| (0..n).map(|j| correlation(&feats[i], &feats[j])).collect())
        .collect();
    let novelty: Vec<f64> = (0..n)
        .map(|i| {
            let mut s = 0.0;
            for a in -(HALF as i64)..HALF as i64 {
                for b in -(HALF as i64)..HALF as i64 {
                    let (x, y) = (i as i64 + a, i as i64 + b);
                    if x < 0 || y < 0 || x >= n as i64 || y >= n as i64 {
                        continue;
                    }
                    let sign = if (a < 0) == (b < 0) { 1.0 } else { -1.0 };
                    let g = (-0.5 * ((a as f64 + 0.5).powi(2) + (b as f64 + 0.5).powi(2))
                        / (HALF as f64 / 2.0).powi(2))
                    .exp();
                    s += sign * g * sim[x as usize][y as usize];
                }
            }
            s
        })
        .collect();
    let mean = novelty.iter().sum::<f64>() / n as f64;
    let sd = (novelty.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n as f64).sqrt();
    let mut peaks: Vec<usize> = (HALF..n - HALF)
        .filter(|&i| {
            novelty[i] > mean + 0.5 * sd
                && novelty[i - HALF..=i + HALF]
                    .iter()
                    .all(|&v| v <= novelty[i])
        })
        .collect();
    peaks.sort_by(|&a, &b| novelty[b].total_cmp(&novelty[a]));
    let mut cuts: Vec<usize> = Vec::new();
    for p in peaks {
        if cuts.iter().all(|&c| c.abs_diff(p) >= MIN_LEN)
            && p >= MIN_LEN / 2
            && n - p >= MIN_LEN / 2
        {
            cuts.push(p);
        }
    }
    cuts.sort_unstable();
    let snap = |t: f64| -> f64 {
        bars.iter()
            .copied()
            .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
            .filter(|b| (b - t).abs() < 1.0)
            .unwrap_or(t)
    };
    let mut bounds: Vec<(f64, usize)> = vec![(0.0, 0)];
    for &c in &cuts {
        let t = round3(snap(units[c].0 as f64 / FPS));
        if t > bounds.last().map_or(0.0, |b| b.0) {
            bounds.push((t, c));
        }
    }
    bounds.push((round3(duration), n));
    let mut labels: Vec<(String, Vec<f64>)> = Vec::new();
    bounds
        .windows(2)
        .map(|w| {
            let ((start, a), (end, b)) = (w[0], w[1]);
            let mut centroid = vec![0.0; feats[0].len()];
            for f in &feats[a..b.max(a + 1).min(n)] {
                centroid.iter_mut().zip(f).for_each(|(c, v)| *c += v);
            }
            let label = match labels
                .iter()
                .map(|(l, c)| (l, correlation(c, &centroid)))
                .max_by(|x, y| x.1.total_cmp(&y.1))
            {
                Some((l, r)) if r > 0.6 => l.clone(),
                _ => {
                    let l = letter(labels.len());
                    labels.push((l.clone(), centroid));
                    l
                }
            };
            Section {
                label,
                start,
                end,
                loudness: mean_loudness(energy, start, end),
            }
        })
        .collect()
}

/// A, B ... Z, then A2 ...
fn letter(i: usize) -> String {
    let c = char::from(b'A' + (i % 26) as u8);
    if i < 26 {
        c.to_string()
    } else {
        format!("{c}{}", i / 26 + 1)
    }
}

/// Each unit's sound: its mean log-mel spectrum and chroma, each dimension standardised over the song, the two
/// halves weighted alike.
fn unit_features(spec: &Spectrogram, units: &[(usize, usize)]) -> Vec<Vec<f64>> {
    let raw: Vec<Vec<f64>> = units
        .iter()
        .map(|&(a, b)| {
            let n = (b - a) as f64;
            let mut v = vec![0.0; N_MELS + 12];
            for f in a..b {
                for (k, m) in spec.mel[f].iter().enumerate() {
                    v[k] += f64::from(*m) / n;
                }
                for (k, c) in spec.chroma[f].iter().enumerate() {
                    v[N_MELS + k] += f64::from(*c) / n;
                }
            }
            v
        })
        .collect();
    let dims = N_MELS + 12;
    let n = raw.len() as f64;
    let mut out = raw.clone();
    for d in 0..dims {
        let mean = raw.iter().map(|v| v[d]).sum::<f64>() / n;
        let sd = (raw.iter().map(|v| (v[d] - mean).powi(2)).sum::<f64>() / n).sqrt();
        let weight = if d < N_MELS {
            1.0 / (N_MELS as f64).sqrt()
        } else {
            1.0 / 12f64.sqrt()
        };
        for (o, r) in out.iter_mut().zip(&raw) {
            o[d] = if sd > 1e-9 {
                (r[d] - mean) / sd * weight
            } else {
                0.0
            };
        }
    }
    out
}

/// Pearson correlation of two vectors (0 when either is flat).
fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma).powi(2);
        bb += (y - mb).powi(2);
    }
    if aa < 1e-12 || bb < 1e-12 {
        0.0
    } else {
        ab / (aa * bb).sqrt()
    }
}

/// Mean loudness (of the power, in dB) from a to b.
fn mean_loudness(energy: &Curve, a: f64, b: f64) -> f64 {
    let (i, j) = (
        (a / energy.hop) as usize,
        ((b / energy.hop).ceil() as usize).min(energy.values.len()),
    );
    let v = &energy.values[i.min(j)..j];
    if v.is_empty() {
        return -90.0;
    }
    let p = v
        .iter()
        .map(|&d| 10f64.powf(f64::from(d) / 10.0))
        .sum::<f64>()
        / v.len() as f64;
    round2(10.0 * p.log10())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{self, Part};

    #[test]
    fn click_track_beats_tempo_and_bars() {
        for bpm in [90.0, 120.0, 140.0] {
            let pcm = synth::song(bpm, &[Part::A], 24.0, 0.25, 1);
            let map = analyze(&pcm, &Options::default());
            assert!((map.tempo.bpm - bpm).abs() < 0.5, "{bpm}: {:?}", map.tempo);
            assert!(map.tempo.r > 0.95, "{:?}", map.tempo);
            let period = 60.0 / bpm;
            // every beat sits on a click, within 30 ms
            for b in &map.beats {
                let k = ((b - 0.25) / period).round();
                assert!((b - (0.25 + k * period)).abs() < 0.03, "{bpm}: beat at {b}");
            }
            assert!(
                map.beats.len() as f64 >= 24.0 / period - 3.0,
                "{}",
                map.beats.len()
            );
            // the accented click opens each bar
            for t in &map.bars {
                let k = ((t - 0.25) / period).round() as i64;
                assert_eq!(k % 4, 0, "{bpm}: bar at {t}");
            }
            assert!(map.onsets.len() >= map.beats.len());
        }
    }

    #[test]
    fn sections_follow_the_sound_and_repeat_labels() {
        let pcm = synth::song(120.0, &[Part::A, Part::B, Part::A], 16.0, 0.0, 2);
        let map = analyze(&pcm, &Options::default());
        let labels: Vec<&str> = map.sections.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["A", "B", "A"], "{:?}", map.sections);
        for (s, want) in map.sections.iter().zip([0.0, 16.0, 32.0]) {
            assert!((s.start - want).abs() <= 0.5, "{:?}", map.sections);
        }
        assert_eq!(map.sections.last().map(|s| s.end), Some(48.0));
        // B is louder
        assert!(map.sections[1].loudness > map.sections[0].loudness + 2.0);
        assert!(map.energy_at(20.0) > map.energy_at(5.0));
    }

    #[test]
    fn silence_and_tiny_input_do_not_panic() {
        for pcm in [vec![0.0; 16_000 * 3], vec![0.1; 10], Vec::new()] {
            let map = analyze(&pcm, &Options::default());
            assert!(map.beats.is_empty());
            assert_eq!(map.sections.len(), 1);
        }
    }
}
