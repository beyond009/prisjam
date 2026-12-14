//! Song analysis: beats and downbeats (Beat This! in ONNX), tempo and meter derived from them,
//! and the global key (chroma + key profiles, plain DSP).

pub mod beats;
pub mod chords;
pub mod cqt;
pub mod drums;
pub mod gp5;
pub mod key;
mod mel;
pub mod notes;
pub mod sections;
pub mod tab;

use anyhow::Result;
use std::path::Path;

pub use beats::{BeatMeta, BeatTracker, Logits};
pub use chords::{ChordRecognizer, ChordSpan};
pub use drums::{DrumTranscriber, Hit};
pub use key::{key_name, rank_keys, Chroma, KeyScore};
pub use mel::LogMel;
pub use notes::{Note, NoteParams, NoteTranscriber};
pub use sections::{find_sections, Part};
pub use tab::{BarCost, FretCost, Grid, Instrument, RhythmCost, Tab, TabNote, Tuned, Tuning};

/// Bump when the stored result changes meaning, so old analyses are redone.
pub const VERSION: u32 = 2;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub version: u32,
    /// Beat times in seconds.
    pub beats: Vec<f64>,
    /// The subset of `beats` that start a bar.
    pub downbeats: Vec<f64>,
    /// From the median beat interval; `None` with too few beats.
    pub bpm: Option<f64>,
    /// Most common number of beats between downbeats.
    pub beats_per_bar: Option<u32>,
    pub key: Option<Key>,
    pub beat_model: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Key {
    /// 0 = C … 11 = B
    pub tonic: u8,
    pub minor: bool,
    pub name: String,
    /// Score margin over the runner-up (0 = a coin toss between them).
    pub margin: f64,
    /// The best few keys, best first (includes this one).
    pub candidates: Vec<KeyScore>,
    /// Distance of the recording from A = 440 Hz.
    pub tuning_cents: f64,
    /// "stems" (everything but drums) or "mix".
    pub source: String,
}

/// Tempo in BPM from the median inter-beat interval, to 0.1 BPM.
pub fn tempo(beats: &[f64]) -> Option<f64> {
    if beats.len() < 4 {
        return None;
    }
    let mut d: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).filter(|&x| x > 0.0).collect();
    d.sort_by(f64::total_cmp);
    let n = d.len();
    let med = if n % 2 == 1 { d[n / 2] } else { (d[n / 2 - 1] + d[n / 2]) / 2.0 };
    Some((600.0 / med).round() / 10.0)
}

/// The most common number of beats per bar (ties go to the larger count).
pub fn beats_per_bar(beats: &[f64], downbeats: &[f64]) -> Option<u32> {
    let mut hist = std::collections::BTreeMap::<usize, usize>::new();
    for w in downbeats.windows(2) {
        let n = beats.iter().filter(|&&b| b >= w[0] - 1e-6 && b < w[1] - 1e-6).count();
        if (2..=12).contains(&n) {
            *hist.entry(n).or_default() += 1;
        }
    }
    let (&n, &count) = hist.iter().max_by_key(|(n, c)| (**c, **n))?;
    (count >= 2).then_some(n as u32)
}

/// Mono downmix resampled to `rate`.
pub fn mono_at(stereo: &[Vec<f32>; 2], from: u32, rate: u32) -> Result<Vec<f32>> {
    let mono: Vec<f32> = stereo[0].iter().zip(&stereo[1]).map(|(l, r)| 0.5 * (l + r)).collect();
    let a = audio_io::resample(&audio_io::Audio { sample_rate: from, channels: vec![mono] }, rate)?;
    Ok(a.channels.into_iter().next().unwrap_or_default())
}

/// Key of a mono signal; `source` is recorded in the result.
pub fn estimate_key(mono: &[f32], sample_rate: u32, source: &str) -> Option<Key> {
    let c = key::chroma(mono, sample_rate);
    if c.bins.iter().all(|&b| b == 0.0) {
        return None;
    }
    let ranked = rank_keys(&c.bins);
    let best = ranked[0];
    Some(Key {
        tonic: best.tonic,
        minor: best.minor,
        name: best.name(),
        margin: best.score - ranked[1].score,
        candidates: ranked[..4].to_vec(),
        tuning_cents: (c.tuning_cents * 10.0).round() / 10.0,
        source: source.into(),
    })
}

pub struct Analyzer {
    tracker: BeatTracker,
}

impl Analyzer {
    pub fn open(beat_model: &Path, device: infer::Device, cache_dir: Option<&Path>) -> Result<Self> {
        Ok(Self { tracker: BeatTracker::open(beat_model, device, cache_dir)? })
    }

    /// `mix`: the whole song, stereo at `rate`. `pitched`: the song without drums at `rate`, if
    /// there are stems (cleaner for the key).
    pub fn analyze(&mut self, mix: &[Vec<f32>; 2], pitched: Option<&[Vec<f32>; 2]>, rate: u32) -> Result<Analysis> {
        let sr = self.tracker.meta().sample_rate;
        let mono = mono_at(mix, rate, sr)?;
        let (_, beats, downbeats) = self.tracker.track(&mono)?;
        let (beats, downbeats) = beats::steady(&beats, &downbeats);
        let key = match pitched {
            Some(p) => estimate_key(&mono_at(p, rate, sr)?, sr, "stems"),
            None => estimate_key(&mono, sr, "mix"),
        };
        Ok(Analysis {
            version: VERSION,
            bpm: tempo(&beats),
            beats_per_bar: beats_per_bar(&beats, &downbeats),
            beats,
            downbeats,
            key,
            beat_model: self.tracker.meta().name.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_and_meter_from_a_grid() {
        let beats: Vec<f64> = (0..40).map(|i| 0.3 + i as f64 * 0.5).collect(); // 120 BPM
        let downbeats: Vec<f64> = beats.iter().step_by(3).copied().collect();
        assert_eq!(tempo(&beats), Some(120.0));
        assert_eq!(beats_per_bar(&beats, &downbeats), Some(3));
        assert_eq!(tempo(&beats[..3]), None);
        assert_eq!(beats_per_bar(&beats, &downbeats[..2]), None); // one bar is not evidence
    }
}
