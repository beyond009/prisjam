//! Beat and downbeat tracking with Beat This! (CPJKU, ISMIR 2024, MIT), exported by
//! tools/model-lab/export_beat_this.py. Around the ONNX core this reproduces
//! `beat_this.inference.Audio2Beats` with the "minimal" post-processing: log-mel at 50 fps,
//! 1500-frame chunks overlapping by the 6-frame borders ("keep_first"), then peaks of the
//! logits above 0 within ±3 frames, adjacent peaks merged, downbeats moved onto the nearest beat.
//! Checked against PyTorch with tools/model-lab/compare_beats.py.

use crate::mel::LogMel;
use anyhow::{ensure, Context, Result};
use infer::ort::session::Session;
use infer::ort::value::Tensor;
use infer::Device;
use std::path::Path;

#[derive(Debug, Clone, serde::Deserialize)]
pub struct BeatMeta {
    pub name: String,
    pub sample_rate: u32,
    pub n_fft: usize,
    pub hop: usize,
    pub f_min: f64,
    pub f_max: f64,
    pub n_mels: usize,
    pub chunk: usize,
    pub border: usize,
    pub fps: u32,
}

/// Frame-wise logits for the whole piece.
pub struct Logits {
    pub beat: Vec<f32>,
    pub downbeat: Vec<f32>,
}

pub struct BeatTracker {
    meta: BeatMeta,
    session: Session,
    mel: LogMel,
}

impl BeatTracker {
    pub fn open(model: &Path, device: Device, cache_dir: Option<&Path>) -> Result<Self> {
        let meta_path = model.with_extension("json");
        let meta: BeatMeta = serde_json::from_str(
            &std::fs::read_to_string(&meta_path).with_context(|| format!("read {}", meta_path.display()))?,
        )?;
        let mel = LogMel::new(meta.sample_rate, meta.n_fft, meta.hop, meta.f_min, meta.f_max, meta.n_mels);
        let session = infer::session(model, device, cache_dir)?;
        Ok(Self { meta, session, mel })
    }

    pub fn meta(&self) -> &BeatMeta {
        &self.meta
    }

    /// `(T, n_mels)` log-mel of a mono signal at the model's sample rate.
    pub fn mel(&self, mono: &[f32]) -> Vec<f32> {
        self.mel.compute(mono)
    }

    /// Runs the model over a log-mel spectrogram of `mel.len() / n_mels` frames.
    pub fn logits(&mut self, mel: &[f32]) -> Result<Logits> {
        let nm = self.meta.n_mels;
        let (chunk, border) = (self.meta.chunk, self.meta.border);
        let t = mel.len() / nm;
        ensure!(t > 0, "empty input");
        let (cs, b) = (chunk as isize, border as isize);
        let ti = t as isize;

        // beat_this.inference.split_piece(avoid_short_end=True)
        let mut starts: Vec<isize> = (-b..ti - b).step_by((cs - 2 * b) as usize).collect();
        if ti > cs - 2 * b {
            *starts.last_mut().unwrap() = ti - (cs - b);
        }

        let mut beat = vec![f32::NAN; t];
        let mut down = vec![f32::NAN; t];
        for &start in &starts {
            let lo = start.max(0) as usize;
            let hi = (start + cs).min(ti) as usize;
            let left = (-start).max(0) as usize;
            let right = (start + cs - ti).clamp(0, b) as usize;
            let len = left + (hi - lo) + right; // == chunk, except for pieces shorter than one chunk
                                                // the export has a fixed length: zero-pad short pieces (log-mel 0 is silence)
            let mut x = vec![0f32; chunk * nm];
            x[left * nm..(left + hi - lo) * nm].copy_from_slice(&mel[lo * nm..hi * nm]);
            let out =
                self.session.run(infer::ort::inputs!["spect" => Tensor::from_array(([1usize, chunk, nm], x))?])?;
            let (_, pb) = out["beat"].try_extract_tensor::<f32>()?;
            let (_, pd) = out["downbeat"].try_extract_tensor::<f32>()?;
            // aggregate_prediction: drop `border` frames at both ends of the chunk; earlier chunks win
            for i in border..len - border {
                let at = start + i as isize;
                if at < 0 || at >= ti {
                    continue;
                }
                let at = at as usize;
                if beat[at].is_nan() {
                    beat[at] = pb[i];
                    down[at] = pd[i];
                }
            }
        }
        ensure!(beat.iter().chain(&down).all(|v| v.is_finite()), "model produced non-finite output");
        Ok(Logits { beat, downbeat: down })
    }

    /// Beats and downbeats in seconds for a mono signal at the model's sample rate.
    pub fn track(&mut self, mono: &[f32]) -> Result<(Logits, Vec<f64>, Vec<f64>)> {
        let mel = self.mel(mono);
        let l = self.logits(&mel)?;
        let (beats, downbeats) = postprocess(&l, self.meta.fps as f64);
        Ok((l, beats, downbeats))
    }
}

/// `Postprocessor(type="minimal")`.
pub fn postprocess(l: &Logits, fps: f64) -> (Vec<f64>, Vec<f64>) {
    let beats: Vec<f64> = dedup(&peaks(&l.beat)).into_iter().map(|f| f / fps).collect();
    let mut downbeats: Vec<f64> = dedup(&peaks(&l.downbeat))
        .into_iter()
        .map(|f| f / fps)
        .map(|d| {
            // nearest beat; the first one on ties, like np.argmin
            beats
                .iter()
                .copied()
                .fold(None::<f64>, |best, b| match best {
                    Some(x) if (x - d).abs() <= (b - d).abs() => Some(x),
                    _ => Some(b),
                })
                .unwrap_or(d)
        })
        .collect();
    downbeats.sort_by(f64::total_cmp);
    downbeats.dedup();
    (beats, downbeats)
}

/// Beats at one metrical level throughout. The model sometimes follows a fast song at half speed
/// for a while (a beat every other beat) or doubles up in a fill; `postprocess` keeps whatever it
/// says. Taking the median interval as the song's beat: beats closer than 0.6 of it to the last
/// one kept are dropped, gaps of 2 to 4 beats (each within 15%) are filled evenly, and bars that
/// now hold a whole number of bars of the usual length are split.
pub fn steady(beats: &[f64], downbeats: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let Some(bpm) = crate::tempo(beats) else { return (beats.to_vec(), downbeats.to_vec()) };
    let p = 60.0 / bpm;
    let mut out: Vec<f64> = Vec::with_capacity(beats.len());
    for &b in beats {
        match out.last() {
            Some(&last) if b - last < 0.6 * p => {}
            Some(&last) => {
                let gap = b - last;
                let k = (gap / p).round();
                if (2.0..=4.0).contains(&k) && (gap / k - p).abs() <= 0.15 * p {
                    out.extend((1..k as usize).map(|i| last + gap * i as f64 / k));
                }
                out.push(b);
            }
            None => out.push(b),
        }
    }
    // each downbeat on the nearest beat kept
    let near = |d: f64| out.iter().copied().min_by(|a, b| (a - d).abs().total_cmp(&(b - d).abs())).unwrap_or(d);
    let mut down: Vec<f64> = downbeats.iter().map(|&d| near(d)).collect();
    down.dedup();
    if let Some(n) = crate::beats_per_bar(&out, &down) {
        let n = n as usize;
        let idx = |t: f64| out.partition_point(|&b| b < t - 1e-6);
        let mut split = Vec::with_capacity(down.len());
        for (i, &d) in down.iter().enumerate() {
            split.push(d);
            if let Some(&next) = down.get(i + 1) {
                let (a, z) = (idx(d), idx(next));
                if z - a > n && (z - a) % n == 0 {
                    split.extend((a + n..z).step_by(n).map(|j| out[j]));
                }
            }
        }
        down = split;
    }
    (out, down)
}

/// Frames that are the maximum within ±3 frames and above 0 (probability 0.5).
fn peaks(x: &[f32]) -> Vec<usize> {
    (0..x.len())
        .filter(|&i| {
            let w = &x[i.saturating_sub(3)..(i + 4).min(x.len())];
            x[i] > 0.0 && w.iter().all(|&v| v <= x[i])
        })
        .collect()
}

/// `deduplicate_peaks(width=1)`: a peak within 1 frame of the running mean of the current group
/// joins it; each group becomes its mean position.
fn dedup(p: &[usize]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut it = p.iter().map(|&v| v as f64);
    let Some(mut mean) = it.next() else { return out };
    let mut c = 1.0;
    for q in it {
        if q - mean <= 1.0 {
            c += 1.0;
            mean += (q - mean) / c;
        } else {
            out.push(mean);
            mean = q;
            c = 1.0;
        }
    }
    out.push(mean);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_follows_the_running_mean() {
        // 10, 11 -> mean 10.5; 12 - 10.5 > 1 starts a new group, as in Python
        assert_eq!(dedup(&[10, 11, 12, 20]), vec![10.5, 12.0, 20.0]);
        assert_eq!(dedup(&[10, 11, 11]), vec![10.0 + 2.0 / 3.0]);
        assert_eq!(dedup(&[]), Vec::<f64>::new());
    }

    #[test]
    fn steady_keeps_one_level() {
        // 0.25 s beats, 4 to a bar; from 4 s to 8 s at half speed (bars still 4 beats of the model,
        // so 2 s long), and a fill of 0.1 s doubles at 10 s
        let mut beats: Vec<f64> = (0..16).map(|i| i as f64 * 0.25).collect();
        beats.extend((0..8).map(|i| 4.0 + i as f64 * 0.5));
        beats.extend((0..8).map(|i| 8.0 + i as f64 * 0.25));
        beats.extend([10.0, 10.1, 10.25, 10.35, 10.5]);
        beats.extend((0..14).map(|i| 10.75 + i as f64 * 0.25));
        let downbeats: Vec<f64> = [0.0, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0].to_vec();
        let (b, d) = steady(&beats, &downbeats);
        let want: Vec<f64> = (0..57).map(|i| i as f64 * 0.25).collect();
        assert_eq!(b, want);
        assert_eq!(d, (0..14).map(|i| i as f64).collect::<Vec<_>>());
    }

    #[test]
    fn peaks_need_a_local_maximum_above_zero() {
        let x = [-1.0, 0.5, 2.0, 1.0, -3.0, -3.0, -3.0, -3.0, 0.2, -1.0];
        assert_eq!(peaks(&x), vec![2, 8]);
        // equal neighbours both count (max_pool equality), then dedup merges them
        assert_eq!(peaks(&[1.0, 1.0]), vec![0, 1]);
    }
}
