//! The Beat This! front end: `log1p(1000 * MelSpectrogram(x))` with torchaudio's settings
//! (beat_this/preprocessing.py): 22050 Hz, n_fft 1024, hop 441 (50 fps), periodic Hann,
//! centred with reflect padding, STFT normalised by 1/sqrt(n_fft), magnitude (power 1),
//! 128 slaney-scale triangular bands from 30 to 11000 Hz without area normalisation.

use separate::TorchStft;

pub struct LogMel {
    stft: TorchStft,
    n_fft: usize,
    /// `n_mels` filters, each `(first bin, weights)`.
    bands: Vec<(usize, Vec<f32>)>,
}

/// Slaney mel scale, as `torchaudio.functional._hz_to_mel(mel_scale="slaney")`.
pub(crate) fn hz_to_mel(f: f64) -> f64 {
    let (f_sp, min_log_hz) = (200.0 / 3.0, 1000.0);
    let logstep = 6.4f64.ln() / 27.0;
    if f >= min_log_hz {
        min_log_hz / f_sp + (f / min_log_hz).ln() / logstep
    } else {
        f / f_sp
    }
}

pub(crate) fn mel_to_hz(m: f64) -> f64 {
    let (f_sp, min_log_hz) = (200.0 / 3.0, 1000.0);
    let min_log_mel = min_log_hz / f_sp;
    let logstep = 6.4f64.ln() / 27.0;
    if m >= min_log_mel {
        min_log_hz * (logstep * (m - min_log_mel)).exp()
    } else {
        f_sp * m
    }
}

/// `torchaudio.functional.melscale_fbanks(n_fft/2+1, f_min, f_max, n_mels, sr, norm=None, "slaney")`
/// as `[n_mels][n_freqs]`.
pub fn mel_filters(sample_rate: u32, n_fft: usize, f_min: f64, f_max: f64, n_mels: usize) -> Vec<Vec<f64>> {
    let n_freqs = n_fft / 2 + 1;
    let nyq = (sample_rate / 2) as f64; // torch.linspace(0, sample_rate // 2, n_freqs)
    let freqs: Vec<f64> = (0..n_freqs).map(|k| nyq * k as f64 / (n_freqs - 1) as f64).collect();
    let (m0, m1) = (hz_to_mel(f_min), hz_to_mel(f_max));
    let pts: Vec<f64> = (0..n_mels + 2).map(|i| mel_to_hz(m0 + (m1 - m0) * i as f64 / (n_mels + 1) as f64)).collect();
    (0..n_mels)
        .map(|m| {
            let (lo, c, hi) = (pts[m], pts[m + 1], pts[m + 2]);
            freqs.iter().map(|&f| ((f - lo) / (c - lo)).min((hi - f) / (hi - c)).max(0.0)).collect()
        })
        .collect()
}

impl LogMel {
    pub fn new(sample_rate: u32, n_fft: usize, hop: usize, f_min: f64, f_max: f64, n_mels: usize) -> Self {
        let bands = mel_filters(sample_rate, n_fft, f_min, f_max, n_mels)
            .into_iter()
            .map(|w| {
                let first = w.iter().position(|&v| v > 0.0).unwrap_or(0);
                let last = w.iter().rposition(|&v| v > 0.0).map_or(first, |i| i + 1);
                (first, w[first..last].iter().map(|&v| v as f32).collect())
            })
            .collect();
        Self { stft: TorchStft::new(n_fft, hop), n_fft, bands }
    }

    pub fn n_mels(&self) -> usize {
        self.bands.len()
    }

    /// `1 + len / hop` frames of `n_mels` values, row-major `(T, n_mels)`.
    pub fn compute(&self, x: &[f32]) -> Vec<f32> {
        let norm = 1.0 / (self.n_fft as f32).sqrt();
        let spec = self.stft.spec(x);
        let mut out = Vec::with_capacity(spec.len() * self.bands.len());
        let mut mag = vec![0f32; self.n_fft / 2 + 1];
        for frame in &spec {
            for (m, z) in mag.iter_mut().zip(frame) {
                *m = z.norm() * norm;
            }
            for (first, w) in &self.bands {
                let v: f32 = w.iter().zip(&mag[*first..]).map(|(a, b)| a * b).sum();
                out.push((1000.0 * v).ln_1p());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slaney_scale_round_trips() {
        for f in [30.0, 440.0, 999.0, 1000.0, 1500.0, 11000.0] {
            assert!((mel_to_hz(hz_to_mel(f)) - f).abs() < 1e-9, "{f}");
        }
        assert!((hz_to_mel(1000.0) - 15.0).abs() < 1e-12);
    }

    #[test]
    fn filters_are_triangles_peaking_at_one() {
        let fb = mel_filters(22050, 1024, 30.0, 11000.0, 128);
        assert_eq!(fb.len(), 128);
        assert_eq!(fb[0].len(), 513);
        for w in &fb[20..] {
            // wide enough bands hit a bin close to their centre
            let peak = w.iter().copied().fold(0.0, f64::max);
            assert!(peak > 0.5 && peak <= 1.0, "peak {peak}");
        }
    }
}
