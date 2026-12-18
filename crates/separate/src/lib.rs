//! HTDemucs source separation.
//!
//! The neural core runs in ONNX Runtime (exported by tools/model-lab/export_htdemucs.py, with a
//! sibling `<model>.json` describing it). Everything around it reproduces PyTorch Demucs:
//! global normalisation (`demucs.separate`), overlapping chunks with a triangular cross-fade
//! (`demucs.apply.apply_model`, shifts=0, overlap=0.25), and `HTDemucs._spec/_ispec`
//! (torch.stft/istft, normalized, reflect padding). Verified against PyTorch to 54+ dB SDR
//! with tools/model-lab/compare.py; re-run it after touching this file.

mod roformer;
mod stft;

use anyhow::{bail, ensure, Context, Result};
use infer::ort::session::Session;
use infer::ort::value::Tensor;
use infer::Device;
use rayon::prelude::*;
use realfft::num_complex::Complex32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub use roformer::{Roformer, RoformerMeta};
pub use stft::{Stft, TorchStft};

/// Sample rate every HTDemucs model works at.
pub const SAMPLE_RATE: u32 = 44_100;

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ModelMeta {
    pub name: String,
    pub sources: Vec<String>,
    pub samplerate: u32,
    pub segment_len: usize,
    pub nfft: usize,
    pub hop: usize,
    pub freqs: usize,
    pub frames: usize,
}

/// One separated source, stereo, at [`SAMPLE_RATE`].
pub struct Stem {
    pub name: String,
    pub channels: [Vec<f32>; 2],
}

pub struct Separator {
    meta: ModelMeta,
    session: Session,
    /// Where it opened: one of the requested device's candidates.
    device: Device,
    stft: Stft,
}

impl Separator {
    /// Opens `model` (`.onnx`, with `.json` metadata next to it).
    pub fn open(model: &Path, device: Device, cache_dir: Option<&Path>) -> Result<Self> {
        let meta_path = model.with_extension("json");
        let meta: ModelMeta = serde_json::from_str(
            &std::fs::read_to_string(&meta_path).with_context(|| format!("read {}", meta_path.display()))?,
        )?;
        ensure!(meta.samplerate == SAMPLE_RATE, "model sample rate {}", meta.samplerate);
        ensure!(meta.hop * 4 == meta.nfft && meta.freqs == meta.nfft / 2, "unexpected STFT params");
        let (session, device) = infer::open(model, device, cache_dir)?;
        Ok(Self { stft: Stft::new(meta.nfft, meta.hop), meta, session, device })
    }

    /// The device the model runs on (for `Auto`, the one it picked).
    pub fn device(&self) -> Device {
        self.device
    }

    pub fn meta(&self) -> &ModelMeta {
        &self.meta
    }

    /// Separates a stereo mix at [`SAMPLE_RATE`]. `progress(done, total)` is called after each
    /// chunk; setting `cancel` aborts with an error at the next chunk boundary.
    pub fn separate(
        &mut self,
        mix: &[Vec<f32>; 2],
        mut progress: impl FnMut(usize, usize),
        cancel: &AtomicBool,
    ) -> Result<Vec<Stem>> {
        let n = mix[0].len();
        ensure!(mix[1].len() == n, "channel lengths differ");
        ensure!(n > 1, "empty input");

        // demucs.separate: normalise by the mono reference (torch .std() is unbiased)
        let refm = (0..n).map(|i| (mix[0][i] as f64 + mix[1][i] as f64) / 2.0);
        let mean = refm.clone().sum::<f64>() / n as f64;
        let std = (refm.map(|v| (v - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0)).sqrt().max(1e-8);
        let norm = |c: &Vec<f32>| c.iter().map(|&v| ((v as f64 - mean) / std) as f32).collect::<Vec<_>>();
        let mix = [norm(&mix[0]), norm(&mix[1])];

        let l = self.meta.segment_len;
        let s_n = self.meta.sources.len();
        let stride = (0.75 * l as f64) as usize;
        let max_w = (l / 2) as f32;
        let weight: Vec<f32> =
            (0..l).map(|i| if i < l / 2 { (i + 1) as f32 } else { (l - i) as f32 } / max_w).collect();

        let mut out: Vec<[Vec<f32>; 2]> = (0..s_n).map(|_| [vec![0f32; n], vec![0f32; n]]).collect();
        let mut sum_w = vec![0f32; n];
        let offsets: Vec<usize> = (0..n).step_by(stride).collect();
        progress(0, offsets.len());
        for (ci, &offset) in offsets.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let chunk_len = l.min(n - offset);
            // TensorChunk.padded: centred, real neighbouring audio as context, zeros past the ends
            let delta = l - chunk_len;
            let start = offset as isize - (delta / 2) as isize;
            let take = |c: &Vec<f32>| -> Vec<f32> {
                (0..l as isize)
                    .map(|i| usize::try_from(start + i).ok().filter(|&j| j < n).map_or(0.0, |j| c[j]))
                    .collect()
            };
            let y = self.run_chunk(&[take(&mix[0]), take(&mix[1])])?;
            let trim = delta / 2; // center_trim
            for (dst, src) in out.iter_mut().zip(&y) {
                for c in 0..2 {
                    let d = &mut dst[c][offset..offset + chunk_len];
                    for ((d, s), w) in d.iter_mut().zip(&src[c][trim..trim + chunk_len]).zip(&weight) {
                        *d += w * s;
                    }
                }
            }
            for (s, w) in sum_w[offset..offset + chunk_len].iter_mut().zip(&weight) {
                *s += w;
            }
            progress(ci + 1, offsets.len());
        }

        let stems = out
            .into_par_iter()
            .zip(self.meta.sources.par_iter())
            .map(|(mut chans, name)| {
                for c in chans.iter_mut() {
                    for (v, w) in c.iter_mut().zip(&sum_w) {
                        *v = ((*v / w) as f64 * std + mean) as f32;
                    }
                }
                Stem { name: name.clone(), channels: chans }
            })
            .collect();
        Ok(stems)
    }

    /// One fixed-length chunk (2 x L) -> sources (S x 2 x L), like `HTDemucs.forward`.
    fn run_chunk(&mut self, chunk: &[Vec<f32>; 2]) -> Result<Vec<[Vec<f32>; 2]>> {
        let (l, fq, t) = (self.meta.segment_len, self.meta.freqs, self.meta.frames);
        let s_n = self.meta.sources.len();

        let specs: Vec<Vec<Vec<Complex32>>> = chunk.par_iter().map(|c| self.stft.spec(c)).collect();
        ensure!(specs[0].len() == t, "frames {} != {t}", specs[0].len());
        // complex-as-channels: [ch0.re, ch0.im, ch1.re, ch1.im], each F x T
        let mut mag = vec![0f32; 4 * fq * t];
        for (c, sp) in specs.iter().enumerate() {
            for (ti, frame) in sp.iter().enumerate() {
                for (f, z) in frame.iter().enumerate() {
                    mag[(2 * c * fq + f) * t + ti] = z.re;
                    mag[((2 * c + 1) * fq + f) * t + ti] = z.im;
                }
            }
        }
        let mix = [chunk[0].as_slice(), chunk[1].as_slice()].concat();

        let outputs = self.session.run(infer::ort::inputs![
            "mix" => Tensor::from_array(([1usize, 2, l], mix))?,
            "mag" => Tensor::from_array(([1usize, 4, fq, t], mag))?,
        ])?;
        let (xs, x) = outputs["x"].try_extract_tensor::<f32>()?;
        let (xts, xt) = outputs["xt"].try_extract_tensor::<f32>()?;
        ensure!(xs.iter().copied().eq([1, s_n as i64, 4, fq as i64, t as i64]), "x shape {xs:?}");
        ensure!(xts.iter().copied().eq([1, s_n as i64, 2, l as i64]), "xt shape {xts:?}");
        // all of it: a GPU that goes wrong may do so anywhere, and the caller then retries elsewhere
        ensure!(x.iter().chain(xt).all(|v| v.is_finite()), "model produced non-finite output");

        let stft = &self.stft;
        let chans: Vec<Vec<f32>> = (0..s_n * 2)
            .into_par_iter()
            .map(|sc| {
                let (s, c) = (sc / 2, sc % 2);
                let re = (s * 4 + 2 * c) * fq * t;
                let im = (s * 4 + 2 * c + 1) * fq * t;
                let mut y = stft.ispec(t, l, |f, ti| Complex32::new(x[re + f * t + ti], x[im + f * t + ti]));
                let xt0 = sc * l;
                for (v, a) in y.iter_mut().zip(&xt[xt0..xt0 + l]) {
                    *v += a;
                }
                y
            })
            .collect();
        let mut it = chans.into_iter();
        Ok((0..s_n).map(|_| [it.next().unwrap(), it.next().unwrap()]).collect())
    }
}
