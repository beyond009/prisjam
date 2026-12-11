//! Chord recognition with LVC (Jiang, Chen, Li, Xia: "Large-Vocabulary Chord Transcription via
//! Chord Structure Decomposition", ISMIR 2019; music-x-lab, MIT), exported by
//! tools/model-lab/export_lvc.py: the authors' five networks averaged in one ONNX file.
//!
//! As their `chord_recognition.py`: mono 22050 Hz, librosa's hybrid CQT (288 bins, 36 per octave
//! from F#0, tuning estimated), bins 18..270 to the networks; each dictionary chord scored per
//! frame from the six heads (triad, bass, 7th, 9th, 11th, 13th), then Viterbi with a fixed penalty
//! for changing chord (no beats). Checked against the Python reference in the tests.

use crate::cqt::{estimate_tuning, hybrid_cqt, Cqt, CqtParams};
use anyhow::{ensure, Context, Result};
use infer::ort::session::Session;
use infer::ort::value::Tensor;
use infer::Device;
use std::path::Path;

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ChordMeta {
    pub name: String,
    pub sample_rate: u32,
    pub hop: usize,
    pub fmin: f64,
    pub n_bins: usize,
    pub bins_per_octave: usize,
    pub slice_start: usize,
    pub slice_len: usize,
    pub change_penalty: f64,
    /// Harte-style names ("N", "C:maj", "A:min7/b3", …), in dictionary order.
    pub chords: Vec<String>,
    /// For each chord, its index in each of the six heads (-1: the head doesn't take part).
    pub heads: Vec<[i32; 6]>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChordSpan {
    pub start: f64,
    pub end: f64,
    /// Harte-style name; "N" for no chord.
    pub chord: String,
}

/// Per-frame probabilities of the six heads, each `(frames, width)` row-major.
pub struct HeadProbs {
    pub frames: usize,
    pub heads: Vec<(usize, Vec<f32>)>,
}

pub struct ChordRecognizer {
    meta: ChordMeta,
    session: Session,
}

const HEADS: [&str; 6] = ["triad", "bass", "seventh", "ninth", "eleventh", "thirteenth"];

impl ChordRecognizer {
    pub fn open(model: &Path, device: Device, cache_dir: Option<&Path>) -> Result<Self> {
        let meta_path = model.with_extension("json");
        let meta: ChordMeta = serde_json::from_str(
            &std::fs::read_to_string(&meta_path).with_context(|| format!("read {}", meta_path.display()))?,
        )?;
        ensure!(meta.chords.len() == meta.heads.len(), "chord dictionary and head indices differ in length");
        let session = infer::session(model, device, cache_dir)?;
        Ok(Self { meta, session })
    }

    pub fn meta(&self) -> &ChordMeta {
        &self.meta
    }

    pub fn cqt_params(&self) -> CqtParams {
        CqtParams {
            sample_rate: self.meta.sample_rate,
            hop: self.meta.hop,
            fmin: self.meta.fmin,
            n_bins: self.meta.n_bins,
            bins_per_octave: self.meta.bins_per_octave,
        }
    }

    /// The networks' averaged head probabilities for a CQT.
    pub fn probs(&mut self, cqt: &Cqt) -> Result<HeadProbs> {
        let (s, w) = (self.meta.slice_start, self.meta.slice_len);
        ensure!(cqt.bins >= s + w, "CQT has {} bins, the model needs {}", cqt.bins, s + w);
        let t = cqt.frames;
        let mut x = Vec::with_capacity(t * w);
        for f in 0..t {
            x.extend_from_slice(&cqt.data[f * cqt.bins + s..f * cqt.bins + s + w]);
        }
        let out = self.session.run(infer::ort::inputs!["cqt" => Tensor::from_array(([1usize, t, w], x))?])?;
        let mut heads = Vec::new();
        for name in HEADS {
            let (shape, v) = out[name].try_extract_tensor::<f32>()?;
            ensure!(shape.len() == 2 && shape[0] as usize == t, "unexpected {name} shape {shape:?}");
            heads.push((shape[1] as usize, v.to_vec()));
        }
        Ok(HeadProbs { frames: t, heads })
    }

    /// Viterbi over the chord dictionary (XHMMDecoder.decode without beats): one chord per frame.
    pub fn decode(&self, p: &HeadProbs) -> Vec<usize> {
        let n = p.frames;
        let k = self.meta.chords.len();
        if n == 0 {
            return Vec::new();
        }
        let obs = |t: usize, c: usize| -> f64 {
            let mut s = 0.0;
            for (h, &i) in self.meta.heads[c].iter().enumerate() {
                if i >= 0 {
                    let (width, v) = &p.heads[h];
                    s += (v[t * width + i as usize] as f64).ln();
                }
            }
            s
        };
        let mut dp: Vec<f64> = (0..k).map(|c| if c == 0 { obs(0, 0) } else { f64::NEG_INFINITY }).collect();
        let mut pre = vec![0u16; n * k];
        let mut next = vec![0f64; k];
        for t in 1..n {
            let best = argmax(&dp);
            let change = dp[best] - self.meta.change_penalty;
            for c in 0..k {
                let stay = dp[c] > change;
                pre[t * k + c] = if stay { c as u16 } else { best as u16 };
                next[c] = dp[c].max(change) + obs(t, c);
            }
            std::mem::swap(&mut dp, &mut next);
        }
        let mut path = vec![0usize; n];
        path[n - 1] = argmax(&dp);
        for t in (1..n).rev() {
            path[t - 1] = pre[t * k + path[t]] as usize;
        }
        path
    }

    /// Chords of a mono signal at the model's sample rate.
    pub fn recognize(&mut self, mono: &[f32]) -> Result<Vec<ChordSpan>> {
        let params = self.cqt_params();
        let tuning = estimate_tuning(mono, params.sample_rate, params.bins_per_octave);
        let cqt = hybrid_cqt(mono, &params, tuning);
        let p = self.probs(&cqt)?;
        Ok(self.spans(&self.decode(&p)))
    }

    /// Frame labels to spans (frame `i` covers `[i, i+1) * hop / sr`).
    pub fn spans(&self, path: &[usize]) -> Vec<ChordSpan> {
        let dt = self.meta.hop as f64 / self.meta.sample_rate as f64;
        let mut out = Vec::new();
        let mut start = 0;
        for i in 0..path.len() {
            if i + 1 == path.len() || path[i + 1] != path[i] {
                out.push(ChordSpan {
                    start: start as f64 * dt,
                    end: (i + 1) as f64 * dt,
                    chord: self.meta.chords[path[i]].clone(),
                });
                start = i + 1;
            }
        }
        out
    }
}

/// First index of the largest value (numpy's argmax).
fn argmax(v: &[f64]) -> usize {
    let mut b = 0;
    for i in 1..v.len() {
        if v[i] > v[b] {
            b = i;
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn read_f32(p: &Path) -> Vec<f32> {
        std::fs::read(p).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
    }

    /// Against `export_lvc.py --dump $PRISJAM_LVC_REF` (librosa + the authors' networks).
    #[test]
    #[ignore = "needs the exported model and a reference dump"]
    fn matches_the_python_reference() {
        let dir = PathBuf::from(std::env::var("PRISJAM_LVC_REF").unwrap_or("/tmp/pj_lvc_ref".into()));
        let model = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/chords_lvc.onnx"));
        let reference: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("ref.json")).unwrap()).unwrap();
        let mut r = ChordRecognizer::open(&model, Device::Cpu, None).unwrap();
        let audio = read_f32(&dir.join("audio_22050.f32"));
        let params = r.cqt_params();

        let tuning = estimate_tuning(&audio, params.sample_rate, params.bins_per_octave);
        let want_tuning = reference["tuning"].as_f64().unwrap();
        eprintln!("tuning: ours {tuning:.3}, librosa {want_tuning:.3}");
        assert!((tuning - want_tuning).abs() < 0.015);

        let cqt = hybrid_cqt(&audio, &params, want_tuning);
        let want = read_f32(&dir.join("cqt.f32"));
        let frames = reference["frames"].as_u64().unwrap() as usize;
        assert_eq!(cqt.frames, frames, "frame count");
        // relative error per bin, over frames with some energy
        let mut worst = (0.0f64, 0usize);
        let mut total = (0.0f64, 0.0f64);
        for k in 0..cqt.bins {
            let (mut e, mut s) = (0.0f64, 0.0f64);
            for t in 0..frames {
                let (a, b) = (cqt.data[t * cqt.bins + k] as f64, want[t * cqt.bins + k] as f64);
                e += (a - b).powi(2);
                s += b * b;
            }
            total.0 += e;
            total.1 += s;
            let rel = (e / s.max(1e-20)).sqrt();
            if rel > worst.0 {
                worst = (rel, k);
            }
        }
        let overall = (total.0 / total.1).sqrt();
        for k in (0..cqt.bins).step_by(12) {
            let (mut e, mut s, mut ra) = (0.0f64, 0.0f64, 0.0f64);
            for t in 0..frames {
                let (a, b) = (cqt.data[t * cqt.bins + k] as f64, want[t * cqt.bins + k] as f64);
                e += (a - b).powi(2);
                s += b * b;
                ra += a * a;
            }
            eprintln!(
                "  bin {k:>3}: rel err {:.4}, energy ratio ours/librosa {:.4}",
                (e / s.max(1e-20)).sqrt(),
                (ra / s.max(1e-20)).sqrt()
            );
        }
        eprintln!("cqt: overall relative error {overall:.4}, worst bin {} at {:.4}", worst.1, worst.0);
        assert!(overall < 0.02);

        // networks on librosa's CQT = the reference probabilities
        let p = r.probs(&Cqt { frames, bins: cqt.bins, data: want.clone() }).unwrap();
        let want_p = read_f32(&dir.join("probs.f32"));
        let width: usize = p.heads.iter().map(|h| h.0).sum();
        let mut d = 0f32;
        for t in 0..frames {
            let mut off = 0;
            for (w, v) in &p.heads {
                for i in 0..*w {
                    d = d.max((v[t * w + i] - want_p[t * width + off + i]).abs());
                }
                off += w;
            }
        }
        eprintln!("probs from librosa's CQT: max abs diff {d:.2e}");
        assert!(d < 1e-3); // ONNX Runtime vs PyTorch rounding
        let labels: Vec<String> = serde_json::from_value(reference["labels"].clone()).unwrap();
        let ours: Vec<&String> = r.decode(&p).iter().map(|&i| &r.meta.chords[i]).collect();
        assert!(ours.iter().zip(&labels).all(|(a, b)| *a == b), "decoding librosa's CQT differs");

        // and the whole pipeline from audio
        let p2 = r.probs(&cqt).unwrap();
        let all: Vec<&String> = r.decode(&p2).iter().map(|&i| &r.meta.chords[i]).collect();
        let agree = all.iter().zip(&labels).filter(|(a, b)| **a == *b).count() as f64 / labels.len() as f64;
        eprintln!("labels from our CQT agree with the reference on {:.1}% of frames", 100.0 * agree);
        assert!(agree > 0.95);
    }
}
