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
    fn peaks_need_a_local_maximum_above_zero() {
        let x = [-1.0, 0.5, 2.0, 1.0, -3.0, -3.0, -3.0, -3.0, 0.2, -1.0];
        assert_eq!(peaks(&x), vec![2, 8]);
        // equal neighbours both count (max_pool equality), then dedup merges them
        assert_eq!(peaks(&[1.0, 1.0]), vec![0, 1]);
    }
}
