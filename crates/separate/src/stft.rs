//! STFT / iSTFT with exactly the semantics of `HTDemucs._spec` / `_ispec`
//! (torch.stft/istft, `normalized=True`, `center=True`, reflect padding, periodic Hann).

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// torch "reflect" padding (edge sample not repeated). Requires `left, right < x.len()`.
pub fn reflect_pad(x: &[f32], left: usize, right: usize) -> Vec<f32> {
    let n = x.len() as isize;
    (-(left as isize)..n + right as isize)
        .map(|i| {
            let j = if i < 0 {
                -i
            } else if i >= n {
                2 * (n - 1) - i
            } else {
                i
            };
            x[j as usize]
        })
        .collect()
}

pub struct Stft {
    nfft: usize,
    hop: usize,
    win: Vec<f32>,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
}

impl Stft {
    pub fn new(nfft: usize, hop: usize) -> Self {
        assert_eq!(hop * 4, nfft, "HTDemucs uses hop = nfft / 4");
        let mut p = RealFftPlanner::<f32>::new();
        let win = (0..nfft)
            .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / nfft as f64).cos()) as f32)
            .collect();
        Self { nfft, hop, win, fwd: p.plan_fft_forward(nfft), inv: p.plan_fft_inverse(nfft) }
    }

    /// `HTDemucs._spec` for one channel of length L: `ceil(L / hop)` frames of `nfft / 2` bins.
    pub fn spec(&self, x: &[f32]) -> Vec<Vec<Complex32>> {
        let (nfft, hl) = (self.nfft, self.hop);
        let le = x.len().div_ceil(hl);
        let pad = hl / 2 * 3;
        let x = reflect_pad(x, pad, pad + le * hl - x.len());
        let x = reflect_pad(&x, nfft / 2, nfft / 2); // torch.stft(center=True)
        debug_assert_eq!(1 + (x.len() - nfft) / hl, le + 4);
        let norm = 1.0 / (nfft as f32).sqrt();
        let mut buf = self.fwd.make_input_vec();
        let mut spec = self.fwd.make_output_vec();
        let mut scratch = self.fwd.make_scratch_vec();
        (2..2 + le)
            .map(|t| {
                for ((b, s), w) in buf.iter_mut().zip(&x[t * hl..t * hl + nfft]).zip(&self.win) {
                    *b = s * w;
                }
                self.fwd.process_with_scratch(&mut buf, &mut spec, &mut scratch).expect("fft sizes");
                spec[..nfft / 2].iter().map(|c| c * norm).collect()
            })
            .collect()
    }

    /// `HTDemucs._ispec(z, length)` for one channel; `bin(f, t)` gives bin f < nfft/2 of frame t.
    pub fn ispec(&self, frames: usize, length: usize, bin: impl Fn(usize, usize) -> Complex32) -> Vec<f32> {
        let (nfft, hl) = (self.nfft, self.hop);
        let n_frames = frames + 4; // F.pad(z, (2, 2))
        let ola_len = nfft + hl * (n_frames - 1);
        let mut y = vec![0f32; ola_len];
        let mut env = vec![0f32; ola_len];
        // normalized=True multiplies by sqrt(nfft); realfft's inverse is unnormalised (x nfft)
        let scale = (nfft as f32).sqrt() / nfft as f32;
        let mut spec = self.inv.make_input_vec();
        let mut buf = self.inv.make_output_vec();
        let mut scratch = self.inv.make_scratch_vec();
        for k in 0..n_frames {
            let off = k * hl;
            for i in 0..nfft {
                env[off + i] += self.win[i] * self.win[i];
            }
            if k < 2 || k >= frames + 2 {
                continue; // zero-padded frames contribute nothing
            }
            for (f, s) in spec[..nfft / 2].iter_mut().enumerate() {
                *s = bin(f, k - 2) * scale;
            }
            spec[0].im = 0.0; // irfft ignores the imaginary part of DC / Nyquist
            spec[nfft / 2] = Complex32::new(0.0, 0.0); // F.pad(z, (0, 0, 0, 1))
            self.inv.process_with_scratch(&mut spec, &mut buf, &mut scratch).expect("fft sizes");
            for i in 0..nfft {
                y[off + i] += buf[i] * self.win[i];
            }
        }
        for (v, e) in y.iter_mut().zip(&env) {
            if *e > 1e-11 {
                *v /= e;
            }
        }
        let start = nfft / 2 + hl / 2 * 3; // istft(center=True), then x[pad: pad + length]
        y[start..start + length].to_vec()
    }
}

/// Plain `torch.stft` / `torch.istft` with `center=True` (reflect padding), a periodic Hann window
/// of length `nfft`, `normalized=False`, one-sided: what the RoFormer models use. Any hop works.
pub struct TorchStft {
    nfft: usize,
    hop: usize,
    win: Vec<f32>,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
}

impl TorchStft {
    pub fn new(nfft: usize, hop: usize) -> Self {
        let mut p = RealFftPlanner::<f32>::new();
        let win = (0..nfft).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / nfft as f32).cos()).collect();
        Self { nfft, hop, win, fwd: p.plan_fft_forward(nfft), inv: p.plan_fft_inverse(nfft) }
    }

    pub fn bins(&self) -> usize {
        self.nfft / 2 + 1
    }

    /// `1 + len / hop` frames of `nfft / 2 + 1` bins. Requires `len > nfft / 2` (reflect padding).
    pub fn spec(&self, x: &[f32]) -> Vec<Vec<Complex32>> {
        let (nfft, hop) = (self.nfft, self.hop);
        let x = reflect_pad(x, nfft / 2, nfft / 2);
        let frames = 1 + (x.len() - nfft) / hop;
        let mut buf = self.fwd.make_input_vec();
        let mut scratch = self.fwd.make_scratch_vec();
        (0..frames)
            .map(|k| {
                for (i, b) in buf.iter_mut().enumerate() {
                    *b = x[k * hop + i] * self.win[i];
                }
                let mut out = self.fwd.make_output_vec();
                self.fwd.process_with_scratch(&mut buf, &mut out, &mut scratch).expect("fft sizes");
                out
            })
            .collect()
    }

    /// Inverse of `spec` for `frames` frames: `(frames - 1) * hop` samples, as `torch.istft` gives
    /// without `length`. `bin(f, t)` is bin `f` (of `nfft / 2 + 1`) of frame `t`.
    pub fn istft(&self, frames: usize, bin: impl Fn(usize, usize) -> Complex32) -> Vec<f32> {
        let (nfft, hop) = (self.nfft, self.hop);
        let ola_len = nfft + hop * (frames - 1);
        let mut y = vec![0f32; ola_len];
        let mut env = vec![0f32; ola_len];
        let scale = 1.0 / nfft as f32; // realfft's inverse is unnormalised
        let mut spec = self.inv.make_input_vec();
        let mut buf = self.inv.make_output_vec();
        let mut scratch = self.inv.make_scratch_vec();
        for k in 0..frames {
            for (f, s) in spec.iter_mut().enumerate() {
                *s = bin(f, k) * scale;
            }
            spec[0].im = 0.0; // irfft ignores the imaginary part of DC and Nyquist
            spec[nfft / 2].im = 0.0;
            self.inv.process_with_scratch(&mut spec, &mut buf, &mut scratch).expect("fft sizes");
            let off = k * hop;
            for i in 0..nfft {
                y[off + i] += buf[i] * self.win[i];
                env[off + i] += self.win[i] * self.win[i];
            }
        }
        for (v, e) in y.iter_mut().zip(&env) {
            if *e > 1e-11 {
                *v /= e;
            }
        }
        y[nfft / 2..nfft / 2 + hop * (frames - 1)].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflect_pad_matches_torch() {
        // torch.nn.functional.pad(tensor([1,2,3,4]), (2, 3), mode="reflect") -> 3 2 1 2 3 4 3 2 1
        assert_eq!(reflect_pad(&[1., 2., 3., 4.], 2, 3), vec![3., 2., 1., 2., 3., 4., 3., 2., 1.]);
    }

    #[test]
    fn spec_then_ispec_reconstructs() {
        let stft = Stft::new(4096, 1024);
        let len: usize = 20_000; // deliberately not a multiple of hop
        let x: Vec<f32> = (0..len)
            .map(|i| {
                let t = i as f32 / 44_100.0;
                0.5 * (2.0 * std::f32::consts::PI * 220.0 * t).sin()
                    + 0.2 * (2.0 * std::f32::consts::PI * 3_000.0 * t).cos()
            })
            .collect();
        let spec = stft.spec(&x);
        assert_eq!(spec.len(), len.div_ceil(1024));
        let y = stft.ispec(spec.len(), len, |f, t| spec[t][f]);
        let max_err = |r: std::ops::Range<usize>| r.map(|i| (x[i] - y[i]).abs()).fold(0f32, f32::max);
        // _ispec zero-pads two frames at each end, so HTDemucs' own round trip is lossy within
        // nfft/2 of the edges (the chunk cross-fade hides it). PyTorch on this exact signal:
        // whole-signal max error 0.3234, < 5e-7 once 2048 samples are ignored at each end
        // (tools/model-lab/spec_roundtrip.py). Match both.
        let whole = max_err(0..len);
        assert!((whole - 0.3234).abs() < 1e-3, "whole-signal error {whole}, PyTorch gives 0.3234");
        let inner = max_err(2048..len - 2048);
        assert!(inner < 1e-5, "interior reconstruction error {inner}");
    }

    #[test]
    fn torch_stft_roundtrip_with_odd_hop() {
        let st = TorchStft::new(2048, 441);
        let n = 441 * 300;
        let x: Vec<f32> = (0..n).map(|i| ((i as f32 * 0.01).sin() + (i as f32 * 0.37).cos() * 0.3) * 0.5).collect();
        let s = st.spec(&x);
        assert_eq!(s.len(), 301);
        assert_eq!(s[0].len(), 1025);
        let y = st.istft(s.len(), |f, t| s[t][f]);
        assert_eq!(y.len(), n);
        let err = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(err < 1e-4, "max error {err}");
    }
}
