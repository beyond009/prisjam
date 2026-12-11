//! Global key: a pitch-class profile (chroma) from spectral peaks, correlated with the 24
//! rotations of a major and a minor key profile (Krumhansl–Schmuckler method).
//!
//! The chroma uses only peaks of a long-window spectrum between 50 Hz and 2 kHz, after
//! estimating how far the recording is from A = 440 Hz, so detuned recordings still land on
//! the right pitch classes. Every frame counts equally (quiet passages included), skipping
//! near-silence. Run it on the pitched stems (everything but drums) when there are stems.

use separate::TorchStft;

/// Pitch class names, sharps or flats chosen per key the way musicians write them.
const SHARPS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const FLATS: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"];

/// Temperley's profiles from the Kostka–Payne corpus (Temperley 2001, "The Cognition of
/// Basic Musical Structures"): probability that each scale degree occurs in a segment.
const MAJOR: [f64; 12] = [0.748, 0.060, 0.488, 0.082, 0.670, 0.460, 0.096, 0.715, 0.104, 0.366, 0.057, 0.400];
const MINOR: [f64; 12] = [0.712, 0.084, 0.474, 0.618, 0.049, 0.460, 0.105, 0.747, 0.404, 0.067, 0.133, 0.330];

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyScore {
    /// 0 = C … 11 = B
    pub tonic: u8,
    pub minor: bool,
    /// Correlation with the key profile, -1..1.
    pub score: f64,
}

impl KeyScore {
    pub fn name(&self) -> String {
        key_name(self.tonic, self.minor)
    }
}

/// "F# minor", "Bb major": the spelling with fewer accidentals in its key signature.
pub fn key_name(tonic: u8, minor: bool) -> String {
    // The relative major decides the signature. F#/Gb major tie at six accidentals: charts
    // usually write F# major but Eb minor.
    let major_pc = if minor { (tonic + 3) % 12 } else { tonic };
    let flat = matches!(major_pc, 1 | 3 | 5 | 8 | 10) || (minor && major_pc == 6);
    let names = if flat { FLATS } else { SHARPS };
    format!("{} {}", names[tonic as usize % 12], if minor { "minor" } else { "major" })
}

pub struct Chroma {
    /// Energy per pitch class, C first, summing to 1.
    pub bins: [f64; 12],
    /// How far the recording sits from A = 440 Hz, in cents (-50..50).
    pub tuning_cents: f64,
}

const N_FFT: usize = 8192;
const HOP: usize = 2048;
const F_LO: f64 = 50.0;
const F_HI: f64 = 2000.0;

/// Spectral peaks per frame: (fractional MIDI pitch, magnitude).
fn frame_peaks(mono: &[f32], sample_rate: u32) -> Vec<Vec<(f64, f64)>> {
    if mono.len() <= N_FFT / 2 {
        return Vec::new();
    }
    let stft = TorchStft::new(N_FFT, HOP);
    let bin_hz = sample_rate as f64 / N_FFT as f64;
    let (k_lo, k_hi) = ((F_LO / bin_hz).floor() as usize, (F_HI / bin_hz).ceil() as usize);
    stft.spec(mono)
        .iter()
        .map(|frame| {
            let mag: Vec<f64> = frame[..=k_hi + 1].iter().map(|z| z.norm() as f64).collect();
            let max = mag[k_lo..=k_hi].iter().copied().fold(0.0, f64::max);
            let floor = max * 0.01; // -40 dB below the loudest peak in range
            (k_lo.max(1)..=k_hi)
                .filter(|&k| mag[k] > floor && mag[k] > mag[k - 1] && mag[k] >= mag[k + 1])
                .map(|k| {
                    // parabolic interpolation on log magnitude for the true peak frequency
                    let (a, b, c) = (mag[k - 1].max(1e-12).ln(), mag[k].ln(), mag[k + 1].max(1e-12).ln());
                    let den = a - 2.0 * b + c;
                    let off = if den.abs() > 1e-12 { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 };
                    let hz = (k as f64 + off) * bin_hz;
                    (69.0 + 12.0 * (hz / 440.0).log2(), mag[k])
                })
                .collect()
        })
        .collect()
}

/// Pitch-class profile of a mono signal.
pub fn chroma(mono: &[f32], sample_rate: u32) -> Chroma {
    let frames = frame_peaks(mono, sample_rate);

    // tuning: magnitude-weighted circular mean of each peak's offset from the nearest semitone
    let (mut s, mut c) = (0.0, 0.0);
    for &(m, a) in frames.iter().flatten() {
        let ang = 2.0 * std::f64::consts::PI * m;
        s += a * ang.sin();
        c += a * ang.cos();
    }
    let tuning = if s == 0.0 && c == 0.0 { 0.0 } else { s.atan2(c) / (2.0 * std::f64::consts::PI) }; // semitones

    let energy: Vec<f64> = frames.iter().map(|f| f.iter().map(|p| p.1).sum()).collect();
    let mut sorted = energy.clone();
    sorted.sort_by(f64::total_cmp);
    let loud = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0);

    let mut bins = [0f64; 12];
    for (peaks, &e) in frames.iter().zip(&energy) {
        if e <= loud * 0.02 || e == 0.0 {
            continue; // near-silence
        }
        let mut f = [0f64; 12];
        for &(m, a) in peaks {
            let m = m - tuning;
            let d = m - m.round(); // -0.5..0.5 semitones off the grid
            let w = (std::f64::consts::PI * d).cos().powi(2); // in-tune partials count most
            f[(m.round() as i64).rem_euclid(12) as usize] += a.sqrt() * w;
        }
        let sum: f64 = f.iter().sum();
        if sum > 0.0 {
            for (b, v) in bins.iter_mut().zip(f) {
                *b += v / sum;
            }
        }
    }
    let sum: f64 = bins.iter().sum();
    if sum > 0.0 {
        bins.iter_mut().for_each(|b| *b /= sum);
    }
    Chroma { bins, tuning_cents: tuning * 100.0 }
}

fn pearson(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let (ma, mb) = (a.iter().sum::<f64>() / 12.0, b.iter().sum::<f64>() / 12.0);
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        num += (a[i] - ma) * (b[i] - mb);
        da += (a[i] - ma).powi(2);
        db += (b[i] - mb).powi(2);
    }
    if da == 0.0 || db == 0.0 {
        0.0
    } else {
        num / (da * db).sqrt()
    }
}

/// All 24 keys, best first.
pub fn rank_keys(chroma: &[f64; 12]) -> Vec<KeyScore> {
    let mut out = Vec::with_capacity(24);
    for (minor, profile) in [(false, &MAJOR), (true, &MINOR)] {
        for tonic in 0..12u8 {
            // profile[degree] belongs to pitch class (tonic + degree)
            let rotated: [f64; 12] = std::array::from_fn(|pc| profile[(pc + 12 - tonic as usize) % 12]);
            out.push(KeyScore { tonic, minor, score: pearson(chroma, &rotated) });
        }
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(midi: &[f64], secs: f64, sr: u32, cents: f64) -> Vec<f32> {
        let n = (secs * sr as f64) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / sr as f64;
                midi.iter()
                    .map(|&m| {
                        let f = 440.0 * 2f64.powf((m - 69.0 + cents / 100.0) / 12.0);
                        // a few harmonics, like an instrument
                        (1..=4).map(|h| (2.0 * std::f64::consts::PI * f * h as f64 * t).sin() / h as f64).sum::<f64>()
                    })
                    .sum::<f64>() as f32
                    * 0.1
            })
            .collect()
    }

    /// I-IV-V-I in a key, with the tonic chord held longest.
    fn cadence(tonic: f64, minor: bool, cents: f64) -> Vec<f32> {
        let third = if minor { 3.0 } else { 4.0 };
        let chords = [
            vec![tonic, tonic + third, tonic + 7.0, tonic - 12.0],
            vec![tonic + 5.0, tonic + 5.0 + if minor { 3.0 } else { 4.0 }, tonic + 12.0, tonic - 7.0],
            vec![tonic + 7.0, tonic + 11.0, tonic + 14.0, tonic - 5.0],
            vec![tonic, tonic + third, tonic + 7.0, tonic - 12.0],
        ];
        let mut out = Vec::new();
        for (i, c) in chords.iter().enumerate() {
            out.extend(tone(c, if i == 3 { 3.0 } else { 1.5 }, 22050, cents));
        }
        out
    }

    #[test]
    fn finds_major_and_minor_keys() {
        for (tonic_midi, minor, want) in
            [(60.0, false, "C major"), (57.0, true, "A minor"), (66.0, false, "F# major"), (62.0, true, "D minor")]
        {
            let c = chroma(&cadence(tonic_midi, minor, 0.0), 22050);
            let best = rank_keys(&c.bins)[0];
            assert_eq!(best.name(), want, "chroma {:?}", c.bins);
        }
    }

    #[test]
    fn survives_detuning() {
        // a quarter-tone flat would be ambiguous; 30 cents flat is a real-world worst case
        let c = chroma(&cadence(64.0, false, -30.0), 22050);
        assert!((c.tuning_cents + 30.0).abs() < 5.0, "tuning {}", c.tuning_cents);
        assert_eq!(rank_keys(&c.bins)[0].name(), "E major");
    }

    #[test]
    fn spells_keys_like_charts() {
        assert_eq!(key_name(10, false), "Bb major");
        assert_eq!(key_name(6, true), "F# minor");
        assert_eq!(key_name(3, true), "Eb minor"); // relative of Gb major
        assert_eq!(key_name(3, false), "Eb major");
        assert_eq!(key_name(8, true), "G# minor"); // relative of B major
    }
}
