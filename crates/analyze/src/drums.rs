//! Drum transcription with ADTOF's Frame_RNN (Zehren, Alunno & Bientinesi, Signals 2023; weights
//! CC BY-NC-SA 4.0), exported by tools/model-lab/export_adtof.py. Around the ONNX core this
//! reproduces the PyTorch port's pipeline: a log-filtered spectrogram at 100 fps, one pass over the
//! whole song, then madmom-style peak picking per class (kick, snare, toms, hi-hat, cymbals).
//!
//! On the published scores of data/rock (tools/score-eval/drum_eval.py) it beat ADT_STR, the
//! synthetic-data transformer, by 12 F points on the drum stem and 25 on the mix; it reads the mix
//! about as well as the drum stem, so it needs no separation.

use anyhow::{ensure, Context, Result};
use infer::ort::session::Session;
use infer::ort::value::Tensor;
use infer::Device;
use realfft::RealFftPlanner;
use std::path::Path;

#[derive(Debug, Clone, serde::Deserialize)]
pub struct DrumMeta {
    pub name: String,
    pub sample_rate: u32,
    pub n_fft: usize,
    pub hop: usize,
    pub fps: u32,
    pub bands_per_octave: u32,
    pub f_min: f64,
    pub f_max: f64,
    pub n_bins: usize,
    /// "BD", "SD", "TT", "HH", "CY"
    pub classes: Vec<String>,
    /// The General MIDI key written for each class.
    pub gm_keys: Vec<u8>,
    pub thresholds: Vec<f32>,
}

/// One drum hit.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Hit {
    /// Seconds from the start.
    pub time: f64,
    /// Index into the model's classes: 0 kick, 1 snare, 2 toms, 3 hi-hat, 4 cymbals.
    pub class: u8,
    /// General MIDI percussion key.
    pub key: u8,
    /// The model's activation at the hit, 0..1 (how sure, and roughly how loud).
    pub strength: f32,
}

impl Hit {
    /// As a note (how the app keeps hits with the stems' notes): `pitch` is the drum's key.
    pub fn to_note(&self) -> crate::Note {
        crate::Note { start: self.time, end: self.time + 0.05, pitch: self.key, amplitude: self.strength, bends: None }
    }

    /// Back from `to_note`; a key the model doesn't write counts as the cymbals.
    pub fn from_note(n: &crate::Note) -> Hit {
        let class = match n.pitch {
            35 | 36 => KICK,
            37..=40 => SNARE,
            41 | 43 | 45 | 47 | 48 | 50 => TOMS,
            42 | 44 | 46 => HIHAT,
            _ => CYMBAL,
        };
        Hit { time: n.start, class, key: n.pitch, strength: n.amplitude }
    }
}

pub const KICK: u8 = 0;
pub const SNARE: u8 = 1;
pub const TOMS: u8 = 2;
pub const HIHAT: u8 = 3;
pub const CYMBAL: u8 = 4;

pub struct DrumTranscriber {
    meta: DrumMeta,
    session: Session,
    /// `n_bins` filters, each `(first fft bin, weights)`.
    bands: Vec<(usize, Vec<f32>)>,
}

/// madmom's log-spaced triangular filterbank as ADTOF uses it: centres 12 to the octave from
/// `f_min`, each snapped to the nearest FFT bin (duplicates dropped); a filter spans its two
/// neighbours' bins and is normalised to sum 1.
fn filterbank(m: &DrumMeta) -> Vec<(usize, Vec<f32>)> {
    let n_bins = m.n_fft / 2;
    let bin_hz = m.sample_rate as f64 / m.n_fft as f64;
    let factor = 2f64.powf(1.0 / m.bands_per_octave as f64);
    let mut centres: Vec<usize> = Vec::new();
    let mut f = m.f_min;
    while f <= m.f_max * (1.0 + 1e-12) {
        // np.argmin(|fft_freqs - f|): the first of two equally near bins
        let b = ((f / bin_hz).round() as usize).min(n_bins - 1);
        let b = if b > 0 && (f - (b - 1) as f64 * bin_hz).abs() <= (f - b as f64 * bin_hz).abs() { b - 1 } else { b };
        if centres.last().is_none_or(|&l| b > l) {
            centres.push(b);
        }
        f *= factor;
    }
    centres
        .windows(3)
        .map(|w| {
            let (l, c, r) = (w[0], w[1], w[2]);
            let mut v: Vec<f32> = if r - l < 2 {
                vec![1.0]
            } else {
                (l..r)
                    .map(|b| {
                        if b < c {
                            (b - l) as f32 / (c - l) as f32
                        } else if b == c {
                            1.0
                        } else {
                            (r - b) as f32 / (r - c) as f32
                        }
                    })
                    .collect()
            };
            let sum: f32 = v.iter().sum();
            v.iter_mut().for_each(|x| *x /= sum);
            (l, v)
        })
        .collect()
}

impl DrumTranscriber {
    pub fn open(model: &Path, device: Device, cache_dir: Option<&Path>) -> Result<Self> {
        let meta_path = model.with_extension("json");
        let meta: DrumMeta = serde_json::from_str(
            &std::fs::read_to_string(&meta_path).with_context(|| format!("read {}", meta_path.display()))?,
        )?;
        let bands = filterbank(&meta);
        ensure!(bands.len() == meta.n_bins, "filterbank has {} bands, the model wants {}", bands.len(), meta.n_bins);
        ensure!(
            meta.classes.len() == meta.gm_keys.len() && meta.classes.len() == meta.thresholds.len(),
            "bad {}",
            meta_path.display()
        );
        let session = infer::session(model, device, cache_dir)?;
        Ok(Self { meta, session, bands })
    }

    pub fn meta(&self) -> &DrumMeta {
        &self.meta
    }

    /// `(T, n_bins)` row-major: `log10(1 + filterbank @ |STFT|)` of a mono signal at the model's
    /// rate, with a symmetric Hann window, centred frames and zero padding (`1 + len / hop` frames).
    pub fn spectrogram(&self, mono: &[f32]) -> Vec<f32> {
        let (n_fft, hop) = (self.meta.n_fft, self.meta.hop);
        // np.hanning: symmetric
        let win: Vec<f32> = (0..n_fft)
            .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n_fft - 1) as f64).cos()) as f32)
            .collect();
        let frames = 1 + mono.len() / hop;
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n_fft);
        let mut buf = fft.make_input_vec();
        let mut spec = fft.make_output_vec();
        let mut scratch = fft.make_scratch_vec();
        let mut mag = vec![0f32; n_fft / 2];
        let mut out = Vec::with_capacity(frames * self.bands.len());
        let half = (n_fft / 2) as isize;
        for k in 0..frames {
            let start = (k * hop) as isize - half;
            for (i, b) in buf.iter_mut().enumerate() {
                let at = start + i as isize;
                *b = if at >= 0 && (at as usize) < mono.len() { mono[at as usize] * win[i] } else { 0.0 };
            }
            fft.process_with_scratch(&mut buf, &mut spec, &mut scratch).expect("fft sizes");
            for (m, z) in mag.iter_mut().zip(&spec) {
                *m = z.norm();
            }
            for (first, w) in &self.bands {
                let s: f32 = w.iter().zip(&mag[*first..]).map(|(a, b)| a * b).sum();
                out.push((1.0 + s).log10());
            }
        }
        out
    }

    /// `(T, classes)` activations for a spectrogram of `spect.len() / n_bins` frames.
    pub fn activations(&mut self, spect: &[f32]) -> Result<Vec<f32>> {
        let nb = self.meta.n_bins;
        let t = spect.len() / nb;
        ensure!(t > 0, "empty input");
        let out = self
            .session
            .run(infer::ort::inputs!["spect" => Tensor::from_array(([1usize, t, nb, 1], spect.to_vec()))?])?;
        let (_, act) = out["act"].try_extract_tensor::<f32>()?;
        ensure!(act.len() == t * self.meta.classes.len(), "unexpected output size");
        ensure!(act.iter().all(|v| v.is_finite()), "model produced non-finite output");
        Ok(act.to_vec())
    }

    /// Drum hits of a mono signal at the model's sample rate, in time order.
    pub fn transcribe(&mut self, mono: &[f32]) -> Result<Vec<Hit>> {
        let spect = self.spectrogram(mono);
        let act = self.activations(&spect)?;
        Ok(self.hits(&act, 1.0))
    }

    /// Peak picking on `(T, classes)` activations; `scale` multiplies every class's threshold.
    pub fn hits(&self, act: &[f32], scale: f32) -> Vec<Hit> {
        let nc = self.meta.classes.len();
        let t = act.len() / nc;
        let fps = self.meta.fps as f64;
        let mut out = Vec::new();
        for c in 0..nc {
            let a: Vec<f32> = (0..t).map(|i| act[i * nc + c]).collect();
            for i in peaks(&a, self.meta.thresholds[c] * scale) {
                out.push(Hit { time: i as f64 / fps, class: c as u8, key: self.meta.gm_keys[c], strength: a[i] });
            }
        }
        out.sort_by(|a, b| a.time.total_cmp(&b.time).then(a.class.cmp(&b.class)));
        out
    }
}

/// madmom's `NotePeakPickingProcessor` as ADTOF sets it up at 100 fps: the activation minus its
/// mean over the 10 frames before to 1 after (edges repeated), kept where it is the maximum of
/// frames -2..+1 and at least `threshold`; peaks within 2 frames of the previous one form a group
/// that keeps its strongest.
pub fn peaks(act: &[f32], threshold: f32) -> Vec<usize> {
    let n = act.len();
    if n == 0 {
        return Vec::new();
    }
    let at = |i: isize| act[i.clamp(0, n as isize - 1) as usize];
    let p: Vec<f32> = (0..n as isize)
        .map(|i| {
            let avg = (i - 10..=i + 1).map(at).sum::<f32>() / 12.0;
            (act[i as usize] - avg).max(0.0)
        })
        .collect();
    let pa = |i: isize| p[i.clamp(0, n as isize - 1) as usize];
    let mut out = Vec::new();
    let mut group: Vec<usize> = Vec::new();
    let flush = |group: &mut Vec<usize>, out: &mut Vec<usize>| {
        // the first of equal maxima, as Python's max()
        if let Some(&best) = group.iter().reduce(|a, b| if p[*b] > p[*a] { b } else { a }) {
            out.push(best);
        }
        group.clear();
    };
    for (i, &v) in p.iter().enumerate() {
        let ii = i as isize;
        let mx = (ii - 2..=ii + 1).map(pa).fold(f32::MIN, f32::max);
        if v >= mx && v >= threshold {
            if group.last().is_some_and(|&g| i - g > 2) {
                flush(&mut group, &mut out);
            }
            group.push(i);
        }
    }
    flush(&mut group, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_pick_one_hit_per_attack() {
        let mut a = vec![0.0f32; 100];
        for (i, v) in [(20, 0.9), (21, 0.5), (50, 0.3), (52, 0.35), (80, 0.1)] {
            a[i] = v;
        }
        // 50 and 52 are two frames apart: one group, the stronger wins; 80 is under the threshold
        assert_eq!(peaks(&a, 0.2), vec![20, 52]);
    }
}
