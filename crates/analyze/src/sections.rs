//! Song sections from repetition: where the music changes (boundaries) and which parts are the
//! same kind of part (labels), on the beat grid, without a model.
//!
//! The method chosen in tools/model-lab/sections_lab.py, scored on 142 SALAMI recordings
//! (boundary F at 3 s 50.4, pairwise F 55.1, against 30.1 and 26.4 for "a part every 8 bars"):
//!
//!   frames     one per beat: medians of CQT chroma and MFCCs between beats
//!   labels     spectral clustering after McFee & Ellis (ISMIR 2014): a mutual k-nearest-
//!              neighbour recurrence graph on stacked chroma + MFCC, path-enhanced along
//!              diagonals, plus links between neighbouring beats weighted by timbre similarity;
//!              k-means (k = 5) on the first eigenvectors of its normalised Laplacian
//!   boundaries Foote novelty: a 64-beat checkerboard kernel along the diagonal of the cosine
//!              self-similarity of chroma + MFCC; peaks at least 16 beats apart
//!   parts      each part takes its commonest label; starts moved onto the nearest downbeat;
//!              parts shorter than two bars folded into the one before

use nalgebra::{DMatrix, SymmetricEigen};
use rayon::prelude::*;

use crate::cqt::{estimate_tuning, hybrid_cqt, stft_mag, CqtParams};
use crate::mel::{hz_to_mel, mel_to_hz};

pub const SAMPLE_RATE: u32 = 22_050;
const HOP: usize = 512;
const KINDS: usize = 5;
const NOVELTY_HALF: usize = 32;
const MIN_GAP_BEATS: usize = 16;
const MIN_BARS: f64 = 2.0;

/// One part of the song. `label`s count from 0 in order of first appearance: parts with the same
/// label sound alike (verse, verse).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Part {
    pub start: f64,
    pub end: f64,
    pub label: usize,
}

/// Feature rows, `(frames, dims)` row-major.
struct Rows {
    n: usize,
    d: usize,
    v: Vec<f64>,
}

impl Rows {
    fn row(&self, i: usize) -> &[f64] {
        &self.v[i * self.d..(i + 1) * self.d]
    }
}

/// The parts of a song from mono audio at 22050 Hz and its beats and downbeats (seconds).
/// Empty when the song is too short to say (fewer than 64 beats).
pub fn find_sections(mono: &[f32], beats: &[f64], downbeats: &[f64]) -> Vec<Part> {
    let duration = mono.len() as f64 / SAMPLE_RATE as f64;
    if beats.len() < 64 {
        return Vec::new();
    }
    let (chroma, mfcc) = rayon::join(|| chroma(mono), || mfcc(mono));
    let n = chroma.n.min(mfcc.n);
    let bounds = beat_frames(beats, n);
    let chroma = sync(&chroma, &bounds);
    let mfcc = sync(&mfcc, &bounds);
    let starts: Vec<f64> = bounds[..bounds.len() - 1].iter().map(|&b| (b * HOP) as f64 / SAMPLE_RATE as f64).collect();

    let both = hstack(&zscore(&chroma), &zscore(&mfcc));
    let (labels, novelty) = rayon::join(|| cluster(&both, &mfcc), || novelty_bounds(&both));
    let labels = majority(&novelty, &labels);
    parts(&labels, &novelty, &starts, downbeats, duration)
}

// ---------- features ----------

/// librosa `chroma_cqt`: CQT from C1, 84 bins, folded to 12 pitch classes, each frame scaled
/// to a maximum of 1.
fn chroma(y: &[f32]) -> Rows {
    let p =
        CqtParams { sample_rate: SAMPLE_RATE, hop: HOP, fmin: 32.703_195_662_574_83, n_bins: 84, bins_per_octave: 12 };
    let c = hybrid_cqt(y, &p, estimate_tuning(y, SAMPLE_RATE, 12));
    let mut v = vec![0f64; c.frames * 12];
    for t in 0..c.frames {
        let row = &mut v[t * 12..(t + 1) * 12];
        for b in 0..c.bins {
            row[b % 12] += c.data[t * c.bins + b] as f64;
        }
        let m = row.iter().cloned().fold(0.0, f64::max);
        if m > 0.0 {
            row.iter_mut().for_each(|x| *x /= m);
        }
    }
    Rows { n: c.frames, d: 12, v }
}

/// librosa `mfcc(n_mfcc=14)[1:]`: power STFT (2048, hop 512), 128 Slaney mel bands to sr/2 with
/// area normalisation, dB with an 80 dB floor, orthonormal DCT-II.
fn mfcc(y: &[f32]) -> Rows {
    const N_FFT: usize = 2048;
    const MELS: usize = 128;
    const KEEP: usize = 13;
    let frames = 1 + y.len() / HOP;
    let half = N_FFT / 2 + 1;
    let mag = stft_mag(y, N_FFT, HOP, frames);
    let sr = SAMPLE_RATE as f64;
    let (m0, m1) = (hz_to_mel(0.0), hz_to_mel(sr / 2.0));
    let pts: Vec<f64> = (0..MELS + 2).map(|i| mel_to_hz(m0 + (m1 - m0) * i as f64 / (MELS + 1) as f64)).collect();
    let freqs: Vec<f64> = (0..half).map(|k| sr / 2.0 * k as f64 / (half - 1) as f64).collect();
    let bands: Vec<Vec<(usize, f64)>> = (0..MELS)
        .map(|m| {
            let (lo, c, hi) = (pts[m], pts[m + 1], pts[m + 2]);
            let norm = 2.0 / (hi - lo);
            freqs
                .iter()
                .enumerate()
                .filter_map(|(k, &f)| {
                    let w = ((f - lo) / (c - lo)).min((hi - f) / (hi - c));
                    (w > 0.0).then_some((k, w * norm))
                })
                .collect()
        })
        .collect();
    let mut db = vec![0f64; frames * MELS];
    db.par_chunks_mut(MELS).enumerate().for_each(|(t, row)| {
        let spec = &mag[t * half..(t + 1) * half];
        for (m, band) in bands.iter().enumerate() {
            let p: f64 = band.iter().map(|&(k, w)| w * spec[k] * spec[k]).sum();
            row[m] = 10.0 * p.max(1e-10).log10();
        }
    });
    let floor = db.iter().cloned().fold(f64::MIN, f64::max) - 80.0;
    db.iter_mut().for_each(|x| *x = x.max(floor));
    let basis: Vec<Vec<f64>> = (1..=KEEP)
        .map(|k| {
            let s = (2.0 / MELS as f64).sqrt();
            (0..MELS)
                .map(|n| s * (std::f64::consts::PI * k as f64 * (2 * n + 1) as f64 / (2 * MELS) as f64).cos())
                .collect()
        })
        .collect();
    let mut v = vec![0f64; frames * KEEP];
    v.par_chunks_mut(KEEP).enumerate().for_each(|(t, row)| {
        let x = &db[t * MELS..(t + 1) * MELS];
        for (o, b) in row.iter_mut().zip(&basis) {
            *o = b.iter().zip(x).map(|(a, b)| a * b).sum();
        }
    });
    Rows { n: frames, d: KEEP, v }
}

/// Frame boundaries for beat-synchronous features (librosa `fix_frames`): 0, the frame of every
/// beat, and `n`.
fn beat_frames(beats: &[f64], n: usize) -> Vec<usize> {
    let mut b: Vec<usize> = std::iter::once(0)
        .chain(beats.iter().map(|&t| ((t * SAMPLE_RATE as f64 / HOP as f64).floor().max(0.0) as usize).min(n)))
        .chain(std::iter::once(n))
        .collect();
    b.sort_unstable();
    b.dedup();
    b
}

/// The median of each dimension between consecutive boundaries (librosa `util.sync`).
fn sync(x: &Rows, bounds: &[usize]) -> Rows {
    let m = bounds.len() - 1;
    let mut v = vec![0f64; m * x.d];
    let mut buf = Vec::new();
    for s in 0..m {
        let (a, b) = (bounds[s], bounds[s + 1].max(bounds[s] + 1).min(x.n));
        for d in 0..x.d {
            buf.clear();
            buf.extend((a..b).map(|t| x.v[t * x.d + d]));
            v[s * x.d + d] = median(&mut buf);
        }
    }
    Rows { n: m, d: x.d, v }
}

/// numpy's median: the mean of the two middle values for an even count.
fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_unstable_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

fn zscore(x: &Rows) -> Rows {
    let mut v = x.v.clone();
    for d in 0..x.d {
        let mean = (0..x.n).map(|t| x.v[t * x.d + d]).sum::<f64>() / x.n as f64;
        let var = (0..x.n).map(|t| (x.v[t * x.d + d] - mean).powi(2)).sum::<f64>() / x.n as f64;
        let s = var.sqrt() + 1e-9;
        for t in 0..x.n {
            v[t * x.d + d] = (x.v[t * x.d + d] - mean) / s;
        }
    }
    Rows { n: x.n, d: x.d, v }
}

fn hstack(a: &Rows, b: &Rows) -> Rows {
    let d = a.d + b.d;
    let mut v = Vec::with_capacity(a.n * d);
    for t in 0..a.n {
        v.extend_from_slice(a.row(t));
        v.extend_from_slice(b.row(t));
    }
    Rows { n: a.n, d, v }
}

/// librosa `stack_memory(x, n_steps, mode="edge")`: each frame followed by the `steps - 1` before it.
fn stack_memory(x: &Rows, steps: usize) -> Rows {
    let d = x.d * steps;
    let mut v = Vec::with_capacity(x.n * d);
    for t in 0..x.n {
        for s in 0..steps {
            v.extend_from_slice(x.row(t.saturating_sub(s)));
        }
    }
    Rows { n: x.n, d, v }
}

// ---------- labels: spectral clustering ----------

/// A cluster per beat frame.
fn cluster(both: &Rows, mfcc: &Rows) -> Vec<usize> {
    let x = stack_memory(both, 4);
    let n = x.n;
    let r = path_enhance(&recurrence(&x, 3), n);

    // neighbouring beats, as alike as their timbre
    let step: Vec<f64> =
        (0..n - 1).map(|i| mfcc.row(i + 1).iter().zip(mfcc.row(i)).map(|(a, b)| (a - b).powi(2)).sum()).collect();
    let sigma = {
        let mut s = step.clone();
        let m = median(&mut s);
        if m > 0.0 {
            m
        } else {
            1.0
        }
    };
    let path: Vec<f64> = step.iter().map(|d| (-d / sigma).exp()).collect();
    let deg_path: Vec<f64> =
        (0..n).map(|i| if i > 0 { path[i - 1] } else { 0.0 } + if i + 1 < n { path[i] } else { 0.0 }).collect();
    let deg_rec: Vec<f64> = (0..n).map(|i| r[i * n..(i + 1) * n].iter().sum()).collect();
    let num: f64 = deg_path.iter().zip(&deg_rec).map(|(p, q)| p * (p + q)).sum();
    let den: f64 = deg_path.iter().zip(&deg_rec).map(|(p, q)| (p + q).powi(2)).sum();
    let mu = if den > 0.0 { num / den } else { 0.5 };

    let mut a = DMatrix::<f64>::from_fn(n, n, |i, j| mu * r[i * n + j]);
    for i in 0..n - 1 {
        a[(i, i + 1)] += (1.0 - mu) * path[i];
        a[(i + 1, i)] += (1.0 - mu) * path[i];
    }
    let deg: Vec<f64> = (0..n).map(|i| a.row(i).sum()).map(|d| if d > 0.0 { d } else { 1.0 }).collect();
    let lap =
        DMatrix::<f64>::from_fn(n, n, |i, j| if i == j { 1.0 } else { 0.0 } - a[(i, j)] / (deg[i] * deg[j]).sqrt());
    let eig = SymmetricEigen::new(lap);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&p, &q| eig.eigenvalues[p].total_cmp(&eig.eigenvalues[q]));

    // the first KINDS eigenvectors, smoothed over time, each row scaled by its cumulative norm
    let k = KINDS.min(n);
    let mut vecs = vec![0f64; n * k];
    for (c, &e) in order.iter().take(k).enumerate() {
        let col: Vec<f64> = (0..n).map(|i| eig.eigenvectors[(i, e)]).collect();
        for (i, v) in median_filter(&col, 9).into_iter().enumerate() {
            vecs[i * k + c] = v;
        }
    }
    for i in 0..n {
        let row = &mut vecs[i * k..(i + 1) * k];
        let norm = row.iter().map(|v| v * v).sum::<f64>().sqrt() + 1e-9;
        row.iter_mut().for_each(|v| *v /= norm);
    }
    kmeans(&vecs, n, k, k)
}

/// librosa `recurrence_matrix(x, width, mode="affinity", sym=True)`: links to each frame's k
/// nearest neighbours (none closer than `width` frames in time), kept only where both ends chose
/// each other, as `exp(-distance / median distance to the k-th neighbour)`. Dense `(n, n)`.
fn recurrence(x: &Rows, width: usize) -> Vec<f64> {
    let n = x.n;
    let k = (2.0 * ((n as f64 - 2.0 * width as f64 + 1.0).max(1.0)).sqrt().ceil()) as usize;
    let search = (k + 2 * width).min(n - 1);
    // each row's chosen neighbours: (column, distance)
    let chosen: Vec<Vec<(usize, f64)>> = (0..n)
        .into_par_iter()
        .map(|i| {
            let xi = x.row(i);
            let mut d: Vec<(usize, f64)> = (0..n)
                .filter(|&j| j != i)
                .map(|j| (j, xi.iter().zip(x.row(j)).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt()))
                .collect();
            d.sort_by(|a, b| a.1.total_cmp(&b.1));
            d.truncate(search);
            d.retain(|&(j, _)| i.abs_diff(j) >= width);
            d.truncate(k);
            d
        })
        .collect();
    let mut rec = vec![0f64; n * n];
    for (i, row) in chosen.iter().enumerate() {
        for &(j, d) in row {
            rec[i * n + j] = d;
        }
    }
    // mutual neighbours only (the minimum of a sparse matrix and its transpose)
    let mut sym = vec![0f64; n * n];
    for i in 0..n {
        for j in 0..n {
            let (a, b) = (rec[i * n + j], rec[j * n + i]);
            if a > 0.0 && b > 0.0 {
                sym[i * n + j] = a.min(b);
            }
        }
    }
    let mut kth: Vec<f64> = (0..n)
        .filter_map(|i| {
            let mut d: Vec<f64> = sym[i * n..(i + 1) * n].iter().cloned().filter(|&v| v > 0.0).collect();
            d.sort_by(|a, b| a.total_cmp(b));
            d.truncate(k);
            d.last().copied()
        })
        .collect();
    let bw = if kth.is_empty() { 1.0 } else { median(&mut kth).max(1e-9) };
    sym.iter_mut().filter(|v| **v > 0.0).for_each(|v| *v = (-*v / bw).exp());
    sym
}

/// librosa `path_enhance(r, 7)`: smoothing along diagonals at seven slopes from 1/2 to 2, keeping
/// the largest response, so that repeated passages played a little faster or slower still line up.
fn path_enhance(r: &[f64], n: usize) -> Vec<f64> {
    const LEN: usize = 7;
    let hann: Vec<f64> =
        (0..LEN).map(|m| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * m as f64 / (LEN - 1) as f64).cos()).collect();
    let kernels: Vec<Vec<(i64, i64, f64)>> = (0..7)
        .map(|f| {
            let slope = 2f64.powf(-1.0 + 2.0 * f as f64 / 6.0);
            // the main diagonal's samples (spacing sqrt 2), turned to this slope about the centre
            let theta = slope.atan();
            let (dr, dc) = (theta.cos(), theta.sin());
            let mut taps = std::collections::HashMap::<(i64, i64), f64>::new();
            for (m, &w) in hann.iter().enumerate() {
                let u = (m as f64 - (LEN - 1) as f64 / 2.0) * std::f64::consts::SQRT_2;
                let (pr, pc) = (u * dr, u * dc);
                let (r0, c0) = (pr.floor(), pc.floor());
                let (fr, fc) = (pr - r0, pc - c0);
                for (or, wr) in [(0, 1.0 - fr), (1, fr)] {
                    for (oc, wc) in [(0, 1.0 - fc), (1, fc)] {
                        *taps.entry((r0 as i64 + or, c0 as i64 + oc)).or_default() += w * wr * wc;
                    }
                }
            }
            let sum: f64 = taps.values().sum();
            taps.into_iter().filter(|t| t.1 > 1e-12).map(|((a, b), w)| (a, b, w / sum)).collect()
        })
        .collect();
    let links: Vec<(usize, usize, f64)> =
        (0..n).flat_map(|i| (0..n).map(move |j| (i, j, r[i * n + j]))).filter(|&(_, _, v)| v > 0.0).collect();
    let smoothed: Vec<Vec<f64>> = kernels
        .par_iter()
        .map(|kern| {
            let mut out = vec![0f64; n * n];
            for &(i, j, v) in &links {
                for &(a, b, w) in kern {
                    let (p, q) = (i as i64 + a, j as i64 + b);
                    if p >= 0 && q >= 0 && (p as usize) < n && (q as usize) < n {
                        out[p as usize * n + q as usize] += v * w;
                    }
                }
            }
            out
        })
        .collect();
    (0..n * n).map(|i| smoothed.iter().map(|s| s[i]).fold(0.0, f64::max)).collect()
}

/// scipy `median_filter(x, size)` along one axis, mode "reflect" (d c b a | a b c d | d c b a).
fn median_filter(x: &[f64], size: usize) -> Vec<f64> {
    let n = x.len() as i64;
    let h = (size / 2) as i64;
    let at = |i: i64| -> f64 {
        let mut i = i;
        while i < 0 || i >= n {
            i = if i < 0 { -i - 1 } else { 2 * n - i - 1 };
        }
        x[i as usize]
    };
    let mut buf = Vec::with_capacity(size);
    (0..n)
        .map(|i| {
            buf.clear();
            buf.extend((i - h..=i + h).map(at));
            median(&mut buf)
        })
        .collect()
}

/// k-means with k-means++ starts, the best of ten runs; deterministic.
fn kmeans(x: &[f64], n: usize, d: usize, k: usize) -> Vec<usize> {
    let dist = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(p, q)| (p - q).powi(2)).sum::<f64>();
    let row = |i: usize| &x[i * d..(i + 1) * d];
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut rand = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut best: Option<(f64, Vec<usize>)> = None;
    for _ in 0..10 {
        let mut centres: Vec<Vec<f64>> = vec![row((rand() * n as f64) as usize % n).to_vec()];
        while centres.len() < k {
            let d2: Vec<f64> =
                (0..n).map(|i| centres.iter().map(|c| dist(row(i), c)).fold(f64::MAX, f64::min)).collect();
            let total: f64 = d2.iter().sum();
            let mut pick = rand() * total;
            let mut chosen = n - 1;
            for (i, v) in d2.iter().enumerate() {
                if pick < *v {
                    chosen = i;
                    break;
                }
                pick -= v;
            }
            centres.push(row(chosen).to_vec());
        }
        let mut labels = vec![0usize; n];
        for _ in 0..300 {
            let mut changed = false;
            for (i, label) in labels.iter_mut().enumerate() {
                let l =
                    (0..k).min_by(|&a, &b| dist(row(i), &centres[a]).total_cmp(&dist(row(i), &centres[b]))).unwrap();
                if l != *label {
                    *label = l;
                    changed = true;
                }
            }
            for (c, centre) in centres.iter_mut().enumerate() {
                let members: Vec<usize> = (0..n).filter(|&i| labels[i] == c).collect();
                if members.is_empty() {
                    continue;
                }
                for (dd, v) in centre.iter_mut().enumerate() {
                    *v = members.iter().map(|&i| x[i * d + dd]).sum::<f64>() / members.len() as f64;
                }
            }
            if !changed {
                break;
            }
        }
        let inertia: f64 = (0..n).map(|i| dist(row(i), &centres[labels[i]])).sum();
        if best.as_ref().is_none_or(|(b, _)| inertia < *b) {
            best = Some((inertia, labels));
        }
    }
    best.unwrap().1
}

// ---------- boundaries: novelty ----------

/// Beat frames where one kind of music gives way to another.
fn novelty_bounds(both: &Rows) -> Vec<usize> {
    let x = stack_memory(both, 2);
    let n = x.n;
    let unit: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            let r = x.row(i);
            let norm = r.iter().map(|v| v * v).sum::<f64>().sqrt() + 1e-9;
            r.iter().map(|v| v / norm).collect()
        })
        .collect();
    let h = NOVELTY_HALF;
    let size = 2 * h;
    let std = h as f64 / 2.0;
    let g: Vec<f64> = (0..size).map(|m| (-0.5 * ((m as f64 - (size - 1) as f64 / 2.0) / std).powi(2)).exp()).collect();
    let sign = |m: usize| if m < h { -1.0 } else { 1.0 };
    let sim = |i: usize, j: usize| unit[i].iter().zip(&unit[j]).map(|(a, b)| a * b).sum::<f64>();
    // edge padding: indices outside the song take the first or last frame
    let clamp = |i: i64| i.clamp(0, n as i64 - 1) as usize;
    let mut nov: Vec<f64> = (0..n)
        .into_par_iter()
        .map(|i| {
            let mut s = 0.0;
            for a in 0..size {
                let p = clamp(i as i64 - h as i64 + a as i64);
                for b in 0..size {
                    let q = clamp(i as i64 - h as i64 + b as i64);
                    s += g[a] * g[b] * sign(a) * sign(b) * sim(p, q);
                }
            }
            s.max(0.0)
        })
        .collect();
    let top = nov.iter().cloned().fold(0.0, f64::max) + 1e-9;
    nov.iter_mut().for_each(|v| *v /= top);
    let thr = median_filter(&nov, size + 1);
    let mut peaks: Vec<usize> = (1..n.saturating_sub(1))
        .filter(|&i| nov[i] >= nov[i - 1] && nov[i] > nov[i + 1] && nov[i] > thr[i] + 0.05)
        .collect();
    peaks.sort_by(|&a, &b| nov[b].total_cmp(&nov[a]));
    let mut chosen: Vec<usize> = Vec::new();
    for p in peaks {
        if chosen.iter().all(|&c| p.abs_diff(c) >= MIN_GAP_BEATS) {
            chosen.push(p);
        }
    }
    chosen.sort_unstable();
    chosen
}

/// Each part (between boundaries) gets its commonest cluster.
fn majority(bounds: &[usize], labels: &[usize]) -> Vec<usize> {
    let edges: Vec<usize> =
        std::iter::once(0).chain(bounds.iter().copied()).chain(std::iter::once(labels.len())).collect();
    let mut out = labels.to_vec();
    for w in edges.windows(2) {
        let mut count = [0usize; KINDS];
        for &l in &labels[w[0]..w[1]] {
            count[l.min(KINDS - 1)] += 1;
        }
        let top = (0..KINDS).max_by_key(|&c| (count[c], std::cmp::Reverse(c))).unwrap();
        out[w[0]..w[1]].iter_mut().for_each(|l| *l = top);
    }
    out
}

/// Parts in seconds: starts on the nearest downbeat, none shorter than two bars, labels renumbered
/// by first appearance.
fn parts(labels: &[usize], bounds: &[usize], starts: &[f64], downbeats: &[f64], duration: f64) -> Vec<Part> {
    let bar = if downbeats.len() > 1 {
        let mut d: Vec<f64> = downbeats.windows(2).map(|w| w[1] - w[0]).collect();
        median(&mut d)
    } else {
        2.0
    };
    let snap = |t: f64| -> f64 {
        if downbeats.len() < 2 {
            return t;
        }
        downbeats.iter().cloned().min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs())).unwrap()
    };
    let mut times: Vec<f64> = vec![0.0];
    for &b in bounds {
        let t = snap(starts[b]);
        if t - times.last().unwrap() >= MIN_BARS * bar - 0.1 {
            times.push(t);
        }
    }
    let mut seen: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for (i, &t) in times.iter().enumerate() {
        let end = times.get(i + 1).copied().unwrap_or(duration);
        if end <= t {
            continue;
        }
        // the label heard for most of the part (a folded short part doesn't decide it)
        let mut count = [0usize; KINDS];
        for (f, &s) in starts.iter().enumerate() {
            if s >= t - 1e-6 && s < end - 1e-6 {
                count[labels[f].min(KINDS - 1)] += 1;
            }
        }
        let l = (0..KINDS).max_by_key(|&c| (count[c], std::cmp::Reverse(c))).unwrap();
        let label = seen.iter().position(|&s| s == l).unwrap_or_else(|| {
            seen.push(l);
            seen.len() - 1
        });
        out.push(Part { start: t, end, label });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_filter_reflects_at_the_edges() {
        // scipy.ndimage.median_filter([5, 1, 9, 2, 7], size=3) == [5, 5, 2, 7, 7]
        assert_eq!(median_filter(&[5.0, 1.0, 9.0, 2.0, 7.0], 3), vec![5.0, 5.0, 2.0, 7.0, 7.0]);
    }

    #[test]
    fn parts_snap_fold_and_renumber() {
        let downbeats: Vec<f64> = (0..40).map(|i| i as f64 * 2.0).collect();
        let starts: Vec<f64> = (0..160).map(|i| i as f64 * 0.5).collect();
        let mut labels = vec![3usize; 160];
        labels[32..64].iter_mut().for_each(|l| *l = 1);
        labels[64..70].iter_mut().for_each(|l| *l = 4); // a part of 1.5 bars: folded
        labels[70..].iter_mut().for_each(|l| *l = 3);
        let p = parts(&labels, &[33, 64, 70], &starts, &downbeats, 80.0);
        assert_eq!(p.iter().map(|p| (p.start, p.label)).collect::<Vec<_>>(), vec![(0.0, 0), (16.0, 1), (32.0, 0)]);
        assert_eq!(p.last().unwrap().end, 80.0);
    }
}
