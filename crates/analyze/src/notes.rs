//! Note transcription with Basic Pitch (Bittner et al., "A Lightweight Instrument-Agnostic Model
//! for Polyphonic Note Transcription and Multipitch Estimation", ICASSP 2022; Spotify, Apache-2.0).
//! The model is Spotify's own ONNX file with renamed tensors (tools/model-lab/export_basic_pitch.py).
//!
//! As `basic_pitch.inference.predict`: mono 22050 Hz in 2 s windows overlapping by 30 frames, the
//! three outputs unwrapped into one timeline (86 frames/s), then `note_creation`: onsets also
//! inferred from rises in the note posteriorgram, each onset peak followed until its energy stays
//! low, then the "melodia trick" (leftover energy becomes notes too), pitch bends from the contour
//! output. Checked against the vendored Python post-processing in the tests.

use anyhow::{ensure, Context, Result};
use infer::ort::session::Session;
use infer::ort::value::Tensor;
use infer::Device;
use std::collections::BinaryHeap;
use std::path::Path;

/// Semitones A0..C8.
pub const N_PITCHES: usize = 88;
/// Contour bins per semitone.
const CONTOUR_BINS: usize = 3;
pub const N_CONTOUR: usize = N_PITCHES * CONTOUR_BINS;
const MIDI_OFFSET: u8 = 21;

#[derive(Debug, Clone, serde::Deserialize)]
pub struct NoteMeta {
    pub name: String,
    pub sample_rate: u32,
    pub hop: usize,
    /// Samples per model window.
    pub window: usize,
    /// Output frames per window.
    pub frames_per_window: usize,
    /// Frames shared by neighbouring windows; half is cut from each side.
    pub overlap_frames: usize,
}

/// The model's three outputs over the whole song, each `(frames, width)` row-major.
pub struct Posteriors {
    pub frames: usize,
    /// Note is sounding (88 wide).
    pub note: Vec<f32>,
    /// Note starts (88 wide).
    pub onset: Vec<f32>,
    /// Pitch, a third of a semitone per bin (264 wide).
    pub contour: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Note {
    /// Seconds.
    pub start: f64,
    pub end: f64,
    /// MIDI note number.
    pub pitch: u8,
    /// Mean note activation over the note, 0..1 (Basic Pitch writes it as velocity * 127).
    pub amplitude: f32,
    /// Pitch bend per frame in thirds of a semitone, relative to `pitch`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bends: Option<Vec<i32>>,
}

/// Note creation settings; the defaults are those of `basic_pitch.inference.predict`.
#[derive(Debug, Clone, Copy)]
pub struct NoteParams {
    /// An onset peak must reach this to start a note.
    pub onset_threshold: f64,
    /// A note continues while its activation stays above this.
    pub frame_threshold: f64,
    /// Shortest note, in milliseconds.
    pub min_note_ms: f64,
    /// Lowest and highest allowed frequency in Hz.
    pub min_freq: Option<f64>,
    pub max_freq: Option<f64>,
    /// Add onsets where the note activation rises sharply.
    pub infer_onsets: bool,
    /// Turn leftover activation without an onset into notes as well.
    pub melodia_trick: bool,
    /// Frames below threshold that end a note.
    pub energy_tolerance: usize,
}

impl Default for NoteParams {
    fn default() -> Self {
        Self {
            onset_threshold: 0.5,
            frame_threshold: 0.3,
            min_note_ms: 127.7,
            min_freq: None,
            max_freq: None,
            infer_onsets: true,
            melodia_trick: true,
            energy_tolerance: 11,
        }
    }
}

impl NoteParams {
    /// Only notes from MIDI `lo` to `hi` (inclusive): an instrument's range.
    pub fn range(lo: u8, hi: u8) -> Self {
        let hz = |m: f64| 440.0 * 2f64.powf((m - 69.0) / 12.0);
        // constrain_frequency keeps bins from round(min) up to, not including, round(max)
        Self { min_freq: Some(hz(lo as f64)), max_freq: Some(hz(hi as f64 + 1.0)), ..Self::default() }
    }

    /// A guitar's range, and notes down to 100 ms: palm-muted eighths in a fast rock song are
    /// shorter than Basic Pitch's default 128 ms and were dropped. On published tabs of seven rock
    /// recordings (tools/score-eval) note F went 27.2 -> 28.8 with GuitarSet unchanged; 60 ms
    /// gave 29.5 but split the ringing notes of clean guitar (GuitarSet solo onset F 80.7 -> 75.4).
    pub fn guitar() -> Self {
        Self { min_note_ms: 100.0, ..Self::range(35, 90) }
    }

    /// A five-string bass's low B to the 24th fret of the G string (then `monophonic`).
    pub fn bass() -> Self {
        Self::range(23, 67)
    }
}

/// One note at a time, for an instrument that mostly plays single notes (bass): of notes that
/// start together (within `together` s) the strongest stays, and a note still sounding when the
/// next one starts is cut there. Overtones and octave doublings are what this removes.
pub fn monophonic(mut notes: Vec<Note>, together: f64) -> Vec<Note> {
    notes.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut out: Vec<Note> = Vec::with_capacity(notes.len());
    for n in notes {
        if let Some(last) = out.last_mut() {
            if n.start - last.start < together {
                if n.amplitude > last.amplitude {
                    *last = n;
                }
                continue;
            }
            if last.end > n.start {
                last.end = n.start;
                last.bends = None; // per frame of the old length; no longer lines up
            }
        }
        out.push(n);
    }
    out
}

/// A lone note's root or fifth is added when its partials stand this far out (relative to the
/// note's own first three harmonics)...
const POWER_MIN: f32 = 0.25;
/// ...and at least this many times more than those of the other reading.
const POWER_OVER: f32 = 2.0;

/// Completes the power chords of a distorted guitar. Basic Pitch often hears only the root or only
/// the fifth of one; distortion leaves the other plain in the spectrum: a fifth above `f` adds
/// partials at 1.5f (4.5f, ...), a root a fifth below adds 2f/3 and 4f/3, where a single note has
/// none. So for each note started without a fourth or fifth beside it, the missing one is added
/// when its partials stand out. Tuned on synthetic riffs (single notes and power chords through a
/// clipping amp, with bass bleed) and checked on the root/fifth pairs Basic Pitch does find in
/// real recordings: the two readings never swap, and almost no single note gets a fifth.
/// A root with its fifth also gets the octave above the root (see below).
/// `mono` is the audio the notes came from, at `rate`.
pub fn power_chords(mut notes: Vec<Note>, mono: &[f32], rate: u32) -> Vec<Note> {
    use realfft::RealFftPlanner;
    const TOGETHER: f64 = 0.06;
    let n_fft = ((rate as f64 * 0.74) as usize).next_power_of_two();
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n_fft);
    let (mut buf, mut spec) = (fft.make_input_vec(), fft.make_output_vec());
    let hz = rate as f32 / n_fft as f32;
    let mut added = Vec::new();
    for n in &notes {
        let p = n.pitch as i32;
        let beside =
            |d: &[i32]| notes.iter().any(|m| (m.start - n.start).abs() < TOGETHER && d.contains(&(m.pitch as i32 - p)));
        // root and fifth without the root an octave up: most rock players play the three-note
        // shape, and Basic Pitch takes that octave (the root's second harmonic) for an overtone.
        // Added always: on published tabs of seven rock songs it was right as often as Basic
        // Pitch's own notes, and a spectral test on 2f didn't do better.
        if beside(&[7]) && !beside(&[-7, -5, 12]) && p <= 64 {
            added.push(Note { pitch: (p + 12) as u8, bends: None, ..n.clone() });
            continue;
        }
        if beside(&[-7, -5, 5, 7]) || p > 71 {
            continue;
        }
        // past the attack, up to 186 ms of the note (46 ms at least)
        let a = ((n.start + 0.02) * rate as f64) as usize;
        let len = (((n.end - n.start - 0.02) * rate as f64) as usize)
            .clamp(rate as usize * 46 / 1000, rate as usize * 186 / 1000);
        let Some(seg) = mono.get(a..a + len) else { continue };
        buf.fill(0.0);
        for (i, (b, x)) in buf.iter_mut().zip(seg).enumerate() {
            let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (len - 1) as f32).cos();
            *b = x * w;
        }
        if fft.process(&mut buf, &mut spec).is_err() {
            continue;
        }
        let mag: Vec<f32> = spec.iter().map(|c| c.norm()).collect();
        let f0 = 440.0 * 2f32.powf((p - 69) as f32 / 12.0);
        // the strongest bin within 1.5% of f
        let at = |f: f32| {
            let (i, w) = ((f / hz).round() as usize, ((f * 0.015 / hz) as usize).max(1));
            mag[i.saturating_sub(w)..(i + w + 1).min(mag.len())].iter().fold(0f32, |m, &v| m.max(v))
        };
        let harm = (at(f0) + at(2.0 * f0) + at(3.0 * f0)) / 3.0;
        if harm <= 0.0 {
            continue;
        }
        let up = at(1.5 * f0) / harm;
        let down = (at(2.0 / 3.0 * f0) + at(4.0 / 3.0 * f0)) / 2.0 / harm;
        let pitch = if up > POWER_MIN && up > POWER_OVER * down && p <= 64 {
            p + 7
        } else if down > POWER_MIN && down > POWER_OVER * up && p - 7 >= 38 {
            p - 7
        } else {
            continue;
        };
        added.push(Note { pitch: pitch as u8, bends: None, ..n.clone() });
    }
    notes.extend(added);
    notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    notes
}

/// Onset strength frames: hop and FFT size, at Basic Pitch's 22050 Hz 5.8 ms and 93 ms.
const ATTACK_HOP: usize = 128;
const ATTACK_FFT: usize = 2048;

/// Onset strength of `mono` at `rate`, one value per `ATTACK_HOP` samples, as
/// `librosa.onset.onset_strength(n_mels=128, lag=2, max_size=3)`: the mean over 128 mel bands
/// (power in dB, floored 80 dB under the loudest) of each band's rise over two frames, measured
/// from the loudest of it and its neighbours. Shifted, as librosa does, so a peak is at the attack.
pub fn onset_strength(mono: &[f32], rate: u32) -> Vec<f32> {
    use realfft::RealFftPlanner;
    const BANDS: usize = 128;
    const LAG: usize = 2;
    let filters: Vec<(usize, Vec<f32>)> = crate::mel::mel_filters(rate, ATTACK_FFT, 0.0, rate as f64 / 2.0, BANDS)
        .into_iter()
        .map(|w| {
            let first = w.iter().position(|&v| v > 0.0).unwrap_or(0);
            let last = w.iter().rposition(|&v| v > 0.0).map_or(first, |i| i + 1);
            (first, w[first..last].iter().map(|&v| v as f32).collect())
        })
        .collect();
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(ATTACK_FFT);
    let (mut buf, mut spec, mut scratch) = (fft.make_input_vec(), fft.make_output_vec(), fft.make_scratch_vec());
    let win: Vec<f32> = (0..ATTACK_FFT)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / ATTACK_FFT as f32).cos())
        .collect();
    // centred frames, zero padding (librosa's pad_mode="constant")
    let mut x = vec![0f32; ATTACK_FFT / 2];
    x.extend_from_slice(mono);
    x.resize(x.len() + ATTACK_FFT / 2, 0.0);
    let frames = 1 + (x.len() - ATTACK_FFT) / ATTACK_HOP;
    let mut db = Vec::with_capacity(frames * BANDS);
    let mut power = vec![0f32; ATTACK_FFT / 2 + 1];
    for k in 0..frames {
        for (i, b) in buf.iter_mut().enumerate() {
            *b = x[k * ATTACK_HOP + i] * win[i];
        }
        fft.process_with_scratch(&mut buf, &mut spec, &mut scratch).expect("fft sizes");
        for (p, z) in power.iter_mut().zip(&spec) {
            *p = z.norm_sqr();
        }
        for (first, w) in &filters {
            let v: f32 = w.iter().zip(&power[*first..]).map(|(a, b)| a * b).sum();
            db.push(10.0 * v.max(1e-10).log10());
        }
    }
    let floor = db.iter().fold(f32::MIN, |m, &v| m.max(v)) - 80.0;
    db.iter_mut().for_each(|v| *v = v.max(floor));
    // librosa pads LAG + FFT / (2 HOP) frames in front: frame j holds the rise into frame j - 8
    let shift = ATTACK_FFT / (2 * ATTACK_HOP);
    let mut env = vec![0f32; frames];
    for (j, e) in env.iter_mut().enumerate().skip(LAG + shift) {
        let (now, before) = (&db[(j - shift) * BANDS..][..BANDS], &db[(j - shift - LAG) * BANDS..][..BANDS]);
        let rise: f32 = (0..BANDS)
            .map(|b| {
                let r = before[b.saturating_sub(1)].max(before[b]).max(before[(b + 1).min(BANDS - 1)]);
                (now[b] - r).max(0.0)
            })
            .sum();
        *e = rise / BANDS as f32;
    }
    env
}

/// An attack is a peak of the onset strength this many times its median over half a second.
const ATTACK_OVER_MEDIAN: f32 = 3.0;

/// Times of the attacks in an onset strength (`onset_strength`): local maxima (over -3..+2
/// frames, at least 5 frames apart, as `librosa.util.peak_pick`) standing out from the music.
fn attacks(env: &[f32], rate: u32) -> Vec<f64> {
    let n = env.len();
    let half = (0.5 * rate as f64 / ATTACK_HOP as f64) as usize / 2;
    let mut win = Vec::with_capacity(2 * half + 1);
    let mut out = Vec::new();
    let mut last: Option<usize> = None;
    for i in 0..n {
        let lo = i.saturating_sub(3);
        let hi = (i + 3).min(n);
        if env[i] <= 0.0 || env[lo..hi].iter().any(|&v| v > env[i]) || last.is_some_and(|l| i <= l + 4) {
            continue;
        }
        win.clear();
        win.extend_from_slice(&env[i.saturating_sub(half)..(i + half).min(n)]);
        let mid = win.len() / 2;
        let median = *win.select_nth_unstable_by(mid, f32::total_cmp).1;
        if env[i] > ATTACK_OVER_MEDIAN * (median + 1e-6) {
            out.push(i as f64 * ATTACK_HOP as f64 / rate as f64);
            last = Some(i);
        }
    }
    out
}

/// Splits held notes where the string was picked again. Basic Pitch hears a note picked over and
/// over at one pitch (palm-muted eighths, a strummed chord) as one long note when the onset output
/// stays under its threshold. A note is cut at an attack of the guitar (`mono` at `rate`) that
///  - is about as strong as the note's own attack (`AS_STRONG` of it at least),
///  - has Basic Pitch's onset output for the note's pitch above `RESTRIKE_ONSET` (any attack at all
///    cuts every note still ringing, wrong on clean guitar where notes ring into each other),
///  - is not where another note starts (that attack is the other note's),
///
/// and leaves both parts at least 80 / 60 ms long. On published tabs of seven rock recordings note
/// F went 28.8 -> 29.7; on GuitarSet onset F moved 67.9 -> 67.8 (comp) and 80.7 -> 80.4 (solo).
/// A lower `RESTRIKE_ONSET` (0.3) gave 29.9 but 79.8 on the solos.
/// `onset` is Basic Pitch's onset output (`Posteriors::onset`) at frame times `times`.
pub fn restrikes(notes: Vec<Note>, mono: &[f32], rate: u32, onset: &[f32], times: &[f64]) -> Vec<Note> {
    const RESTRIKE_ONSET: f32 = 0.4;
    const GAP: f64 = 0.08;
    const MIN_LEFT: f64 = 0.06;
    const OTHER: f64 = 0.03;
    const AS_STRONG: f32 = 0.7;
    let env = onset_strength(mono, rate);
    let cand = attacks(&env, rate);
    // strongest onset strength within `w` s of `t`
    let strength = |t: f64, w: f64| {
        let f = |t: f64| (t.max(0.0) * rate as f64 / ATTACK_HOP as f64).round() as usize;
        env.get(f(t - w)..(f(t + w) + 1).min(env.len())).map_or(0.0, |s| s.iter().fold(0f32, |m, &v| m.max(v)))
    };
    let mut starts: Vec<f64> = notes.iter().map(|n| n.start).collect();
    starts.sort_by(f64::total_cmp);
    let starts_near = |t: f64| {
        let i = starts.partition_point(|&s| s < t - OTHER);
        i < starts.len() && starts[i] <= t + OTHER
    };
    let mut out = Vec::with_capacity(notes.len());
    for n in notes {
        let bin = n.pitch as usize - MIDI_OFFSET as usize;
        // the frame of Basic Pitch's strongest onset for the pitch near `t`, if strong enough: the
        // cut goes there, in step with the other notes (librosa's peaks come ~25 ms after)
        let picked = |t: f64| {
            let i = times.partition_point(|&x| x < t);
            (i.saturating_sub(3)..(i + 4).min(times.len()))
                .map(|k| (onset[k * N_PITCHES + bin], k))
                .filter(|&(o, _)| o >= RESTRIKE_ONSET)
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, k)| times[k])
        };
        let own = strength(n.start, 0.04);
        let from = cand.partition_point(|&t| t <= n.start + GAP);
        let mut cuts = vec![n.start];
        for &t in cand[from..].iter().take_while(|&&t| t < n.end - MIN_LEFT) {
            if t - cuts[cuts.len() - 1] < GAP || starts_near(t) || strength(t, 0.012) < AS_STRONG * own {
                continue;
            }
            if let Some(at) = picked(t).filter(|&at| at - cuts[cuts.len() - 1] >= GAP && at < n.end - MIN_LEFT) {
                cuts.push(at);
            }
        }
        if cuts.len() == 1 {
            out.push(n);
            continue;
        }
        cuts.push(n.end);
        for w in cuts.windows(2) {
            // bends are per frame of the whole note
            out.push(Note { start: w[0], end: w[1], bends: None, ..n.clone() });
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    out
}

pub struct NoteTranscriber {
    meta: NoteMeta,
    session: Session,
}

/// Windows per model call: the model is small, so batching saves most of the per-call cost.
const BATCH: usize = 16;

impl NoteTranscriber {
    pub fn open(model: &Path, device: Device, cache_dir: Option<&Path>) -> Result<Self> {
        let meta_path = model.with_extension("json");
        let meta: NoteMeta = serde_json::from_str(
            &std::fs::read_to_string(&meta_path).with_context(|| format!("read {}", meta_path.display()))?,
        )?;
        ensure!(meta.overlap_frames.is_multiple_of(2) && meta.overlap_frames < meta.frames_per_window, "bad overlap");
        let session = infer::session(model, device, cache_dir)?;
        Ok(Self { meta, session })
    }

    pub fn meta(&self) -> &NoteMeta {
        &self.meta
    }

    /// Model outputs for a mono signal at the model's sample rate (`run_inference`).
    pub fn posteriors(&mut self, mono: &[f32]) -> Result<Posteriors> {
        let m = &self.meta;
        let (win, fpw) = (m.window, m.frames_per_window);
        let overlap_len = m.overlap_frames * m.hop;
        let hop_size = win - overlap_len;
        // half an overlap of silence in front, so the first frames are not at a window edge
        let mut x = vec![0f32; overlap_len / 2];
        x.extend_from_slice(mono);
        let starts: Vec<usize> = (0..x.len()).step_by(hop_size).collect();

        let olap = m.overlap_frames / 2;
        let keep = fpw - 2 * olap;
        let n_frames = (mono.len() as f64 / hop_size as f64 * keep as f64) as usize;
        let mut note = Vec::with_capacity(starts.len() * keep * N_PITCHES);
        let mut onset = Vec::with_capacity(starts.len() * keep * N_PITCHES);
        let mut contour = Vec::with_capacity(starts.len() * keep * N_CONTOUR);
        for batch in starts.chunks(BATCH) {
            let b = batch.len();
            let mut input = vec![0f32; b * win];
            for (w, &s) in batch.iter().enumerate() {
                let end = (s + win).min(x.len());
                input[w * win..w * win + end - s].copy_from_slice(&x[s..end]);
            }
            let out = self.session.run(infer::ort::inputs!["audio" => Tensor::from_array(([b, win, 1], input))?])?;
            for (name, width, dst) in
                [("note", N_PITCHES, &mut note), ("onset", N_PITCHES, &mut onset), ("contour", N_CONTOUR, &mut contour)]
            {
                let (shape, v) = out[name].try_extract_tensor::<f32>()?;
                ensure!(
                    shape.len() == 3
                        && shape[0] as usize == b
                        && shape[1] as usize == fpw
                        && shape[2] as usize == width,
                    "unexpected {name} shape {shape:?}"
                );
                for w in 0..b {
                    let base = w * fpw * width;
                    dst.extend_from_slice(&v[base + olap * width..base + (olap + keep) * width]);
                }
            }
        }
        let frames = n_frames.min(note.len() / N_PITCHES);
        note.truncate(frames * N_PITCHES);
        onset.truncate(frames * N_PITCHES);
        contour.truncate(frames * N_CONTOUR);
        Ok(Posteriors { frames, note, onset, contour })
    }

    /// Notes of a mono signal at the model's sample rate.
    pub fn transcribe(&mut self, mono: &[f32], params: &NoteParams) -> Result<Vec<Note>> {
        let p = self.posteriors(mono)?;
        Ok(self.notes(&p, params))
    }

    /// Notes of a guitar (`params` normally `NoteParams::guitar()`): `transcribe`, then notes
    /// picked again split (`restrikes`) and power chords completed (`power_chords`).
    pub fn guitar(&mut self, mono: &[f32], params: &NoteParams) -> Result<Vec<Note>> {
        let p = self.posteriors(mono)?;
        Ok(self.guitar_notes(&p, mono, params))
    }

    /// `guitar` from the model outputs already computed for `mono`.
    pub fn guitar_notes(&self, p: &Posteriors, mono: &[f32], params: &NoteParams) -> Vec<Note> {
        let rate = self.meta.sample_rate;
        let notes = restrikes(self.notes(p, params), mono, rate, &p.onset, &frame_times(p.frames, &self.meta));
        power_chords(notes, mono, rate)
    }

    /// `note_creation.model_output_to_notes` without the MIDI file: notes sorted by start time.
    pub fn notes(&self, p: &Posteriors, params: &NoteParams) -> Vec<Note> {
        let fps = self.meta.sample_rate as f64 / self.meta.hop as f64;
        let min_len = (params.min_note_ms / 1000.0 * fps).round() as usize;
        let events = notes_polyphonic(p, params, min_len);
        let times = frame_times(p.frames, &self.meta);
        let mut notes: Vec<Note> = events
            .into_iter()
            .map(|e| Note {
                start: times[e.start],
                end: times[e.end],
                pitch: e.pitch + MIDI_OFFSET,
                amplitude: e.amplitude,
                bends: Some(pitch_bends(&p.contour, &e)),
            })
            .collect();
        notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
        notes
    }
}

/// A note in frames; `pitch` is the bin (0 = A0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameNote {
    pub start: usize,
    pub end: usize,
    pub pitch: u8,
    pub amplitude: f32,
}

/// `model_frames_to_time`, quirk included: it subtracts a per-window drift counted in windows of
/// 172 frames (the model's window, not the 142 kept after unwrapping), plus a "magic" 1.8 ms.
pub fn frame_times(n: usize, m: &NoteMeta) -> Vec<f64> {
    let sr = m.sample_rate as f64;
    let hop = m.hop as f64;
    let fpw = m.frames_per_window as f64;
    let offset = hop / sr * (fpw - m.window as f64 / hop) + 0.0018;
    (0..n).map(|i| i as f64 * hop / sr - offset * (i as f64 / fpw).floor()).collect()
}

/// `get_infered_onsets`: the larger of the onset output and the note output's rise over 1 and 2
/// frames (the smaller rise of the two), rescaled to the onsets' maximum.
fn inferred_onsets(onset: &[f32], note: &[f32], frames: usize) -> Vec<f64> {
    let w = N_PITCHES;
    let at = |t: isize, f: usize| if t < 0 { 0.0 } else { note[t as usize * w + f] as f64 };
    let mut diff = vec![0f64; frames * w];
    for t in 2..frames {
        for f in 0..w {
            let d1 = at(t as isize, f) - at(t as isize - 1, f);
            let d2 = at(t as isize, f) - at(t as isize - 2, f);
            diff[t * w + f] = d1.min(d2).max(0.0);
        }
    }
    let max_diff = diff.iter().cloned().fold(0.0, f64::max);
    let max_onset = onset.iter().cloned().fold(f32::MIN, f32::max) as f64;
    if max_diff <= 0.0 {
        return onset.iter().map(|&o| o as f64).collect();
    }
    onset.iter().zip(&diff).map(|(&o, &d)| (o as f64).max(max_onset * d / max_diff)).collect()
}

/// `output_to_notes_polyphonic`. Notes from onsets come out latest first, then the melodia ones.
pub fn notes_polyphonic(p: &Posteriors, params: &NoteParams, min_len: usize) -> Vec<FrameNote> {
    let (n, w) = (p.frames, N_PITCHES);
    let mut frames = p.note.clone();
    let mut onsets = p.onset.clone();
    // constrain_frequency
    let midi_bin = |hz: f64| (12.0 * (hz / 440.0).log2() + 69.0 - MIDI_OFFSET as f64).round();
    let lo = params.min_freq.map_or(0, |hz| midi_bin(hz).clamp(0.0, w as f64) as usize);
    let hi = params.max_freq.map_or(w, |hz| midi_bin(hz).clamp(0.0, w as f64) as usize);
    for t in 0..n {
        for f in (0..lo).chain(hi..w) {
            frames[t * w + f] = 0.0;
            onsets[t * w + f] = 0.0;
        }
    }
    // NumPy works in float64 from here on (thresholds compare as doubles)
    let onsets: Vec<f64> = if params.infer_onsets {
        inferred_onsets(&onsets, &frames, n)
    } else {
        onsets.iter().map(|&o| o as f64).collect()
    };

    // onset peaks over time (scipy argrelmax: strictly above both neighbours, edges never),
    // visited from the end backwards, higher pitch first within a frame
    let mut peaks = Vec::new();
    for t in 1..n.saturating_sub(1) {
        for f in 0..w {
            let o = onsets[t * w + f];
            if o > onsets[(t - 1) * w + f] && o > onsets[(t + 1) * w + f] && o >= params.onset_threshold {
                peaks.push((t, f));
            }
        }
    }
    let thr = params.frame_threshold;
    let tol = params.energy_tolerance;
    let mut energy: Vec<f64> = frames.iter().map(|&x| x as f64).collect();
    let mean = |s: usize, e: usize, f: usize| -> f32 {
        let sum: f64 = (s..e).map(|t| frames[t * w + f] as f64).sum();
        (sum / (e - s) as f64) as f32
    };
    let mut out = Vec::new();
    for &(start, f) in peaks.iter().rev() {
        if start >= n - 1 {
            continue;
        }
        let mut i = start + 1;
        let mut k = 0;
        while i < n - 1 && k < tol {
            if energy[i * w + f] < thr {
                k += 1;
            } else {
                k = 0;
            }
            i += 1;
        }
        i -= k; // back to the last frame above the threshold
        if i - start <= min_len {
            continue;
        }
        for t in start..i {
            energy[t * w + f] = 0.0;
            if f + 1 < w {
                energy[t * w + f + 1] = 0.0;
            }
            if f > 0 {
                energy[t * w + f - 1] = 0.0;
            }
        }
        out.push(FrameNote { start, end: i, pitch: f as u8, amplitude: mean(start, i, f) });
    }

    if params.melodia_trick {
        // Repeatedly take the strongest leftover cell (first in row-major order on ties, as
        // np.argmax) and follow it both ways. Cells only ever drop to zero, so a max-heap with
        // stale entries skipped gives the same order as rescanning the matrix each time.
        let mut heap: BinaryHeap<(OrdF64, std::cmp::Reverse<usize>)> = energy
            .iter()
            .enumerate()
            .filter(|(_, &e)| e > thr)
            .map(|(i, &e)| (OrdF64(e), std::cmp::Reverse(i)))
            .collect();
        let clear = |energy: &mut [f64], t: usize, f: usize| {
            energy[t * w + f] = 0.0;
            if f + 1 < w {
                energy[t * w + f + 1] = 0.0;
            }
            if f > 0 {
                energy[t * w + f - 1] = 0.0;
            }
        };
        while let Some((OrdF64(e), std::cmp::Reverse(idx))) = heap.pop() {
            if energy[idx] != e {
                continue; // zeroed since it was queued
            }
            let (mid, f) = (idx / w, idx % w);
            energy[idx] = 0.0;

            let mut i = mid + 1;
            let mut k = 0;
            while i < n - 1 && k < tol {
                if energy[i * w + f] < thr {
                    k += 1;
                } else {
                    k = 0;
                }
                clear(&mut energy, i, f);
                i += 1;
            }
            let end = i as isize - 1 - k as isize;

            let mut i = mid as isize - 1;
            let mut k = 0;
            while i > 0 && k < tol {
                if energy[i as usize * w + f] < thr {
                    k += 1;
                } else {
                    k = 0;
                }
                clear(&mut energy, i as usize, f);
                i -= 1;
            }
            let start = i + 1 + k as isize;

            if end - start <= min_len as isize {
                continue;
            }
            let (start, end) = (start as usize, end as usize);
            out.push(FrameNote { start, end, pitch: f as u8, amplitude: mean(start, end, f) });
        }
    }
    out
}

/// `get_pitch_bends`: per frame of the note, the contour bin with the most activation within
/// 25 bins (Gaussian-weighted, std 5), relative to the note's own bin, in thirds of a semitone.
fn pitch_bends(contour: &[f32], e: &FrameNote) -> Vec<i32> {
    const TOL: usize = 25;
    let len = 2 * TOL + 1;
    let gauss: Vec<f64> = (0..len).map(|i| (-0.5 * ((i as f64 - TOL as f64) / 5.0).powi(2)).exp()).collect();
    let fi = e.pitch as usize * CONTOUR_BINS;
    let f0 = fi.saturating_sub(TOL);
    let f1 = (fi + TOL + 1).min(N_CONTOUR);
    let g0 = TOL.saturating_sub(fi);
    let shift = (TOL - g0) as i32;
    (e.start..e.end)
        .map(|t| {
            let row = &contour[t * N_CONTOUR..(t + 1) * N_CONTOUR];
            let mut best = (0usize, f64::MIN);
            for (j, f) in (f0..f1).enumerate() {
                let v = row[f] as f64 * gauss[g0 + j];
                if v > best.1 {
                    best = (j, v);
                }
            }
            best.0 as i32 - shift
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct OrdF64(f64);
impl Eq for OrdF64 {}
impl PartialOrd for OrdF64 {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for OrdF64 {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0)
    }
}

/// Writes notes as a standard MIDI file (format 0, one channel, 480 ticks per quarter at `bpm`).
/// Velocity is amplitude * 127, as Basic Pitch writes it. Pitch bends are left out.
pub fn write_midi(path: &Path, notes: &[Note], bpm: f64, program: u8) -> Result<()> {
    write_midi_on(path, notes, bpm, Some(program), 0)
}

/// Drum hits (`pitch` = General MIDI drum key) on the percussion channel.
pub fn write_drum_midi(path: &Path, notes: &[Note], bpm: f64) -> Result<()> {
    write_midi_on(path, notes, bpm, None, 9)
}

fn write_midi_on(path: &Path, notes: &[Note], bpm: f64, program: Option<u8>, channel: u8) -> Result<()> {
    const PPQ: u16 = 480;
    let ticks_per_s = PPQ as f64 * bpm / 60.0;
    let tick = |s: f64| (s.max(0.0) * ticks_per_s).round() as u64;
    // (tick, order, bytes): note-offs sort before note-ons at the same tick
    let mut ev: Vec<(u64, u8, [u8; 3])> = Vec::with_capacity(notes.len() * 2);
    for n in notes {
        let vel = ((n.amplitude as f64 * 127.0).round() as u8).clamp(1, 127);
        let (on, off) = (tick(n.start), tick(n.end).max(tick(n.start) + 1));
        ev.push((on, 1, [0x90 | channel, n.pitch, vel]));
        ev.push((off, 0, [0x80 | channel, n.pitch, 0]));
    }
    ev.sort_by_key(|e| (e.0, e.1));

    let mut track = Vec::new();
    let tempo = (60_000_000.0 / bpm).round() as u32;
    track.extend_from_slice(&[0x00, 0xFF, 0x51, 0x03]);
    track.extend_from_slice(&tempo.to_be_bytes()[1..]);
    if let Some(program) = program {
        track.extend_from_slice(&[0x00, 0xC0 | channel, program & 0x7F]);
    }
    let mut last = 0;
    for (t, _, bytes) in ev {
        vlq(&mut track, t - last);
        track.extend_from_slice(&bytes);
        last = t;
    }
    track.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);

    let mut f = Vec::with_capacity(track.len() + 22);
    f.extend_from_slice(b"MThd");
    f.extend_from_slice(&6u32.to_be_bytes());
    f.extend_from_slice(&0u16.to_be_bytes()); // format 0
    f.extend_from_slice(&1u16.to_be_bytes());
    f.extend_from_slice(&PPQ.to_be_bytes());
    f.extend_from_slice(b"MTrk");
    f.extend_from_slice(&(track.len() as u32).to_be_bytes());
    f.extend_from_slice(&track);
    // several stems go to a folder named after the song, which may not exist yet
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("could not make the folder {}", dir.display()))?;
    }
    std::fs::write(path, f).with_context(|| format!("write {}", path.display()))
}

/// MIDI variable-length quantity.
fn vlq(out: &mut Vec<u8>, mut v: u64) {
    let mut buf = [0u8; 10];
    let mut i = buf.len() - 1;
    buf[i] = (v & 0x7F) as u8;
    v >>= 7;
    while v > 0 {
        i -= 1;
        buf[i] = 0x80 | (v & 0x7F) as u8;
        v >>= 7;
    }
    out.extend_from_slice(&buf[i..]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn read_f32(p: &Path) -> Vec<f32> {
        std::fs::read(p).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
    }

    #[test]
    fn monophonic_keeps_one_note_at_a_time() {
        let n = |start: f64, end: f64, pitch: u8, amplitude: f32| Note { start, end, pitch, amplitude, bends: None };
        // an octave doubling at the same onset, then a note that overlaps the next one
        let got = monophonic(vec![n(0.0, 0.5, 52, 0.4), n(0.01, 0.5, 40, 0.7), n(0.4, 1.0, 43, 0.6)], 0.05);
        assert_eq!(got, vec![n(0.01, 0.4, 40, 0.7), n(0.4, 1.0, 43, 0.6)]);
    }

    /// Distorted strums: a harmonic tone per string, summed and clipped.
    fn distorted(pitches: &[u8], rate: u32, secs: f32) -> Vec<f32> {
        let hz = |m: u8| 440.0 * 2f32.powf((m as f32 - 69.0) / 12.0);
        (0..(rate as f32 * secs) as usize)
            .map(|i| {
                let t = i as f32 / rate as f32;
                let x: f32 = pitches
                    .iter()
                    .flat_map(|&m| {
                        (1..12).map(move |k| (2.0 * std::f32::consts::PI * k as f32 * hz(m) * t).sin() / k as f32)
                    })
                    .sum();
                (4.0 * x).tanh() * 0.5
            })
            .collect()
    }

    #[test]
    fn power_chords_get_their_missing_note() {
        let n = |pitch: u8| Note { start: 0.0, end: 0.5, pitch, amplitude: 0.5, bends: None };
        let pitches = |v: Vec<Note>| v.iter().map(|n| n.pitch).collect::<Vec<_>>();
        let rate = 22050;
        // A5 (45 + 52) heard as its root, or as its fifth
        assert_eq!(pitches(power_chords(vec![n(45)], &distorted(&[45, 52], rate, 0.6), rate)), [45, 52]);
        assert_eq!(pitches(power_chords(vec![n(52)], &distorted(&[45, 52], rate, 0.6), rate)), [45, 52]);
        // a single note, an octave and a whole chord already there stay as they are
        assert_eq!(pitches(power_chords(vec![n(45)], &distorted(&[45], rate, 0.6), rate)), [45]);
        assert_eq!(pitches(power_chords(vec![n(45)], &distorted(&[45, 57], rate, 0.6), rate)), [45]);
        // a root and fifth get the octave
        assert_eq!(pitches(power_chords(vec![n(45), n(52)], &distorted(&[45, 52], rate, 0.6), rate)), [45, 52, 57]);
        assert_eq!(
            pitches(power_chords(vec![n(45), n(52), n(57)], &distorted(&[45, 52], rate, 0.6), rate)),
            [45, 52, 57]
        );
    }

    #[test]
    fn restrikes_split_a_note_picked_again() {
        let rate = 22050;
        // E2 picked every 250 ms from 0.25 s, each pick dying away (palm muted), through distortion,
        // over a little noise. The held note starts at the second pick: the first, out of silence,
        // is a stronger attack than any other.
        let picks: Vec<f64> = (0..9).map(|i| 0.25 + 0.25 * i as f64).collect();
        let tone = distorted(&[40], rate, 3.0);
        let mut seed = 1u32;
        let mono: Vec<f32> = tone
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let t = i as f64 / rate as f64;
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = 0.02 * (seed >> 8) as f32 / (1 << 24) as f32 - 0.01;
                // each pick starts the string afresh, so all attacks are alike
                noise
                    + picks.iter().rev().find(|&&p| p <= t).map_or(0.0, |&p| {
                        let since = t - p;
                        tone[(since * rate as f64) as usize] * (-since / 0.06).exp() as f32
                    })
            })
            .collect();
        // Basic Pitch heard one note; its onset output for E2 has a bump at each pick (`bump`)
        let fps = 86.13;
        let times: Vec<f64> = (0..(3.0 * fps) as usize).map(|i| i as f64 / fps).collect();
        let onset_at = |bump: f32| {
            let mut o = vec![0f32; times.len() * N_PITCHES];
            for &p in &picks {
                o[(p * fps).round() as usize * N_PITCHES + 40 - 21] = bump;
            }
            o
        };
        let held = |pitch: u8| Note { start: 0.5, end: 2.45, pitch, amplitude: 0.5, bends: None };
        let starts = |v: Vec<Note>| v.iter().filter(|n| n.pitch == 40).map(|n| n.start).collect::<Vec<_>>();

        let got = starts(restrikes(vec![held(40)], &mono, rate, &onset_at(0.4), &times));
        assert_eq!(got.len(), picks.len() - 1, "{got:?}");
        for (g, p) in got.iter().zip(&picks[1..]) {
            assert!((g - p).abs() < 0.012, "{got:?}");
        }
        // no sign of E2 itself being picked: the attacks are another string's
        assert_eq!(starts(restrikes(vec![held(40)], &mono, rate, &onset_at(0.1), &times)), [0.5]);
        // where another note starts, the attack is that note's
        let other = Note { start: 1.0, end: 1.2, pitch: 47, amplitude: 0.5, bends: None };
        let got = starts(restrikes(vec![held(40), other], &mono, rate, &onset_at(0.4), &times));
        assert!(got.len() == picks.len() - 2 && !got.iter().any(|&t| (t - 1.0).abs() < 0.03), "{got:?}");
    }

    #[test]
    fn range_keeps_the_instrument() {
        // the same bin arithmetic as constrain_frequency
        let p = NoteParams::range(40, 88);
        let bin = |hz: f64| (12.0 * (hz / 440.0).log2() + 69.0 - 21.0).round() as usize;
        assert_eq!(bin(p.min_freq.unwrap()), 40 - 21);
        assert_eq!(bin(p.max_freq.unwrap()), 89 - 21); // first bin cut
    }

    #[test]
    fn vlq_examples() {
        for (v, bytes) in [(0u64, vec![0x00]), (0x7F, vec![0x7F]), (0x80, vec![0x81, 0x00]), (0x3FFF, vec![0xFF, 0x7F])]
        {
            let mut out = Vec::new();
            vlq(&mut out, v);
            assert_eq!(out, bytes, "{v:#x}");
        }
    }

    /// Model output and notes against the Python reference:
    /// `uv run export_basic_pitch.py --reference SONG --out ../../data/notes_ref`.
    #[test]
    #[ignore = "needs models/basic_pitch.onnx and data/notes_ref"]
    fn matches_python() {
        let r = root();
        let dir = r.join("data/notes_ref");
        let mono = read_f32(&dir.join("mono22k.f32"));
        let mut tr = NoteTranscriber::open(&r.join("models/basic_pitch.onnx"), Device::Cpu, None).unwrap();
        let p = tr.posteriors(&mono).unwrap();
        for (name, ours) in [("note", &p.note), ("onset", &p.onset), ("contour", &p.contour)] {
            let theirs = read_f32(&dir.join(format!("{name}.f32")));
            assert_eq!(ours.len(), theirs.len(), "{name} length");
            let worst = ours.iter().zip(&theirs).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
            eprintln!("{name}: {} frames, largest difference {worst:.2e}", p.frames);
            assert!(worst < 1e-4, "{name} differs by {worst}");
        }

        // post-processing on the reference posteriors, so model rounding can't flip a threshold
        let reference = Posteriors {
            frames: p.frames,
            note: read_f32(&dir.join("note.f32")),
            onset: read_f32(&dir.join("onset.f32")),
            contour: read_f32(&dir.join("contour.f32")),
        };
        let ours = tr.notes(&reference, &NoteParams::default());
        /// [start, end, pitch, amplitude, bends or null]
        type RefNote = (f64, f64, u8, f32, Option<Vec<i32>>);
        #[derive(serde::Deserialize)]
        struct Ref {
            notes: Vec<RefNote>,
        }
        let want: Ref = serde_json::from_str(&std::fs::read_to_string(dir.join("notes.json")).unwrap()).unwrap();
        let mut want: Vec<Note> = want
            .notes
            .into_iter()
            .map(|(start, end, pitch, amplitude, bends)| Note { start, end, pitch, amplitude, bends })
            .collect();
        want.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
        assert_eq!(ours.len(), want.len(), "note count");
        for (a, b) in ours.iter().zip(&want) {
            assert!((a.start - b.start).abs() < 1e-9 && (a.end - b.end).abs() < 1e-9, "{a:?} vs {b:?}");
            assert_eq!(a.pitch, b.pitch);
            assert!((a.amplitude - b.amplitude).abs() < 1e-5, "{a:?} vs {b:?}");
            // Python gives no bends for a note with none; we give an empty list
            assert_eq!(a.bends.as_deref().unwrap_or(&[]), b.bends.as_deref().unwrap_or(&[]), "{a:?}");
        }
        eprintln!("{} notes identical", ours.len());
    }
}
