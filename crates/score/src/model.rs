//! Plays a fretted track with modelled instruments, without samples: each string is a digital
//! waveguide (a delay line one period long, with the string's losses, its stiffness and the
//! pick's position in the loop), heard through a magnetic pickup at its place on the string, then
//! an amplifier (an oversampled valve-like preamp, a tone stack, a power stage), a speaker
//! cabinet and a room.
//!
//! The strings play the events of `synth::played` (strummed chords, timing and force varied by
//! hand): a struck note excites its string, a note sounded by the fretting hand (hammer-on,
//! pull-off, legato slide) retunes the string that rings, bends, slides and vibrato move its pitch
//! continuously, a new pick first stops what was ringing, palm mutes and released notes damp it.
//!
//! The cabinet is made from its parameters (speaker size, closed or open back, the microphone at
//! the cone's centre or edge) as a cascade of filters, so nothing has to be downloaded; an impulse
//! response can take its place (`render_model`'s `cab`).

use crate::sound::{level_kept, mostly_chords, room, Filter, Part};
use crate::synth::{hash01, played, Event};
use crate::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelInstrument {
    Electric,
    Bass,
}

/// Where the pickup sits: nearer the bridge it hears fewer of the low partials, brighter and
/// thinner; at the neck, rounder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pickup {
    Neck,
    Middle,
    Bridge,
}

/// The speaker cabinet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cabinet {
    /// One 12-inch speaker, open back: lighter lows, a little air behind.
    Combo1x12,
    /// Four 12-inch speakers, closed back: a deep low thump, the classic rock stack.
    Closed4x12,
    /// Four 10-inch speakers for bass.
    Bass4x10,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub instrument: ModelInstrument,
    pub pickup: Pickup,
    /// How the strings are struck, 0 (fingers, soft) .. 1 (a hard pick).
    pub attack: f32,
    /// The amplifier, 0 (clean) .. 1 (saturated).
    pub drive: f32,
    /// The tone stack, -1 .. 1 each (0 flat).
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    pub cabinet: Cabinet,
    /// The microphone, 0 (the cone's centre, bright) .. 1 (its edge, darker).
    pub mic: f32,
    /// The room, 0 (dry) .. 1 (large); 0.5 is the room the sampled sounds have.
    pub room: f32,
}

#[allow(clippy::too_many_arguments)]
const fn model(
    instrument: ModelInstrument,
    pickup: Pickup,
    attack: f32,
    drive: f32,
    tone: [f32; 3],
    cabinet: Cabinet,
    mic: f32,
    room: f32,
) -> Model {
    Model { instrument, pickup, attack, drive, bass: tone[0], mid: tone[1], treble: tone[2], cabinet, mic, room }
}

static PRESETS: [(&str, Model); 5] = {
    use Cabinet::*;
    use ModelInstrument::*;
    use Pickup::*;
    [
        ("electric-clean", model(Electric, Neck, 0.55, 0.08, [0.1, -0.2, 0.2], Combo1x12, 0.3, 0.55)),
        ("electric-crunch", model(Electric, Bridge, 0.7, 0.55, [0.2, 0.1, 0.1], Closed4x12, 0.35, 0.45)),
        ("electric-lead", model(Electric, Bridge, 0.7, 0.85, [0.1, 0.35, 0.0], Closed4x12, 0.45, 0.6)),
        ("bass-finger", model(Bass, Neck, 0.25, 0.05, [0.2, 0.0, -0.1], Bass4x10, 0.3, 0.3)),
        ("bass-pick", model(Bass, Bridge, 0.8, 0.12, [0.1, 0.1, 0.3], Bass4x10, 0.2, 0.3)),
    ]
};

impl Model {
    /// The presets, by id: electric-clean, electric-crunch, electric-lead, bass-finger, bass-pick.
    pub fn presets() -> &'static [(&'static str, Model)] {
        &PRESETS
    }

    pub fn preset(id: &str) -> Option<Model> {
        PRESETS.iter().find(|(k, _)| *k == id).map(|(_, m)| m.clone())
    }

    /// The preset a track gets unless chosen, from its General MIDI program.
    pub fn for_track(track: &Track) -> Model {
        let id = match (track.instrument, track.program) {
            (Instrument::Bass, 34) => "bass-pick",
            (Instrument::Bass, _) => "bass-finger",
            (_, 30) => "electric-lead",
            (_, 29) => "electric-crunch",
            _ => "electric-clean",
        };
        Model::preset(id).unwrap()
    }
}

/// The part as stereo audio, `frames` long at `rate`, played by `model`. `cab`: a mono impulse
/// response at `rate` to play the cabinet instead of the model's own. Drum parts are silent. A
/// driven rhythm part is played twice, a little differently, one take on each side.
pub fn render_model(
    score: &Score,
    part: Part,
    model: &Model,
    cab: Option<&[f32]>,
    rate: u32,
    frames: usize,
) -> [Vec<f32>; 2] {
    let Part::Track(ti) = part else { return [vec![0.0; frames], vec![0.0; frames]] };
    let Some(track) = score.tracks.get(ti) else { return [vec![0.0; frames], vec![0.0; frames]] };
    let take = |k: u32, tune: f32| {
        let mut x = strings(score, ti, model, rate, frames, k, tune);
        amp(&mut x, model, cab, rate);
        x
    };
    let (mut left, mut right) = if model.drive > 0.3 && mostly_chords(track) {
        let (a, b) = (take(0, 0.0), take(1, 0.06));
        let (near, far) = (0.95f32, 0.3f32);
        let l = a.iter().zip(&b).map(|(a, b)| near * a + far * b).collect();
        let r = a.iter().zip(&b).map(|(a, b)| far * a + near * b).collect();
        (l, r)
    } else {
        let a = take(0, 0.0);
        (a.clone(), a)
    };
    room(&mut left, &mut right, rate, 2.0 * model.room);
    [left, right]
}

/// Loudness of the strings before the amplifier, set beside the sampled sounds (whole songs'
/// RMS, clean and driven, guitar and bass, against the built-in font's).
const LEVEL: f32 = 0.108;
const PICKUP_DEPTH: f32 = 0.55;
const MAX_DELAY: usize = 1 << 13;
const MASK: usize = MAX_DELAY - 1;

/// x[n - d] from a delay line (`w` the next place written, `d` >= 2), by cubic Lagrange
/// interpolation: smooth while the length glides.
fn read(buf: &[f32], w: usize, d: f64) -> f32 {
    let d = d.clamp(2.0, (MAX_DELAY - 3) as f64);
    let i = d.floor() as usize;
    let f = (d - i as f64) as f32;
    let at = |k: usize| buf[(w + MAX_DELAY - k) & MASK];
    let (y0, y1, y2, y3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
    let c1 = y2 - y0 / 3.0 - y1 / 2.0 - y3 / 6.0;
    let c2 = (y0 + y2) / 2.0 - y1;
    let c3 = (y3 - y0) / 6.0 + (y1 - y2) / 2.0;
    ((c3 * f + c2) * f + c1) * f + y1
}

/// Phase delay, in samples at angular frequency `w`, of the one-pole low-pass `(1-a)/(1-a z^-1)`.
fn lowpass_delay(a: f32, w: f64) -> f64 {
    let a = a as f64;
    (a * w.sin()).atan2(1.0 - a * w.cos()) / w
}

/// Phase delay of the first-order all-pass `(c + z^-1)/(1 + c z^-1)`.
fn allpass_delay(c: f32, w: f64) -> f64 {
    let c = c as f64;
    let num = (-w.sin()).atan2(c + w.cos());
    let den = (-c * w.sin()).atan2(1.0 + c * w.cos());
    -(num - den) / w
}

/// The string's sound for each instrument: its stiffness (an all-pass in the loop: the higher
/// partials a little sharp, as on a real string, more on a bass), how bright its losses leave it,
/// and where the pick strikes it (a fraction of its length from the bridge).
struct Build {
    stiffness: [f32; 2],
    damping: f32,
    pick_at: f32,
    ring: f32,
}

fn build(m: &Model) -> Build {
    match m.instrument {
        ModelInstrument::Electric => Build { stiffness: [-0.12, 0.0], damping: 0.12, pick_at: 0.13, ring: 3.2 },
        ModelInstrument::Bass => Build { stiffness: [-0.25, -0.25], damping: 0.45, pick_at: 0.18, ring: 3.5 },
    }
}

/// How far from the bridge the pickup is, as a fraction of the string, and its own resonance
/// (the coil's inductance against the cable): Hz and Q.
fn pickup(m: &Model) -> (f32, f32, f32) {
    match (m.instrument, m.pickup) {
        (ModelInstrument::Electric, Pickup::Bridge) => (0.06, 4200.0, 2.0),
        (ModelInstrument::Electric, Pickup::Middle) => (0.16, 3800.0, 1.7),
        (ModelInstrument::Electric, Pickup::Neck) => (0.25, 3200.0, 1.5),
        (ModelInstrument::Bass, Pickup::Bridge) => (0.08, 3000.0, 1.2),
        (ModelInstrument::Bass, Pickup::Middle) => (0.15, 2700.0, 1.1),
        (ModelInstrument::Bass, Pickup::Neck) => (0.22, 2400.0, 1.0),
    }
}

/// All the strings of a track through the pickup, mono, in `take` (`tune` semitones off).
fn strings(score: &Score, ti: usize, m: &Model, rate: u32, frames: usize, take: u32, tune: f32) -> Vec<f32> {
    let mut out = vec![0f32; frames];
    for (s, events) in played(score, ti, take).iter().enumerate() {
        string(events, m, rate as f64, &mut out, (ti as u32) << 8 | (s as u32) | take << 16, tune);
    }
    let (_, hz, q) = pickup(m);
    Filter::LowPass(hz, q).run(&mut out, rate);
    Filter::HighPass(30.0, 0.7).run(&mut out, rate);
    // a driven amp sounds as loud as it is pushed; a bass sits a little higher
    let level = LEVEL * (1.0 + 0.8 * m.drive) * if m.instrument == ModelInstrument::Bass { 1.25 } else { 1.0 };
    out.iter_mut().for_each(|x| *x *= level);
    out
}

/// One string's events into `out` (added).
fn string(events: &[Event], m: &Model, rate: f64, out: &mut [f32], seed: u32, tune: f32) {
    let b = build(m);
    let (pickup_at, _, _) = pickup(m);
    let mut buf = vec![0f32; MAX_DELAY];
    let mut w = 0usize;
    let mut lp = 0f32;
    let mut ap = [(0f32, 0f32); 2];
    let hz = |p: f32| 440.0 * 2f64.powf((p + tune - 69.0) as f64 / 12.0);
    for (k, e) in events.iter().enumerate() {
        let next = events.get(k + 1).map_or(f64::INFINITY, |n| n.start);
        let from = (e.start * rate).round().max(0.0) as usize;
        if from >= out.len() {
            break;
        }
        let damp_at = e.end.min(next);
        let last = (next.min(damp_at + 0.6) * rate).round().min(out.len() as f64) as usize;
        let damp_n = (damp_at * rate) as usize;
        // the pick: a shaped pulse and some noise, one period long, through the comb of where
        // it strikes; harder picks and harder strokes are brighter
        let period = rate / hz(e.pitch);
        let mut exc: Vec<f32> = Vec::new();
        if e.pluck > 0.0 {
            let len = period.round().max(4.0) as usize;
            let mut bright = (m.attack * (0.6 + 0.5 * e.pluck) * (e.bright / 0.6).min(1.4)).clamp(0.05, 1.0);
            if e.palm {
                bright *= 0.4;
            }
            // the pick pushes the string and lets go: a smooth decay whose length sets how soft the
            // stroke is (its spectrum falls without notches), with a little scrape of noise
            let tau = (1.0 - bright) * 0.12 * len as f32 + 0.6;
            let mut noise = seed.wrapping_mul(2_654_435_761) ^ (k as u32).wrapping_mul(40_503) | 1;
            let mut nlp = 0f32;
            let kn = 0.08 + 0.85 * bright;
            let noisy = if e.noisy { 1.0 } else { 0.06 + 0.12 * bright };
            exc = (0..len)
                .map(|i| {
                    noise ^= noise << 13;
                    noise ^= noise >> 17;
                    noise ^= noise << 5;
                    nlp += kn * ((noise as f32 / u32::MAX as f32) * 2.0 - 1.0 - nlp);
                    (-(i as f32) / tau).exp() * (1.0 - noisy) + noisy * nlp
                })
                .collect();
            let at = b.pick_at + 0.03 * (hash01(seed, k as u32, 3) - 0.5);
            let pick = ((len as f32) * at).round().max(1.0) as usize;
            for i in (pick..len).rev() {
                exc[i] -= exc[i - pick];
            }
            let mean = exc.iter().sum::<f32>() / len as f32;
            exc.iter_mut().for_each(|x| *x -= mean);
            let peak = exc.iter().fold(1e-6f32, |p, x| p.max(x.abs()));
            // a short period holds less of the pick's energy: high notes would come out quiet
            let high = (hz(e.pitch) as f32 / 300.0).max(1.0).powf(0.5);
            let gain = e.pluck * high / peak;
            exc.iter_mut().for_each(|x| *x *= gain);
        }
        // the pick stops what was ringing first (quickly, not at once: that would click)
        let damper_n = if e.pluck > 0.0 { ((0.0015 * rate) as usize).min((period * 0.8) as usize) } else { 0 };
        let mut delays = (0.0f64, 0.0f64, f64::NAN);
        for (j, o) in out.iter_mut().enumerate().take(last).skip(from) {
            let t = j as f64 / rate;
            let f = hz(e.pitch_at(t));
            let released = j >= damp_n;
            let (ring, a) = if released {
                (0.06, 0.6)
            } else if e.noisy {
                (0.04, 0.7)
            } else if e.palm {
                (0.18, 0.62)
            } else {
                (b.ring * (e.ring / 3.0).clamp(0.3, 2.0), b.damping)
            };
            // the loop's own filters delay it too: the line is shorter by as much
            if (f - delays.2).abs() > 0.01 || (j - from).is_multiple_of(64) {
                let wf = std::f64::consts::TAU * f / rate;
                let disp: f64 = b.stiffness.iter().filter(|c| **c != 0.0).map(|c| allpass_delay(*c, wf)).sum();
                delays = (lowpass_delay(a, wf), disp, f);
            }
            let n = rate / f;
            let x = read(&buf, w, n - delays.0 - delays.1);
            let g = 10f32.powf(-3.0 / (ring * f as f32));
            lp = (1.0 - a) * x + a * lp;
            let mut v = g * lp;
            for (c, st) in b.stiffness.iter().zip(ap.iter_mut()) {
                if *c != 0.0 {
                    let y = c * v + st.0 - c * st.1;
                    st.0 = v;
                    st.1 = y;
                    v = y;
                }
            }
            if j - from < damper_n {
                v *= 0.88;
            }
            if let Some(x) = exc.get(j - from) {
                v += *x;
            }
            buf[w] = v;
            w = (w + 1) & MASK;
            // the pickup hears the string at its place: the wave and its reflection off the bridge
            // (a pickup is wide, so its notches are shallow)
            *o += v - PICKUP_DEPTH * read(&buf, w, 1.0 + (pickup_at as f64 * n).max(1.0));
        }
        if (last as f64) < (next * rate).min(out.len() as f64) {
            buf.iter_mut().for_each(|x| *x = 0.0);
            lp = 0.0;
            ap = [(0.0, 0.0); 2];
        }
    }
}

/// The amplifier, the cabinet (or `cab`, an impulse response) over a take, keeping its loudness.
fn amp(x: &mut [f32], m: &Model, cab: Option<&[f32]>, rate: u32) {
    use Filter::*;
    let mut dummy: Vec<f32> = Vec::new();
    level_kept(x, &mut dummy, |x, _| {
        let drive = m.drive.clamp(0.0, 1.0);
        if drive > 0.15 {
            // tighten the lows and push the mids into the valves, as players do
            HighPass(50.0 + 30.0 * drive, 0.7).run(x, rate);
            Peak(800.0, 0.8, 3.0 * drive).run(x, rate);
            let gain = 10f32.powf(drive * 40.0 / 20.0);
            preamp(x, gain, 0.25 * drive);
        }
        // the tone stack, with a Fender-like dip in the mids at its centre
        LowShelf(120.0, 9.0 * m.bass).run(x, rate);
        Peak(650.0, 0.7, 9.0 * m.mid - 2.0).run(x, rate);
        HighShelf(2500.0, 9.0 * m.treble).run(x, rate);
        if drive > 0.15 {
            // the power stage: a gentler squash
            x.iter_mut().for_each(|v| *v = (1.5 * *v).tanh() / 1.5);
        }
        match cab {
            Some(ir) => convolve(x, ir),
            None => cabinet(m).iter().for_each(|f| f.run(x, rate)),
        }
    });
}

/// The cabinet as filters: the speaker's low resonance, its cone's presence peaks and the steep
/// fall above about 5 kHz, darker towards the cone's edge.
fn cabinet(m: &Model) -> Vec<Filter> {
    use Filter::*;
    let edge = m.mic.clamp(0.0, 1.0);
    let top = 1.0 - 0.3 * edge;
    match m.cabinet {
        Cabinet::Combo1x12 => vec![
            HighPass(75.0, 0.7),
            Peak(120.0, 1.2, 3.0),
            LowShelf(160.0, -2.0),
            Peak(2500.0, 1.5, 4.0 - 4.0 * edge),
            LowPass(6500.0 * top, 0.7),
            LowPass(6500.0 * top, 0.9),
        ],
        Cabinet::Closed4x12 => vec![
            HighPass(65.0, 0.7),
            Peak(110.0, 1.0, 8.0),
            Peak(400.0, 0.8, 3.0),
            Peak(2200.0, 1.0, 7.0),
            Peak(3800.0, 2.0, 4.0 - 4.0 * edge),
            LowPass(5000.0 * top, 0.7),
            LowPass(5000.0 * top, 0.9),
        ],
        Cabinet::Bass4x10 => {
            vec![
                HighPass(35.0, 0.7),
                LowShelf(300.0, 12.0),
                Peak(90.0, 0.8, 4.0),
                Peak(2500.0, 1.0, 3.0 - 3.0 * edge),
                LowPass(5000.0 * top, 0.7),
                LowPass(5000.0 * top, 0.9),
            ]
        }
    }
}

/// The valves of a preamp: an asymmetric soft clip (`bias` adds the even harmonics), at four
/// times the rate so its harmonics don't fold back down as noise.
fn preamp(x: &mut [f32], gain: f32, bias: f32) {
    // a windowed-sinc half-band-ish low-pass for 4x, 12 taps a phase
    const TAPS: usize = 48;
    let h: Vec<f32> = (0..TAPS)
        .map(|i| {
            let n = i as f32 - (TAPS - 1) as f32 / 2.0;
            let sinc =
                if n == 0.0 { 1.0 } else { (std::f32::consts::PI * n / 4.0).sin() / (std::f32::consts::PI * n / 4.0) };
            let win = 0.42 - 0.5 * (std::f32::consts::TAU * i as f32 / (TAPS - 1) as f32).cos()
                + 0.08 * (2.0 * std::f32::consts::TAU * i as f32 / (TAPS - 1) as f32).cos();
            sinc * win / 4.0
        })
        .collect();
    let norm: f32 = h.iter().sum();
    let h: Vec<f32> = h.iter().map(|v| v / norm).collect();
    let shape = |v: f32| (gain * v + bias).tanh() - bias.tanh();
    let mut hist_in = [0f32; TAPS / 4];
    let mut hist_up = [0f32; TAPS];
    let mut hi = 0usize;
    for v in x.iter_mut() {
        hist_in.rotate_right(1);
        hist_in[0] = *v;
        for p in 0..4 {
            // the upsampled point p of 4
            let mut u = 0.0;
            for (k, xin) in hist_in.iter().enumerate() {
                u += h[p + 4 * k] * xin;
            }
            hist_up[hi] = shape(4.0 * u);
            hi = (hi + 1) % TAPS;
        }
        // back down: only every fourth point is needed
        let mut y = 0.0;
        for (j, hj) in h.iter().enumerate() {
            y += hj * hist_up[(hi + TAPS - 1 - j) % TAPS];
        }
        *v = y;
    }
}

/// `x` convolved with `ir` (by blocks, through the FFT), the same length.
fn convolve(x: &mut [f32], ir: &[f32]) {
    use realfft::RealFftPlanner;
    if ir.is_empty() || x.is_empty() {
        return;
    }
    let block = 4096usize;
    let size = (block + ir.len()).next_power_of_two();
    let mut planner = RealFftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(size);
    let inv = planner.plan_fft_inverse(size);
    let mut buf = fwd.make_input_vec();
    buf[..ir.len()].copy_from_slice(ir);
    let mut irs = fwd.make_output_vec();
    fwd.process(&mut buf, &mut irs).unwrap();
    let mut out = vec![0f32; x.len() + size];
    let mut spec = fwd.make_output_vec();
    for start in (0..x.len()).step_by(block) {
        let end = (start + block).min(x.len());
        buf.iter_mut().for_each(|v| *v = 0.0);
        buf[..end - start].copy_from_slice(&x[start..end]);
        fwd.process(&mut buf, &mut spec).unwrap();
        for (s, h) in spec.iter_mut().zip(&irs) {
            *s *= h;
        }
        inv.process(&mut spec, &mut buf).unwrap();
        for (i, v) in buf.iter().enumerate() {
            out[start + i] += v / size as f32;
        }
    }
    x.copy_from_slice(&out[..x.len()]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(n: Note, instrument: Instrument, strings: Vec<u8>, beats: usize) -> Score {
        let mut bar = MasterBar::new(4, 4);
        bar.times = vec![0.0, 0.5, 1.0, 1.5, 2.0];
        let mut b = vec![Beat { dur: Duration::plain(1), notes: vec![n], text: None }];
        if beats == 2 {
            b = vec![
                Beat { dur: Duration::plain(2), notes: vec![b[0].notes[0].clone()], text: None },
                Beat { dur: Duration::plain(2), notes: vec![], text: None },
            ];
        }
        Score {
            title: String::new(),
            artist: String::new(),
            tempo: 120.0,
            drums: Vec::new(),
            source: None,
            bars: vec![bar],
            tracks: vec![Track {
                name: "t".into(),
                instrument,
                stem: None,
                strings,
                frets: 22,
                capo: 0,
                program: 27,
                bars: vec![Bar { beats: b }],
            }],
        }
    }

    fn guitar(n: Note) -> Score {
        one(n, Instrument::Guitar, vec![64, 59, 55, 50, 45, 40], 1)
    }

    /// The strongest period between `lo` and `hi` samples, by autocorrelation, in Hz.
    fn pitch(x: &[f32], rate: f64, lo: usize, hi: usize) -> f64 {
        let c = |l: usize| x.iter().zip(&x[l..]).map(|(p, q)| p * q).sum::<f32>();
        let best = (lo..hi).max_by(|&a, &b| c(a).total_cmp(&c(b))).unwrap();
        // parabolic peak for the fraction
        let (a, b, cc) = (c(best - 1), c(best), c(best + 1));
        let frac = 0.5 * (a - cc) / (a - 2.0 * b + cc);
        rate / (best as f64 + frac as f64)
    }

    fn mono(s: &Score, m: &Model) -> Vec<f32> {
        let rate = 44_100;
        let [l, r] = render_model(s, Part::Track(0), m, None, rate, rate as usize * 3);
        l.iter().zip(&r).map(|(a, b)| 0.5 * (a + b)).collect()
    }

    #[test]
    fn strings_play_in_tune() {
        let rate = 44_100.0;
        for id in ["electric-clean", "electric-crunch"] {
            let m = Model::preset(id).unwrap();
            // A on the 5th fret of the high E string, and the low E open
            let a = mono(&guitar(Note::new(1, 5)), &m);
            let hz = pitch(&a[8820..17640], rate, 60, 200);
            assert!((hz - 440.0).abs() < 440.0 * 0.006, "{id} A {hz}");
            let e = mono(&guitar(Note::new(6, 0)), &m);
            let hz = pitch(&e[8820..26460], rate, 400, 1400);
            assert!((hz - 82.41).abs() < 82.41 * 0.006, "{id} E {hz}");
        }
        let bass = one(Note::new(4, 0), Instrument::Bass, vec![43, 38, 33, 28], 1);
        let b = mono(&bass, &Model::preset("bass-finger").unwrap());
        let hz = pitch(&b[8820..30870], rate, 800, 1500);
        assert!((hz - 41.2).abs() < 41.2 * 0.008, "bass E {hz}");
    }

    #[test]
    fn bends_move_the_ringing_string() {
        let mut n = Note::new(1, 5);
        let at = |at: f32, semitones: f32| BendPoint { at, semitones };
        n.bend = Some(Bend { points: vec![at(0.0, 0.0), at(0.5, 0.0), at(0.75, 2.0), at(1.0, 2.0)] });
        let x = mono(&guitar(n), &Model::preset("electric-clean").unwrap());
        let hz = pitch(&x[(1.6 * 44_100.0) as usize..(1.75 * 44_100.0) as usize], 44_100.0, 60, 200);
        assert!((hz - 493.9).abs() < 493.9 * 0.01, "{hz}");
    }

    #[test]
    fn hammer_ons_are_not_struck_again() {
        let mut a = Note::new(3, 5);
        a.hammer = true;
        let mut s = guitar(a);
        s.tracks[0].bars[0].beats = vec![
            Beat { dur: Duration::plain(4), notes: vec![s.tracks[0].bars[0].beats[0].notes[0].clone()], text: None },
            Beat { dur: Duration::plain(2), notes: vec![Note::new(3, 7)], text: None },
        ];
        let x = mono(&s, &Model::preset("electric-clean").unwrap());
        let rms = |a: f64, b: f64| {
            let s = &x[(a * 44_100.0) as usize..(b * 44_100.0) as usize];
            (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt()
        };
        // no new attack at the hammer-on: the string only goes on dying away
        assert!(rms(0.5, 0.55) < rms(0.0, 0.05), "{} {}", rms(0.5, 0.55), rms(0.0, 0.05));
        // and it sounds at the new pitch (D4, 293.7 Hz)
        let hz = pitch(&x[(0.6 * 44_100.0) as usize..(0.75 * 44_100.0) as usize], 44_100.0, 110, 200);
        assert!((hz - 293.7).abs() < 293.7 * 0.008, "{hz}");
    }

    #[test]
    fn palm_mutes_die_quickly() {
        let mut n = Note::new(6, 0);
        n.palm_mute = true;
        let m = Model::preset("electric-crunch").unwrap();
        let pm = mono(&guitar(n), &m);
        let open = mono(&guitar(Note::new(6, 0)), &m);
        let rms = |x: &[f32], a: usize, b: usize| (x[a..b].iter().map(|v| v * v).sum::<f32>() / (b - a) as f32).sqrt();
        assert!(rms(&pm, 13_230, 17_640) < 0.3 * rms(&open, 13_230, 17_640));
    }

    #[test]
    fn loud_enough_and_never_clipping() {
        for (id, m) in Model::presets() {
            let s = if m.instrument == ModelInstrument::Bass {
                one(Note::new(3, 3), Instrument::Bass, vec![43, 38, 33, 28], 2)
            } else {
                one(Note::new(5, 3), Instrument::Guitar, vec![64, 59, 55, 50, 45, 40], 2)
            };
            let x = mono(&s, m);
            let peak = x.iter().fold(0f32, |p, v| p.max(v.abs()));
            assert!(peak > 0.03 && peak < 1.0, "{id} {peak}");
            assert!(x.iter().all(|v| v.is_finite()), "{id}");
        }
    }

    #[test]
    fn presets_round_trip() {
        for (id, m) in Model::presets() {
            let j = serde_json::to_string(m).unwrap();
            assert_eq!(&serde_json::from_str::<Model>(&j).unwrap(), m, "{id}");
        }
        assert!(Model::preset("nope").is_none());
    }

    #[test]
    fn an_impulse_response_plays_the_cabinet() {
        let mut x = vec![0f32; 10_000];
        x[100] = 1.0;
        let ir = [0.5f32, 0.25, 0.0, -0.1];
        convolve(&mut x, &ir);
        assert!((x[100] - 0.5).abs() < 1e-4 && (x[101] - 0.25).abs() < 1e-4 && (x[103] + 0.1).abs() < 1e-4);
    }
}
