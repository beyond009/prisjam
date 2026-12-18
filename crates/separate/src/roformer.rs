//! Mel-Band RoFormer separation (e.g. lead guitar out of a guitar stem).
//!
//! The network runs in ONNX Runtime (exported by tools/model-lab/export_roformer.py, with a sibling
//! `<model>.json`). Around it, this reproduces `MelBandRoformer.forward` (STFT, complex masks
//! averaged over overlapping mel bands, zeroed DC, iSTFT) and the MSST / Sound Razor chunking:
//! windows of `chunk` samples, `overlap` windows per sample (2 by default), linear fades over a
//! tenth of a window, reflect padding at both ends.

use crate::stft::TorchStft;
use crate::{Stem, SAMPLE_RATE};
use anyhow::{bail, ensure, Context, Result};
use infer::ort::session::Session;
use infer::ort::value::Tensor;
use infer::Device;
use rayon::prelude::*;
use realfft::num_complex::Complex32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, serde::Deserialize)]
pub struct RoformerMeta {
    pub name: String,
    pub stems: Vec<String>,
    pub sample_rate: u32,
    pub n_fft: usize,
    pub hop: usize,
    pub chunk: usize,
    /// How many windows cover each sample (MSST's `num_overlap`): the step is `chunk / overlap`.
    #[serde(default = "two")]
    pub overlap: usize,
    pub frames: usize,
    /// For each (band, bin) the network sees: index into the stereo-interleaved bins (f * 2 + ch).
    pub freq_indices: Vec<usize>,
    /// How many bands cover each one-sided bin.
    pub num_bands_per_freq: Vec<u32>,
}

fn two() -> usize {
    2
}

pub struct Roformer {
    meta: RoformerMeta,
    session: Session,
    /// Where it opened: one of the requested device's candidates.
    device: Device,
    stft: TorchStft,
}

impl Roformer {
    pub fn open(model: &Path, device: Device, cache_dir: Option<&Path>) -> Result<Self> {
        let meta_path = model.with_extension("json");
        let meta: RoformerMeta = serde_json::from_str(
            &std::fs::read_to_string(&meta_path).with_context(|| format!("read {}", meta_path.display()))?,
        )?;
        ensure!(meta.sample_rate == SAMPLE_RATE, "model sample rate {}", meta.sample_rate);
        let stft = TorchStft::new(meta.n_fft, meta.hop);
        ensure!(meta.num_bands_per_freq.len() == stft.bins(), "band table does not match n_fft");
        ensure!(meta.frames == 1 + meta.chunk / meta.hop, "frames do not match chunk");
        ensure!(meta.freq_indices.iter().all(|&i| i < 2 * stft.bins()), "band index out of range");
        let (session, device) = infer::open(model, device, cache_dir)?;
        Ok(Self { meta, session, stft, device })
    }

    /// The device the model runs on (for `Auto`, the one it picked).
    pub fn device(&self) -> Device {
        self.device
    }

    pub fn meta(&self) -> &RoformerMeta {
        &self.meta
    }

    /// Runs the model over a stereo signal at [`SAMPLE_RATE`]; returns one [`Stem`] per model stem.
    /// `progress(done, total)` after each window; `cancel` aborts at the next window.
    pub fn separate(
        &mut self,
        input: &[Vec<f32>; 2],
        mut progress: impl FnMut(usize, usize),
        cancel: &AtomicBool,
    ) -> Result<Vec<Stem>> {
        let (chunk, step) = (self.meta.chunk, self.meta.chunk / self.meta.overlap.max(1));
        let border = chunk - step; // MSST pads the song's ends by this much
        let fade = chunk / 10;
        let n = input[0].len();
        ensure!(n > 0 && input[1].len() == n, "empty or uneven input");
        let s_n = self.meta.stems.len();

        let padded = border > 0 && n > 2 * border;
        let audio: [Vec<f32>; 2] = if padded {
            [crate::stft::reflect_pad(&input[0], border, border), crate::stft::reflect_pad(&input[1], border, border)]
        } else {
            input.clone()
        };
        let len = audio[0].len();

        let mut window = vec![1f32; chunk];
        for i in 0..fade {
            let v = i as f32 / (fade - 1) as f32; // torch.linspace(0, 1, fade)
            window[i] = v;
            window[chunk - 1 - i] = v;
        }

        let mut result = vec![[vec![0f32; len], vec![0f32; len]]; s_n];
        let mut counter = vec![0f32; len];
        let starts: Vec<usize> = (0..len).step_by(step).collect();
        progress(0, starts.len());
        for (k, &start) in starts.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let size = (len - start).min(chunk);
            let part: [Vec<f32>; 2] = std::array::from_fn(|c| {
                let x = &audio[c][start..start + size];
                if size == chunk {
                    x.to_vec()
                } else if size > chunk / 2 {
                    crate::stft::reflect_pad(x, 0, chunk - size)
                } else {
                    let mut v = x.to_vec();
                    v.resize(chunk, 0.0);
                    v
                }
            });
            let pred = self.run_chunk(&part)?;

            let mut blend = window.clone();
            if start == 0 {
                blend[..fade].fill(1.0);
            } else if start + step >= len {
                blend[chunk - fade..].fill(1.0);
            }
            for (s, p) in pred.iter().enumerate() {
                for c in 0..2 {
                    for i in 0..size {
                        result[s][c][start + i] += p[c][i] * blend[i];
                    }
                }
            }
            for i in 0..size {
                counter[start + i] += blend[i];
            }
            progress(k + 1, starts.len());
        }

        let off = if padded { border } else { 0 };
        Ok(result
            .into_iter()
            .zip(&self.meta.stems)
            .map(|(chans, name)| Stem {
                name: name.clone(),
                channels: chans.map(|ch| (0..n).map(|i| ch[off + i] / counter[off + i]).collect()),
            })
            .collect())
    }

    /// One window of exactly `chunk` samples: per stem, the stereo prediction.
    fn run_chunk(&mut self, part: &[Vec<f32>; 2]) -> Result<Vec<[Vec<f32>; 2]>> {
        let (bins, t) = (self.stft.bins(), self.meta.frames);
        let stft = &self.stft;
        let specs: Vec<Vec<Vec<Complex32>>> = part.par_iter().map(|x| stft.spec(x)).collect();
        ensure!(specs[0].len() == t, "got {} frames, model wants {t}", specs[0].len());

        // (1, bins*2, T, 2): stereo interleaved along frequency, (re, im) last
        let mut spec = vec![0f32; bins * 2 * t * 2];
        for (c, sp) in specs.iter().enumerate() {
            for (ti, frame) in sp.iter().enumerate() {
                for (f, z) in frame.iter().enumerate() {
                    let o = ((f * 2 + c) * t + ti) * 2;
                    spec[o] = z.re;
                    spec[o + 1] = z.im;
                }
            }
        }
        let outputs = self.session.run(infer::ort::inputs![
            "spec" => Tensor::from_array(([1usize, bins * 2, t, 2], spec))?,
        ])?;
        let (ms, mask) = outputs["mask"].try_extract_tensor::<f32>()?;
        let s_n = self.meta.stems.len();
        let k_n = self.meta.freq_indices.len();
        ensure!(ms.iter().copied().eq([1, s_n as i64, k_n as i64, t as i64, 2]), "mask shape {ms:?}");
        // all of it: a GPU that goes wrong may do so anywhere, and the caller then retries elsewhere
        ensure!(mask.iter().all(|v| v.is_finite()), "model produced non-finite output");

        let fi = &self.meta.freq_indices;
        let nbf = &self.meta.num_bands_per_freq;
        (0..s_n)
            .into_par_iter()
            .map(|s| {
                // sum the masks of every band covering a bin, then average
                let mut m = vec![Complex32::new(0.0, 0.0); bins * 2 * t];
                let base = s * k_n * t * 2;
                for (k, &idx) in fi.iter().enumerate() {
                    for ti in 0..t {
                        let o = base + (k * t + ti) * 2;
                        m[idx * t + ti] += Complex32::new(mask[o], mask[o + 1]);
                    }
                }
                let chans: [Vec<f32>; 2] = std::array::from_fn(|c| {
                    stft.istft(t, |f, ti| {
                        if f == 0 {
                            return Complex32::new(0.0, 0.0); // zero_dc
                        }
                        let idx = f * 2 + c;
                        specs[c][ti][f] * m[idx * t + ti] / (nbf[f].max(1) as f32)
                    })
                });
                Ok(chans)
            })
            .collect()
    }
}
