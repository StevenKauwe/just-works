//! The timing map: what the analysis found, and the questions a film asks of it at song time t.

use serde::{Deserialize, Serialize};

/// Everything a film needs to keep time with its song. Times are seconds from the start of the audio.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TimingMap {
    /// The format of this file; [`TimingMap::VERSION`].
    pub version: u32,
    /// The song's length.
    pub duration: f64,
    /// One steady tempo fitted to the beats, and how well it holds window by window.
    pub tempo: Tempo,
    /// Beats in a bar (4 unless the caller said otherwise).
    pub meter: u32,
    /// Every beat, in order. The spacing follows the song, so it may drift from the steady tempo.
    pub beats: Vec<f64>,
    /// The first beat of each bar (the downbeats), in order.
    pub bars: Vec<f64>,
    /// Note and drum onsets: hits to key motion to.
    pub onsets: Vec<f64>,
    /// The song's parts, back to back from 0 to `duration`. Parts that sound alike share a label (A, B, C ...).
    pub sections: Vec<Section>,
    /// Loudness in dBFS, every `hop` seconds.
    pub energy: Curve,
    /// The lyric lines, in order, with their times when they could be found.
    pub lyrics: Vec<LyricLine>,
}

/// A steady tempo, as `beatfit` fitted it: a beat every `60 / bpm` s, the first at `offset`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tempo {
    pub bpm: f64,
    /// The first beat of the grid, within one beat of 0.
    pub offset: f64,
    /// How tightly the beats sit on the grid, 0 to 1. Above about 0.6 the song keeps one tempo; lower, it drifts
    /// (or the tracker was unsure): key hits to `beats`, `onsets` and the lyrics rather than the grid.
    pub r: f64,
    /// The same fit window by window (15 s each), so drift shows.
    pub windows: Vec<Window>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// Window start, seconds.
    pub t: f64,
    pub r: f64,
    /// Where the beats fall within one beat period in this window, seconds.
    pub phase: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Section {
    /// Parts that sound alike share a label: A, B, A, C ... (a chorus that comes back keeps its letter).
    pub label: String,
    pub start: f64,
    pub end: f64,
    /// Mean loudness, dBFS.
    pub loudness: f64,
}

/// Values sampled every `hop` seconds from 0.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub hop: f64,
    pub values: Vec<f32>,
}

impl Curve {
    /// Linear interpolation at t (held at the ends).
    pub fn at(&self, t: f64) -> f64 {
        let n = self.values.len();
        if n == 0 || self.hop <= 0.0 {
            return 0.0;
        }
        let x = (t / self.hop).clamp(0.0, (n - 1) as f64);
        let i = x.floor() as usize;
        let j = (i + 1).min(n - 1);
        let k = x - i as f64;
        f64::from(self.values[i]) * (1.0 - k) + f64::from(self.values[j]) * k
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    pub text: String,
    /// When the line starts, if it was found in the audio (or placed between found lines).
    pub start: Option<f64>,
    pub end: Option<f64>,
    /// Share of the line's words heard in the recognised phrases, 0 to 1. 0 with a time means the time was
    /// interpolated between its neighbours: a guess to check.
    pub matched: f64,
    /// The line's words as written, each timed when it was heard.
    pub words: Vec<LyricWord>,
}

/// A word of a lyric line, as written, and when it was sung if it was heard.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LyricWord {
    pub text: String,
    pub start: Option<f64>,
    pub end: Option<f64>,
}

impl TimingMap {
    pub const VERSION: u32 = 2;

    pub fn from_json(s: &str) -> Result<TimingMap, String> {
        let map: TimingMap = serde_json::from_str(s).map_err(|e| format!("timing map: {e}"))?;
        if map.version != Self::VERSION {
            return Err(format!(
                "timing map version {} (this build reads {})",
                map.version,
                Self::VERSION
            ));
        }
        Ok(map)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The beat count at t, fractional: 3.5 is halfway from the fourth beat to the fifth (beats count from 0).
    /// Between tracked beats it follows them; before the first and after the last it carries on at the
    /// neighbouring spacing. With no beats it is the steady grid.
    pub fn beat_at(&self, t: f64) -> f64 {
        grid_at(&self.beats, t, &self.tempo)
    }

    /// The time of beat `n` (fractional), the inverse of [`TimingMap::beat_at`].
    pub fn beat_time(&self, n: f64) -> f64 {
        grid_time(&self.beats, n, &self.tempo)
    }

    /// How far through the current beat t is, 0 at the beat to 1 at the next.
    pub fn beat_phase(&self, t: f64) -> f64 {
        frac(self.beat_at(t))
    }

    /// 1 on each beat, falling to 0 by the next: `(1 - phase)^sharpness`. 4 to 8 reads as a hit.
    pub fn pulse(&self, t: f64, sharpness: f64) -> f64 {
        (1.0 - self.beat_phase(t)).powf(sharpness)
    }

    /// True within `window` seconds after a beat.
    pub fn on_beat(&self, t: f64, window: f64) -> bool {
        let n = self.beat_at(t).floor();
        t - self.beat_time(n) < window
    }

    /// A count that steps by one each beat, easing from one whole number to the next over the first
    /// `share` of the beat (0 to 1) and holding for the rest: things that move on the beat and settle.
    pub fn step(&self, t: f64, share: f64, ease: impl Fn(f64) -> f64) -> f64 {
        let b = self.beat_at(t);
        let n = b.floor();
        let k = if share <= 0.0 {
            1.0
        } else {
            ((b - n) / share).min(1.0)
        };
        n + ease(k)
    }

    /// Progress from beat `from` to beat `to`, 0 to 1, eased: a move that starts and lands on beats.
    pub fn between_beats(&self, t: f64, from: f64, to: f64, ease: impl Fn(f64) -> f64) -> f64 {
        let (a, b) = (self.beat_time(from), self.beat_time(to));
        if b <= a {
            return if t >= a { 1.0 } else { 0.0 };
        }
        ease(((t - a) / (b - a)).clamp(0.0, 1.0))
    }

    /// The bar count at t, fractional (bars count from 0 at the first downbeat).
    pub fn bar_at(&self, t: f64) -> f64 {
        let bar_tempo = Tempo {
            bpm: self.tempo.bpm / f64::from(self.meter.max(1)),
            offset: self.bars.first().copied().unwrap_or(self.tempo.offset),
            ..Tempo::default()
        };
        grid_at(&self.bars, t, &bar_tempo)
    }

    /// The bar t falls in (negative before the first downbeat).
    pub fn bar_index(&self, t: f64) -> i64 {
        self.bar_at(t).floor() as i64
    }

    /// The section playing at t, and its index.
    pub fn section_at(&self, t: f64) -> Option<(usize, &Section)> {
        let i = self
            .sections
            .iter()
            .rposition(|s| s.start <= t)
            .unwrap_or(0);
        self.sections.get(i).map(|s| (i, s))
    }

    /// How far through its section t is, 0 to 1.
    pub fn section_progress(&self, t: f64) -> f64 {
        match self.section_at(t) {
            Some((_, s)) if s.end > s.start => ((t - s.start) / (s.end - s.start)).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    /// Loudness at t in dBFS.
    pub fn loudness(&self, t: f64) -> f64 {
        self.energy.at(t)
    }

    /// Loudness at t scaled to the song: 0 at its quiet parts (10th percentile), 1 at its loudest.
    pub fn energy_at(&self, t: f64) -> f64 {
        let mut v: Vec<f32> = self.energy.values.clone();
        if v.is_empty() {
            return 0.0;
        }
        v.sort_by(f32::total_cmp);
        let lo = f64::from(v[v.len() / 10]);
        let hi = f64::from(v[v.len() - 1]);
        if hi - lo < 1e-6 {
            return 0.0;
        }
        ((self.loudness(t) - lo) / (hi - lo)).clamp(0.0, 1.0)
    }

    /// The lyric line being sung at t, if any.
    pub fn lyric_at(&self, t: f64) -> Option<&LyricLine> {
        self.lyrics.iter().rev().find(|l| match (l.start, l.end) {
            (Some(a), Some(b)) => a <= t && t < b,
            (Some(a), None) => a <= t,
            _ => false,
        })
    }

    /// The onset nearest t within `window` seconds.
    pub fn onset_near(&self, t: f64, window: f64) -> Option<f64> {
        let i = self.onsets.partition_point(|&o| o < t);
        [i.checked_sub(1), Some(i)]
            .into_iter()
            .flatten()
            .filter_map(|i| self.onsets.get(i).copied())
            .filter(|o| (o - t).abs() <= window)
            .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
    }
}

fn frac(x: f64) -> f64 {
    x - x.floor()
}

/// Fractional index of t in a sorted list of grid times, carried on past the ends at the end spacing, or the
/// steady tempo when there are fewer than two times.
fn grid_at(times: &[f64], t: f64, tempo: &Tempo) -> f64 {
    let n = times.len();
    if n < 2 {
        let period = period(tempo);
        let first = times.first().copied().unwrap_or(tempo.offset);
        return (t - first) / period;
    }
    let i = times.partition_point(|&x| x <= t);
    let j = i.clamp(1, n - 1);
    let (a, b) = (times[j - 1], times[j]);
    (j - 1) as f64 + (t - a) / (b - a)
}

fn grid_time(times: &[f64], k: f64, tempo: &Tempo) -> f64 {
    let n = times.len();
    if n < 2 {
        let first = times.first().copied().unwrap_or(tempo.offset);
        return first + k * period(tempo);
    }
    let j = (k.floor() as i64 + 1).clamp(1, n as i64 - 1) as usize;
    let (a, b) = (times[j - 1], times[j]);
    a + (k - (j - 1) as f64) * (b - a)
}

fn period(tempo: &Tempo) -> f64 {
    if tempo.bpm > 0.0 {
        60.0 / tempo.bpm
    } else {
        0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> TimingMap {
        TimingMap {
            version: TimingMap::VERSION,
            duration: 10.0,
            tempo: Tempo {
                bpm: 120.0,
                offset: 0.25,
                r: 1.0,
                windows: vec![],
            },
            meter: 4,
            beats: (0..20).map(|i| 0.25 + 0.5 * f64::from(i)).collect(),
            bars: (0..5).map(|i| 0.25 + 2.0 * f64::from(i)).collect(),
            onsets: vec![1.0, 2.0, 3.0],
            sections: vec![
                Section {
                    label: "A".into(),
                    start: 0.0,
                    end: 4.0,
                    loudness: -20.0,
                },
                Section {
                    label: "B".into(),
                    start: 4.0,
                    end: 10.0,
                    loudness: -10.0,
                },
            ],
            energy: Curve {
                hop: 1.0,
                values: (0..11).map(|i| -40.0 + 3.0 * i as f32).collect(),
            },
            lyrics: vec![LyricLine {
                text: "la".into(),
                start: Some(2.0),
                end: Some(3.0),
                matched: 1.0,
                words: vec![],
            }],
        }
    }

    #[test]
    fn beats_and_their_inverse() {
        let m = map();
        assert!((m.beat_at(0.25) - 0.0).abs() < 1e-9);
        assert!((m.beat_at(0.5) - 0.5).abs() < 1e-9);
        assert!(
            (m.beat_at(0.0) + 0.5).abs() < 1e-9,
            "carries on before the first beat"
        );
        assert!((m.beat_at(11.0) - 21.5).abs() < 1e-9, "and after the last");
        for n in [-1.5, 0.0, 3.25, 19.0, 25.0] {
            assert!((m.beat_at(m.beat_time(n)) - n).abs() < 1e-9, "{n}");
        }
        assert!((m.pulse(0.25, 4.0) - 1.0).abs() < 1e-9);
        assert!(m.pulse(0.70, 4.0) < 0.01);
        assert!(m.on_beat(0.30, 0.1) && !m.on_beat(0.40, 0.1));
        assert!(
            (m.step(0.5, 0.5, |k| k) - 1.0).abs() < 1e-9,
            "eased to the next count by mid-beat"
        );
        assert!((m.between_beats(1.25, 0.0, 4.0, |k| k) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn bars_sections_energy_lyrics() {
        let m = map();
        assert_eq!(m.bar_index(0.1), -1);
        assert_eq!(m.bar_index(2.3), 1);
        assert!((m.bar_at(3.25) - 1.5).abs() < 1e-9);
        assert_eq!(
            m.section_at(5.0).map(|(i, s)| (i, s.label.as_str())),
            Some((1, "B"))
        );
        assert!((m.section_progress(7.0) - 0.5).abs() < 1e-9);
        assert!((m.loudness(2.5) + 32.5).abs() < 1e-6);
        assert!((m.energy_at(10.0) - 1.0).abs() < 1e-9 && m.energy_at(0.0) == 0.0);
        assert_eq!(m.lyric_at(2.5).map(|l| l.text.as_str()), Some("la"));
        assert!(m.lyric_at(3.5).is_none());
        assert_eq!(m.onset_near(2.04, 0.05), Some(2.0));
        assert_eq!(m.onset_near(2.5, 0.05), None);
    }

    #[test]
    fn json_round_trip_and_version_check() {
        let m = map();
        assert_eq!(TimingMap::from_json(&m.to_json()), Ok(m.clone()));
        let old = m.to_json().replace("\"version\": 2", "\"version\": 1");
        assert!(TimingMap::from_json(&old).is_err());
    }
}
