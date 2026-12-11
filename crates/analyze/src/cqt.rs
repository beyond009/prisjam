//! librosa's `hybrid_cqt` magnitudes (librosa 1.0) and `estimate_tuning`, for the chord model.
//!
//! The upper bins, whose filters are short (≤ 2 hops), are librosa's pseudo-CQT reproduced step by
//! step: a Hann STFT's magnitudes projected onto the magnitudes of the sparsified filter spectra.
//!
//! The other bins are a true CQT. librosa computes those octave by octave on a repeatedly
//! downsampled signal; here each bin is the exact correlation of the song with its filter (Hann
//! window × complex tone, L1-normalised, scaled by √length as librosa's `scale=True`), done in the
//! frequency domain: one FFT of the whole song, then for each bin only the band where its filter's
//! spectrum lives, folded into a small inverse FFT whose samples land exactly on the hop grid.
//! That leaves out only librosa's own approximations (resampling, sparsified filters, ~1 %).

use rayon::prelude::*;
use realfft::num_complex::Complex;
use realfft::RealFftPlanner;
use rustfft::FftPlanner;
use std::f64::consts::PI;

#[derive(Debug, Clone, Copy)]
pub struct CqtParams {
    pub sample_rate: u32,
    pub hop: usize,
    /// Before tuning.
    pub fmin: f64,
    pub n_bins: usize,
    pub bins_per_octave: usize,
}

/// `(frames, n_bins)` magnitudes, row-major, frame `t` centred on sample `t * hop`.
pub struct Cqt {
    pub frames: usize,
    pub bins: usize,
    pub data: Vec<f32>,
}

/// librosa `hybrid_cqt(y, sr, hop_length, fmin, n_bins, bins_per_octave, tuning)` magnitudes, with
/// `tuning` in fractions of a bin (as `estimate_tuning` gives).
pub fn hybrid_cqt(y: &[f32], p: &CqtParams, tuning: f64) -> Cqt {
    let sr = p.sample_rate as f64;
    let bpo = p.bins_per_octave as f64;
    let fmin = p.fmin * 2f64.powf(tuning / bpo);
    let freqs: Vec<f64> = (0..p.n_bins).map(|k| fmin * 2f64.powf(k as f64 / bpo)).collect();
    // filters._relative_bandwidth for evenly spaced bins, then wavelet_lengths (gamma 0)
    let r = 2f64.powf(2.0 / bpo);
    let q = 1.0 / ((r - 1.0) / (r + 1.0));
    let lengths: Vec<f64> = freqs.iter().map(|f| q * sr / f).collect();
    let pseudo: Vec<bool> = lengths.iter().map(|l| 2f64.powf(l.log2().ceil()) < 2.0 * p.hop as f64).collect();
    let n_full = pseudo.iter().filter(|x| !**x).count();

    let frames = 1 + y.len() / p.hop;
    let mut data = vec![0f32; frames * p.n_bins];
    if n_full < p.n_bins {
        let c = pseudo_cqt(y, sr, p.hop, &freqs[n_full..], &lengths[n_full..], frames);
        for t in 0..frames {
            data[t * p.n_bins + n_full..(t + 1) * p.n_bins]
                .copy_from_slice(&c[t * (p.n_bins - n_full)..(t + 1) * (p.n_bins - n_full)]);
        }
    }
    if n_full > 0 {
        let cols = full_cqt(y, sr, p.hop, &freqs[..n_full], &lengths[..n_full], frames);
        for (k, col) in cols.iter().enumerate() {
            for t in 0..frames {
                data[t * p.n_bins + k] = col[t];
            }
        }
    }
    Cqt { frames, bins: p.n_bins, data }
}

/// Number of samples and first sample offset of librosa's wavelet of (fractional) length `l`:
/// `np.arange(-l // 2, l // 2)`.
fn taps(l: f64) -> (usize, i64) {
    let lo = (-l / 2.0).floor() as i64;
    let hi = (l / 2.0).floor() as i64;
    ((hi - lo) as usize, lo)
}

fn hann(n: usize) -> Vec<f64> {
    (0..n).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()).collect()
}

/// pseudo_cqt with librosa's defaults (filter_scale 1, norm 1, sparsity 0.01, Hann).
fn pseudo_cqt(y: &[f32], sr: f64, hop: usize, freqs: &[f64], lengths: &[f64], frames: usize) -> Vec<f32> {
    // __vqt_filter_fft(hop_length=hop)
    let max_len = 2f64.powf(lengths.iter().cloned().fold(0.0, f64::max).log2().ceil()) as usize;
    let n_fft = max_len.max(2usize.pow(1 + (hop as f64).log2().ceil() as u32));
    let half = n_fft / 2 + 1;
    let mut planner = FftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(n_fft);
    let basis: Vec<Vec<(usize, f64)>> = freqs
        .iter()
        .zip(lengths)
        .map(|(&f, &l)| {
            let (n, lo) = taps(l);
            let w = hann(n);
            let norm: f64 = w.iter().sum(); // L1 norm of window × unit phasor
            let lpad = (max_len - n) / 2;
            let mut buf = vec![Complex::new(0.0, 0.0); n_fft];
            for i in 0..n {
                let ph = (lo + i as i64) as f64 * 2.0 * PI * f / sr;
                buf[lpad + i] = Complex::from_polar(w[i] / norm * l / n_fft as f64, ph);
            }
            fft.process(&mut buf);
            let mags: Vec<f64> = buf[..half].iter().map(|c| c.norm()).collect();
            // util.sparsify_rows(quantile=0.01): drop the smallest coefficients holding 1 % of the L1 mass
            let total: f64 = mags.iter().sum();
            let mut sorted = mags.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let mut cum = 0.0;
            let mut thresh = sorted[0];
            for &m in &sorted {
                cum += m / total;
                if cum >= 0.01 {
                    thresh = m;
                    break;
                }
            }
            mags.iter().enumerate().filter(|(_, m)| **m >= thresh).map(|(i, m)| (i, *m)).collect()
        })
        .collect();

    let spec = stft_mag(y, n_fft, hop, frames);
    let scale = 1.0 / (n_fft as f64).sqrt();
    let nb = freqs.len();
    let mut out = vec![0f32; frames * nb];
    out.par_chunks_mut(nb).enumerate().for_each(|(t, row)| {
        let s = &spec[t * half..(t + 1) * half];
        for (k, b) in basis.iter().enumerate() {
            row[k] = (b.iter().map(|&(i, m)| m * s[i]).sum::<f64>() * scale) as f32;
        }
    });
    out
}

/// `|stft(y, n_fft, hop, window="hann", center=True, pad_mode="constant")|`, `(frames, n_fft/2+1)`.
pub(crate) fn stft_mag(y: &[f32], n_fft: usize, hop: usize, frames: usize) -> Vec<f64> {
    let half = n_fft / 2 + 1;
    let w = hann(n_fft);
    let mut planner = RealFftPlanner::<f64>::new();
    let r2c = planner.plan_fft_forward(n_fft);
    let mut out = vec![0f64; frames * half];
    out.par_chunks_mut(half).enumerate().for_each_init(
        || (r2c.make_input_vec(), r2c.make_output_vec(), r2c.make_scratch_vec()),
        |(inp, spec, scratch), (t, row)| {
            let start = (t * hop) as i64 - (n_fft / 2) as i64;
            for (i, v) in inp.iter_mut().enumerate() {
                let j = start + i as i64;
                *v = if j >= 0 && (j as usize) < y.len() { y[j as usize] as f64 * w[i] } else { 0.0 };
            }
            r2c.process_with_scratch(inp, spec, scratch).unwrap();
            for (o, c) in row.iter_mut().zip(spec.iter()) {
                *o = c.norm();
            }
        },
    );
    out
}

/// True-CQT bins: for each, `(frames)` magnitudes.
fn full_cqt(y: &[f32], sr: f64, hop: usize, freqs: &[f64], lengths: &[f64], frames: usize) -> Vec<Vec<f32>> {
    let max_taps = lengths.iter().map(|&l| taps(l).0).max().unwrap();
    // the song sits at `pad` (a multiple of the hop) in a zero buffer long enough that no filter wraps
    let pad = (max_taps / 2 + 1).div_ceil(hop) * hop;
    let need = pad + y.len() + max_taps / 2 + 1;
    let n = smooth_size(need.div_ceil(hop)) * hop;
    let mut planner = RealFftPlanner::<f64>::new();
    let r2c = planner.plan_fft_forward(n);
    let mut buf = r2c.make_input_vec();
    for (i, v) in y.iter().enumerate() {
        buf[pad + i] = *v as f64;
    }
    let mut spec = r2c.make_output_vec();
    r2c.process(&mut buf, &mut spec).unwrap();
    drop(buf);

    const LOBES: f64 = 12.0; // band kept around each bin, in units of the window's bin width
    freqs
        .par_iter()
        .zip(lengths)
        .map(|(&f, &l)| {
            let (nt, _) = taps(l);
            // librosa applies the filter through an FFT product, i.e. as a convolution: the window
            // ends up starting at -floor(n/2) relative to the frame centre
            let lo = -((nt / 2) as i64);
            let norm = nt as f64 / 2.0; // sum of a periodic Hann window
            let omega = 2.0 * PI * f / sr;
            let centre = f / sr * n as f64;
            let width = LOBES * n as f64 / nt as f64;
            let f_lo = ((centre - width).floor().max(0.0)) as usize;
            let f_hi = ((centre + width).ceil() as usize).min(n / 2);
            // the largest power-of-two decimation (dividing the hop) whose IFFT still holds the band
            let mut d = hop;
            while d > 1 && n / d < f_hi - f_lo + 1 {
                d /= 2;
            }
            let m = n / d;
            let mut folded = vec![Complex::new(0.0, 0.0); m];
            for k in f_lo..=f_hi {
                let theta = 2.0 * PI * k as f64 / n as f64 - omega;
                folded[k % m] += spec[k] * filter_response(theta, nt, lo);
            }
            let mut planner = FftPlanner::<f64>::new();
            planner.plan_fft_inverse(m).process(&mut folded);
            let scale = l.sqrt() / norm / n as f64;
            (0..frames).map(|t| (folded[(t * hop + pad) / d].norm() * scale) as f32).collect()
        })
        .collect()
}

/// `Σ_i w[i] e^{iθ(lo+i)}` for the periodic Hann `w` of `n` taps starting at offset `lo`: the
/// spectrum of one bin's correlation filter, in closed form.
fn filter_response(theta: f64, n: usize, lo: i64) -> Complex<f64> {
    let phi = 2.0 * PI / n as f64;
    let geo = |a: f64| -> Complex<f64> {
        // Σ_{i<n} e^{i a i}
        let z = Complex::from_polar(1.0, a);
        let den = z - 1.0;
        if den.norm() < 1e-12 {
            Complex::new(n as f64, 0.0)
        } else {
            (Complex::from_polar(1.0, a * n as f64) - 1.0) / den
        }
    };
    let s = geo(theta) * 0.5 - geo(theta + phi) * 0.25 - geo(theta - phi) * 0.25;
    s * Complex::from_polar(1.0, theta * lo as f64)
}

/// Smallest 2^a·3^b·5^c ≥ n, for a fast FFT.
fn smooth_size(n: usize) -> usize {
    let mut m = n.max(1);
    loop {
        let mut x = m;
        for p in [2, 3, 5] {
            while x.is_multiple_of(p) {
                x /= p;
            }
        }
        if x == 1 {
            return m;
        }
        m += 1;
    }
}

/// librosa `estimate_tuning(y, sr, bins_per_octave)`: the most common deviation, in fractions of
/// a bin, of spectral peaks (piptrack, 150 Hz–4 kHz) from equal temperament at A = 440 Hz.
pub fn estimate_tuning(y: &[f32], sample_rate: u32, bins_per_octave: usize) -> f64 {
    let (n_fft, hop) = (2048, 512);
    let sr = sample_rate as f64;
    let half = n_fft / 2 + 1;
    let frames = 1 + y.len() / hop;
    let s = stft_mag(y, n_fft, hop, frames);
    let bin_hz = sr / n_fft as f64;
    let (mut pitches, mut mags) = (Vec::new(), Vec::new());
    for t in 0..frames {
        let row = &s[t * half..(t + 1) * half];
        let ref_value = 0.1 * row.iter().cloned().fold(f64::MIN, f64::max);
        for k in 1..half - 1 {
            let fk = k as f64 * bin_hz;
            if !(150.0..4000.0).contains(&fk) {
                continue;
            }
            let (c, l, r) = (row[k], row[k - 1], row[k + 1]);
            if !(c > l && c >= r) || c <= ref_value {
                continue;
            }
            let a = r + l - 2.0 * c;
            let b = 0.5 * (r - l);
            let shift = if b.abs() < a.abs() { -b / a } else { 0.0 };
            pitches.push((k as f64 + shift) * bin_hz);
            mags.push(c + 0.5 * b * shift);
        }
    }
    if pitches.is_empty() {
        return 0.0;
    }
    let mut sorted = mags.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mid = sorted.len() / 2;
    let median = if sorted.len() % 2 == 1 { sorted[mid] } else { 0.5 * (sorted[mid - 1] + sorted[mid]) };
    // pitch_tuning(resolution=0.01): histogram of residuals over 100 bins spanning [-0.5, 0.5]
    let mut counts = [0usize; 100];
    for (f, m) in pitches.iter().zip(&mags) {
        if *m < median || *f <= 0.0 {
            continue;
        }
        let mut res = (bins_per_octave as f64 * (f / 27.5).log2()).rem_euclid(1.0);
        if res >= 0.5 {
            res -= 1.0;
        }
        let i = (((res + 0.5) / 0.01).floor() as usize).min(99);
        counts[i] += 1;
    }
    let best = (0..100).fold(0, |b, i| if counts[i] > counts[b] { i } else { b });
    -0.5 + best as f64 * 0.01
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_form_filter_response_matches_the_direct_sum() {
        for (n, lo) in [(1024usize, -512i64), (1023, -512), (5001, -2501)] {
            let w = hann(n);
            for theta in [0.0, 1e-4, 0.003, 0.02, 1.0] {
                let direct: Complex<f64> =
                    (0..n).map(|i| Complex::from_polar(w[i], theta * (lo + i as i64) as f64)).sum();
                let fast = filter_response(theta, n, lo);
                assert!((direct - fast).norm() < 1e-6 * (n as f64), "n {n} θ {theta}: {direct} vs {fast}");
            }
        }
    }

    /// The frequency-domain bins equal a direct time-domain correlation with librosa's wavelet.
    #[test]
    fn full_bins_match_direct_correlation() {
        let sr = 22050.0;
        let y: Vec<f32> = (0..30000)
            .map(|i| ((i as f64 * 0.37).sin() * 0.3 + ((i * 7919) % 1000) as f64 / 3000.0 - 0.17) as f32)
            .collect();
        let freqs = [110.0, 440.0];
        let lengths: Vec<f64> = freqs.iter().map(|f| 51.43 * sr / f).collect();
        let frames = 1 + y.len() / 512;
        let got = full_cqt(&y, sr, 512, &freqs, &lengths, frames);
        for (k, (&f, &l)) in freqs.iter().zip(&lengths).enumerate() {
            let (n, _) = taps(l);
            let lo = -((n / 2) as i64);
            let w = hann(n);
            let norm = n as f64 / 2.0;
            for t in [0usize, 7, 30, frames - 1] {
                let c = (t * 512) as i64;
                let z: Complex<f64> = (0..n)
                    .filter_map(|i| {
                        let j = c + lo + i as i64;
                        (j >= 0 && (j as usize) < y.len()).then(|| {
                            Complex::from_polar(
                                w[i] * y[j as usize] as f64,
                                -2.0 * PI * f / sr * (lo + i as i64) as f64,
                            )
                        })
                    })
                    .sum();
                let want = z.norm() * l.sqrt() / norm;
                let have = got[k][t] as f64;
                assert!((want - have).abs() <= 1e-3 * want.max(1e-3), "bin {k} frame {t}: {want} vs {have}");
                // band truncation
            }
        }
    }
}
